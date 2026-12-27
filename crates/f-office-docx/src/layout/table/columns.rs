//! Unified table column-width solver (`solve_columns`) for both fixed-layout (`w:tblLayout="fixed"`)
//! and autofit (`w:tblLayout` absent or `"autofit"`) tables.
//!
//! Autofit column widths are solved from cell content bounds (`min`, `max`), explicit cell widths
//! (`dxa` and `pct`), multi-column spans (`gridSpan`, `gridBefore`, `gridAfter`), and table width
//! constraints (`w:tblW` and room) rather than relying on cached `w:tblGrid` widths, so Word-saved
//! and generator-authored tables follow the same rules.

use std::cmp::Ordering;
use std::num::NonZeroUsize;

use f_office_units::{Length, div_round, div_round_i128};

use super::shape::{Context, PageEdges, TableGrid, row_spans};
use super::{Sides, Slot, Span, width};
use crate::layout::Column;
use crate::layout::decisions::{
    AskedCell, ColumnAsk, PercentLeast, ShortfallPayers, SpanAsk, SpanLeast, SpanOrder, SpanShare,
    SpanText, TableRules, TwipShares, spread_from_first,
};
use crate::mode::ModeRules;
use crate::params::{
    FIXED_COLUMN_FLOOR_EXTRA, FIXED_TABLE_GRID_TOLERANCE, MAX_TABLE_UNBROKEN_CONTENT,
    MIN_TABLE_CELL_CONTENT,
};
use crate::props::Border;
use crate::styles::TableStyle;
use crate::table::{Merge, PreferredWidth, Row, Table, TableAlignment, TableLayout};

/// 100% in OOXML fiftieths of a percent (`5,000`).
const FULL_PERCENT: i64 =
    f_office_units::scale::FIFTIETHS_PER_PERCENT * f_office_units::scale::PERCENT;

/// Measured content widths of one table cell (without its own margins or borders).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CellContent {
    /// Minimum unbreakable width (widest word with margin-clamped indents), or `None` if empty.
    pub(super) min: Option<Length>,
    /// Unwrapped content width (widest unbroken line with indents).
    pub(super) max: Length,
}

/// How a grid column's preferred width was specified or deduced.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum AskedWidth {
    /// No explicit width (`w:tcW` absent or `auto`).
    #[default]
    Auto,
    /// Explicit width in twips (`w:tcW w:type="dxa"`) or deduced from a multi-column span.
    Fixed { width: Length, from_span: bool },
    /// Percentage width (`w:tcW w:type="pct"`), resolved to twips against the target width.
    Percent { fiftieths: i64, width: Length },
}

impl AskedWidth {
    const fn is_auto(self) -> bool {
        matches!(self, Self::Auto)
    }

    const fn is_pct(self) -> bool {
        matches!(self, Self::Percent { .. })
    }

    const fn is_span_deduced(self) -> bool {
        matches!(
            self,
            Self::Fixed {
                from_span: true,
                ..
            }
        )
    }

    const fn explicit(self) -> Option<Length> {
        match self {
            Self::Auto => None,
            Self::Fixed { width, .. } | Self::Percent { width, .. } => Some(width),
        }
    }

    fn add_explicit(&mut self, delta: Length) {
        if let Self::Fixed { width, .. } | Self::Percent { width, .. } = self {
            *width += delta;
        }
    }

    const fn percent_fiftieths(self) -> Option<i64> {
        match self {
            Self::Percent { fiftieths, .. } => Some(fiftieths),
            _ => None,
        }
    }
}

/// Per-column bounds and preferred width collected for an autofit table.
#[derive(Clone, Copy, Debug, Default)]
struct ColumnSpec {
    /// Minimum unbreakable column width (including margins, borders, and cell spacing).
    min: Length,
    /// Widest unwrapped content width across all cells in this column (including margins/spacing).
    max: Length,
    /// `max` of the column's own cells, before the cells over several columns widen it.
    own_max: Length,
    /// Widest unwrapped content width contributed specifically by `tcW="auto"` cells.
    auto_max: Length,
    /// Maximum cell padding (margins, borders, and spacing) for overflow `min` scaling.
    pad: Length,
    /// Resolved preferred width (`Auto`, `Fixed`, or `Percent`).
    asked: AskedWidth,
    /// Explicit `tcW dxa` width locked as a floor by `w:noWrap`.
    nowrap_floor: Option<Length>,
}

impl ColumnSpec {
    /// Column's requested width during final fitting: explicit `pct` ignores `auto_max`, explicit
    /// `dxa` yields to wider `auto` cells in the same column, and `Auto` uses `max`. Always at
    /// least `min`.
    fn effective_asked(&self) -> Length {
        match self.asked {
            AskedWidth::Auto => self.max.max(self.min),
            AskedWidth::Fixed { width, .. } => width.max(self.auto_max).max(self.min),
            AskedWidth::Percent { width, .. } => width.max(self.min),
        }
    }

    /// Column's requested width during multi-column span constraint propagation.
    fn span_asked(&self) -> Length {
        self.asked.explicit().unwrap_or(self.max).max(self.min)
    }

    /// Strips a column's cell-spacing share so autofit scaling applies only to the cell widths
    /// themselves, matching how Word reserves spacing outside proportional widening.
    fn without_spacing(&mut self, sp: Length) {
        self.min = (self.min - sp).max(Length::ZERO);
        self.max = (self.max - sp).max(Length::ZERO);
        self.own_max = (self.own_max - sp).max(Length::ZERO);
        self.auto_max = (self.auto_max - sp).max(Length::ZERO);
        self.pad = (self.pad - sp).max(Length::ZERO);
        if let AskedWidth::Fixed { width, .. } | AskedWidth::Percent { width, .. } = &mut self.asked
        {
            *width = (*width - sp).max(Length::ZERO);
        }
        if let Some(floor) = &mut self.nowrap_floor {
            *floor = (*floor - sp).max(Length::ZERO);
        }
    }
}

/// A multi-column cell or phantom (`gridBefore` / `gridAfter`) constraint over `first..end`.
#[derive(Clone, Copy, Debug)]
struct SpanConstraint {
    first: usize,
    end: usize,
    dxa: Option<Length>,
    pct: Option<i64>,
    min: Length,
    max: Length,
}

impl SpanConstraint {
    /// Resolved span target width in twips, including `w:tblCellSpacing` if set.
    fn resolved_width(
        &self,
        ncols: usize,
        spacing: Option<Length>,
        preferred: Option<Length>,
    ) -> Option<Length> {
        let mut span_w = self.dxa.or_else(|| {
            let target = preferred?;
            PreferredWidth::Percent(self.pct?).of(target)
        })?;
        if let Some(s) = spacing {
            let edges = i64::from(self.first == 0) + i64::from(self.end == ncols);
            span_w += s * (2 + edges);
        }
        Some(span_w)
    }

    /// What the spanning cell asks for: twips where it asks for them, else a percent, else
    /// nothing.
    fn ask(&self) -> SpanAsk {
        match (self.dxa, self.pct) {
            (Some(_), _) => SpanAsk::Twips,
            (None, Some(_)) => SpanAsk::Percent,
            (None, None) => SpanAsk::Nothing,
        }
    }
}

/// Raw single-column observations and multi-column span constraints scanned from table rows.
struct ScannedTable {
    specs: Vec<ColumnSpec>,
    raw_dxa: Vec<Option<Length>>,
    phantom_dxa: Vec<Option<Length>>,
    raw_pct: Vec<Option<i64>>,
    /// The cells over several columns, by their first column and then by the number of their
    /// columns.
    multi_spans: Vec<SpanConstraint>,
    /// The indices into `multi_spans` in the order of the rows, from the left in a row.
    row_order: Vec<usize>,
    spacing: Option<Length>,
}

/// Rounds a non-negative length up to whole twips (`ceil`).
pub(super) fn ceil_twip(len: Length) -> Length {
    let units = len.units();
    if units <= 0 {
        return Length::ZERO;
    }
    let twips = (units + Length::UNITS_PER_TWIP - 1) / Length::UNITS_PER_TWIP;
    Length::from_twips(twips).unwrap_or(len)
}

/// Rounds a length to the nearest whole twip.
fn round_twip(len: Length) -> i64 {
    div_round(len.units(), Length::UNITS_PER_TWIP)
}

/// Converts whole-twip counts to `Length`s, falling back to `Length::ZERO` on overflow.
fn twips_to_lengths(twips: Vec<i64>) -> Vec<Length> {
    twips
        .into_iter()
        .map(|t| Length::from_twips(t).unwrap_or(Length::ZERO))
        .collect()
}

/// Updates an optional maximum value in place.
fn update_max<T: Ord + Copy>(slot: &mut Option<T>, value: T) {
    *slot = Some(slot.map_or(value, |cur| cur.max(value)));
}

/// The share `part / whole` of `length`, to the nearest unit of the display list. `None` when
/// `whole` is not above zero or the share does not fit.
fn share(length: Length, part: Length, whole: Length) -> Option<Length> {
    if whole <= Length::ZERO {
        return None;
    }
    let units = div_round_i128(
        i128::from(length.units()) * i128::from(part.units()),
        i128::from(whole.units()),
    );
    i64::try_from(units).ok().map(Length::from_units)
}

/// The shares of a spanning cell's `excess` that the columns of `weights` take, each in
/// proportion to its weight and rounded as `rounding` says; equal shares, cut toward zero, where
/// the weights add up to zero or less.
fn span_shares(rounding: SpanShare, excess: Length, weights: &[Length]) -> Vec<Length> {
    let whole: Length = weights.iter().copied().sum();
    if whole <= Length::ZERO {
        let count = i64::try_from(weights.len()).unwrap_or(1).max(1);
        return vec![excess.div_toward_zero(count); weights.len()];
    }
    match rounding {
        SpanShare::Nearest => weights
            .iter()
            .map(|&part| share(excess, part, whole).unwrap_or(Length::ZERO))
            .collect(),
        SpanShare::NearestTwip => {
            let units: Vec<i64> = weights.iter().map(|w| w.units()).collect();
            nearest_twip_shares(excess, &units)
        }
    }
}

/// The shares of `whole` among `weights` (in one unit), each to the nearest twip with a half up,
/// and the twips that they lack of `whole` at its nearest twip given one per column from the
/// first, as many times over as they need where the weights add up to zero; twips that they pass
/// it by stay.
fn nearest_twip_shares(whole: Length, weights: &[i64]) -> Vec<Length> {
    let sum: i128 = weights.iter().map(|&w| i128::from(w.max(0))).sum();
    let denominator = sum * i128::from(Length::UNITS_PER_TWIP);
    let each: Vec<i64> = weights
        .iter()
        .map(|&w| {
            let numerator = i128::from(whole.units()) * i128::from(w.max(0));
            i64::try_from(div_round_i128(numerator, denominator)).unwrap_or(0)
        })
        .collect();
    let lacking = (round_twip(whole) - each.iter().sum::<i64>()).max(0);
    twips_to_lengths(spread_from_first(each, lacking))
}

/// Distributes `total_twips` across `weights` in whole twips using largest-remainder (Hamilton)
/// rounding so the sum equals `total_twips` exactly.
fn distribute_twips(total_twips: i64, weights: &[i64]) -> Vec<i64> {
    share_twips(total_twips, weights, TwipShares::LargestRemainder)
}

/// Equal distribution of `total_twips` across `n` buckets, adding `+1` left-to-right for remainder.
fn distribute_equal(total_twips: i64, n: usize) -> Vec<i64> {
    let count = i64::try_from(n).unwrap_or(1);
    let base = total_twips / count;
    let rem = total_twips - base * count;
    (0..n)
        .map(|i| base + i64::from(i64::try_from(i).unwrap_or(0) < rem))
        .collect()
}

/// `total_twips` shared out among `weights` in whole twips as `form` says, so that the shares
/// add up to `total_twips`; equal shares where no weight is above zero.
fn share_twips(total_twips: i64, weights: &[i64], form: TwipShares) -> Vec<i64> {
    let n = weights.len();
    if n == 0 {
        return Vec::new();
    }
    let sum: i128 = weights.iter().map(|&w| i128::from(w.max(0))).sum();
    if sum <= 0 {
        return distribute_equal(total_twips, n);
    }
    match form {
        TwipShares::NearestEdgesLastDown | TwipShares::DownEdgesLastNearest => {
            edge_shares(total_twips, weights, sum, form)
        }
        TwipShares::NearestFromFirst => nearest_shares(total_twips, weights, sum),
        TwipShares::WholeFiftieths
        | TwipShares::FiftiethsMadeUpFromFirst
        | TwipShares::WholeFiftiethsSpareToAll => {
            whole_fiftieths_shares(total_twips, total_twips, weights, sum, form)
        }
        TwipShares::DownFromLast => {
            let (mut out, _, extra) = cut_down_shares(total_twips, weights, sum);
            give_one_each(out.iter_mut().zip(weights).rev(), extra);
            out
        }
        TwipShares::DownFromFirst => {
            let (mut out, _, extra) = cut_down_shares(total_twips, weights, sum);
            give_one_each(out.iter_mut().zip(weights), extra);
            out
        }
        TwipShares::LargestRemainder => {
            let (mut out, rems, extra) = cut_down_shares(total_twips, weights, sum);
            give_to_largest_remainders(&mut out, rems, extra);
            out
        }
    }
}

/// `total_twips` shared among `weights` (of sum `sum`, above zero), each share rounded to the
/// nearest twip, a half up, and the total less the sum of the shares given out, or taken back,
/// one twip per column from the first.
fn nearest_shares(total_twips: i64, weights: &[i64], sum: i128) -> Vec<i64> {
    let each: Vec<i64> = weights
        .iter()
        .map(|&w| {
            let part = i128::from(total_twips) * i128::from(w.max(0));
            i64::try_from(div_round_i128(part, sum)).unwrap_or(0)
        })
        .collect();
    let residual = total_twips - each.iter().sum::<i64>();
    spread_from_first(each, residual)
}

/// The shares of `total_twips` among `weights` (of sum `sum`, above zero) cut down to whole
/// twips, each share's remainder with its column, and the twips that are left.
fn cut_down_shares(
    total_twips: i64,
    weights: &[i64],
    sum: i128,
) -> (Vec<i64>, Vec<(i128, usize)>, i64) {
    let mut out = Vec::with_capacity(weights.len());
    let mut rems = Vec::with_capacity(weights.len());
    for (i, &w) in weights.iter().enumerate() {
        let part = i128::from(total_twips) * i128::from(w.max(0));
        out.push(i64::try_from(part / sum).unwrap_or(0));
        rems.push((part % sum, i));
    }
    let extra = (total_twips - out.iter().sum::<i64>()).max(0);
    (out, rems, extra)
}

/// `extra` twips given one per column to the largest remainders of `rems` first, the first
/// column first among equal remainders.
fn give_to_largest_remainders(out: &mut [i64], mut rems: Vec<(i128, usize)>, extra: i64) {
    rems.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for &(_, idx) in rems.iter().take(usize::try_from(extra).unwrap_or(0)) {
        if let Some(slot) = out.get_mut(idx) {
            *slot += 1;
        }
    }
}

/// `total_twips` of a table of `table_twips` shared among `weights` (of sum `sum`, above zero)
/// by whole fiftieths of a percent of the table's width: the total taken as its nearest whole
/// fiftieths of the table's width (100% where the two are equal), each weight scaled to its
/// nearest whole fiftieth of that (a half up), and under `FiftiethsMadeUpFromFirst` the
/// fiftieths that they lack of it given one per column from the first; each share the nearest
/// twip of its fiftieths of `table_twips`, and the twips that those shares miss or pass
/// `total_twips` by given out, or taken back, one per column from the first.
fn whole_fiftieths_shares(
    total_twips: i64,
    table_twips: i64,
    weights: &[i64],
    sum: i128,
    form: TwipShares,
) -> Vec<i64> {
    let each = nearest_fiftieths_twips(total_twips, table_twips, weights, sum, form);
    let residual = total_twips - each.iter().sum::<i64>();
    spread_from_first(each, residual)
}

/// The whole twips that the percent columns of a narrowed table take of `total_twips`, the rest
/// of a table of `table_twips` beside the least widths of its other columns, and the twips of
/// that rest that they leave to every column of the table.
struct NarrowedTwips {
    percent: Vec<i64>,
    spare: i64,
}

/// As `whole_fiftieths_shares`, but under `TwipShares::WholeFiftiethsSpareToAll` the twips that
/// the shares lack of `total_twips` left as spare twips for every column of the table.
fn whole_fiftieths_narrowed(
    total_twips: i64,
    table_twips: i64,
    weights: &[i64],
    sum: i128,
    form: TwipShares,
) -> NarrowedTwips {
    let each = nearest_fiftieths_twips(total_twips, table_twips, weights, sum, form);
    let residual = total_twips - each.iter().sum::<i64>();
    if form == TwipShares::WholeFiftiethsSpareToAll && residual > 0 {
        return NarrowedTwips {
            percent: each,
            spare: residual,
        };
    }
    NarrowedTwips {
        percent: spread_from_first(each, residual),
        spare: 0,
    }
}

/// The twips of the shares of `whole_fiftieths_shares` before the twips that they miss or pass
/// `total_twips` by are given out or taken back: each the nearest twip of its fiftieths of
/// `table_twips`.
fn nearest_fiftieths_twips(
    total_twips: i64,
    table_twips: i64,
    weights: &[i64],
    sum: i128,
    form: TwipShares,
) -> Vec<i64> {
    let full = i128::from(FULL_PERCENT);
    let table = i128::from(table_twips.max(1));
    let room = div_round_i128(i128::from(total_twips) * full, table);
    let mut fiftieths: Vec<i64> = weights
        .iter()
        .map(|&w| i64::try_from(div_round_i128(i128::from(w.max(0)) * room, sum)).unwrap_or(0))
        .collect();
    let missing = i64::try_from(room).unwrap_or(0) - fiftieths.iter().sum::<i64>();
    if form == TwipShares::FiftiethsMadeUpFromFirst && missing > 0 {
        fiftieths = spread_from_first(fiftieths, missing);
    }
    fiftieths
        .iter()
        .map(|&f| i64::try_from(div_round_i128(table * i128::from(f), full)).unwrap_or(0))
        .collect()
}

/// `total_twips` shared among `weights` (of sum `sum`, above zero) by the edges between the
/// columns: each edge the sum of the shares before it in whole twips, rounded as `form` says for
/// the edges before the last one and for the last one, and each width the twips between two
/// edges.
fn edge_shares(total_twips: i64, weights: &[i64], sum: i128, form: TwipShares) -> Vec<i64> {
    let last = weights.len().saturating_sub(1);
    let mut before = 0_i128;
    let mut edge = 0_i64;
    let mut out = Vec::with_capacity(weights.len());
    for (index, &weight) in weights.iter().enumerate() {
        let next = if index == last {
            total_twips
        } else {
            before += i128::from(weight.max(0));
            let exact = i128::from(total_twips) * before;
            let up = index + 1 == last;
            let whole = match form {
                TwipShares::NearestEdgesLastDown if up => (exact + sum - 1).div_euclid(sum),
                TwipShares::DownEdgesLastNearest if !up => exact.div_euclid(sum),
                _ => div_round_i128(exact, sum),
            };
            i64::try_from(whole).unwrap_or(total_twips)
        };
        out.push(next - edge);
        edge = next;
    }
    out
}

/// One twip more for each of `slots` of a weight above zero, in their order, until `extra`
/// twips are given.
fn give_one_each<'a>(slots: impl Iterator<Item = (&'a mut i64, &'a i64)>, mut extra: i64) {
    for (width, &weight) in slots {
        if extra <= 0 {
            break;
        }
        if weight > 0 {
            *width += 1;
            extra -= 1;
        }
    }
}

/// Distributes `total_twips` across `caps` (`0 <= take_i <= cap_i`) using half-up rounding per
/// column followed by left-to-right `+/- 1` adjustment so the sum equals `total_twips` exactly.
fn distribute_capped_round_lr(total_twips: i64, caps: &[i64]) -> Vec<i64> {
    let total_cap: i64 = caps.iter().copied().sum();
    if total_cap <= 0 {
        return vec![0_i64; caps.len()];
    }
    let den = i128::from(total_cap);
    let mut takes: Vec<i64> = caps
        .iter()
        .map(|&cap| {
            let num = i128::from(total_twips) * i128::from(cap);
            i64::try_from((num + den / 2) / den).unwrap_or(0).min(cap)
        })
        .collect();
    let rem = total_twips - takes.iter().copied().sum::<i64>();
    adjust_capped_remainder(&mut takes, caps, rem);
    takes
}

fn adjust_capped_remainder(takes: &mut [i64], caps: &[i64], rem: i64) {
    if rem > 0 {
        add_capped_remainder(takes, caps, rem);
    } else if rem < 0 {
        sub_capped_remainder(takes, -rem);
    }
}

fn add_capped_remainder(takes: &mut [i64], caps: &[i64], mut rem: i64) {
    for (take, &cap) in takes.iter_mut().zip(caps) {
        if rem == 0 {
            break;
        }
        if *take < cap {
            *take += 1;
            rem -= 1;
        }
    }
}

fn sub_capped_remainder(takes: &mut [i64], mut rem: i64) {
    for take in takes {
        if rem == 0 {
            break;
        }
        if *take > 0 {
            *take -= 1;
            rem -= 1;
        }
    }
}

/// Extra width that `w:tblCellSpacing` adds to column `col` of `ncols`.
fn spacing_for_column(col: usize, ncols: usize, spacing: Option<Length>) -> Length {
    let Some(s) = spacing else {
        return Length::ZERO;
    };
    let edges = i64::from(col == 0) + i64::from(col + 1 == ncols);
    s * (2 + edges)
}

/// The widths of `widths` cut down to one level, from the widest, so that they add up to
/// `total`: the widths below the level stay.
fn cut_widest(widths: &[Length], total: Length) -> Vec<Length> {
    let mut sorted: Vec<Length> = widths.to_vec();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    let mut above = 0_i64;
    let mut kept: Length = sorted.iter().copied().sum();
    let mut level = Length::ZERO;
    for (index, &w) in sorted.iter().enumerate() {
        kept -= w;
        above += 1;
        let next = sorted.get(index + 1).copied().unwrap_or(Length::ZERO);
        let room = total - kept;
        if room.units() >= next.units().saturating_mul(above) {
            level = Length::from_units(room.units().div_euclid(above.max(1)));
            break;
        }
    }
    let mut extra = total.units() - kept.units() - level.units().saturating_mul(above);
    widths
        .iter()
        .map(|&w| {
            if w > level {
                let one = i64::from(extra > 0);
                extra -= one;
                level + Length::from_units(one)
            } else {
                w
            }
        })
        .collect()
}

/// Fits `(min_w, asked)` to `target` in whole twips:
/// - widens proportionally when `target >= sum(asked)`, each column's share of `target` in
///   proportion to its asked width rounded to whole twips as `stretch` says (the target's
///   `TableRules::stretch_shares`),
/// - shrinks `asked - min_w` proportionally when `sum(min_w) < target < sum(asked)`,
/// - keeps `min_w` (when `allow_exceed_for_min`) or cuts widest columns when `target <= sum(min_w)`.
fn fit_columns_to_target(
    min_w: &[Length],
    asked: &[Length],
    target: Length,
    allow_exceed_for_min: bool,
    stretch: TwipShares,
) -> Vec<Length> {
    if asked.is_empty() {
        return Vec::new();
    }
    let target_t = round_twip(target).max(0);
    let min_t: Vec<i64> = min_w.iter().map(|&w| round_twip(w).max(0)).collect();
    let asked_t: Vec<i64> = asked
        .iter()
        .zip(&min_t)
        .map(|(&a, &m)| round_twip(a).max(m))
        .collect();
    let asked_total: i64 = asked_t.iter().copied().sum();
    if target_t >= asked_total {
        return twips_to_lengths(share_twips(target_t, &asked_t, stretch));
    }
    let min_total: i64 = min_t.iter().copied().sum();
    if target_t <= min_total {
        return if allow_exceed_for_min {
            twips_to_lengths(min_t)
        } else {
            let min_lens = twips_to_lengths(min_t);
            let target_len = Length::from_twips(target_t).unwrap_or(target);
            cut_widest(&min_lens, target_len)
        };
    }
    let slacks: Vec<i64> = asked_t
        .iter()
        .zip(&min_t)
        .map(|(&a, &m)| (a - m).max(0))
        .collect();
    if slacks.iter().copied().sum::<i64>() <= 0 {
        return twips_to_lengths(asked_t);
    }
    let takes = distribute_capped_round_lr(asked_total - target_t, &slacks);
    twips_to_lengths(asked_t.into_iter().zip(takes).map(|(a, t)| a - t).collect())
}

/// Scales `min_w` down to `target` when `sum(min_w) > target`.
/// Word scales the content part `min_w - pad_w` proportionally while preserving per-column `pad_w`.
fn scale_overflow_min(min_w: &[Length], pad_w: &[Length], target: Length) -> Vec<Length> {
    if min_w.is_empty() {
        return Vec::new();
    }
    let target_t = round_twip(target).max(0);
    let min_t: Vec<i64> = min_w.iter().map(|&w| round_twip(w).max(0)).collect();
    let pad_t: Vec<i64> = pad_w
        .iter()
        .zip(&min_t)
        .map(|(&p, &m)| round_twip(p).clamp(0, m))
        .collect();
    let pad_sum: i64 = pad_t.iter().copied().sum();
    let out_t = if pad_sum < target_t {
        let content: Vec<i64> = min_t.iter().zip(&pad_t).map(|(&m, &p)| m - p).collect();
        let scaled = distribute_twips(target_t - pad_sum, &content);
        pad_t.into_iter().zip(scaled).map(|(p, c)| p + c).collect()
    } else {
        distribute_twips(target_t, &min_t)
    };
    twips_to_lengths(out_t)
}

/// When percentage columns under an explicit `tblW` overflow `min_w > pct_w` (while
/// `sum(min_w) <= target`), subtracts the overflow equally from sibling columns that still have
/// slack (`w > min_w`), clamping each at `min_w`.
fn fit_pct_overflow(min_w: &[Length], pct_w: &[Length], target: Length) -> Vec<Length> {
    let target_t = round_twip(target).max(0);
    let min_t: Vec<i64> = min_w.iter().map(|&w| round_twip(w).max(0)).collect();
    let mut out_t: Vec<i64> = pct_w
        .iter()
        .zip(&min_t)
        .map(|(&p, &m)| round_twip(p).max(m))
        .collect();
    let mut excess: i64 = out_t.iter().copied().sum::<i64>() - target_t;
    while excess > 0 {
        let reduced = subtract_pct_overflow_round(&mut out_t, &min_t, excess);
        if reduced == 0 {
            break;
        }
        excess -= reduced;
    }
    twips_to_lengths(out_t)
}

fn subtract_pct_overflow_round(out_t: &mut [i64], min_t: &[i64], excess: i64) -> i64 {
    let active_count = out_t.iter().zip(min_t).filter(|&(&w, &m)| w > m).count();
    if active_count == 0 {
        return 0;
    }
    let count = i64::try_from(active_count).unwrap_or(1).max(1);
    let base = excess / count;
    let rem = excess - base * count;
    let mut pos = 0_i64;
    let mut reduced = 0_i64;
    for (w, &m) in out_t.iter_mut().zip(min_t) {
        if *w <= m {
            continue;
        }
        let want = base + i64::from(pos < rem);
        pos += 1;
        let take = want.min(*w - m);
        *w -= take;
        reduced += take;
    }
    reduced
}

/// The outer left and right room adjustments of a table's first and last cells for `rules`:
/// from mode 15 on, minus half the outer borders (rounded up to whole twips) so borders sit
/// inside the text column; before mode 15, plus the outer cell margins (or half outer borders)
/// and cell-spacing gaps so the cells' text reaches the text column's edges.
fn outer_room_edges(first: &Slot, last: &Slot, rules: ModeRules) -> (Length, Length) {
    if rules.aligns_table_edge() {
        (
            -ceil_twip(width(first.borders.left).div_toward_zero(2)),
            -ceil_twip(width(last.borders.right).div_toward_zero(2)),
        )
    } else {
        let half_left = ceil_twip(width(first.borders.left).div_toward_zero(2));
        let half_right = ceil_twip(width(last.borders.right).div_toward_zero(2));
        let gap_left = first.gaps.map_or(Length::ZERO, |g| g.left);
        let gap_right = last.gaps.map_or(Length::ZERO, |g| g.right);
        (
            first.margins.left.max(half_left) + gap_left,
            last.margins.right.max(half_right) + gap_right,
        )
    }
}

/// Intrinsic `(min, max)` outer width of a nested table, used to contribute to its enclosing cell.
pub(super) fn intrinsic_table_bounds(
    table: &Table,
    style: &TableStyle,
    context: &Context,
    cells: &[Vec<CellContent>],
) -> CellContent {
    let mut props = style.table.clone();
    props.apply(&table.props);
    let ncols = table.column_count();
    if ncols == 0 {
        return CellContent::default();
    }
    let grid = TableGrid {
        table,
        props,
        style: style.clone(),
        lines: Vec::new(),
        columns: ncols,
        headers: 0,
        rounding: None,
        twip_rest: Length::ZERO,
        halves_away_from: None,
        extra_dot: super::shape::ExtraDot::Left,
        leading_left_dot_below: None,
        drawn_shift: Length::ZERO,
        text_start: super::shape::TextStart::default(),
        outer_place: None,
        table_rules: context.table_rules,
        device: context.device,
        align_rows: false,
        spans: table.rows.iter().map(row_spans).collect(),
        held_shading: None,
    };
    let rules = context.rules.for_table(true);
    let outer_extra = nested_outer_extra(&grid, rules);
    if grid.props.layout == Some(TableLayout::Fixed) {
        let total = grid
            .props
            .width
            .and_then(PreferredWidth::length)
            .filter(|w| *w > Length::ZERO)
            .unwrap_or_else(|| table.grid.iter().copied().sum());
        return CellContent {
            min: Some(total + outer_extra),
            max: total + outer_extra,
        };
    }
    let (specs, _, spread) = grid.collect_autofit_columns(ncols, None, Length::ZERO, cells);
    let min_sum: Length = if spread.is_empty() {
        specs.iter().map(|c| c.min).sum()
    } else {
        let mut floors: Vec<i64> = specs.iter().map(|s| round_twip(s.min).max(0)).collect();
        for cell in &spread {
            cell.raise(&mut floors);
        }
        twips_to_lengths(floors).into_iter().sum()
    };
    let asked_sum: Length = specs
        .iter()
        .map(|c| {
            c.asked
                .explicit()
                .map_or(c.max, |e| e.max(c.auto_max))
                .max(c.min)
        })
        .sum();
    let explicit_tblw = grid
        .props
        .width
        .and_then(PreferredWidth::length)
        .filter(|w| *w > Length::ZERO);
    let min_total = explicit_tblw.map_or(min_sum, |w| w.max(min_sum));
    let largest = explicit_tblw.unwrap_or_else(|| {
        context.table_rules.nested_percent_width(asked_sum, || {
            let scanned = scan_rows(&grid, ncols, cells);
            let whole = percent_whole(&scanned, all_percent(&scanned), &context.table_rules);
            implied_pct_width(&scanned, whole, &context.table_rules)
        })
    });
    let max_total = largest.max(min_total);
    CellContent {
        min: Some(min_total + outer_extra),
        max: max_total + outer_extra,
    }
}

fn nested_outer_extra(grid: &TableGrid<'_>, rules: ModeRules) -> Length {
    let slots = grid.build_slots(0, PageEdges::default());
    let outer_borders = match (slots.first(), slots.last()) {
        (Some(first), Some(last)) if rules.aligns_table_edge() => {
            ceil_twip(width(first.borders.left).div_toward_zero(2))
                + ceil_twip(width(last.borders.right).div_toward_zero(2))
        }
        _ => Length::ZERO,
    };
    let indent = match grid.props.alignment {
        Some(TableAlignment::End) => Length::ZERO,
        _ => grid.props.indent.unwrap_or(Length::ZERO).max(Length::ZERO),
    };
    outer_borders + indent
}

/// Pass 1: scans every row's `gridBefore`, cells, and `gridAfter` to collect single-column bounds
/// (`min`, `max`, `auto_max`, `pad`, `raw_dxa`, `raw_pct`, `nowrap_floor`) and multi-column
/// `SpanConstraint`s.
fn scan_rows(grid: &TableGrid<'_>, ncols: usize, cells: &[Vec<CellContent>]) -> ScannedTable {
    let spacing = grid.table_rules.cell_width_spacing(grid.column_spacing());
    let mut scanned = ScannedTable {
        specs: vec![ColumnSpec::default(); ncols],
        raw_dxa: vec![None; ncols],
        phantom_dxa: vec![None; ncols],
        raw_pct: vec![None; ncols],
        multi_spans: Vec::new(),
        row_order: Vec::new(),
        spacing,
    };

    for (row_idx, (row, spans)) in grid.table.rows.iter().zip(&grid.spans).enumerate() {
        let mut row_rem_pct = FULL_PERCENT;
        if row.grid_before > 0
            && let Some(pw) = row.width_before
        {
            record_phantom_span(
                &mut scanned,
                0,
                row.grid_before.min(ncols),
                pw,
                &mut row_rem_pct,
                true,
            );
        }
        let mut row_end = row.grid_before;
        for (cell_idx, span) in spans.iter().enumerate() {
            let end = span.end.min(ncols);
            row_end = end;
            if span.first >= ncols || end <= span.first {
                continue;
            }
            let cell_c = cells
                .get(row_idx)
                .and_then(|r| r.get(cell_idx))
                .copied()
                .unwrap_or_default();
            record_cell(
                grid,
                &mut scanned,
                row_idx,
                *span,
                end,
                cell_c,
                &mut row_rem_pct,
            );
        }
        if row.grid_after > 0
            && row_end < ncols
            && let Some(pw) = row.width_after
        {
            record_phantom_span(
                &mut scanned,
                row_end,
                (row_end + row.grid_after).min(ncols),
                pw,
                &mut row_rem_pct,
                false,
            );
        }
    }

    sort_spans_keeping_row_order(&mut scanned);
    scanned
}

/// Sorts the cells over several columns of `scanned`, recorded in the order of the rows, by
/// their first column and then by the number of their columns, and keeps where each of them
/// stands in the order of the rows (`ScannedTable::row_order`).
fn sort_spans_keeping_row_order(scanned: &mut ScannedTable) {
    let mut sorted: Vec<usize> = (0..scanned.multi_spans.len()).collect();
    sorted.sort_by_key(|&i| {
        scanned
            .multi_spans
            .get(i)
            .map_or((0, 0), |s| (s.first, s.end - s.first))
    });
    let mut row_order = vec![0; sorted.len()];
    for (place, &recorded) in sorted.iter().enumerate() {
        if let Some(slot) = row_order.get_mut(recorded) {
            *slot = place;
        }
    }
    scanned.multi_spans = sorted
        .iter()
        .filter_map(|&i| scanned.multi_spans.get(i).copied())
        .collect();
    scanned.row_order = row_order;
}

fn record_phantom_span(
    scanned: &mut ScannedTable,
    first: usize,
    end: usize,
    pw: PreferredWidth,
    row_rem_pct: &mut i64,
    consume_pct: bool,
) {
    if end <= first {
        return;
    }
    if end - first == 1 {
        record_single_phantom(scanned, first, pw, row_rem_pct, consume_pct);
        return;
    }
    let (dxa, pct) = split_span_preferred(Some(pw), row_rem_pct, consume_pct);
    if dxa.is_some() || pct.is_some() {
        scanned.multi_spans.push(SpanConstraint {
            first,
            end,
            dxa,
            pct,
            min: Length::ZERO,
            max: Length::ZERO,
        });
    }
}

fn record_single_phantom(
    scanned: &mut ScannedTable,
    col: usize,
    pw: PreferredWidth,
    row_rem_pct: &mut i64,
    consume_pct: bool,
) {
    let ncols = scanned.specs.len();
    match pw {
        PreferredWidth::Length(w) if w > Length::ZERO => {
            let w = w + spacing_for_column(col, ncols, scanned.spacing);
            if let Some(slot) = scanned.phantom_dxa.get_mut(col) {
                update_max(slot, w);
            }
        }
        PreferredWidth::Percent(p) if p > 0 => {
            if consume_pct {
                *row_rem_pct -= p.min(*row_rem_pct);
            }
            if let Some(slot) = scanned.raw_pct.get_mut(col) {
                update_max(slot, p);
            }
        }
        _ => {}
    }
}

fn split_span_preferred(
    pw: Option<PreferredWidth>,
    row_rem_pct: &mut i64,
    consume_pct: bool,
) -> (Option<Length>, Option<i64>) {
    match pw {
        Some(PreferredWidth::Length(w)) if w > Length::ZERO => (Some(w), None),
        Some(PreferredWidth::Percent(p)) if p > 0 => {
            let take = p.min(*row_rem_pct);
            if consume_pct {
                *row_rem_pct -= take;
            }
            (None, (take > 0).then_some(take))
        }
        _ => (None, None),
    }
}

fn record_cell(
    grid: &TableGrid<'_>,
    scanned: &mut ScannedTable,
    row_idx: usize,
    span: Span<'_>,
    end: usize,
    cell_c: CellContent,
    row_rem_pct: &mut i64,
) {
    let pad = cell_padding(grid, row_idx, span);
    let c_min = match cell_c.min {
        Some(w) => ceil_twip((w + pad).max(MIN_TABLE_CELL_CONTENT)),
        None => ceil_twip(MIN_TABLE_CELL_CONTENT + pad),
    };
    let c_max = ceil_twip(
        (cell_c
            .max
            .min(MAX_TABLE_UNBROKEN_CONTENT)
            .max(MIN_TABLE_CELL_CONTENT)
            + pad)
            .max(c_min),
    );
    if end - span.first == 1 {
        record_single_column_cell(grid, scanned, span, c_min, c_max, pad, row_rem_pct);
        return;
    }
    let (dxa, pct) = split_span_preferred(span.cell.width, row_rem_pct, true);
    let min = if span.cell.no_wrap && dxa.is_none() {
        c_max
    } else {
        c_min
    };
    scanned.multi_spans.push(SpanConstraint {
        first: span.first,
        end,
        dxa,
        pct,
        min,
        max: c_max,
    });
}

fn cell_padding(grid: &TableGrid<'_>, row_idx: usize, span: Span<'_>) -> Length {
    let margins = grid.own_margins(row_idx, span);
    let borders = grid.own_borders(row_idx, span, PageEdges::default());
    let border_pad = Length::from_units(i64::midpoint(
        width(borders.left).units(),
        width(borders.right).units(),
    ));
    if grid.row_spacing(row_idx).is_some() {
        margins.left + margins.right + width(borders.left) + width(borders.right)
    } else {
        (margins.left + margins.right).max(border_pad)
    }
}

fn record_single_column_cell(
    grid: &TableGrid<'_>,
    scanned: &mut ScannedTable,
    span: Span<'_>,
    c_min: Length,
    c_max: Length,
    pad: Length,
    row_rem_pct: &mut i64,
) {
    let col = span.first;
    let ncols = scanned.specs.len();
    let sp_col = spacing_for_column(col, ncols, scanned.spacing);
    let is_explicit_dxa = matches!(
        span.cell.width,
        Some(PreferredWidth::Length(w)) if w > Length::ZERO
    );
    let is_auto_width = span.cell.width.is_none();
    let base_min = if span.cell.no_wrap && !is_explicit_dxa {
        c_max
    } else {
        c_min
    };
    let fit_grid = (span.cell.fit_text && is_auto_width)
        .then(|| {
            grid.table
                .grid
                .get(col)
                .copied()
                .filter(|&w| w > Length::ZERO)
        })
        .flatten();
    let cell_min = fit_grid.map_or(base_min, |g| base_min.max(g));
    let cell_max = fit_grid.map_or(c_max, |g| c_max.max(g));

    let Some(spec) = scanned.specs.get_mut(col) else {
        return;
    };
    spec.min = spec.min.max(cell_min + sp_col);
    spec.max = spec.max.max(cell_max + sp_col);
    let asked = match span.cell.width {
        Some(PreferredWidth::Length(w)) if w > Length::ZERO => Some(AskedCell::Twips(w + sp_col)),
        None => Some(AskedCell::Nothing(cell_max + sp_col)),
        Some(_) => None,
    };
    if let (Some(cell), Some(slot)) = (asked, scanned.raw_dxa.get_mut(col)) {
        let ask = ColumnAsk {
            twips: *slot,
            widening: spec.auto_max,
        };
        let ask = grid.table_rules.column_ask(ask, cell);
        *slot = ask.twips;
        spec.auto_max = ask.widening;
    }
    spec.pad = spec.pad.max(ceil_twip(pad) + sp_col);
    record_single_column_preferred(
        spec,
        scanned.raw_pct.get_mut(col),
        span.cell,
        sp_col,
        row_rem_pct,
    );
}

/// Records the floor of a cell that asks for a width without wrapping, and the percent that a
/// percent cell takes of its row's rest; what a cell asks of its column's width in twips is
/// `TableRules::column_ask`'s.
fn record_single_column_preferred(
    spec: &mut ColumnSpec,
    raw_pct: Option<&mut Option<i64>>,
    cell: &crate::table::Cell,
    sp_col: Length,
    row_rem_pct: &mut i64,
) {
    match cell.width {
        Some(PreferredWidth::Length(w)) if w > Length::ZERO => {
            let w = w + sp_col;
            if cell.no_wrap {
                update_max(&mut spec.nowrap_floor, w);
            }
        }
        Some(PreferredWidth::Percent(p)) if p > 0 => {
            let take = p.min(*row_rem_pct);
            *row_rem_pct -= take;
            if take > 0
                && let Some(slot) = raw_pct
            {
                update_max(slot, take);
            }
        }
        _ => {}
    }
}

/// Pass 2: propagates multi-column `pct` constraints in exact fiftieths before clamping at 5000,
/// then resolves `raw_pct` and `raw_dxa` into each column's `AskedWidth`. Returns whether every
/// column resolved to a percentage width.
fn resolve_percent_widths(
    scanned: &mut ScannedTable,
    preferred: Option<Length>,
    room: Length,
    rules: &TableRules,
) -> bool {
    if preferred.is_some() {
        propagate_exact_percent_spans(scanned);
    }
    let all_pct = all_percent(scanned);
    let pct_target = preferred.or_else(|| implied_auto_pct_target(scanned, all_pct, room, rules));
    match pct_target {
        Some(target) => assign_percent_widths(scanned, target, all_pct, rules),
        None => assign_dxa_widths(scanned),
    }
    all_pct
}

fn propagate_exact_percent_spans(scanned: &mut ScannedTable) {
    let ncols = scanned.specs.len();
    for _ in 0..ncols {
        let mut changed = false;
        for sc in &scanned.multi_spans {
            if deduce_single_unknown_pct(
                &mut scanned.specs,
                &scanned.raw_dxa,
                &mut scanned.raw_pct,
                *sc,
            ) {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    if scanned.raw_pct.iter().all(Option::is_some) && scanned.raw_dxa.iter().all(Option::is_none) {
        for sc in &scanned.multi_spans {
            let Some(sp) = sc.pct else { continue };
            let cur_sum: i64 = scanned
                .raw_pct
                .get(sc.first..sc.end)
                .unwrap_or(&[])
                .iter()
                .flatten()
                .copied()
                .sum();
            if sp > cur_sum
                && let Some(Some(p)) = sc
                    .end
                    .checked_sub(1)
                    .and_then(|i| scanned.raw_pct.get_mut(i))
            {
                *p += sp - cur_sum;
            }
        }
    }
}

fn deduce_single_unknown_pct(
    specs: &mut [ColumnSpec],
    raw_dxa: &[Option<Length>],
    raw_pct: &mut [Option<i64>],
    sc: SpanConstraint,
) -> bool {
    let Some(sp) = sc.pct else {
        return false;
    };
    let mut unknown: Option<usize> = None;
    let mut known_sum = 0_i64;
    for j in sc.first..sc.end {
        if raw_dxa.get(j).copied().flatten().is_some() {
            return false;
        }
        if let Some(p) = raw_pct.get(j).copied().flatten() {
            known_sum += p;
        } else if unknown.is_none() {
            unknown = Some(j);
        } else {
            return false;
        }
    }
    if let Some(u) = unknown
        && sp > known_sum
    {
        if let Some(slot) = raw_pct.get_mut(u) {
            *slot = Some(sp - known_sum);
        }
        if let Some(spec) = specs.get_mut(u) {
            spec.auto_max = Length::ZERO;
        }
        return true;
    }
    false
}

/// Whether every column of `scanned` asks for a percent, and none for twips.
fn all_percent(scanned: &ScannedTable) -> bool {
    scanned.raw_pct.iter().all(Option::is_some)
        && scanned.raw_dxa.iter().all(Option::is_none)
        && scanned.phantom_dxa.iter().all(Option::is_none)
}

/// Under `tblW = auto` with `tcW pct`, computes the implied width of a table of the body
/// `max_j(asked_j * whole / pct_j)` capped at `room`.
fn implied_auto_pct_target(
    scanned: &ScannedTable,
    all_pct: bool,
    room: Length,
    rules: &TableRules,
) -> Option<Length> {
    if room <= Length::ZERO {
        return None;
    }
    implied_pct_width(scanned, percent_whole(scanned, all_pct, rules), rules)
        .map(|implied| implied.min(room))
}

/// The whole, in fiftieths of a percent, that the percents of a table's implied width are of:
/// where every column asks for a percent and they sum to less than 100%, the whole that the
/// target takes there (`TableRules::all_percent_whole`), else 100%.
fn percent_whole(scanned: &ScannedTable, all_pct: bool, rules: &TableRules) -> i64 {
    let sum_pct: i64 = scanned.raw_pct.iter().flatten().copied().sum();
    if all_pct && sum_pct > 0 && sum_pct < FULL_PERCENT {
        rules.all_percent_whole(sum_pct, FULL_PERCENT)
    } else {
        FULL_PERCENT
    }
}

/// The implied width of a table whose cells ask for a percent, with no room to cap it: the
/// largest of each percent column's largest width times `whole` (in fiftieths of a percent)
/// over its percent and the other columns' widths times 100% over the percent that the percent
/// columns leave, each width less the part of its column's spacing part that the target counts
/// outside the percents (`TableRules::implied_outside_spacing`), which the table then adds back.
/// `None` for a table without percent cells.
fn implied_pct_width(scanned: &ScannedTable, whole: i64, rules: &TableRules) -> Option<Length> {
    if !scanned.raw_pct.iter().any(Option::is_some) {
        return None;
    }
    let ncols = scanned.specs.len();
    let outside: Vec<Length> = (0..ncols)
        .map(|col| rules.implied_outside_spacing(spacing_for_column(col, ncols, scanned.spacing)))
        .collect();
    let sum_pct: i64 = scanned.raw_pct.iter().flatten().copied().sum();
    let mut implied = Length::ZERO;
    for ((spec, pct), &out) in scanned.specs.iter().zip(&scanned.raw_pct).zip(&outside) {
        if let Some(p) = *pct
            && p > 0
            && let Some(len) =
                ceil_ratio_twips((spec.max.max(spec.min) - out).max(Length::ZERO), whole, p)
        {
            implied = implied.max(len);
        }
    }
    let non_pct_sum: Length = scanned
        .specs
        .iter()
        .zip(&scanned.raw_pct)
        .zip(&scanned.raw_dxa)
        .zip(&outside)
        .filter(|&(((_, pct), _), _)| pct.is_none())
        .map(|(((spec, _), dxa), &out)| {
            (dxa.unwrap_or(spec.max).max(spec.min) - out).max(Length::ZERO)
        })
        .sum();
    let rem_pct = (FULL_PERCENT - sum_pct.min(FULL_PERCENT)).max(0);
    if non_pct_sum > Length::ZERO
        && rem_pct > 0
        && let Some(len) = ceil_ratio_twips(non_pct_sum, FULL_PERCENT, rem_pct)
    {
        implied = implied.max(len);
    }
    (implied > Length::ZERO).then(|| implied + outside.iter().copied().sum::<Length>())
}

fn ceil_ratio_twips(len: Length, num: i64, den: i64) -> Option<Length> {
    let needed = (i128::from(round_twip(len).max(0)) * i128::from(num) + i128::from(den) - 1)
        / i128::from(den);
    Length::from_twips(i64::try_from(needed).ok()?)
}

/// The fiftieths that each of `percents` takes, in their order: its percent, as much as the
/// percents before it leave of the whole.
fn clamped_percents(percents: impl Iterator<Item = i64>) -> Vec<i64> {
    let mut remaining = FULL_PERCENT;
    percents
        .map(|pct| {
            let take = pct.min(remaining);
            remaining -= take;
            take
        })
        .collect()
}

/// Sets the asked width of the percent column `col` of `ncols`, of `pct` fiftieths, to `twips`
/// and the cell spacing beside it.
fn assign_percent_twips(
    spec: &mut ColumnSpec,
    (col, ncols): (usize, usize),
    spacing: Option<Length>,
    pct: i64,
    twips: i64,
) {
    if let Some(len) = Length::from_twips(twips) {
        spec.asked = AskedWidth::Percent {
            fiftieths: pct,
            width: len + spacing_for_column(col, ncols, spacing),
        };
    }
}

/// Resolves the percent and twip widths of the columns against the table's width `target`. A
/// table whose every column is a percent rounds each share alone, and the fit fills it to its
/// width later; a table with other columns rounds its percent shares by the target's rules.
fn assign_percent_widths(
    scanned: &mut ScannedTable,
    target: Length,
    all_pct: bool,
    rules: &TableRules,
) {
    let ncols = scanned.specs.len();
    let total_spacing: Length = (0..ncols)
        .map(|j| spacing_for_column(j, ncols, scanned.spacing))
        .sum();
    let table_twips = round_twip((target - total_spacing).max(Length::ZERO));
    if all_pct {
        assign_all_percent_widths(scanned, table_twips, rules);
        return;
    }
    let takes = clamped_percents(scanned.raw_pct.iter().flatten().copied());
    let mut widths = rules
        .percent_twips(table_twips, &takes, FULL_PERCENT)
        .into_iter();
    for (j, ((spec, pct), dxa)) in scanned
        .specs
        .iter_mut()
        .zip(&scanned.raw_pct)
        .zip(&scanned.raw_dxa)
        .enumerate()
    {
        if let Some(pct) = *pct {
            if let Some(twips) = widths.next() {
                assign_percent_twips(spec, (j, ncols), scanned.spacing, pct, twips);
            }
        } else if let Some(dxa) = *dxa {
            spec.asked = AskedWidth::Fixed {
                width: dxa,
                from_span: false,
            };
        }
    }
}

/// Resolves the widths of a table whose every column is a percent against its width
/// `table_twips`: percents that add up to less than 100% and whose rounded shares leave more
/// twips of the width than there are columns widen to the width in whole twips as `rules` share
/// them, and otherwise each column takes its clamped share rounded alone.
fn assign_all_percent_widths(scanned: &mut ScannedTable, table_twips: i64, rules: &TableRules) {
    let ncols = scanned.specs.len();
    let pcts: Vec<i64> = scanned.raw_pct.iter().map(|p| p.unwrap_or(0)).collect();
    let sum_pct: i64 = pcts.iter().copied().sum();
    if sum_pct > 0 && sum_pct < FULL_PERCENT {
        let clamped_sum: i64 = pcts
            .iter()
            .map(|&p| div_round(table_twips.saturating_mul(p), FULL_PERCENT))
            .sum();
        if table_twips - clamped_sum > i64::try_from(ncols).unwrap_or(0) {
            let parts = share_twips(table_twips, &pcts, rules.widened_percent_twips());
            for (j, ((spec, pct), part)) in
                scanned.specs.iter_mut().zip(pcts).zip(parts).enumerate()
            {
                if let Some(len) = Length::from_twips(part) {
                    spec.asked = AskedWidth::Percent {
                        fiftieths: pct,
                        width: len + spacing_for_column(j, ncols, scanned.spacing),
                    };
                }
            }
            return;
        }
    }
    let takes = clamped_percents(pcts.iter().copied());
    for (j, ((spec, pct), take)) in scanned.specs.iter_mut().zip(pcts).zip(takes).enumerate() {
        let twips = div_round(table_twips.saturating_mul(take), FULL_PERCENT);
        assign_percent_twips(spec, (j, ncols), scanned.spacing, pct, twips);
    }
}

fn assign_dxa_widths(scanned: &mut ScannedTable) {
    for (spec, dxa) in scanned.specs.iter_mut().zip(&scanned.raw_dxa) {
        if let Some(dxa) = *dxa {
            spec.asked = AskedWidth::Fixed {
                width: dxa,
                from_span: false,
            };
        }
    }
}

/// Pass 3: propagates multi-column span `tcW` constraints into `ColumnSpec::asked`:
/// - Pass 3a: iteratively deduces any single unknown column from its known siblings, then merges
///   single-column `gridBefore`/`gridAfter` widths so phantom margins do not shadow real cell spans.
/// - Pass 3b: distributes remaining span `tcW` over multiple unknown columns (widest span first
///   per start column), or widens the last column when all spanned columns are already known.
///   When a `dxa` span crosses a mix of `pct` and non-`pct` columns, scales those columns in their
///   pre-`pct` widths so non-`pct` columns reflect the span before percentage columns lock.
///   Where the target counts each cell over several columns in turn in the order of the rows
///   (`SpanOrder::InRowOrder`), a `dxa` span over columns of which some ask for no width is left
///   out here and returned, by its index into `multi_spans`, with its width, for
///   `propagate_span_bounds` to share in its turn. Each column's share of a span's width is
///   rounded as the target rounds the shares of a spanning cell (`TableRules::span_share`).
fn propagate_span_widths(
    scanned: &mut ScannedTable,
    preferred: Option<Length>,
    all_pct_resolved: bool,
    rules: &TableRules,
) -> (Option<Vec<Length>>, Vec<(usize, Length)>) {
    let span_order = rules.span_order();
    propagate_single_unknown_spans(
        &mut scanned.specs,
        &scanned.multi_spans,
        scanned.spacing,
        preferred,
    );
    merge_phantom_dxa(&mut scanned.specs, &scanned.phantom_dxa);
    propagate_single_unknown_spans(
        &mut scanned.specs,
        &scanned.multi_spans,
        scanned.spacing,
        preferred,
    );
    let mut pre_pct = init_pre_pct_widths(scanned, preferred);
    let mut in_turn = Vec::new();
    let mut widest_first: Vec<usize> = (0..scanned.multi_spans.len()).collect();
    widest_first.sort_by_key(|&i| {
        scanned
            .multi_spans
            .get(i)
            .map_or((0, std::cmp::Reverse(0)), |s| {
                (s.first, std::cmp::Reverse(s.end - s.first))
            })
    });
    for idx in widest_first {
        let Some(&sc) = scanned.multi_spans.get(idx) else {
            continue;
        };
        if all_pct_resolved && sc.dxa.is_none() {
            continue;
        }
        let Some(span_w) = sc.resolved_width(scanned.specs.len(), scanned.spacing, preferred)
        else {
            continue;
        };
        if sc.dxa.is_some()
            && let Some(pre) = pre_pct.as_deref_mut()
            && scale_mixed_pct_span(&mut scanned.specs, pre, sc, span_w)
        {
            continue;
        }
        if span_order == SpanOrder::InRowOrder
            && sc.dxa.is_some()
            && scanned
                .specs
                .get(sc.first..sc.end)
                .is_some_and(|slice| slice.iter().any(|s| s.asked.is_auto()))
        {
            in_turn.push((idx, span_w));
            continue;
        }
        distribute_span_unknowns_only(&mut scanned.specs, sc, span_w, rules.span_share());
    }
    widen_known_spans_narrowest_first(scanned, all_pct_resolved, preferred);
    (pre_pct, in_turn)
}

fn widen_known_spans_narrowest_first(
    scanned: &mut ScannedTable,
    all_pct_resolved: bool,
    preferred: Option<Length>,
) {
    let mut widen_order: Vec<usize> = (0..scanned.multi_spans.len()).collect();
    widen_order.sort_by_key(|&i| {
        scanned
            .multi_spans
            .get(i)
            .map_or((0, 0), |s| (s.end - s.first, s.first))
    });
    for idx in widen_order {
        let Some(&sc) = scanned.multi_spans.get(idx) else {
            continue;
        };
        if all_pct_resolved && sc.dxa.is_none() {
            continue;
        }
        let Some(span_w) = sc.resolved_width(scanned.specs.len(), scanned.spacing, preferred)
        else {
            continue;
        };
        let slice = scanned.specs.get(sc.first..sc.end).unwrap_or(&[]);
        if slice.iter().any(|s| s.asked.is_auto()) {
            continue;
        }
        let known_sum: Length = slice.iter().filter_map(|s| s.asked.explicit()).sum();
        if span_w > known_sum {
            widen_span_last_column(&mut scanned.specs, sc, span_w - known_sum);
        }
    }
}

fn merge_phantom_dxa(specs: &mut [ColumnSpec], phantom_dxa: &[Option<Length>]) {
    for (spec, dxa) in specs.iter_mut().zip(phantom_dxa) {
        let Some(w) = *dxa else {
            continue;
        };
        match &mut spec.asked {
            AskedWidth::Auto => {
                spec.asked = AskedWidth::Fixed {
                    width: w,
                    from_span: false,
                };
            }
            AskedWidth::Fixed { width, .. } => {
                *width = (*width).max(w);
            }
            AskedWidth::Percent { .. } => {}
        }
    }
}

fn init_pre_pct_widths(scanned: &ScannedTable, preferred: Option<Length>) -> Option<Vec<Length>> {
    preferred?;
    let has_pct = scanned.specs.iter().any(|s| s.asked.is_pct());
    let has_non_pct = scanned.specs.iter().any(|s| !s.asked.is_pct());
    if !has_pct || !has_non_pct {
        return None;
    }
    Some(
        scanned
            .specs
            .iter()
            .zip(&scanned.raw_dxa)
            .map(|(spec, dxa)| {
                if spec.asked.is_pct() {
                    dxa.unwrap_or(Length::ZERO).max(spec.max).max(spec.min)
                } else {
                    spec.span_asked()
                }
            })
            .collect(),
    )
}

fn scale_mixed_pct_span(
    specs: &mut [ColumnSpec],
    pre_pct: &mut [Length],
    sc: SpanConstraint,
    target_w: Length,
) -> bool {
    let Some(slice) = specs.get(sc.first..sc.end) else {
        return false;
    };
    let mixed = slice.iter().any(|s| s.asked.is_pct())
        && slice.iter().any(|s| !s.asked.is_pct())
        && !slice.iter().any(|s| s.asked.is_auto());
    if !mixed {
        return false;
    }
    let Some(pre_slice) = pre_pct.get_mut(sc.first..sc.end) else {
        return false;
    };
    let cur_sum: Length = pre_slice.iter().copied().sum();
    if target_w <= cur_sum || cur_sum <= Length::ZERO {
        return true;
    }
    let weights: Vec<i64> = pre_slice.iter().map(|&w| round_twip(w).max(0)).collect();
    let parts = distribute_twips(round_twip(target_w).max(0), &weights);
    if let Some(mut_slice) = specs.get_mut(sc.first..sc.end) {
        for ((spec, pre_slot), part_t) in mut_slice.iter_mut().zip(pre_slice.iter_mut()).zip(parts)
        {
            if let Some(part) = Length::from_twips(part_t) {
                *pre_slot = (*pre_slot).max(part);
                if let AskedWidth::Fixed { width, .. } = &mut spec.asked {
                    *width = (*width).max(part);
                }
            }
        }
    }
    true
}

fn propagate_single_unknown_spans(
    specs: &mut [ColumnSpec],
    multi_spans: &[SpanConstraint],
    spacing: Option<Length>,
    preferred: Option<Length>,
) {
    let ncols = specs.len();
    for _ in 0..ncols {
        let mut changed = false;
        for sc in multi_spans {
            if deduce_single_unknown_width(specs, *sc, spacing, preferred) {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

fn deduce_single_unknown_width(
    specs: &mut [ColumnSpec],
    sc: SpanConstraint,
    spacing: Option<Length>,
    preferred: Option<Length>,
) -> bool {
    let Some(span_w) = sc.resolved_width(specs.len(), spacing, preferred) else {
        return false;
    };
    let mut unknown: Option<usize> = None;
    let mut unknown_count = 0usize;
    let mut known_sum = Length::ZERO;
    for (j, spec) in specs.iter().enumerate().take(sc.end).skip(sc.first) {
        if let Some(ew) = spec.asked.explicit() {
            known_sum += ew;
        } else {
            unknown = Some(j);
            unknown_count += 1;
        }
    }
    if unknown_count == 1
        && let Some(k) = unknown
        && span_w > known_sum
        && let Some(spec) = specs.get_mut(k)
    {
        spec.asked = AskedWidth::Fixed {
            width: span_w - known_sum,
            from_span: false,
        };
        spec.auto_max = Length::ZERO;
        return true;
    }
    false
}

/// Shares a `dxa` span's width `span_w` out over its columns where some of them ask for no width
/// (`distribute_span_over_unknowns`), each share rounded as `rounding` says.
fn distribute_span_unknowns_only(
    specs: &mut [ColumnSpec],
    sc: SpanConstraint,
    span_w: Length,
    rounding: SpanShare,
) {
    let slice = specs.get(sc.first..sc.end).unwrap_or(&[]);
    let unknowns: Vec<usize> = slice
        .iter()
        .enumerate()
        .filter_map(|(off, s)| s.asked.is_auto().then_some(sc.first + off))
        .collect();
    let known_sum: Length = slice.iter().filter_map(|s| s.asked.explicit()).sum();
    if !unknowns.is_empty() && span_w > known_sum {
        distribute_span_over_unknowns(specs, sc, span_w, known_sum, &unknowns, rounding);
    }
}

/// Where the span's width passes what its columns that ask for no percent ask for together and
/// some of them ask for a width, those columns each take their share of it in proportion to what
/// they ask for, rounded as `rounding` says (`span_shares`); otherwise the columns of `unknowns`
/// share what the others leave, in proportion to their widest widths.
fn distribute_span_over_unknowns(
    specs: &mut [ColumnSpec],
    sc: SpanConstraint,
    span_w: Length,
    known_sum: Length,
    unknowns: &[usize],
    rounding: SpanShare,
) {
    let slice = specs.get(sc.first..sc.end).unwrap_or(&[]);
    let non_pct: Vec<usize> = slice
        .iter()
        .enumerate()
        .filter_map(|(off, s)| (!s.asked.is_pct()).then_some(sc.first + off))
        .collect();
    let pct_sum: Length = slice
        .iter()
        .filter(|s| s.asked.is_pct())
        .filter_map(|s| s.asked.explicit())
        .sum();
    let cur_non_pct_sum: Length = non_pct
        .iter()
        .filter_map(|&j| specs.get(j).map(ColumnSpec::span_asked))
        .sum();
    let target_non_pct = (span_w - pct_sum).max(Length::ZERO);
    if non_pct.len() > unknowns.len() && target_non_pct > cur_non_pct_sum {
        let weights: Vec<i64> = non_pct
            .iter()
            .filter_map(|&j| specs.get(j).map(|s| round_twip(s.span_asked()).max(0)))
            .collect();
        let parts = match rounding {
            SpanShare::Nearest => twips_to_lengths(distribute_twips(
                round_twip(target_non_pct).max(0),
                &weights,
            )),
            SpanShare::NearestTwip => nearest_twip_shares(target_non_pct, &weights),
        };
        for (&j, part) in non_pct.iter().zip(parts) {
            if let Some(spec) = specs.get_mut(j) {
                let from_span = spec.asked.is_auto() || spec.asked.is_span_deduced();
                spec.asked = AskedWidth::Fixed {
                    width: part,
                    from_span,
                };
                spec.auto_max = Length::ZERO;
            }
        }
        return;
    }
    let rem = span_w - known_sum;
    let max_sum: Length = unknowns
        .iter()
        .filter_map(|&j| specs.get(j).map(|s| s.max))
        .sum();
    if rem < max_sum {
        return;
    }
    let count = i64::try_from(unknowns.len()).unwrap_or(1).max(1);
    for &j in unknowns {
        if let Some(spec) = specs.get_mut(j) {
            let part = if max_sum > Length::ZERO {
                share(rem, spec.max, max_sum).unwrap_or(Length::ZERO)
            } else {
                rem.div_toward_zero(count)
            };
            spec.asked = AskedWidth::Fixed {
                width: part,
                from_span: true,
            };
            spec.auto_max = Length::ZERO;
        }
    }
}

fn widen_span_last_column(specs: &mut [ColumnSpec], sc: SpanConstraint, deficit: Length) {
    let slice = specs.get(sc.first..sc.end).unwrap_or(&[]);
    let skip_pct_rounding = sc.pct.is_some_and(|p| {
        slice.iter().all(|s| s.asked.is_pct())
            && p <= slice
                .iter()
                .filter_map(|s| s.asked.percent_fiftieths())
                .sum::<i64>()
    });
    let crosses_mixed_pct = sc.dxa.is_some()
        && slice.iter().any(|s| s.asked.is_pct())
        && slice.iter().any(|s| !s.asked.is_pct());
    if !skip_pct_rounding
        && !crosses_mixed_pct
        && let Some(spec) = sc.end.checked_sub(1).and_then(|last| specs.get_mut(last))
    {
        spec.asked.add_explicit(deficit);
    }
}

/// Pass 4: propagates multi-column content `max` and `min` bounds into `ColumnSpec`, and ensures
/// span-only columns with a positive deduced explicit width keep Word's 6-twip content floor.
/// The target's `rules` say how a spanning cell's least width counts, from how far it passes
/// what its columns ask for together (`TableRules::span_least`), how the widest line of its text
/// counts, from what it asks for (`TableRules::span_text`), how each column rounds its shares of
/// both (`TableRules::span_share`), how far the widest line may pass the columns and leave them
/// (`TableRules::span_text_allowance`), and which of the two counts first
/// (`TableRules::span_order`). A least width is capped at `span_min_cap` (`span_min_cap`), where
/// that is above zero. Where the target counts each cell in turn in the order of the rows
/// (`SpanOrder::InRowOrder`), `row_order` gives that order as indices into `multi_spans`, and
/// each cell of `in_turn` (an index with its width in twips) first shares its twips among its
/// columns as `distribute_span_unknowns_only` does. Each column keeps the widest width of its own
/// cells first (`ColumnSpec::own_max`). A cell whose least width counts only after the fit
/// (`holds_until_fit`) spreads it over its columns at its turn (`SpreadWidths::spread_in_turn`):
/// in the order of the rows, after the least widths of all other cells where the widest lines
/// count first. Returns the floors that such cells give their columns after the fit, in the
/// order of the rows.
fn propagate_span_bounds(
    specs: &mut [ColumnSpec],
    multi_spans: &[SpanConstraint],
    row_order: &[usize],
    in_turn: &[(usize, Length)],
    mut pre_pct: Option<Vec<Length>>,
    span_min_cap: Length,
    rules: &TableRules,
) -> Vec<SpreadCell> {
    for spec in specs.iter_mut() {
        spec.own_max = spec.max;
    }
    let own_mins: Vec<Length> = specs.iter().map(|s| s.min).collect();
    let mut spread = Vec::new();
    match rules.span_order() {
        SpanOrder::WidestFirst => {
            propagate_span_maxes(specs, multi_spans, pre_pct.as_deref_mut(), rules);
            let held_at: Vec<usize> = row_order
                .iter()
                .copied()
                .filter(|&k| {
                    multi_spans.get(k).is_some_and(|&sc| {
                        holds_until_fit(specs, &own_mins, sc, span_min_cap, rules)
                    })
                })
                .collect();
            propagate_span_mins(specs, multi_spans, &held_at, span_min_cap, rules);
            let mut widths = SpreadWidths::new(specs);
            for &k in &held_at {
                if let Some(&sc) = multi_spans.get(k) {
                    spread.extend(widths.spread_in_turn(specs, sc));
                }
            }
        }
        SpanOrder::InRowOrder => {
            let raw_mins = floor_span_deduced_mins(specs);
            let mut widths = SpreadWidths::new(specs);
            for &k in row_order {
                let Some(&sc) = multi_spans.get(k) else {
                    continue;
                };
                if let Some(&(_, span_w)) = in_turn.iter().find(|&&(i, _)| i == k) {
                    distribute_span_unknowns_only(specs, sc, span_w, rules.span_share());
                }
                if holds_until_fit(specs, &own_mins, sc, span_min_cap, rules) {
                    spread.extend(widths.spread_in_turn(specs, sc));
                } else {
                    propagate_span_min(specs, &raw_mins, sc, span_min_cap, rules);
                }
                propagate_span_max(specs, sc, pre_pct.as_deref_mut(), rules);
            }
        }
    }
    spread
}

/// Whether the target's `rules` count the least width of the cell `sc` only after the fit
/// (`PercentLeast::RoundedSharesOrAfterTheFit`, `widen_to_shares`): where its columns of `specs`
/// all ask for a percent and its least width does not pass what they hold together: each column
/// its percent or the least width of its own cells (`own_mins`) where that is wider, whatever
/// least widths other cells over several columns gave it; or where its least width passes the
/// room that caps the least width of a cell over several columns (`span_min_cap`, where that is
/// above zero).
fn holds_until_fit(
    specs: &[ColumnSpec],
    own_mins: &[Length],
    sc: SpanConstraint,
    span_min_cap: Length,
    rules: &TableRules,
) -> bool {
    rules.percent_least() == PercentLeast::RoundedSharesOrAfterTheFit
        && specs.get(sc.first..sc.end).is_some_and(|slice| {
            let own = own_mins.get(sc.first..sc.end).unwrap_or(&[]);
            let held_together: Length = slice
                .iter()
                .zip(own)
                .filter_map(|(s, &own_min)| s.asked.explicit().map(|w| w.max(own_min)))
                .sum();
            slice.iter().all(|s| s.asked.is_pct())
                && (sc.min <= held_together
                    || (span_min_cap > Length::ZERO && sc.min > span_min_cap))
        })
}

/// Gives each span-only column with a positive deduced explicit width Word's 6-twip content
/// floor as its least width, and returns the least widths of the columns before it, those of
/// their cells of one column.
fn floor_span_deduced_mins(specs: &mut [ColumnSpec]) -> Vec<Length> {
    let raw_mins: Vec<Length> = specs.iter().map(|s| s.min).collect();
    for spec in specs.iter_mut() {
        if spec.min == Length::ZERO
            && let Some(e) = spec.asked.explicit()
            && e > Length::ZERO
        {
            spec.min = MIN_TABLE_CELL_CONTENT.min(e);
        }
    }
    raw_mins
}

/// Grows the least widths of the columns of the spanning cell `sc` to hold its least width
/// (capped at `span_min_cap` where that is above zero) as the target's `rules` say, where they
/// do not settle it first; `raw_mins` are the columns' least widths from their cells of one
/// column.
fn propagate_span_min(
    specs: &mut [ColumnSpec],
    raw_mins: &[Length],
    sc: SpanConstraint,
    span_min_cap: Length,
    rules: &TableRules,
) {
    if !settles_span_least(specs, raw_mins, sc, rules) {
        propagate_one_span_min(specs, raw_mins, sc, span_min_cap, rules);
    }
}

/// The cap of a spanning cell's least width in a table that fits its columns to `room`: the
/// room, or the preferred width where it is wider, when the table prefers no width beyond the
/// room; else zero, no cap.
fn span_min_cap(preferred: Option<Length>, room: Length) -> Length {
    if preferred.is_none_or(|p| p <= room) {
        room.max(preferred.unwrap_or(Length::ZERO))
    } else {
        Length::ZERO
    }
}

/// Grows the least widths of the columns of each spanning cell of `multi_spans` to hold its
/// least width (capped at `span_min_cap` where that is above zero) as the target's `rules` say,
/// after the span-only columns with a positive deduced explicit width take Word's 6-twip content
/// floor. The cells at the indices of `held_at` wait for the fit and grow nothing here.
fn propagate_span_mins(
    specs: &mut [ColumnSpec],
    multi_spans: &[SpanConstraint],
    held_at: &[usize],
    span_min_cap: Length,
    rules: &TableRules,
) {
    let raw_mins = floor_span_deduced_mins(specs);
    for (k, &sc) in multi_spans.iter().enumerate() {
        if !held_at.contains(&k) {
            propagate_span_min(specs, &raw_mins, sc, span_min_cap, rules);
        }
    }
}

/// Grows the widest widths of the columns of each spanning cell of `multi_spans` by the widest
/// line of its text where the target's `rules` say that it counts, from what the cell asks for
/// (`TableRules::span_text`), and where it passes what they ask for by more than the target's
/// allowance (`TableRules::span_text_allowance`). A cell that asks for nothing over columns in
/// percents and others shares its text by `scale_mixed_pct_span` instead, with the widths
/// before the percents (`pre_pct`).
fn propagate_span_maxes(
    specs: &mut [ColumnSpec],
    multi_spans: &[SpanConstraint],
    mut pre_pct: Option<&mut [Length]>,
    rules: &TableRules,
) {
    for &sc in multi_spans {
        propagate_span_max(specs, sc, pre_pct.as_deref_mut(), rules);
    }
}

/// Grows the widest widths of the columns of the spanning cell `sc` by the widest line of its
/// text as `propagate_span_maxes` says for each cell.
fn propagate_span_max(
    specs: &mut [ColumnSpec],
    sc: SpanConstraint,
    pre_pct: Option<&mut [Length]>,
    rules: &TableRules,
) {
    if sc.ask() == SpanAsk::Nothing
        && let Some(pre) = pre_pct
        && scale_mixed_pct_span(specs, pre, sc, sc.max)
    {
        return;
    }
    let (rounding, asked_too) = match rules.span_text(sc.ask()) {
        SpanText::Nowhere => return,
        SpanText::Grows(rounding) => (rounding, false),
        SpanText::GrowsAsked(rounding) => (rounding, true),
    };
    propagate_one_span_max(specs, sc, rounding, asked_too, rules.span_text_allowance());
}

/// Grows the widest widths of the columns of the spanning cell `sc` where the widest line of its
/// text passes what they ask for together by more than `allowance`, each column in proportion
/// to what it asks for: the columns that ask for nothing or only through cells over several
/// columns take it, else all, each share rounded as `rounding` says. With `asked_too`
/// (`SpanText::GrowsAsked`) each column's width from cells that ask for nothing also takes its
/// part, so that a column that asks for a width counts it.
fn propagate_one_span_max(
    specs: &mut [ColumnSpec],
    sc: SpanConstraint,
    rounding: SpanShare,
    asked_too: bool,
    allowance: Length,
) {
    let slice = specs.get(sc.first..sc.end).unwrap_or(&[]);
    let cur_asked: Length = slice.iter().map(ColumnSpec::span_asked).sum();
    if sc.max <= cur_asked + allowance {
        return;
    }
    let deficit = sc.max - cur_asked;
    let auto_cols: Vec<usize> = slice
        .iter()
        .enumerate()
        .filter_map(|(off, s)| {
            (s.asked.is_auto() || s.asked.is_span_deduced()).then_some(sc.first + off)
        })
        .collect();
    let targets: Vec<usize> = if auto_cols.is_empty() {
        (sc.first..sc.end).collect()
    } else {
        auto_cols
    };
    let weights: Vec<Length> = targets
        .iter()
        .map(|&j| specs.get(j).map_or(Length::ZERO, ColumnSpec::span_asked))
        .collect();
    let adds = span_shares(rounding, deficit, &weights);
    for (&j, add) in targets.iter().zip(adds) {
        if let Some(spec) = specs.get_mut(j) {
            let cur_j = spec.span_asked();
            spec.max = spec.max.max(cur_j) + add;
            if spec.asked.is_span_deduced() {
                spec.asked.add_explicit(add);
            }
            if asked_too {
                spec.auto_max = spec.auto_max.max(cur_j + add);
            }
        }
    }
}

/// Whether the target's `rules` settle the least width of the spanning cell `sc` before it
/// counts in its columns' least widths (`raw_mins` are those of their cells of one column).
/// Where the columns do not all ask for a percent and one of them has a cell of its own,
/// `TableRules::span_least` may say, from how far the least width passes what they ask for together, that each column takes
/// its asked width as its least width, which this gives it.
fn settles_span_least(
    specs: &mut [ColumnSpec],
    raw_mins: &[Length],
    sc: SpanConstraint,
    rules: &TableRules,
) -> bool {
    let Some(slice) = specs.get_mut(sc.first..sc.end) else {
        return false;
    };
    let raw_slice = raw_mins.get(sc.first..sc.end).unwrap_or(&[]);
    if slice.iter().all(|s| s.asked.is_pct()) || !raw_slice.iter().any(|&m| m > Length::ZERO) {
        return false;
    }
    let asked: Length = slice.iter().map(ColumnSpec::span_asked).sum();
    match rules.span_least(sc.min - asked) {
        SpanLeast::Counts => false,
        SpanLeast::AskedWidths => {
            for spec in slice {
                spec.min = spec.min.max(spec.span_asked());
                spec.max = spec.max.max(spec.min);
            }
            true
        }
    }
}

/// Grows the least widths of the columns of the spanning cell `sc` to hold its least width
/// (capped at `span_min_cap` where that is above zero); `raw_mins` are the columns' least widths
/// from their cells of one column. Where every column asks for a percent, the target's `rules`
/// say how the cell's least width counts there, or that it counts only after the fit
/// (`TableRules::percent_least`); elsewhere each column's share is rounded as they say
/// (`TableRules::span_share`).
fn propagate_one_span_min(
    specs: &mut [ColumnSpec],
    raw_mins: &[Length],
    sc: SpanConstraint,
    span_min_cap: Length,
    rules: &TableRules,
) {
    let rounding = rules.span_share();
    let Some(slice) = specs.get(sc.first..sc.end) else {
        return;
    };
    let raw_slice = raw_mins.get(sc.first..sc.end).unwrap_or(&[]);
    let orig_min: Vec<Length> = slice.iter().map(|s| s.min).collect();
    let cur_min: Length = orig_min.iter().copied().sum();
    let cur_asked: Length = slice.iter().map(ColumnSpec::span_asked).sum();
    let all_have_single_min =
        raw_slice.len() == slice.len() && raw_slice.iter().all(|&m| m > Length::ZERO);
    let any_has_single_min = raw_slice.iter().any(|&m| m > Length::ZERO);
    let all_pct = slice.iter().all(|s| s.asked.is_pct());

    if !all_pct && sc.min > cur_asked && any_has_single_min {
        let weights: Vec<i64> = slice
            .iter()
            .map(|s| round_twip(s.span_asked() + s.min).max(0))
            .collect();
        if let Some(mut_slice) = specs.get_mut(sc.first..sc.end) {
            apply_weighted_span_min(mut_slice, sc.min, &weights, rounding);
        }
        return;
    }

    let eff_min = if span_min_cap > Length::ZERO {
        sc.min.min(span_min_cap)
    } else {
        sc.min
    };
    if eff_min <= cur_min {
        return;
    }
    let Some(mut_slice) = specs.get_mut(sc.first..sc.end) else {
        return;
    };
    if all_pct {
        let weights: Vec<i64> = mut_slice
            .iter()
            .map(|spec| spec.asked.percent_fiftieths().unwrap_or(0).max(0))
            .collect();
        match rules.percent_least() {
            PercentLeast::RoundedSharesOrAfterTheFit => {
                apply_rounded_percent_shares(mut_slice, eff_min, &weights, raw_slice);
                return;
            }
            PercentLeast::WhatTheyLack if eff_min > cur_asked => {
                apply_weighted_span_min_ceil(mut_slice, eff_min, &weights);
                return;
            }
            PercentLeast::WhatTheyLack => {}
        }
    }
    let use_min_weights = !all_pct && all_have_single_min;
    let remaining = if !all_pct && !all_have_single_min {
        absorb_span_min_sequential(mut_slice, eff_min - cur_min)
    } else {
        absorb_span_min_into_slack(mut_slice, eff_min - cur_min, use_min_weights)
    };
    if remaining > Length::ZERO {
        distribute_span_min_overflow(mut_slice, &orig_min, remaining);
    }
}

fn absorb_span_min_sequential(slice: &mut [ColumnSpec], mut deficit: Length) -> Length {
    let active: Vec<usize> = slice
        .iter()
        .enumerate()
        .filter_map(|(k, s)| (s.span_asked() > s.min).then_some(k))
        .collect();
    let weight_sum: Length = active
        .iter()
        .filter_map(|&k| slice.get(k).map(|s| s.span_asked() + s.min))
        .sum();
    if weight_sum <= Length::ZERO {
        return deficit;
    }
    for &k in &active {
        if deficit <= Length::ZERO {
            break;
        }
        let Some(spec) = slice.get_mut(k) else {
            continue;
        };
        let a = spec.span_asked();
        let w = a + spec.min;
        let slack = (a - spec.min).max(Length::ZERO);
        let add = share(deficit, w, weight_sum)
            .unwrap_or(Length::ZERO)
            .min(slack);
        if add > Length::ZERO {
            spec.min += add;
            spec.max = spec.max.max(spec.min);
            deficit -= add;
        }
    }
    absorb_slack_equal(slice, deficit)
}

fn absorb_slack_equal(slice: &mut [ColumnSpec], mut deficit: Length) -> Length {
    while deficit > Length::ZERO {
        let active: Vec<usize> = slice
            .iter()
            .enumerate()
            .filter_map(|(k, s)| (s.span_asked() > s.min).then_some(k))
            .collect();
        if active.is_empty() {
            break;
        }
        let parts = distribute_equal(round_twip(deficit).max(0), active.len());
        let mut taken = Length::ZERO;
        for (&k, part_t) in active.iter().zip(parts) {
            let Some(spec) = slice.get_mut(k) else {
                continue;
            };
            let slack = (spec.span_asked() - spec.min).max(Length::ZERO);
            let want = Length::from_twips(part_t).unwrap_or(Length::ZERO);
            let add = want.min(slack).min(deficit - taken);
            if add > Length::ZERO {
                spec.min += add;
                spec.max = spec.max.max(spec.min);
                taken += add;
            }
        }
        if taken == Length::ZERO {
            return absorb_slack_fallback(slice, &active, deficit);
        }
        deficit -= taken;
    }
    deficit
}

/// Raises the least width of each column of `slice`, and its widest width with it, to its share
/// of a spanning cell's least width `total` in proportion to `weights`, rounded as `rounding`
/// says: in whole twips by the largest fractions (`SpanShare::Nearest`), or each to the nearest
/// twip with the twips lacking given from the first (`NearestTwip`).
fn apply_weighted_span_min(
    slice: &mut [ColumnSpec],
    total: Length,
    weights: &[i64],
    rounding: SpanShare,
) {
    let parts = match rounding {
        SpanShare::Nearest => twips_to_lengths(distribute_twips(round_twip(total).max(0), weights)),
        SpanShare::NearestTwip => nearest_twip_shares(total, weights),
    };
    for (spec, part) in slice.iter_mut().zip(parts) {
        spec.min = spec.min.max(part);
        spec.max = spec.max.max(spec.min);
    }
}

/// Raises the least width of each column of `slice`, and its widest width with it, to its share
/// of a spanning cell's least width `total` in proportion to `weights`, each rounded up to whole
/// twips. Where at least one column, at its widest as the cells counted before this one leave
/// it, is narrower than its share (`each_widest_holds`), the twips by which those shares together
/// pass `total` in whole twips are first taken back, one from each column in turn, from the last
/// and again from the last while twips are left. A column whose own least width in whole twips
/// passes its share grows from that share by its least width less its exact share, rounded up,
/// so that it ends one twip wider than its least width where its share kept all its twips, unless
/// its least width is only the least content width of a column with no cell over it alone
/// (`holds_only_floor`, from `raw_mins`, the columns' least widths before that floor), which does
/// not grow. A column of no weight takes nothing and gives nothing back.
fn apply_rounded_percent_shares(
    slice: &mut [ColumnSpec],
    total: Length,
    weights: &[i64],
    raw_mins: &[Length],
) {
    let w_sum: i64 = weights.iter().copied().filter(|&w| w > 0).sum();
    if w_sum <= 0 {
        return;
    }
    let total_t = round_twip(ceil_twip(total));
    let mut parts: Vec<i64> = weights
        .iter()
        .map(|&w| {
            if w > 0 {
                (total_t * w + w_sum - 1) / w_sum
            } else {
                0
            }
        })
        .collect();
    if !each_widest_holds(slice, &parts) {
        let excess = parts.iter().sum::<i64>() - total_t;
        take_back_from_last(&mut parts, weights, excess);
    }
    for (k, ((spec, part_t), &w)) in slice.iter_mut().zip(parts).zip(weights).enumerate() {
        let least_t = if holds_only_floor(raw_mins.get(k).copied(), spec) {
            0
        } else {
            round_twip(ceil_twip(spec.min))
        };
        let width_t = if w > 0 && least_t > part_t {
            let lack = least_t * w_sum - total_t * w;
            part_t + (lack + w_sum - 1) / w_sum
        } else {
            part_t
        };
        if let Some(width) = Length::from_twips(width_t) {
            spec.min = spec.min.max(width);
            spec.max = spec.max.max(spec.min);
        }
    }
}

/// Whether a column, with `spec` and `raw_min`, its least width from its cells of one column
/// before the floor, holds only the least content width that every column keeps: no cell of one
/// column gives it a least width, and no earlier cell raised it past that floor. Such a column
/// does not grow past its share of a spanning cell's least width in percents.
fn holds_only_floor(raw_min: Option<Length>, spec: &ColumnSpec) -> bool {
    raw_min == Some(Length::ZERO) && spec.min <= MIN_TABLE_CELL_CONTENT
}

/// Takes `excess` twips back from `parts`, one from each part of a weight above zero in
/// `weights` in turn, from the last and again from the last while twips are left; a part at
/// zero gives nothing.
fn take_back_from_last(parts: &mut [i64], weights: &[i64], mut excess: i64) {
    let order: Vec<usize> = (0..parts.len())
        .rev()
        .filter(|&k| weights.get(k).is_some_and(|&w| w > 0))
        .collect();
    while excess > 0 {
        let before = excess;
        for &k in &order {
            if excess <= 0 {
                break;
            }
            if let Some(part) = parts.get_mut(k)
                && *part > 0
            {
                *part -= 1;
                excess -= 1;
            }
        }
        if excess == before {
            break;
        }
    }
}

/// Whether the widest width of each column of `slice` is at least its share in `parts` of a
/// spanning cell's least width, in whole twips.
fn each_widest_holds(slice: &[ColumnSpec], parts: &[i64]) -> bool {
    slice
        .iter()
        .zip(parts)
        .all(|(spec, &part)| Length::from_twips(part).is_some_and(|p| spec.max >= p))
}

fn apply_weighted_span_min_ceil(slice: &mut [ColumnSpec], total: Length, weights: &[i64]) {
    let w_sum: i64 = weights.iter().copied().filter(|&w| w > 0).sum();
    let total_t = round_twip(total).max(0);
    if w_sum <= 0 {
        return;
    }
    for (spec, &w) in slice.iter_mut().zip(weights) {
        if w <= 0 {
            continue;
        }
        let part_t = (total_t * w + w_sum - 1) / w_sum;
        if let Some(part) = Length::from_twips(part_t) {
            spec.min = spec.min.max(part);
            spec.max = spec.max.max(spec.min);
        }
    }
}

fn absorb_span_min_into_slack(
    slice: &mut [ColumnSpec],
    mut deficit: Length,
    use_min_weights: bool,
) -> Length {
    let mut active: Vec<usize> = slice
        .iter()
        .enumerate()
        .filter_map(|(k, s)| (s.span_asked() > s.min).then_some(k))
        .collect();
    while deficit > Length::ZERO && !active.is_empty() {
        let weight_sum: Length = active
            .iter()
            .filter_map(|&k| {
                slice.get(k).map(|s| {
                    if use_min_weights {
                        s.min
                    } else {
                        s.span_asked()
                    }
                })
            })
            .sum();
        if weight_sum <= Length::ZERO {
            break;
        }
        let (taken, next) = absorb_slack_step(slice, &active, deficit, weight_sum, use_min_weights);
        if taken == Length::ZERO {
            deficit = absorb_slack_fallback(slice, &active, deficit);
            break;
        }
        deficit -= taken;
        active = next;
    }
    deficit
}

fn absorb_slack_step(
    slice: &mut [ColumnSpec],
    active: &[usize],
    deficit: Length,
    weight_sum: Length,
    use_min_weights: bool,
) -> (Length, Vec<usize>) {
    let mut taken = Length::ZERO;
    let mut next = Vec::with_capacity(active.len());
    for &k in active {
        let Some(spec) = slice.get_mut(k) else {
            continue;
        };
        let a = spec.span_asked();
        let w = if use_min_weights { spec.min } else { a };
        let slack = (a - spec.min).max(Length::ZERO);
        let want = share(deficit, w, weight_sum).unwrap_or(Length::ZERO);
        let add = want.min(slack);
        if add > Length::ZERO {
            spec.min += add;
            spec.max = spec.max.max(spec.min);
            taken += add;
        }
        if slack > add {
            next.push(k);
        }
    }
    (taken, next)
}

fn absorb_slack_fallback(
    slice: &mut [ColumnSpec],
    active: &[usize],
    mut deficit: Length,
) -> Length {
    for &k in active {
        if deficit <= Length::ZERO {
            break;
        }
        let Some(spec) = slice.get_mut(k) else {
            continue;
        };
        let slack = (spec.span_asked() - spec.min).max(Length::ZERO);
        let add = deficit.min(slack);
        if add > Length::ZERO {
            spec.min += add;
            spec.max = spec.max.max(spec.min);
            deficit -= add;
        }
    }
    deficit
}

fn distribute_span_min_overflow(slice: &mut [ColumnSpec], orig_min: &[Length], deficit: Length) {
    let weights: Vec<i64> = slice
        .iter()
        .zip(orig_min)
        .map(|(spec, &om)| round_twip(spec.span_asked() + om).max(0))
        .collect();
    let adds = distribute_twips(round_twip(deficit).max(0), &weights);
    for (spec, add_t) in slice.iter_mut().zip(adds) {
        if let Some(add) = Length::from_twips(add_t) {
            spec.min += add;
            spec.max = spec.max.max(spec.min);
        }
    }
}

/// The fitted `widths` of a table of automatic layout after the cells over several columns that
/// all ask for a percent and spread their least widths over them (`spread`, in the order of the
/// rows). Each column under such a cell is at least the larger of its own least width and its
/// floor of the cell (`SpreadCell`). A column below that widens, and the columns that `rules`
/// name pay its shortfall, each down to its own such floor; what none pays widens the table.
/// Where the table's least widths would shrink to its room (`shrinks`), a table that then
/// overflows `room` keeps each column's padding and shrinks the rest of each column in
/// proportion.
fn widen_to_shares(
    widths: Vec<Length>,
    specs: &[ColumnSpec],
    spread: &[SpreadCell],
    (room, shrinks): (Length, bool),
    rules: &TableRules,
) -> Vec<Length> {
    if spread.is_empty() {
        return widths;
    }
    let count = widths.len();
    let mut out: Vec<i64> = widths.iter().map(|&w| round_twip(w)).collect();
    let mut floors: Vec<i64> = specs.iter().map(|s| round_twip(s.min).max(0)).collect();
    for cell in spread {
        cell.raise(&mut floors);
        for short in cell.first..cell.first + cell.floors.len() {
            let (Some(&width), Some(&floor)) = (out.get(short), floors.get(short)) else {
                continue;
            };
            if width >= floor {
                continue;
            }
            let Some(payers) = rules.percent_span_payers(short, count) else {
                continue;
            };
            if let Some(slot) = out.get_mut(short) {
                *slot = floor;
            }
            pay_shortfall(&mut out, &floors, &payers, floor - width);
        }
    }
    let total: i64 = out.iter().sum();
    let widths = twips_to_lengths(out);
    if shrinks && room > Length::ZERO && total > round_twip(room) {
        let pads: Vec<Length> = specs.iter().map(|s| s.pad).collect();
        return scale_overflow_min(&widths, &pads, room);
    }
    widths
}

/// A cell over several columns that all ask for a percent that spreads its least width over them
/// (`SpreadWidths::spread_in_turn`): its first column, and the floor in twips of each of its
/// columns after the fit, its share of the cell's least width with the twips of the rounding that
/// it takes.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SpreadCell {
    first: usize,
    floors: Vec<i64>,
}

impl SpreadCell {
    /// Raises `floors`, the least widths in twips of a table's columns, to the cell's floors.
    fn raise(&self, floors: &mut [i64]) {
        for (floor, &share) in floors.iter_mut().skip(self.first).zip(&self.floors) {
            *floor = (*floor).max(share);
        }
    }

    /// The cell's floors without each column's share of the cell spacing in `parts`, as
    /// `ColumnSpec::without_spacing` takes it from the columns.
    fn without_spacing(self, parts: &[Length]) -> Self {
        let floors = self
            .floors
            .iter()
            .zip(parts.iter().skip(self.first))
            .map(|(&floor, &part)| {
                let floor = Length::from_twips(floor).unwrap_or(Length::ZERO);
                round_twip((floor - part).max(Length::ZERO))
            })
            .collect();
        Self { floors, ..self }
    }
}

/// The widths in twips of a table's columns while the cells over several columns that all ask
/// for a percent and wait for the fit spread their least widths over them, each at its turn
/// (`spread_in_turn`): each column's least and largest width so far.
struct SpreadWidths {
    least: Vec<i64>,
    largest: Vec<i64>,
}

impl SpreadWidths {
    /// The widths of `specs` before any cell spreads: each column's least width, and its largest
    /// width as the larger of `own_max` and its least width.
    fn new(specs: &[ColumnSpec]) -> Self {
        let mut widths = Self {
            least: vec![0; specs.len()],
            largest: vec![0; specs.len()],
        };
        widths.catch_up(specs);
        widths
    }

    /// Raises each column's least width so far to its least width in `specs`, which the cells
    /// that raise the columns before the fit may have raised since the last cell spread, and its
    /// largest width to the larger of `own_max` and that.
    fn catch_up(&mut self, specs: &[ColumnSpec]) {
        for ((least, largest), spec) in self.least.iter_mut().zip(&mut self.largest).zip(specs) {
            *least = (*least).max(round_twip(spec.min));
            *largest = (*largest).max(round_twip(spec.own_max.max(spec.min)));
        }
    }

    /// Spreads the least width of the cell `sc` over its columns of `specs` at its turn
    /// (`spread`), after the cells before it, and adds the twips that each column takes to its
    /// least width in `specs` at once, so that a cell after it that raises the columns before the
    /// fit raises them from there. Returns the cell's floors; `None` where it does not spread.
    fn spread_in_turn(
        &mut self,
        specs: &mut [ColumnSpec],
        sc: SpanConstraint,
    ) -> Option<SpreadCell> {
        self.catch_up(specs);
        let (cell, takes) = self.spread(specs, sc)?;
        for (spec, &take) in specs.iter_mut().skip(sc.first).zip(&takes) {
            spec.min += Length::from_twips(take).unwrap_or(Length::ZERO);
            spec.max = spec.max.max(spec.min);
        }
        Some(cell)
    }

    /// Spreads the least width of the cell `sc` over its columns by shares (`least_shares`),
    /// where it is wider than the sum of its columns' least widths so far: each column's least
    /// width raised by each earlier cell that spread to its share where that is larger, and by
    /// the twips that it took. A cell that is not narrower than the sum of its columns' largest
    /// widths so far gives the twips that the rounding of its shares leaves one each to its
    /// columns from its first; a narrower cell gives them to the columns whose largest width is
    /// above their least width (`growth_takes`). Returns its floors and the twips that each of its
    /// columns takes; `None` where the cell has no shares or does not pass its columns' least
    /// widths so far.
    fn spread(
        &mut self,
        specs: &[ColumnSpec],
        sc: SpanConstraint,
    ) -> Option<(SpreadCell, Vec<i64>)> {
        let shares = least_shares(specs, sc)?;
        let least_now = self.least.get(sc.first..sc.end)?;
        let largest_now = self.largest.get(sc.first..sc.end)?;
        let width = round_twip(sc.min);
        if width <= least_now.iter().sum::<i64>() {
            return None;
        }
        let raised: Vec<i64> = least_now
            .iter()
            .zip(&shares.down)
            .map(|(&now, &down)| now.max(down))
            .collect();
        let floor_t = round_twip(MIN_TABLE_CELL_CONTENT);
        let may_take: Vec<bool> = specs
            .get(sc.first..sc.end)?
            .iter()
            .zip(least_now)
            .map(|(spec, &now)| spec.own_max > Length::ZERO || now != floor_t)
            .collect();
        let takes = if width >= largest_now.iter().sum::<i64>() {
            first_takes(shares.leftover, &may_take)
        } else {
            growth_takes(shares.leftover, &raised, largest_now, &may_take)
        };
        for (column, (&base, &take)) in (sc.first..).zip(raised.iter().zip(&takes)) {
            self.take(column, base, take);
        }
        let floors = shares.down.iter().zip(&takes).map(|(d, t)| d + t).collect();
        let cell = SpreadCell {
            first: sc.first,
            floors,
        };
        Some((cell, takes))
    }

    /// Sets the least width of `column` to `base` and the `take` twips that it takes, and raises
    /// its largest width to that where it is smaller.
    fn take(&mut self, column: usize, base: i64, take: i64) {
        if let Some(slot) = self.least.get_mut(column) {
            *slot = base + take;
        }
        if let Some(slot) = self.largest.get_mut(column) {
            *slot = (*slot).max(base + take);
        }
    }
}

/// The twips of the columns that take `leftover` twips one each from the first, of those that
/// may take them (`takers`); where none may, of all from the first.
fn first_takes(leftover: usize, takers: &[bool]) -> Vec<i64> {
    let any = takers.iter().any(|&takes| takes);
    let mut left = leftover;
    takers
        .iter()
        .map(|&takes| {
            if (takes || !any) && left > 0 {
                left -= 1;
                1
            } else {
                0
            }
        })
        .collect()
}

/// The twips that each of the columns of a cell takes of the `leftover` twips that the rounding
/// of its shares leaves, where the cell is narrower than its columns' `largest` widths: each
/// column whose largest width is above its least width (`raised`) takes the leftover twips
/// divided by the number of such columns, rounded up, so that together they can take more
/// twips than are left. Where no column's largest width is above its least width, the columns
/// take them one each from the first.
fn growth_takes(leftover: usize, raised: &[i64], largest: &[i64], takers: &[bool]) -> Vec<i64> {
    let grows: Vec<bool> = raised
        .iter()
        .zip(largest)
        .zip(takers)
        .map(|((&now, &most), &takes)| most > now && takes)
        .collect();
    let count = grows.iter().filter(|&&grows| grows).count();
    if count == 0 {
        return first_takes(leftover, takers);
    }
    let each = i64::try_from(leftover.div_ceil(count)).unwrap_or(0);
    grows
        .iter()
        .map(|&grows| if grows { each } else { 0 })
        .collect()
}

/// The shares in whole twips of the least width of a cell over several columns that all ask for
/// a percent, by those percents: each share rounded down, and the twips that the rounding leaves.
struct LeastShares {
    /// Each column's share, rounded down.
    down: Vec<i64>,
    /// The twips that the rounding leaves, which the columns take as `SpreadWidths::spread` says.
    leftover: usize,
}

/// The shares of the least width of the cell over `sc` by the percents of its columns of
/// `specs`; `None` where its columns ask for no percent.
fn least_shares(specs: &[ColumnSpec], sc: SpanConstraint) -> Option<LeastShares> {
    let slice = specs.get(sc.first..sc.end)?;
    let weights: Vec<i64> = slice
        .iter()
        .map(|s| s.asked.percent_fiftieths().unwrap_or(0).max(0))
        .collect();
    let weight_sum: i64 = weights.iter().sum();
    if weight_sum <= 0 {
        return None;
    }
    let least = round_twip(sc.min).max(0);
    let down: Vec<i64> = weights.iter().map(|&w| least * w / weight_sum).collect();
    let left = least - down.iter().sum::<i64>();
    Some(LeastShares {
        down,
        leftover: usize::try_from(left).unwrap_or(0),
    })
}

/// Takes `shortfall` twips from the columns `payers` of `widths`, each down to its floor in
/// `floors`: from those that pay in order one after another, then from those that pay equally
/// in equal parts, as the fit of percent columns takes an overflow; what none can pay stays, and
/// the table widens by it.
fn pay_shortfall(widths: &mut [i64], floors: &[i64], payers: &ShortfallPayers, mut shortfall: i64) {
    for payer in payers.in_order.clone() {
        if shortfall <= 0 {
            break;
        }
        let (Some(width), Some(&floor)) = (widths.get_mut(payer), floors.get(payer)) else {
            continue;
        };
        let pay = shortfall.min(*width - floor).max(0);
        *width -= pay;
        shortfall -= pay;
    }
    let (Some(widths), Some(floors)) = (
        widths.get_mut(payers.equally.clone()),
        floors.get(payers.equally.clone()),
    ) else {
        return;
    };
    while shortfall > 0 {
        let paid = subtract_pct_overflow_round(widths, floors, shortfall);
        if paid == 0 {
            break;
        }
        shortfall -= paid;
    }
}

/// Pass 5: fits the resolved `ColumnSpec`s to `preferred` (or `room` when `preferred` is absent),
/// respecting `noWrap` floors, overflow scaling, percentage tiers, and explicit/auto tier locking;
/// `rules` says how the columns beside percent columns share the rest.
fn fit_autofit_columns(
    specs: &mut [ColumnSpec],
    preferred: Option<Length>,
    room: Length,
    is_nested: bool,
    rules: &TableRules,
) -> Vec<Length> {
    let asked_raw: Vec<Length> = specs.iter().map(ColumnSpec::effective_asked).collect();
    let target = if let Some(w) = preferred {
        w
    } else {
        if asked_raw.iter().copied().sum::<Length>() <= room {
            return asked_raw;
        }
        room
    };

    for spec in specs.iter_mut() {
        if let Some(nw) = spec.nowrap_floor {
            spec.min = spec.min.max(nw);
        }
    }

    let min_w: Vec<Length> = specs.iter().map(|c| c.min).collect();
    let pad_w: Vec<Length> = specs.iter().map(|c| c.pad).collect();
    let min_total: Length = min_w.iter().copied().sum();

    if min_total > room && (target <= room || is_nested) && room > Length::ZERO {
        return scale_overflow_min(&min_w, &pad_w, room);
    }
    if preferred.is_some()
        && let Some(widths) = fit_percent_tier(specs, &min_w, min_total, target, rules)
    {
        return widths;
    }
    let stretch = rules.stretch_shares();
    if let Some(widths) = fit_explicit_auto_tier(specs, target, stretch) {
        return widths;
    }
    let asked: Vec<Length> = specs.iter().map(ColumnSpec::effective_asked).collect();
    fit_columns_to_target(&min_w, &asked, target, preferred.is_some(), stretch)
}

fn fit_percent_tier(
    specs: &[ColumnSpec],
    min_w: &[Length],
    min_total: Length,
    target: Length,
    rules: &TableRules,
) -> Option<Vec<Length>> {
    let has_pct = specs.iter().any(|c| c.asked.is_pct());
    let has_non_pct = specs.iter().any(|c| !c.asked.is_pct());
    if has_pct && !has_non_pct && min_total <= target {
        return fit_all_percent_tier(specs, min_w, target);
    }
    if has_pct && has_non_pct {
        return fit_mixed_percent_tier(specs, min_w, min_total, target, rules);
    }
    None
}

fn fit_all_percent_tier(
    specs: &[ColumnSpec],
    min_w: &[Length],
    target: Length,
) -> Option<Vec<Length>> {
    let pct_w: Vec<Length> = specs
        .iter()
        .map(|c| c.asked.explicit().unwrap_or(Length::ZERO))
        .collect();
    let pct_asked: Vec<Length> = specs
        .iter()
        .map(|c| c.asked.explicit().unwrap_or(Length::ZERO).max(c.min))
        .collect();
    let pct_asked_sum: Length = pct_asked.iter().copied().sum();
    if pct_asked_sum > target {
        return Some(fit_pct_overflow(min_w, &pct_w, target));
    }
    let deficit_t = round_twip(target) - round_twip(pct_asked_sum);
    if deficit_t > 0 && deficit_t <= i64::try_from(specs.len()).unwrap_or(0) {
        let mut out_t: Vec<i64> = pct_asked.iter().map(|&w| round_twip(w)).collect();
        for slot in out_t
            .iter_mut()
            .take(usize::try_from(deficit_t).unwrap_or(0))
        {
            *slot += 1;
        }
        return Some(twips_to_lengths(out_t));
    }
    None
}

fn fit_mixed_percent_tier(
    specs: &[ColumnSpec],
    min_w: &[Length],
    min_total: Length,
    target: Length,
    rules: &TableRules,
) -> Option<Vec<Length>> {
    let pct_indices: Vec<usize> = specs
        .iter()
        .enumerate()
        .filter_map(|(j, c)| c.asked.is_pct().then_some(j))
        .collect();
    let other_indices: Vec<usize> = specs
        .iter()
        .enumerate()
        .filter_map(|(j, c)| (!c.asked.is_pct()).then_some(j))
        .collect();
    let pure_pct_sum: Length = pct_indices
        .iter()
        .filter_map(|&j| specs.get(j).and_then(|c| c.asked.explicit()))
        .sum();
    let other_min_sum: Length = other_indices
        .iter()
        .filter_map(|&j| specs.get(j).map(|c| c.min))
        .sum();
    if pure_pct_sum + other_min_sum <= target {
        return Some(fit_other_columns_around_pct(
            specs,
            min_w,
            min_total,
            (&pct_indices, &other_indices),
            target,
            target - pure_pct_sum,
            rules,
        ));
    }
    if other_min_sum < target {
        return scale_pct_around_other_min(
            specs,
            &pct_indices,
            &other_indices,
            (target - other_min_sum, target),
            rules,
        );
    }
    None
}

/// The widths of a table whose percent columns (the first of `(pct_indices, other_indices)`)
/// take their shares of `target` and whose other columns share the rest `rem`: as the columns of
/// a table without percent columns share it where `rules` says so and that fit applies, else each
/// in proportion to what it asks for.
fn fit_other_columns_around_pct(
    specs: &[ColumnSpec],
    min_w: &[Length],
    min_total: Length,
    (pct_indices, other_indices): (&[usize], &[usize]),
    target: Length,
    rem: Length,
    rules: &TableRules,
) -> Vec<Length> {
    let other_specs: Vec<ColumnSpec> = other_indices
        .iter()
        .filter_map(|&j| specs.get(j).copied())
        .collect();
    let stretch = rules.stretch_shares();
    let without_percent =
        rules.rest_without_percent(|| fit_explicit_auto_tier(&other_specs, rem, stretch));
    let fitted_other = without_percent.unwrap_or_else(|| {
        let other_min: Vec<Length> = other_specs.iter().map(|c| c.min).collect();
        let other_asked: Vec<Length> = other_specs.iter().map(ColumnSpec::span_asked).collect();
        fit_columns_to_target(&other_min, &other_asked, rem, true, stretch)
    });
    let mut out = vec![Length::ZERO; specs.len()];
    for &j in pct_indices {
        if let (Some(slot), Some(spec)) = (out.get_mut(j), specs.get(j)) {
            *slot = spec.asked.explicit().unwrap_or(Length::ZERO);
        }
    }
    for (&idx, w) in other_indices.iter().zip(fitted_other) {
        if let Some(slot) = out.get_mut(idx) {
            *slot = w;
        }
    }
    if out.iter().zip(min_w).any(|(&w, &m)| m > w) && min_total <= target {
        return fit_pct_overflow(min_w, &out, target);
    }
    for (slot, &m) in out.iter_mut().zip(min_w) {
        *slot = (*slot).max(m);
    }
    out
}

/// The whole twips of `rem_twips`, the rest of a table of `table_twips` beside the least widths
/// of its other columns, that the percent columns `pct_specs` take as `form` says: in proportion
/// to their percents in whole fiftieths of the table's width, or else in proportion to what they
/// ask for in twips, at least their least widths; and the twips of the rest that they leave to
/// every column of the table.
fn narrowed_shares(
    pct_specs: &[ColumnSpec],
    rem_twips: i64,
    table_twips: i64,
    form: TwipShares,
) -> NarrowedTwips {
    if matches!(
        form,
        TwipShares::WholeFiftieths
            | TwipShares::FiftiethsMadeUpFromFirst
            | TwipShares::WholeFiftiethsSpareToAll
    ) {
        let fiftieths: Vec<i64> = pct_specs
            .iter()
            .map(|c| match c.asked {
                AskedWidth::Percent { fiftieths, .. } => fiftieths.max(0),
                AskedWidth::Auto | AskedWidth::Fixed { .. } => 0,
            })
            .collect();
        let sum: i128 = fiftieths.iter().map(|&f| i128::from(f)).sum();
        if sum > 0 {
            return whole_fiftieths_narrowed(rem_twips, table_twips, &fiftieths, sum, form);
        }
    }
    let weights: Vec<i64> = pct_specs
        .iter()
        .map(|c| {
            let a = c.asked.explicit().unwrap_or(Length::ZERO).max(c.min);
            round_twip(a).max(0)
        })
        .collect();
    NarrowedTwips {
        percent: share_twips(rem_twips, &weights, form),
        spare: 0,
    }
}

/// `widths` with `spare` twips given one per column from the first, as many times over as they
/// need.
fn give_spare_from_first(widths: &mut [Length], spare: i64) {
    let more = spread_from_first(vec![0; widths.len()], spare);
    for (width, twips) in widths.iter_mut().zip(more) {
        *width += Length::from_twips(twips).unwrap_or(Length::ZERO);
    }
}

fn scale_pct_around_other_min(
    specs: &[ColumnSpec],
    pct_indices: &[usize],
    other_indices: &[usize],
    (rem, target): (Length, Length),
    rules: &TableRules,
) -> Option<Vec<Length>> {
    let pct_min: Vec<Length> = pct_indices
        .iter()
        .filter_map(|&j| specs.get(j).map(|c| c.min))
        .collect();
    if pct_min.iter().copied().sum::<Length>() > rem {
        return None;
    }
    let pct_specs: Vec<ColumnSpec> = pct_indices
        .iter()
        .filter_map(|&j| specs.get(j).copied())
        .collect();
    let NarrowedTwips {
        percent: scaled,
        spare,
    } = narrowed_shares(
        &pct_specs,
        round_twip(rem).max(0),
        round_twip(target),
        rules.narrowed_percent_twips(),
    );
    if !scaled
        .iter()
        .zip(&pct_min)
        .all(|(&s, &m)| s >= round_twip(m))
    {
        return None;
    }
    let mut out = vec![Length::ZERO; specs.len()];
    for &j in other_indices {
        if let (Some(slot), Some(spec)) = (out.get_mut(j), specs.get(j)) {
            *slot = spec.min;
        }
    }
    for (&idx, t) in pct_indices.iter().zip(scaled) {
        if let Some(slot) = out.get_mut(idx) {
            *slot = Length::from_twips(t).unwrap_or(Length::ZERO);
        }
    }
    give_spare_from_first(&mut out, spare);
    Some(out)
}

/// The columns of a table whose columns ask for a width and others for none: those that ask for a
/// width keep it (or their least width where wider), and the others fit to the rest of `target`
/// (`fit_columns_to_target`, stretched as `stretch` says), where all least widths fit.
fn fit_explicit_auto_tier(
    specs: &[ColumnSpec],
    target: Length,
    stretch: TwipShares,
) -> Option<Vec<Length>> {
    let has_explicit = specs.iter().any(|c| !c.asked.is_auto());
    let has_auto = specs.iter().any(|c| c.asked.is_auto());
    if !has_explicit || !has_auto {
        return None;
    }
    let exp_sum: Length = specs
        .iter()
        .filter_map(|c| c.asked.explicit().map(|w| w.max(c.min)))
        .sum();
    let auto_indices: Vec<usize> = specs
        .iter()
        .enumerate()
        .filter_map(|(j, c)| c.asked.is_auto().then_some(j))
        .collect();
    let auto_min: Vec<Length> = auto_indices
        .iter()
        .filter_map(|&j| specs.get(j).map(|c| c.min))
        .collect();
    if exp_sum + auto_min.iter().copied().sum::<Length>() > target {
        return None;
    }
    let auto_asked: Vec<Length> = auto_indices
        .iter()
        .filter_map(|&j| specs.get(j).map(|c| c.max.max(c.min)))
        .collect();
    let fitted_auto =
        fit_columns_to_target(&auto_min, &auto_asked, target - exp_sum, true, stretch);
    let mut out: Vec<Length> = specs
        .iter()
        .map(|c| c.asked.explicit().map_or(Length::ZERO, |w| w.max(c.min)))
        .collect();
    for (idx, w) in auto_indices.into_iter().zip(fitted_auto) {
        if let Some(slot) = out.get_mut(idx) {
            *slot = w;
        }
    }
    Some(out)
}

impl TableGrid<'_> {
    /// Unified table column-width solver for both fixed-layout and autofit tables.
    pub(super) fn solve_columns(
        &mut self,
        column: &Column,
        rules: ModeRules,
        cells: &[Vec<CellContent>],
    ) -> Vec<Length> {
        let ncols = self.table.region_columns();
        self.columns = ncols;
        if ncols == 0 {
            return Vec::new();
        }
        if self.props.layout.is_none() && column.in_fixed_table {
            self.props.layout = Some(TableLayout::Fixed);
        }
        if self.props.layout == Some(TableLayout::Fixed) {
            return self.solve_fixed(column.width, rules);
        }
        self.solve_autofit(ncols, column, rules, cells)
    }

    /// Fixed-layout column solver (`w:tblLayout="fixed"`). A table with an explicit width
    /// `w:tblW` takes its columns from what the parts of its rows ask for, where the target
    /// takes them so (`TableRules::fixed_columns_from_rows`, `fixed_columns_of_rows`), else from
    /// the saved grid and the cells of one column (`fixed_columns_of_grid`); a table without one
    /// from its grid (`solve_fixed_unbounded`). Where the target gives each column the spacing
    /// beside its cells (`TableRules::cell_width_spacing`), the columns of the rows' parts share
    /// out the table's width less each column's spacing part, and the other columns are the
    /// widths of their cells with their spacing parts (`with_spacing_parts`).
    fn solve_fixed(&mut self, room: Length, rules: ModeRules) -> Vec<Length> {
        let spacing = self.table_rules.cell_width_spacing(self.column_spacing());
        if !self.has_explicit_table_width() {
            let widths = self.solve_fixed_unbounded(room, rules);
            return self.with_spacing_parts(widths, spacing);
        }
        let table = self.preferred_table_width(room, rules).unwrap_or(room);
        if self.table_rules.fixed_columns_from_rows() {
            self.fixed_columns_of_rows(table, spacing)
        } else {
            let widths = self.fixed_columns_of_grid(table);
            self.with_spacing_parts(widths, spacing)
        }
    }

    /// `widths` with each column that a cell of one column gives a width in twips
    /// (`cell_length`) set to that width and the column's spacing part of the cell spacing
    /// `spacing` (`spacing_for_column`); `widths` as they are without a spacing.
    fn with_spacing_parts(&self, mut widths: Vec<Length>, spacing: Option<Length>) -> Vec<Length> {
        if spacing.is_none() {
            return widths;
        }
        let count = widths.len();
        for (column, width) in widths.iter_mut().enumerate() {
            if let Some(cell) = self.cell_length(column) {
                *width = cell + spacing_for_column(column, count, spacing);
            }
        }
        widths
    }

    /// Whether the grid `grid` is as wide as the fixed table's width `table`: to the twip for a
    /// width of a length, within `FIXED_TABLE_GRID_TOLERANCE` for a percent.
    fn grid_fits(&self, grid: &[Length], table: Length) -> bool {
        let grid_sum: Length = grid.iter().copied().sum();
        let tolerance = if matches!(self.props.width, Some(PreferredWidth::Length(_))) {
            0
        } else {
            FIXED_TABLE_GRID_TOLERANCE
        };
        grid_sum > Length::ZERO && (round_twip(grid_sum) - round_twip(table)).abs() <= tolerance
    }

    /// The columns of a fixed table of width `table` with the cell spacing `spacing` that the
    /// target gives each column beside its cells (`TableRules::cell_width_spacing`), one set for
    /// every row. Each column has its spacing part (`spacing_for_column`): the columns' parts
    /// come off the table's width and off the saved grid, the rows' parts share out what is
    /// left (`shared_fixed_columns`), and each column takes its spacing part back. Without a
    /// spacing the parts are zero. A width that a percent of the text column makes a fraction of
    /// a twip is first rounded to the nearest whole twip, a half up.
    fn fixed_columns_of_rows(&self, table: Length, spacing: Option<Length>) -> Vec<Length> {
        let table = Length::from_twips(round_twip(table)).unwrap_or(table);
        let parts: Vec<Length> = (0..self.columns)
            .map(|column| spacing_for_column(column, self.columns, spacing))
            .collect();
        let grid: Vec<Length> = self
            .table
            .grid
            .iter()
            .zip(parts.iter().chain(std::iter::repeat(&Length::ZERO)))
            .map(|(width, part)| {
                if *part > Length::ZERO {
                    (*width - *part).max(Length::ZERO)
                } else {
                    *width
                }
            })
            .collect();
        let inner = table - parts.iter().copied().sum::<Length>();
        self.shared_fixed_columns(&grid, inner)
            .into_iter()
            .zip(parts)
            .map(|(column, part)| column + part)
            .collect()
    }

    /// The columns of a fixed table that share out the width `table` with the grid `grid`, as
    /// the cells and the skipped parts of the rows need them (`fixed_columns_from_cells`). When a
    /// part of a row asks for a percent of the table, they become whole twips as
    /// `percent_columns_of_rows` says. Else the grid stays when they are the grid and it is as
    /// wide as the table, and the columns scale to the table's width otherwise, narrowing down to
    /// their column floors (`fixed_column_floors`), with the twips that the rounding leaves
    /// given one to each column from the first on (`FixedRounding::Spread`). The parts in
    /// percents resolve against `table`.
    fn shared_fixed_columns(&self, grid: &[Length], table: Length) -> Vec<Length> {
        let floors = self.fixed_column_floors();
        if self.rows_ask_percents() {
            return self.percent_columns_of_rows(grid, table, &floors);
        }
        let base = self.fixed_columns_from_cells(grid, table, &floors);
        let grid_twips: Vec<i64> = grid.iter().map(|w| round_twip(*w)).collect();
        let base_twips: Vec<i64> = base.iter().map(|w| round_twip(*w)).collect();
        if base_twips == grid_twips && self.grid_fits(grid, table) {
            return grid.to_vec();
        }
        scale_fixed_columns(base, &floors, table, FixedRounding::Spread)
    }

    /// The columns of a fixed table of width `table` whose rows have a part that asks for a
    /// percent of the table, in whole twips: the columns that the parts need
    /// (`fixed_columns_from_cells`, where at a column that a part in percents ends at only the
    /// parts in percents count). Columns together wider than the table keep their widths from
    /// the first while what is left holds the floors `floors` of the columns after them, and the
    /// last takes the rest (`cut_from_first`). Columns together narrower than the table widen
    /// the columns that no part in percents ends at, in proportion to their widths
    /// (`widen_other_columns`); when a part in percents ends at every column, each column takes
    /// its share of their sum in whole fiftieths of a percent as its share of the table
    /// (`whole_fiftieths_twips`). Each column is then rounded to the nearest twip, a half up,
    /// and the twips left go one to each column from the first on (`whole_twips`). The saved
    /// grid `grid` gives only the columns that no part ends at.
    fn percent_columns_of_rows(
        &self,
        grid: &[Length],
        table: Length,
        floors: &[i64],
    ) -> Vec<Length> {
        let columns = self.fixed_columns_from_cells(grid, table, floors);
        let total: Length = columns.iter().copied().sum();
        let target = round_twip(table).max(0);
        let twips = match total.cmp(&table) {
            Ordering::Greater => whole_twips(&cut_from_first(&columns, floors, table), target),
            Ordering::Less => {
                let ends: Vec<bool> = self
                    .parts_by_end(grid, table)
                    .iter()
                    .map(|parts| parts.iter().any(|part| part.percent))
                    .collect();
                widen_other_columns(&columns, &ends, table).map_or_else(
                    || whole_fiftieths_twips(&columns, target),
                    |widened| whole_twips(&widened, target),
                )
            }
            Ordering::Equal => whole_twips(&columns, target),
        };
        twips_to_lengths(twips)
    }

    /// Whether a part of a row of the table asks for a percent of the table's width (`w:tcW`,
    /// `w:wBefore` or `w:wAfter` of type `pct`).
    fn rows_ask_percents(&self) -> bool {
        self.table.rows.iter().any(|row| {
            [row.width_before, row.width_after]
                .into_iter()
                .chain(row.cells.iter().map(|cell| cell.width))
                .any(|width| matches!(width, Some(PreferredWidth::Percent(_))))
        })
    }

    /// The columns of a fixed table of width `table` from its saved grid: the grid when it is as
    /// wide as the table, else the percent cells resolved against it, else the widths that the
    /// first cells of one column ask for, when every column has one, or the grid, scaled to the
    /// table's width. While they narrow, the columns keep their cells' margins
    /// (`fixed_column_pads`), and the twips that the rounding leaves go to the first column
    /// (`FixedRounding::FirstColumn`). A spanning cell changes nothing.
    fn fixed_columns_of_grid(&self, table: Length) -> Vec<Length> {
        if self.grid_fits(&self.table.grid, table) {
            return self.table.grid.clone();
        }
        if let Some(scaled) = self.scaled_percent_columns(self.columns, table) {
            return scaled;
        }
        let grid_sum: Length = self.table.grid.iter().copied().sum();
        let asked: Vec<Length> = (0..self.columns)
            .map(|col| self.asked_width(col, table))
            .collect();
        let every_column_asks = asked.iter().all(|w| *w > Length::ZERO);
        let mut base: Vec<Length> = (0..self.columns)
            .map(|col| {
                let grid_w = self.table.grid.get(col).copied().unwrap_or(Length::ZERO);
                let own = asked.get(col).copied().filter(|w| *w > Length::ZERO);
                if grid_sum > Length::ZERO && !every_column_asks {
                    grid_w
                } else {
                    own.unwrap_or(grid_w)
                }
            })
            .collect();
        fill_missing_columns(&mut base, table);
        scale_fixed_columns(
            base,
            &self.fixed_column_pads(),
            table,
            FixedRounding::FirstColumn,
        )
    }

    /// The parts of `row` of a fixed table of width `table` with the grid `grid`, in order: the
    /// skipped columns before its cells (`w:gridBefore`), its cells and the skipped columns after
    /// them (`w:gridAfter`), leaving out parts of no column. A cell that continues a merged cell over
    /// rows (`w:vMerge` without `restart`) asks for nothing and gives no part: only the other
    /// parts set its columns.
    fn fixed_row_parts(row: &Row, grid: &[Length], table: Length) -> Vec<RowPart> {
        let parts = std::iter::once((row.grid_before, row.width_before, false, true))
            .chain(row.cells.iter().map(|cell| {
                (
                    cell.span.get(),
                    cell.width,
                    cell.span == NonZeroUsize::MIN,
                    cell.merge != Some(Merge::Continue),
                )
            }))
            .chain(std::iter::once((
                row.grid_after,
                row.width_after,
                false,
                true,
            )));
        let mut first = 0;
        parts
            .filter(|(count, ..)| *count > 0)
            .filter_map(|(count, width, single, asks)| {
                let start = first;
                first += count;
                asks.then(|| Self::fixed_row_part(start..first, width, single, (grid, table)))
            })
            .collect()
    }

    /// The part of a row of a fixed table of width `table` with the grid `grid` over the grid
    /// columns `columns`: what `width` asks for, or the sum of its grid columns when it asks for
    /// no length.
    fn fixed_row_part(
        columns: std::ops::Range<usize>,
        width: Option<PreferredWidth>,
        single: bool,
        (grid, table): (&[Length], Length),
    ) -> RowPart {
        let grid_part: Length = grid
            .get(columns.start.min(grid.len())..columns.end.min(grid.len()))
            .map_or(Length::ZERO, |widths| widths.iter().copied().sum());
        let asks = width
            .and_then(|width| width.of(table))
            .filter(|length| *length > Length::ZERO)
            .unwrap_or(grid_part);
        RowPart {
            first: columns.start,
            end: columns.end,
            asks,
            single,
            percent: matches!(width, Some(PreferredWidth::Percent(_))),
        }
    }

    /// The parts of the rows of a fixed table of width `table` with the grid `grid`
    /// (`fixed_row_parts`), for each grid column the parts that end at it.
    fn parts_by_end(&self, grid: &[Length], table: Length) -> Vec<Vec<RowPart>> {
        let mut ending: Vec<Vec<RowPart>> = vec![Vec::new(); self.columns];
        for part in self
            .table
            .rows
            .iter()
            .flat_map(|row| Self::fixed_row_parts(row, grid, table))
        {
            if let Some(parts_here) = part
                .end
                .checked_sub(1)
                .and_then(|last| ending.get_mut(last))
            {
                parts_here.push(part);
            }
        }
        ending
    }

    /// The columns of a fixed table of width `table` with the grid `grid` before they scale.
    /// Each column, from the first to the last, takes what the parts of rows ending at it need
    /// (`column_need`). A column that no part ends at keeps its grid width, and one beyond the
    /// grid takes an equal share of what the others leave. Then each column that a cell of its
    /// own covers rises to its floor of `floors` (whole twips, `fixed_column_floors`).
    fn fixed_columns_from_cells(
        &self,
        grid: &[Length],
        table: Length,
        floors: &[i64],
    ) -> Vec<Length> {
        let ending = self.parts_by_end(grid, table);
        let mut columns: Vec<Length> = Vec::with_capacity(self.columns);
        for (end, parts) in ending.iter().enumerate() {
            let need = column_need(&columns, end, parts);
            columns.push(need.unwrap_or_else(|| grid.get(end).copied().unwrap_or(Length::ZERO)));
        }
        fill_missing_columns(&mut columns, table);
        for ((column, floor), parts) in columns.iter_mut().zip(floors).zip(&ending) {
            if parts.iter().any(|part| part.single)
                && let Some(floor) = Length::from_twips(*floor)
            {
                *column = (*column).max(floor);
            }
        }
        columns
    }

    /// The floor of each column of a fixed table in whole twips: the width that it keeps while
    /// the columns narrow to `w:tblW` (`scale_fixed_twips`). The larger of its cell's left and
    /// right margins together and half its cell's left and right lines together, and
    /// `FIXED_COLUMN_FLOOR_EXTRA`, from the first cell that spans only the column; a column
    /// without one takes the table's margins.
    fn fixed_column_floors(&self) -> Vec<i64> {
        self.floors_of_columns(FIXED_COLUMN_FLOOR_EXTRA, |margins, lines| {
            let half_lines =
                width(lines.left).div_toward_zero(2) + width(lines.right).div_toward_zero(2);
            (margins.left + margins.right).max(half_lines) + FIXED_COLUMN_FLOOR_EXTRA
        })
    }

    /// The left and right margins together, in whole twips, of each column of a fixed table:
    /// the width that it keeps while the columns narrow to `w:tblW` in `fixed_columns_of_grid`,
    /// from the first cell that spans only the column; a column without one takes the table's
    /// margins.
    fn fixed_column_pads(&self) -> Vec<i64> {
        self.floors_of_columns(Length::ZERO, |margins, _| margins.left + margins.right)
    }

    /// For each column of a fixed table, in whole twips and at least 0: `of_cell` of the own
    /// margins and lines of the first cell that spans only the column, or the table's left and
    /// right margins and `extra` for a column without one.
    fn floors_of_columns(
        &self,
        extra: Length,
        of_cell: impl Fn(Sides<Length>, Sides<Option<Border>>) -> Length,
    ) -> Vec<i64> {
        let unset_side = (!self.style.resolved)
            .then(|| self.table_rules.unset_side_margin())
            .flatten();
        let side = |margin: Option<Length>| margin.or(unset_side).unwrap_or(Length::ZERO);
        let default_floor =
            round_twip(side(self.props.margins.left) + side(self.props.margins.right) + extra)
                .max(0);
        let mut floors = vec![None; self.columns];
        for (row_idx, row) in self.spans.iter().enumerate() {
            for &span in row {
                if span.end - span.first == 1
                    && let Some(slot) = floors.get_mut(span.first)
                    && slot.is_none()
                {
                    let margins = self.own_margins(row_idx, span);
                    let lines = self.own_borders(row_idx, span, PageEdges::default());
                    *slot = Some(round_twip(of_cell(margins, lines)).max(0));
                }
            }
        }
        floors
            .into_iter()
            .map(|floor| floor.unwrap_or(default_floor))
            .collect()
    }

    /// Fixed-layout fallback when `w:tblW` is absent or `auto`: takes `w:tblGrid` (or the first
    /// row's cell widths without a grid) and fills any zero-width columns from `room`.
    fn solve_fixed_unbounded(&mut self, room: Length, rules: ModeRules) -> Vec<Length> {
        let mut widths: Vec<Length> = if self.table.grid.is_empty() {
            self.table.rows.first().map_or_else(Vec::new, |row| {
                row.cells
                    .iter()
                    .map(|cell| {
                        cell.width
                            .and_then(PreferredWidth::length)
                            .unwrap_or(Length::ZERO)
                    })
                    .collect()
            })
        } else {
            self.table.grid.clone()
        };
        self.columns = widths.len();
        if widths.iter().all(|w| *w > Length::ZERO) {
            return widths;
        }
        let table = self.preferred_table_width(room, rules).unwrap_or(room);
        for (column, width) in widths.iter_mut().enumerate() {
            if *width <= Length::ZERO {
                *width = self.asked_width(column, table);
            }
        }
        fill_missing_columns(&mut widths, table);
        widths
    }

    /// Autofit column solver (`w:tblLayout` absent or `autofit`), ignoring saved `w:tblGrid` widths.
    fn solve_autofit(
        &self,
        ncols: usize,
        column: &Column,
        rules: ModeRules,
        cells: &[Vec<CellContent>],
    ) -> Vec<Length> {
        let room = self.room_from_start(column, rules).unwrap_or(column.width);
        let preferred = self
            .has_explicit_table_width()
            .then(|| self.preferred_table_width(column.width, rules))
            .flatten()
            .filter(|w| *w > Length::ZERO);

        let spacing = self.table_rules.cell_width_spacing(self.column_spacing());
        let (mut specs, preferred, spread) =
            self.collect_autofit_columns(ncols, preferred, room, cells);
        let parts: Vec<Length> = (0..ncols)
            .map(|col| spacing_for_column(col, ncols, spacing))
            .collect();
        let total_spacing: Length = parts.iter().copied().sum();
        let nested = column.cell.is_some();
        if total_spacing > Length::ZERO
            && room > total_spacing
            && preferred.is_none_or(|p| p > total_spacing)
        {
            for (spec, &sp) in specs.iter_mut().zip(&parts) {
                spec.without_spacing(sp);
            }
            let spread: Vec<SpreadCell> = spread
                .into_iter()
                .map(|cell| cell.without_spacing(&parts))
                .collect();
            let inner_preferred = preferred.map(|p| p - total_spacing);
            let inner_room = room - total_spacing;
            let fitted = fit_autofit_columns(
                &mut specs,
                inner_preferred,
                inner_room,
                nested,
                &self.table_rules,
            );
            let shrinks = inner_preferred.is_none_or(|p| p <= inner_room) || nested;
            return widen_to_shares(
                fitted,
                &specs,
                &spread,
                (inner_room, shrinks),
                &self.table_rules,
            )
            .into_iter()
            .zip(parts)
            .map(|(w, sp)| w + sp)
            .collect();
        }
        let fitted = fit_autofit_columns(&mut specs, preferred, room, nested, &self.table_rules);
        let shrinks = preferred.is_none_or(|p| p <= room) || nested;
        widen_to_shares(fitted, &specs, &spread, (room, shrinks), &self.table_rules)
    }

    /// Runs passes 1 through 4 to produce resolved per-column `ColumnSpec`s for an autofit table,
    /// with the preferred width that the table fits them to: `preferred`, or for a table without
    /// one whose cells ask for a percent, the width that its implied width gives as the target
    /// says (`TableRules::implied_table_width`). A spanning cell's least width counts as the
    /// target says (`TableRules::span_least`); the third part holds the floors of the cells over
    /// percent columns whose least widths the target counts only after the fit
    /// (`widen_to_shares`).
    fn collect_autofit_columns(
        &self,
        ncols: usize,
        preferred: Option<Length>,
        room: Length,
        cells: &[Vec<CellContent>],
    ) -> (Vec<ColumnSpec>, Option<Length>, Vec<SpreadCell>) {
        let mut scanned = scan_rows(self, ncols, cells);
        let preferred = preferred.or_else(|| {
            let implied =
                implied_auto_pct_target(&scanned, all_percent(&scanned), room, &self.table_rules);
            self.table_rules.implied_table_width(implied)
        });
        let all_pct_resolved =
            resolve_percent_widths(&mut scanned, preferred, room, &self.table_rules);
        let (pre_pct, in_turn) =
            propagate_span_widths(&mut scanned, preferred, all_pct_resolved, &self.table_rules);
        let spread = propagate_span_bounds(
            &mut scanned.specs,
            &scanned.multi_spans,
            &scanned.row_order,
            &in_turn,
            pre_pct,
            span_min_cap(preferred, room),
            &self.table_rules,
        );
        (scanned.specs, preferred, spread)
    }

    /// The room of the columns of a table that fits them to their content, from the table's
    /// start to the trailing edge of `column`: from mode 15 (`rules`) less half the outer
    /// leading and trailing borders, the trailing half rounded up to whole twips and in a
    /// left-to-right table the leading half as its target takes it; before mode 15, from the
    /// table's indent + shift to the column's trailing edge plus the trailing cell margin.
    fn room_from_start(&self, column: &Column, rules: ModeRules) -> Option<Length> {
        let slots = self.build_slots(0, PageEdges::default());
        let (first, end) = (slots.first()?, slots.last()?);
        let indent = match self.props.alignment {
            Some(TableAlignment::End) => Length::ZERO,
            _ if column.cell.is_some() => {
                self.props.indent.unwrap_or(Length::ZERO).max(Length::ZERO)
            }
            _ => self.props.indent.unwrap_or(Length::ZERO),
        };
        if self.right_to_left() {
            if rules.aligns_table_edge() {
                let half_leading = ceil_twip(width(first.borders.right).div_toward_zero(2));
                let half_trailing = ceil_twip(width(end.borders.left).div_toward_zero(2));
                return Some(column.width - half_leading - half_trailing - indent);
            }
            return Some(column.width + end.margins.left - indent - self.edge_shift(rules));
        }
        let (left, right) = outer_room_edges(first, end, rules);
        let shift = self.indent_shift(rules, column.cell.is_some());
        if !rules.aligns_table_edge() {
            if self.props.alignment == Some(TableAlignment::Center) {
                return Some(column.width + left + right - indent);
            }
            return Some(column.width + right - indent - shift);
        }
        Some(column.width + right - indent - self.table_rules.left_line_room(shift, -left))
    }

    /// Whether the table sets an explicit positive preferred width (`w:tblW`).
    fn has_explicit_table_width(&self) -> bool {
        match self.props.width {
            Some(PreferredWidth::Length(length)) => length > Length::ZERO,
            Some(PreferredWidth::Percent(pct)) => pct > 0,
            None => false,
        }
    }

    /// The table's preferred width resolved against its room: for `w:type="pct"`, from mode 15
    /// the room minus half the outer left and right borders, and before mode 15 the room plus
    /// the first cell's left margin and the last cell's right margin.
    fn preferred_table_width(&self, room: Length, rules: ModeRules) -> Option<Length> {
        let base = match self.props.width? {
            PreferredWidth::Length(length) => return Some(length),
            PreferredWidth::Percent(_) => self.percent_room(room, rules),
        };
        self.props.width?.of(base)
    }

    /// The 100% width against which a percentage `w:tblW` resolves for `rules`.
    fn percent_room(&self, room: Length, rules: ModeRules) -> Length {
        let slots = self.build_slots(0, PageEdges::default());
        let (Some(first), Some(last)) = (slots.first(), slots.last()) else {
            return room;
        };
        let (left, right) = outer_room_edges(first, last, rules);
        (room + left + right).max(Length::ZERO)
    }

    /// When every column asks for a positive percentage width (`w:tcW w:type="pct"`), resolves
    /// them against `table` in whole twips: sums below 5,000 (100%) scale proportionally to fill
    /// `table`, and sums above 5,000 clamp left to right at 5,000.
    fn scaled_percent_columns(&self, count: usize, table: Length) -> Option<Vec<Length>> {
        let pcts: Vec<i64> = (0..count)
            .map(|column| match self.asked_preferred(column) {
                Some(PreferredWidth::Percent(p)) if p > 0 => Some(p),
                _ => None,
            })
            .collect::<Option<_>>()?;
        let sum: i64 = pcts.iter().copied().sum();
        let table_twips = round_twip(table);
        let denom = sum.clamp(1, FULL_PERCENT);
        let mut remaining = FULL_PERCENT;
        pcts.into_iter()
            .map(|pct| {
                let kept = if sum <= FULL_PERCENT {
                    pct
                } else {
                    let take = pct.min(remaining);
                    remaining -= take;
                    take
                };
                let twips = div_round(table_twips.checked_mul(kept)?, denom);
                Length::from_twips(twips)
            })
            .collect()
    }

    /// The preferred widths that the cells which start at the grid column `column` and span
    /// only it ask for, one for each row that has one, in the order of the rows.
    fn single_cell_widths(&self, column: usize) -> impl Iterator<Item = PreferredWidth> + '_ {
        self.table.rows.iter().filter_map(move |row| {
            let mut start = row.grid_before;
            row.cells.iter().find_map(|cell| {
                let here = start;
                start += cell.span.get();
                cell.width
                    .filter(|_| here == column && cell.span == NonZeroUsize::MIN)
            })
        })
    }

    /// The length that a cell of one column gives the grid column `column`, from the first row
    /// with one, or none.
    fn cell_length(&self, column: usize) -> Option<Length> {
        self.single_cell_widths(column)
            .filter_map(PreferredWidth::length)
            .find(|width| *width > Length::ZERO)
    }

    /// The preferred width that a cell asks for which starts at a grid column and spans only it.
    fn asked_preferred(&self, column: usize) -> Option<PreferredWidth> {
        self.single_cell_widths(column).next()
    }

    /// The width that a cell asks for which starts at a grid column and spans only it, with a
    /// percent of the table's width, or 0.
    fn asked_width(&self, column: usize, table: Length) -> Length {
        self.asked_preferred(column)
            .and_then(|width| width.of(table))
            .unwrap_or(Length::ZERO)
    }
}

fn fill_missing_columns(widths: &mut [Length], table: Length) {
    let missing = widths.iter().filter(|w| **w <= Length::ZERO).count();
    let known: Length = widths.iter().copied().filter(|w| *w > Length::ZERO).sum();
    if let Ok(missing @ 1..) = i64::try_from(missing) {
        let share = (table - known).max(Length::ZERO).div_toward_zero(missing);
        for w in widths.iter_mut().filter(|w| **w <= Length::ZERO) {
            *w = share;
        }
    }
}

/// One part of a row of a fixed table (`TableGrid::fixed_row_parts`): the skipped columns before
/// its cells (`w:gridBefore`), a cell, or the skipped columns after its cells (`w:gridAfter`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RowPart {
    /// Its first grid column.
    first: usize,
    /// The grid column after its last.
    end: usize,
    /// What it asks for (`w:wBefore`, `w:tcW` or `w:wAfter`): a length, or a percent of the
    /// table's width; the sum of its grid columns when it asks for no length.
    asks: Length,
    /// Whether it is a cell of one column.
    single: bool,
    /// Whether it asks for a percent of the table's width (`w:type="pct"`).
    percent: bool,
}

/// What the grid column `end` of a fixed table needs, after the columns before it `columns`:
/// the largest of what each part of `parts` (the parts of rows that end at it) asks for less
/// the columns before it in the part, and at least 0. Where a part that asks for a percent ends
/// at the column, only such parts count. `None` when no part ends at it.
fn column_need(columns: &[Length], end: usize, parts: &[RowPart]) -> Option<Length> {
    let percents = parts.iter().any(|part| part.percent);
    parts
        .iter()
        .filter(|part| part.percent || !percents)
        .map(|part| {
            let before: Length = columns
                .get(part.first..end)
                .unwrap_or(&[])
                .iter()
                .copied()
                .sum();
            part.asks - before
        })
        .max()
        .map(|need| need.max(Length::ZERO))
}

/// `columns` of a fixed table, together wider than its width `table`, kept from the first while
/// what is left holds the floors `floors` (whole twips) of the columns after them; the last
/// column takes the rest of the table.
fn cut_from_first(columns: &[Length], floors: &[i64], table: Length) -> Vec<Length> {
    let Some((_, kept)) = columns.split_last() else {
        return Vec::new();
    };
    let mut used = Length::ZERO;
    let mut out = Vec::with_capacity(columns.len());
    for (place, column) in kept.iter().enumerate() {
        let after: i64 = floors.get(place + 1..).map_or(0, |rest| rest.iter().sum());
        let room = table - used - Length::from_twips(after).unwrap_or(Length::ZERO);
        let width = (*column).min(room).max(Length::ZERO);
        out.push(width);
        used += width;
    }
    out.push(table - used);
    out
}

/// `columns` of a fixed table, together narrower than its width `table`, with the columns that
/// `ends` does not mark widened in proportion to their widths so that all fill the table. `None`
/// when those columns have no width.
fn widen_other_columns(columns: &[Length], ends: &[bool], table: Length) -> Option<Vec<Length>> {
    let marked: Length = columns
        .iter()
        .zip(ends)
        .filter(|(_, end)| **end)
        .map(|(width, _)| *width)
        .sum();
    let total: Length = columns.iter().copied().sum();
    let others = i128::from((total - marked).units());
    let room = i128::from((table - marked).units());
    (others > 0).then(|| {
        columns
            .iter()
            .enumerate()
            .map(|(column, width)| {
                if ends.get(column).copied().unwrap_or(false) {
                    *width
                } else {
                    let units = div_round_i128(i128::from(width.units()) * room, others);
                    Length::from_units(f_office_units::saturated(units))
                }
            })
            .collect()
    })
}

/// `columns` each rounded to the nearest twip, a half up, with the twips left given one to each
/// column from the first on (`spread_residual`) so that they fill `target` twips.
fn whole_twips(columns: &[Length], target: i64) -> Vec<i64> {
    let mut twips: Vec<i64> = columns.iter().map(|width| round_twip(*width)).collect();
    spread_residual(&mut twips, target);
    twips
}

/// `columns`, together narrower than their table of `target` twips, each as its share of their
/// sum in fiftieths of a percent, rounded to a whole fiftieth, a half up, and that share of the
/// table rounded to the nearest twip, a half up; the twips left go one to each column from the
/// first on (`spread_residual`).
fn whole_fiftieths_twips(columns: &[Length], target: i64) -> Vec<i64> {
    let total: i128 = columns.iter().map(|width| i128::from(width.units())).sum();
    if total <= 0 {
        return whole_twips(columns, target);
    }
    let full = i128::from(FULL_PERCENT);
    let mut twips: Vec<i64> = columns
        .iter()
        .map(|width| {
            let fiftieths = div_round_i128(i128::from(width.units()) * full, total);
            f_office_units::saturated(div_round_i128(fiftieths * i128::from(target), full))
        })
        .collect();
    spread_residual(&mut twips, target);
    twips
}

/// How the widths of a fixed table's columns round while they scale to the table's width, and
/// where the twips go that the rounding leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FixedRounding {
    /// Each width or share rounded to the nearest twip, a half up, and the twips left to the
    /// first column (`fixed_columns_of_grid`).
    FirstColumn,
    /// Each width or share rounded to the nearest twip, a half away from zero, and the twips
    /// left one to each column from the first on (`fixed_columns_of_rows`, `spread_residual`).
    Spread,
}

impl FixedRounding {
    /// `numerator / denominator` (`denominator` above 0) rounded to a whole twip.
    fn divide(self, numerator: i128, denominator: i128) -> i64 {
        f_office_units::saturated(match self {
            Self::FirstColumn => div_round_i128(numerator, denominator),
            Self::Spread => div_round_half_away(numerator, denominator),
        })
    }

    /// Brings the sum of `widths` to `target`.
    fn give_back(self, widths: &mut [i64], target: i64) {
        match self {
            Self::FirstColumn => {
                let assigned: i64 = widths.iter().sum();
                if let Some(first) = widths.first_mut() {
                    *first = (*first + target - assigned).max(0);
                }
            }
            Self::Spread => spread_residual(widths, target),
        }
    }
}

/// The columns `columns` of a fixed table scaled to the table's width `table` when they are not
/// as wide as it (`scale_fixed_twips` with `floors` and `rounding`), else as they are.
fn scale_fixed_columns(
    columns: Vec<Length>,
    floors: &[i64],
    table: Length,
    rounding: FixedRounding,
) -> Vec<Length> {
    let total: Length = columns.iter().copied().sum();
    if total > Length::ZERO && total != table {
        let weights: Vec<i64> = columns.iter().map(|w| round_twip(*w).max(0)).collect();
        twips_to_lengths(scale_fixed_twips(
            &weights,
            floors,
            round_twip(table).max(0),
            rounding,
        ))
    } else {
        columns
    }
}

/// Scales fixed-table column widths `weights` (in whole twips) to `target`. Widening, each
/// width in proportion to its width; narrowing (`target < sum`), each width less its share of
/// the reduction in proportion to its width above its floor (`weight - floor`), so that each
/// column keeps its floor. Each width or share is rounded, and the twips that the rounding
/// leaves are given back, as `rounding` says.
fn scale_fixed_twips(
    weights: &[i64],
    floors: &[i64],
    target: i64,
    rounding: FixedRounding,
) -> Vec<i64> {
    let sum: i64 = weights.iter().sum();
    if weights.is_empty() || sum <= 0 || sum == target {
        return weights.to_vec();
    }
    let delta = target - sum;
    let content: Vec<i64> = if delta < 0 {
        weights
            .iter()
            .zip(floors)
            .map(|(&w, &floor)| (w - floor).max(0))
            .collect()
    } else {
        Vec::new()
    };
    let content_sum: i64 = content.iter().sum();
    let mut out: Vec<i64> = if delta < 0 && content_sum > 0 {
        weights
            .iter()
            .zip(&content)
            .map(|(&w, &c)| {
                w + rounding.divide(i128::from(c) * i128::from(delta), i128::from(content_sum))
            })
            .collect()
    } else {
        weights
            .iter()
            .map(|&w| rounding.divide(i128::from(w) * i128::from(target), i128::from(sum)))
            .collect()
    };
    rounding.give_back(&mut out, target);
    out
}

/// `numerator / denominator` (`denominator` above 0) rounded to the nearest whole, a half away
/// from zero.
fn div_round_half_away(numerator: i128, denominator: i128) -> i128 {
    if numerator < 0 {
        -f_office_units::div_round_i128(-numerator, denominator)
    } else {
        f_office_units::div_round_i128(numerator, denominator)
    }
}

/// Brings the sum of `widths` to `target`: one twip more (or less) to each column from the first
/// on, and again from the first while twips are left; a column of no width gives none.
fn spread_residual(widths: &mut [i64], target: i64) {
    let mut residual = target - widths.iter().sum::<i64>();
    let step = residual.signum();
    while residual != 0 {
        let before = residual;
        for width in widths.iter_mut() {
            if residual == 0 {
                break;
            }
            if step > 0 || *width > 0 {
                *width += step;
                residual -= step;
            }
        }
        if residual == before {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Profile;
    use crate::quirks::{
        ColumnStretchShares, ImpliedPercentWhole, ImpliedWidthSpacing, NarrowedPercentTwips,
        PercentRest, PercentSpanLeast, SpanBoundsOrder, SpanLeastWidth, SpanShareRounding,
        SpanWidest, SpanWidestAllowance,
    };

    fn tw(n: i64) -> Length {
        Length::from_twips(n).unwrap()
    }

    /// The table rules of the base profile with the columns beside percent columns as `rest`.
    fn rules(rest: PercentRest) -> TableRules {
        TableRules::of(&Profile::base().with_variant(rest).quirks())
    }

    /// A scanned table whose columns ask for `columns`' percents (in fiftieths), each with its
    /// largest width in twips.
    fn percent_columns(columns: &[(i64, i64)]) -> ScannedTable {
        ScannedTable {
            specs: columns
                .iter()
                .map(|&(_, largest)| ColumnSpec {
                    max: tw(largest),
                    min: tw(largest / 2),
                    ..ColumnSpec::default()
                })
                .collect(),
            raw_dxa: vec![None; columns.len()],
            phantom_dxa: vec![None; columns.len()],
            raw_pct: columns.iter().map(|&(percent, _)| Some(percent)).collect(),
            multi_spans: Vec::new(),
            row_order: Vec::new(),
            spacing: None,
        }
    }

    /// `propagate_span_bounds` of `spans`, recorded in the rows in their order in the list, with
    /// no cell's twips left to share.
    fn bounds_in_list_order(
        specs: &mut [ColumnSpec],
        spans: &[SpanConstraint],
        pre_pct: Option<Vec<Length>>,
        span_min_cap: Length,
        rules: &TableRules,
    ) {
        let rows: Vec<usize> = (0..spans.len()).collect();
        propagate_span_bounds(specs, spans, &rows, &[], pre_pct, span_min_cap, rules);
    }

    #[test]
    fn takes_percents_that_sum_to_less_than_100_percent_of_the_whole_that_the_target_names() {
        let of = |whole: ImpliedPercentWhole| {
            TableRules::of(&Profile::base().with_variant(whole).quirks())
        };
        let room = tw(9_360);
        // Columns of 40% and 20%, the first 2,444 twips at its widest: of their sum (60%) the
        // table is 3,666 twips wide, of 100% 6,110 twips.
        let short = percent_columns(&[(2_000, 2_444), (1_000, 600)]);
        assert_eq!(
            implied_auto_pct_target(&short, true, room, &of(ImpliedPercentWhole::SumOfPercents)),
            Some(tw(3_666))
        );
        assert_eq!(
            implied_auto_pct_target(&short, true, room, &of(ImpliedPercentWhole::HundredPercent)),
            Some(tw(6_110))
        );
        // Percents that sum to 100% take 100% under both.
        let full = percent_columns(&[(2_500, 2_444), (2_500, 600)]);
        for whole in [
            ImpliedPercentWhole::SumOfPercents,
            ImpliedPercentWhole::HundredPercent,
        ] {
            assert_eq!(
                implied_auto_pct_target(&full, true, room, &of(whole)),
                Some(tw(4_888))
            );
        }
    }

    #[test]
    fn counts_the_spacing_parts_of_an_implied_width_where_the_target_names() {
        let of = |spacing: ImpliedWidthSpacing| {
            TableRules::of(
                &Profile::base()
                    .with_variant(ImpliedPercentWhole::HundredPercent)
                    .with_variant(spacing)
                    .quirks(),
            )
        };
        let room = tw(9_360);
        // Two columns of 30% with a cell spacing of 50 twips, so a spacing part of 150 twips
        // each, the first 1,885 twips at its widest with its part: 1,885 over 30% in the
        // columns, 1,735 over 30% and 300 added outside the percents.
        let mut two = percent_columns(&[(1_500, 1_885), (1_500, 600)]);
        two.spacing = Some(tw(50));
        // Three columns of 20%, the middle one, whose spacing part is 100 twips, the widest.
        let mut three = percent_columns(&[(1_000, 400), (1_000, 1_100), (1_000, 400)]);
        three.spacing = Some(tw(50));
        for (table, in_columns, outside) in [(&two, 6_284, 6_084), (&three, 5_500, 5_400)] {
            assert_eq!(
                implied_auto_pct_target(table, true, room, &of(ImpliedWidthSpacing::InColumns)),
                Some(tw(in_columns))
            );
            assert_eq!(
                implied_auto_pct_target(
                    table,
                    true,
                    room,
                    &of(ImpliedWidthSpacing::OutsidePercents)
                ),
                Some(tw(outside))
            );
        }
    }

    #[test]
    fn short_columns_take_whole_fiftieths_of_the_table() {
        // 20 columns of 144 twips, 20 of 148 and one of 2,160 in a table of 10,000 twips: their
        // shares of their sum are 90, 92.5 and 1,350 fiftieths, so the second 20 take 93
        // fiftieths (186 twips) and the 20 twips over come off the first 20 columns.
        let columns: Vec<Length> = std::iter::repeat_n(tw(144), 20)
            .chain(std::iter::repeat_n(tw(148), 20))
            .chain([tw(2160)])
            .collect();
        let expected: Vec<i64> = std::iter::repeat_n(179, 20)
            .chain(std::iter::repeat_n(186, 20))
            .chain([2700])
            .collect();
        assert_eq!(whole_fiftieths_twips(&columns, 10_000), expected);
    }

    #[test]
    fn columns_too_wide_keep_their_widths_from_the_first_down_to_the_floors_after_them() {
        let columns = [tw(6000), tw(3990), tw(3000)];
        assert_eq!(
            cut_from_first(&columns, &[20, 20, 20], tw(10_000)),
            vec![tw(6000), tw(3980), tw(20)]
        );
    }

    #[test]
    fn columns_that_no_part_in_percents_ends_at_widen_to_fill_the_table() {
        let columns = [tw(2700), tw(2000)];
        assert_eq!(
            widen_other_columns(&columns, &[true, false], tw(9000)),
            Some(vec![tw(2700), tw(6300)])
        );
        assert_eq!(widen_other_columns(&columns, &[true, true], tw(9000)), None);
    }

    #[test]
    fn distributes_whole_twips_with_hamilton_rounding() {
        assert_eq!(distribute_twips(100, &[1, 1, 1]), vec![34, 33, 33]);
        assert_eq!(distribute_twips(100, &[1, 2, 1]), vec![25, 50, 25]);
        assert_eq!(distribute_twips(10, &[1, 2, 3]), vec![2, 3, 5]);
    }

    #[test]
    fn scales_fixed_table_twips_with_first_column_residual() {
        let pads = [216; 4];
        // +1 twip when no column reaches 0.5 goes to column 0 even when column 0 is narrowest.
        assert_eq!(
            scale_fixed_twips(
                &[601, 3000, 2004, 1404],
                &pads,
                7010,
                FixedRounding::FirstColumn
            ),
            vec![602, 3000, 2004, 1404]
        );
        // +2 twips rounds columns 1 and 2 up, leaving 0 residual for column 0.
        assert_eq!(
            scale_fixed_twips(
                &[601, 3000, 2004, 1404],
                &pads,
                7011,
                FixedRounding::FirstColumn
            ),
            vec![601, 3001, 2005, 1404]
        );
        // +3 twips across four near-equal columns rounds all 4 up, so -1 residual hits column 0.
        assert_eq!(
            scale_fixed_twips(
                &[1501, 1500, 1500, 1500],
                &pads,
                6004,
                FixedRounding::FirstColumn
            ),
            vec![1501, 1501, 1501, 1501]
        );
        // Shrinking distributes proportionally to content width (weight - pad) with residual on col 0.
        assert_eq!(
            scale_fixed_twips(
                &[602, 3000, 2004, 1404],
                &pads,
                7000,
                FixedRounding::FirstColumn
            ),
            vec![602, 2995, 2001, 1402]
        );
        // Large widening (+100 twips) scales total widths without subtracting padding.
        assert_eq!(
            scale_fixed_twips(
                &[601, 3000, 2004, 1404],
                &pads,
                7109,
                FixedRounding::FirstColumn
            ),
            vec![609, 3043, 2033, 1424]
        );
    }

    #[test]
    fn spreads_the_residual_of_a_fixed_table_one_twip_a_column() {
        // Ten pairs of 150 and 153 twips and a column of 6,000 narrow by 30 to 9,000: the shares
        // round to 0 and -22, and the 8 twips left come off the first eight columns.
        let weights: Vec<i64> = [150, 153].repeat(10).into_iter().chain([6000]).collect();
        let mut expected: Vec<i64> = [149, 152].repeat(4);
        expected.extend([150, 153].repeat(6));
        expected.push(5978);
        assert_eq!(
            scale_fixed_twips(&weights, &[40; 21], 9000, FixedRounding::Spread),
            expected
        );
    }

    #[test]
    fn rounds_a_half_twip_share_of_a_fixed_table_away_from_zero() {
        // Five pairs of 850 and 166 and a column of 4,000 narrow by 80: each 850 gives exactly
        // 7.5 twips, which rounds to 8; the shares then leave 2 twips for the first two columns.
        let weights: Vec<i64> = [850, 166].repeat(5).into_iter().chain([4000]).collect();
        assert_eq!(
            scale_fixed_twips(&weights, &[40; 11], 9000, FixedRounding::Spread),
            vec![843, 166, 842, 165, 842, 165, 842, 165, 842, 165, 3963]
        );
    }

    #[test]
    fn capped_round_lr_respects_caps_and_exact_sum() {
        let caps = [10, 20, 30];
        let takes = distribute_capped_round_lr(25, &caps);
        assert_eq!(takes.iter().sum::<i64>(), 25);
        for (t, c) in takes.iter().zip(&caps) {
            assert!(*t >= 0 && *t <= *c);
        }
    }

    #[test]
    fn fit_columns_widens_shrinks_and_clamps_to_min() {
        let fit = |min: [i64; 2], asked: [i64; 2], target: i64| {
            fit_columns_to_target(
                &min.map(tw),
                &asked.map(tw),
                tw(target),
                true,
                TwipShares::LargestRemainder,
            )
        };
        assert_eq!(fit([100, 100], [200, 600], 1600), vec![tw(400), tw(1200)]);
        assert_eq!(
            fit([1000, 1000], [5000, 3000], 5000),
            vec![tw(3000), tw(2000)]
        );
        assert_eq!(
            fit([3000, 3000], [4000, 4000], 4000),
            vec![tw(3000), tw(3000)]
        );
    }

    /// The columns of a table whose five columns are 980, 1,062, 1,118, 1,235 and 1,022 twips
    /// wide at their widest, stretched to 8,000 twips for the target whose shares round as
    /// `variant` says.
    fn stretched_columns(variant: ColumnStretchShares) -> Vec<i64> {
        let asked = [980, 1_062, 1_118, 1_235, 1_022].map(tw);
        let rules = TableRules::of(&Profile::base().with_variant(variant).quirks());
        fit_columns_to_target(
            &[Length::ZERO; 5],
            &asked,
            tw(8_000),
            true,
            rules.stretch_shares(),
        )
        .into_iter()
        .map(round_twip)
        .collect()
    }

    #[test]
    fn stretched_columns_take_their_shares_to_the_nearest_twip_where_the_target_says() {
        // The shares are 1,447.30, 1,568.40, 1,651.10, 1,823.89 and 1,509.32 twips: by the
        // largest fractions the two twips left go to the fourth and the second column; each to
        // the nearest twip they lack one, which the first column takes.
        assert_eq!(
            stretched_columns(ColumnStretchShares::LargestFractions),
            [1_447, 1_569, 1_651, 1_824, 1_509]
        );
        assert_eq!(
            stretched_columns(ColumnStretchShares::NearestFromFirst),
            [1_448, 1_568, 1_651, 1_824, 1_509]
        );
    }

    #[test]
    fn scale_overflow_min_preserves_padding_and_scales_content() {
        let out = scale_overflow_min(&[tw(6216), tw(2216)], &[tw(216), tw(216)], tw(4432));
        assert_eq!(out, vec![tw(3216), tw(1216)]);
    }

    #[test]
    fn fit_pct_overflow_subtracts_equally_from_siblings_with_slack() {
        let out = fit_pct_overflow(
            &[tw(4000), tw(500), tw(500)],
            &[tw(2000), tw(4000), tw(4000)],
            tw(10000),
        );
        assert_eq!(out, vec![tw(4000), tw(3000), tw(3000)]);
    }

    #[test]
    fn fit_autofit_locks_explicit_columns_and_fits_auto_into_remainder() {
        let mut specs = vec![
            ColumnSpec {
                min: tw(500),
                max: tw(800),
                pad: tw(216),
                asked: AskedWidth::Fixed {
                    width: tw(2000),
                    from_span: false,
                },
                ..ColumnSpec::default()
            },
            ColumnSpec {
                min: tw(500),
                max: tw(3000),
                pad: tw(216),
                asked: AskedWidth::Auto,
                ..ColumnSpec::default()
            },
        ];
        let out = fit_autofit_columns(
            &mut specs,
            Some(tw(8000)),
            tw(9360),
            false,
            &rules(PercentRest::ByAsked),
        );
        assert_eq!(out, vec![tw(2000), tw(6000)]);
    }

    #[test]
    fn columns_beside_a_percent_column_share_the_rest_as_without_percents_where_the_target_does() {
        // A column of 1,800 twips whose least width is 1,842, a column that asks for nothing
        // and a column of 40% (3,738 of 9,344 twips).
        let specs = [
            ColumnSpec {
                min: tw(1842),
                max: tw(1842),
                pad: tw(216),
                asked: AskedWidth::Fixed {
                    width: tw(1800),
                    from_span: false,
                },
                ..ColumnSpec::default()
            },
            ColumnSpec {
                min: tw(900),
                max: tw(3300),
                pad: tw(216),
                asked: AskedWidth::Auto,
                ..ColumnSpec::default()
            },
            ColumnSpec {
                min: tw(1200),
                max: tw(8000),
                pad: tw(216),
                asked: AskedWidth::Percent {
                    fiftieths: 2000,
                    width: tw(3738),
                },
                ..ColumnSpec::default()
            },
        ];
        let fit = |rest| {
            fit_autofit_columns(
                &mut specs.clone(),
                Some(tw(9344)),
                tw(9360),
                false,
                &rules(rest),
            )
        };
        assert_eq!(
            fit(PercentRest::AsWithoutPercent),
            vec![tw(1842), tw(3764), tw(3738)]
        );
        // In proportion to 1,842 and 3,300: 5,606 twips as 2,008 and 3,598.
        assert_eq!(
            fit(PercentRest::ByAsked),
            vec![tw(2008), tw(3598), tw(3738)]
        );
    }

    /// 9,344 twips in proportion to 20%, 25% and 25%: 2,669.71, 3,337.14 and 3,337.14.
    fn widened(form: TwipShares) -> Vec<i64> {
        share_twips(9_344, &[1_000, 1_250, 1_250], form)
    }

    #[test]
    fn shares_twips_in_each_form() {
        assert_eq!(widened(TwipShares::DownFromLast), vec![2_669, 3_337, 3_338]);
        assert_eq!(
            widened(TwipShares::DownFromFirst),
            vec![2_670, 3_337, 3_337]
        );
        assert_eq!(
            widened(TwipShares::NearestFromFirst),
            vec![2_670, 3_337, 3_337]
        );
        assert_eq!(
            widened(TwipShares::LargestRemainder),
            vec![2_670, 3_337, 3_337]
        );
    }

    #[test]
    fn shares_twips_by_their_edges() {
        // The edges at 2,669.71 and 6,006.86 twips: 2,670 and 6,007 or 2,669 and 6,007.
        assert_eq!(
            widened(TwipShares::NearestEdgesLastDown),
            vec![2_670, 3_337, 3_337]
        );
        assert_eq!(
            widened(TwipShares::DownEdgesLastNearest),
            vec![2_669, 3_338, 3_337]
        );
        // 6,999 twips in proportion to 9%, 27% and 19%: edges at 1,145.29 and 4,581.16.
        let three = |form| share_twips(6_999, &[450, 1_350, 950], form);
        assert_eq!(
            three(TwipShares::NearestEdgesLastDown),
            vec![1_145, 3_437, 2_417]
        );
        assert_eq!(
            three(TwipShares::DownEdgesLastNearest),
            vec![1_145, 3_436, 2_418]
        );
    }

    #[test]
    fn shares_twips_by_whole_fiftieths() {
        // 20%, 25% and 25% scale to 1,429, 1,786 and 1,786 fiftieths, which add up to 100.02%:
        // 2,670.52, 3,337.68 and 3,337.68 twips of 9,344 take 2,671, 3,338 and 3,338, and give
        // three twips back from the first.
        assert_eq!(
            widened(TwipShares::WholeFiftieths),
            vec![2_670, 3_337, 3_337]
        );
        // 9%, 27% and 19% scale to 818, 2,455 and 1,727 fiftieths: of 9,576 twips 1,566.65,
        // 4,701.82 and 3,307.55 take 1,567, 4,702 and 3,308 and give one back from the first;
        // of 7,001 twips 1,145.36, 3,437.49 and 2,418.15 take one more from the first.
        let fiftieths = |total| share_twips(total, &[450, 1_350, 950], TwipShares::WholeFiftieths);
        assert_eq!(fiftieths(9_576), vec![1_566, 4_702, 3_308]);
        assert_eq!(fiftieths(7_001), vec![1_146, 3_437, 2_418]);
    }

    #[test]
    fn shares_narrowed_twips_in_each_form() {
        // 1,627 twips in proportion to 1,404 and 936: 976.2 and 650.8.
        let asks = [1_404, 936];
        let narrowed = |form| share_twips(1_627, &asks, form);
        assert_eq!(narrowed(TwipShares::DownFromFirst), vec![977, 650]);
        assert_eq!(narrowed(TwipShares::NearestFromFirst), vec![976, 651]);
        assert_eq!(narrowed(TwipShares::LargestRemainder), vec![976, 651]);
        // Four halves: the nearest shares take two twips too many, given back by the first two.
        let halves = |form| share_twips(10, &[1, 1, 1, 1], form);
        assert_eq!(halves(TwipShares::NearestFromFirst), vec![2, 2, 3, 3]);
        assert_eq!(halves(TwipShares::DownFromFirst), vec![3, 3, 2, 2]);
        assert_eq!(halves(TwipShares::DownFromLast), vec![2, 2, 3, 3]);
    }

    #[test]
    fn shares_narrowed_twips_by_whole_fiftieths_of_the_table() {
        let fiftieths = |rest, table, asks: &[i64]| {
            let sum = asks.iter().map(|&f| i128::from(f)).sum();
            whole_fiftieths_shares(rest, table, asks, sum, TwipShares::WholeFiftieths)
        };
        // 1,627 of 9,344 twips is 870.61 fiftieths, so 871: 15% and 10% take 522.6 and 348.4, so
        // 523 and 348, and 977.38 and 650.34 twips.
        assert_eq!(fiftieths(1_627, 9_344, &[750, 500]), vec![977, 650]);
        // 3,624 of 9,344 twips take 1,939 fiftieths: 30% and 25% take 1,058 and 881, so 1,977.19
        // and 1,646.41 twips, and the twip left goes to the first.
        assert_eq!(fiftieths(3_624, 9_344, &[1_500, 1_250]), vec![1_978, 1_646]);
        // 3,380 of 9,100 twips take 1,857 fiftieths: two halves of 928.5 take 929 each, so
        // 1,690.78 twips each, and the first and the second each give one back.
        assert_eq!(fiftieths(3_380, 9_100, &[1_375, 1_375]), vec![1_690, 1_690]);
        // The whole table's width takes 100%, as a widening does.
        assert_eq!(
            fiftieths(9_344, 9_344, &[1_000, 1_250, 1_250]),
            widened(TwipShares::WholeFiftieths)
        );
    }

    #[test]
    fn shares_twips_by_fiftieths_made_up_from_the_first() {
        // 13%, 20% and 24% scale to 1,140.35, 1,754.39 and 2,105.26 fiftieths, so 1,140, 1,754
        // and 2,105, one short of 100%: the first column takes it, 1,141, so 2,053.8, 3,157.2 and
        // 3,789 twips of 9,000 take 2,054, 3,157 and 3,789; kept short, the first two take the
        // two twips left.
        let widened = |form| share_twips(9_000, &[650, 1_000, 1_200], form);
        assert_eq!(
            widened(TwipShares::FiftiethsMadeUpFromFirst),
            vec![2_054, 3_157, 3_789]
        );
        assert_eq!(
            widened(TwipShares::WholeFiftieths),
            vec![2_053, 3_158, 3_789]
        );
        // An excess is kept: 20%, 25% and 25% scale to 100.02%, as in the plain form.
        assert_eq!(
            share_twips(
                9_344,
                &[1_000, 1_250, 1_250],
                TwipShares::FiftiethsMadeUpFromFirst
            ),
            vec![2_670, 3_337, 3_337]
        );
    }

    #[test]
    fn shares_narrowed_twips_by_fiftieths_made_up_from_the_first() {
        let made_up = |rest, table, asks: &[i64]| {
            let sum = asks.iter().map(|&f| i128::from(f)).sum();
            whole_fiftieths_shares(rest, table, asks, sum, TwipShares::FiftiethsMadeUpFromFirst)
        };
        // 5,000 of 9,576 twips take 2,611 fiftieths: 19.98%, 20.02% and 20% take 869.46, 871.20
        // and 870.33, so 869, 871 and 870, one short; the first takes it, 870, so 1,666, 1,668
        // and 1,666 twips.
        assert_eq!(
            made_up(5_000, 9_576, &[999, 1_001, 1_000]),
            vec![1_666, 1_668, 1_666]
        );
        // 4,032 of 8,608 twips take 2,342 fiftieths: 14%, 23% and 18% take 596, 979 and 766, one
        // short; the first takes it, 597, so 1,028, 1,685 and 1,319 twips.
        assert_eq!(
            made_up(4_032, 8_608, &[700, 1_150, 900]),
            vec![1_028, 1_685, 1_319]
        );
        // An excess is kept: two halves of 928.5 take 929 each, as in the plain form.
        assert_eq!(made_up(3_380, 9_100, &[1_375, 1_375]), vec![1_690, 1_690]);
    }

    #[test]
    fn narrows_percent_columns_with_the_spare_twips_to_every_column() {
        let auto = ColumnSpec {
            min: tw(1_144),
            ..ColumnSpec::default()
        };
        let percent = |fiftieths: i64| ColumnSpec {
            min: tw(300),
            asked: AskedWidth::Percent {
                fiftieths,
                width: tw(9_000 * fiftieths / 5_000),
            },
            ..ColumnSpec::default()
        };
        let narrowed = |variant: NarrowedPercentTwips, specs: &[ColumnSpec]| {
            let rules = TableRules::of(&Profile::base().with_variant(variant).quirks());
            let percent_columns: Vec<usize> = (1..specs.len()).collect();
            let widths = scale_pct_around_other_min(
                specs,
                &percent_columns,
                &[0],
                (tw(9_000 - 1_144), tw(9_000)),
                &rules,
            );
            widths.map(|widths| widths.iter().map(|&w| round_twip(w)).collect::<Vec<_>>())
        };
        // 7,856 of 9,000 twips take 4,364 fiftieths: 30% and 40% take 1,870 and 2,494, so 3,366
        // and 4,489 twips, one short of the rest: the first column of the table takes it, though
        // it asks for no percent, where the plain form gives it to the first percent column.
        let short = [auto, percent(1_500), percent(2_000)];
        assert_eq!(
            narrowed(NarrowedPercentTwips::WholeFiftiethsSpareToAll, &short),
            Some(vec![1_145, 3_366, 4_489])
        );
        assert_eq!(
            narrowed(NarrowedPercentTwips::WholeFiftieths, &short),
            Some(vec![1_144, 3_367, 4_489])
        );
        // Three times 20% take 1,455 fiftieths each, so 2,619 twips, one too many: the first
        // percent column gives it back in both forms.
        let over = [auto, percent(1_000), percent(1_000), percent(1_000)];
        for variant in [
            NarrowedPercentTwips::WholeFiftiethsSpareToAll,
            NarrowedPercentTwips::WholeFiftieths,
        ] {
            assert_eq!(
                narrowed(variant, &over),
                Some(vec![1_144, 2_618, 2_619, 2_619])
            );
        }
    }

    #[test]
    fn shares_down_from_last_give_the_twips_left_from_the_right() {
        assert_eq!(
            share_twips(10820, &[1650, 1650, 1650], TwipShares::DownFromLast),
            vec![3606, 3607, 3607]
        );
        assert_eq!(
            share_twips(9352, &[1650, 1650, 1650], TwipShares::DownFromLast),
            vec![3117, 3117, 3118]
        );
        assert_eq!(
            share_twips(9380, &[1000, 2000, 1950], TwipShares::DownFromLast),
            vec![1894, 3790, 3696]
        );
        assert_eq!(
            share_twips(8504, &[50, 50], TwipShares::DownFromLast),
            vec![4252, 4252]
        );
    }

    #[test]
    fn absorb_span_min_sequential_biases_leading_column_and_splits_rest_equally() {
        let mut specs = vec![
            ColumnSpec {
                asked: AskedWidth::Fixed {
                    width: tw(201),
                    from_span: false,
                },
                ..ColumnSpec::default()
            },
            ColumnSpec {
                asked: AskedWidth::Fixed {
                    width: tw(2389),
                    from_span: false,
                },
                ..ColumnSpec::default()
            },
        ];
        let rem = absorb_span_min_sequential(&mut specs, tw(1592));
        assert_eq!(rem, Length::ZERO);
        assert_eq!(specs[0].min + specs[1].min, tw(1592));
        // First column receives more than pure proportional share (124 twips) because the
        // sequential pass subtracts from deficit in place and splits the remainder equally.
        assert!(specs[0].min > tw(170) && specs[0].min < tw(195));
    }

    #[test]
    fn propagate_span_bounds_weights_overflow_with_partial_single_min_in_row_order() {
        let mut specs = vec![
            ColumnSpec {
                min: tw(222),
                max: tw(222),
                asked: AskedWidth::Fixed {
                    width: tw(407),
                    from_span: false,
                },
                ..ColumnSpec::default()
            },
            ColumnSpec {
                asked: AskedWidth::Fixed {
                    width: tw(861),
                    from_span: false,
                },
                ..ColumnSpec::default()
            },
        ];
        let spans = vec![
            SpanConstraint {
                first: 0,
                end: 2,
                dxa: Some(tw(1268)),
                pct: None,
                min: tw(1150),
                max: tw(1150),
            },
            SpanConstraint {
                first: 0,
                end: 2,
                dxa: Some(tw(1268)),
                pct: None,
                min: tw(1396),
                max: tw(1396),
            },
        ];
        bounds_in_list_order(
            &mut specs,
            &spans,
            None,
            span_min_cap(None, tw(9000)),
            &TableRules::of(&Profile::base().quirks()),
        );
        assert_eq!(specs[0].min + specs[1].min, tw(1396));
        assert!(specs[0].min < tw(520) && specs[1].min > tw(876));
    }

    /// The least widths of two columns that ask for 1,500 twips each, with cells of their own
    /// of 294 twips, after a cell over both whose least width passes them by `beyond`, for the
    /// target whose spanning least widths count as `variant`.
    fn spanned_least_widths(variant: SpanLeastWidth, beyond: i64) -> [i64; 2] {
        let column = ColumnSpec {
            min: tw(294),
            max: tw(294),
            asked: AskedWidth::Fixed {
                width: tw(1_500),
                from_span: false,
            },
            ..ColumnSpec::default()
        };
        let mut specs = vec![column, column];
        let least = tw(3_000 + beyond);
        let spans = [SpanConstraint {
            first: 0,
            end: 2,
            dxa: Some(tw(3_000)),
            pct: None,
            min: least,
            max: least,
        }];
        let table_rules = TableRules::of(&Profile::base().with_variant(variant).quirks());
        bounds_in_list_order(
            &mut specs,
            &spans,
            None,
            span_min_cap(None, tw(9_000)),
            &table_rules,
        );
        [specs[0].min, specs[1].min].map(round_twip)
    }

    /// Two columns that ask for 1,000 and 2,000 twips, `from_span` where only cells over several
    /// columns set what they ask for, after a cell over both whose text is 6,000 twips wide and
    /// that asks for `dxa` twips or nothing, for the target whose spanning text counts as
    /// `variant`: what each column asks for and its width from cells that ask for nothing.
    fn spanned_widest(variant: SpanWidest, from_span: bool, dxa: Option<i64>) -> [[i64; 2]; 2] {
        let column = |width: i64| ColumnSpec {
            asked: AskedWidth::Fixed {
                width: tw(width),
                from_span,
            },
            ..ColumnSpec::default()
        };
        let mut specs = vec![column(1_000), column(2_000)];
        let spans = [SpanConstraint {
            first: 0,
            end: 2,
            dxa: dxa.map(tw),
            pct: None,
            min: tw(400),
            max: tw(6_000),
        }];
        let table_rules = TableRules::of(&Profile::base().with_variant(variant).quirks());
        bounds_in_list_order(
            &mut specs,
            &spans,
            None,
            span_min_cap(None, tw(9_000)),
            &table_rules,
        );
        let asked = specs.iter().map(|s| round_twip(s.effective_asked()));
        let auto = specs.iter().map(|s| round_twip(s.auto_max));
        [
            asked.collect::<Vec<_>>().try_into().unwrap(),
            auto.collect::<Vec<_>>().try_into().unwrap(),
        ]
    }

    #[test]
    fn spanning_text_counts_as_cells_of_one_column() {
        let (text, cells) = (SpanWidest::Text, SpanWidest::AsCells);
        // A cell that asks for nothing: its text counts in columns that ask for a width only
        // where the target counts it as a cell of one column.
        assert_eq!(spanned_widest(text, false, None), [[1_000, 2_000], [0, 0]]);
        assert_eq!(
            spanned_widest(cells, false, None),
            [[2_000, 4_000], [2_000, 4_000]]
        );
        // A cell that asks for twips over columns that only it sets: its text grows them only
        // where the target counts it as text.
        assert_eq!(
            spanned_widest(text, true, Some(3_000)),
            [[2_000, 4_000], [0, 0]]
        );
        assert_eq!(
            spanned_widest(cells, true, Some(3_000)),
            [[1_000, 2_000], [0, 0]]
        );
    }

    #[test]
    fn spanning_least_width_counts_past_the_allowance() {
        let allowance = SpanLeastWidth::Allowance;
        assert_eq!(spanned_least_widths(allowance, 4), [1_500, 1_500]);
        assert_eq!(spanned_least_widths(allowance, 5), [1_503, 1_502]);
        assert_eq!(spanned_least_widths(allowance, 600), [1_800, 1_800]);
        assert_eq!(
            spanned_least_widths(SpanLeastWidth::Spread, 4),
            [1_502, 1_502]
        );
    }

    /// The least widths of four columns whose cells of one column are 1 twip wide, after a cell
    /// over all four whose least width is 10 twips counts before its widest line, for the target
    /// whose shares of it round as `variant` says.
    fn spanned_least_shares(variant: SpanShareRounding) -> Vec<i64> {
        let column = ColumnSpec {
            min: tw(1),
            max: tw(1),
            ..ColumnSpec::default()
        };
        let mut specs = vec![column; 4];
        let spans = [SpanConstraint {
            first: 0,
            end: 4,
            dxa: None,
            pct: None,
            min: tw(10),
            max: tw(10),
        }];
        let profile = Profile::base().with_variant(SpanBoundsOrder::InRowOrder);
        let table_rules = TableRules::of(&profile.with_variant(variant).quirks());
        bounds_in_list_order(
            &mut specs,
            &spans,
            None,
            span_min_cap(None, tw(9_000)),
            &table_rules,
        );
        specs.iter().map(|s| round_twip(s.min)).collect()
    }

    #[test]
    fn spanning_least_width_shares_round_to_the_nearest_twip() {
        // Shares of 2.5 twips: by the largest fractions they add up to the least width; each to
        // the nearest twip, they keep the two twips that pass it.
        assert_eq!(spanned_least_shares(SpanShareRounding::Unit), [3, 3, 2, 2]);
        assert_eq!(
            spanned_least_shares(SpanShareRounding::NearestTwip),
            [3, 3, 3, 3]
        );
    }

    /// The widest widths of two columns of automatic width whose cells of one column are 1,000
    /// and 2,000 twips wide, after a cell over both whose text is `beyond` twips wider than
    /// both, for the target whose spanning text passes them as `variant` says.
    fn spanned_widest_beyond(variant: SpanWidestAllowance, beyond: i64) -> [i64; 2] {
        let column = |width: i64| ColumnSpec {
            max: tw(width),
            ..ColumnSpec::default()
        };
        let mut specs = vec![column(1_000), column(2_000)];
        let spans = [SpanConstraint {
            first: 0,
            end: 2,
            dxa: None,
            pct: None,
            min: Length::ZERO,
            max: tw(3_000 + beyond),
        }];
        let table_rules = TableRules::of(&Profile::base().with_variant(variant).quirks());
        bounds_in_list_order(
            &mut specs,
            &spans,
            None,
            span_min_cap(None, tw(9_000)),
            &table_rules,
        );
        [specs[0].max, specs[1].max].map(round_twip)
    }

    #[test]
    fn spanning_text_grows_its_columns_past_the_allowance() {
        let allowance = SpanWidestAllowance::Allowance;
        assert_eq!(spanned_widest_beyond(allowance, 4), [1_000, 2_000]);
        assert_eq!(spanned_widest_beyond(allowance, 5), [1_002, 2_003]);
        assert_eq!(
            spanned_widest_beyond(SpanWidestAllowance::Spreads, 3),
            [1_001, 2_002]
        );
    }

    #[test]
    fn widen_known_spans_narrowest_first_avoids_double_widening_outer_span() {
        let mut scanned = ScannedTable {
            specs: vec![
                ColumnSpec {
                    asked: AskedWidth::Fixed {
                        width: tw(1000),
                        from_span: false,
                    },
                    ..ColumnSpec::default()
                },
                ColumnSpec {
                    asked: AskedWidth::Fixed {
                        width: tw(1000),
                        from_span: false,
                    },
                    ..ColumnSpec::default()
                },
                ColumnSpec {
                    asked: AskedWidth::Fixed {
                        width: tw(1000),
                        from_span: false,
                    },
                    ..ColumnSpec::default()
                },
            ],
            raw_dxa: vec![None; 3],
            phantom_dxa: vec![None; 3],
            raw_pct: vec![None; 3],
            multi_spans: vec![
                // Outer 3-col span appears before inner 2-col span; both ask for +1 twip.
                SpanConstraint {
                    first: 0,
                    end: 3,
                    dxa: Some(tw(3001)),
                    pct: None,
                    min: Length::ZERO,
                    max: Length::ZERO,
                },
                SpanConstraint {
                    first: 0,
                    end: 2,
                    dxa: Some(tw(2001)),
                    pct: None,
                    min: Length::ZERO,
                    max: Length::ZERO,
                },
            ],
            row_order: vec![0, 1],
            spacing: None,
        };
        widen_known_spans_narrowest_first(&mut scanned, false, None);
        // Inner span widens col 1 to 1001, which already satisfies outer span (3001).
        assert_eq!(scanned.specs[0].asked.explicit(), Some(tw(1000)));
        assert_eq!(scanned.specs[1].asked.explicit(), Some(tw(1001)));
        assert_eq!(scanned.specs[2].asked.explicit(), Some(tw(1000)));
    }

    /// The least widths of three columns that each ask for 700 fiftieths of a percent (1,100
    /// twips, so that two of them hold neither cell below and both cells raise them before the
    /// fit) and whose cells of one column are 650 twips wide, after a cell over the first two
    /// whose least width is 3,064 twips and one over the last two whose least width is `second`
    /// twips, in the order of the rows, the first cell above where `first_above` says, for the
    /// target whose least widths over columns in percents count as `variant` says. The widest
    /// width of the third column is `third_widest` twips, at least its 650.
    fn percent_least_widths(
        variant: PercentSpanLeast,
        second: i64,
        first_above: bool,
        third_widest: i64,
    ) -> Vec<i64> {
        let column = ColumnSpec {
            min: tw(650),
            max: tw(650),
            asked: AskedWidth::Percent {
                fiftieths: 700,
                width: tw(1_100),
            },
            ..ColumnSpec::default()
        };
        let mut specs = vec![column; 3];
        if let Some(third) = specs.get_mut(2) {
            third.max = tw(third_widest);
        }
        let span = |first: usize, least: i64| SpanConstraint {
            first,
            end: first + 2,
            dxa: None,
            pct: Some(1_400),
            min: tw(least),
            max: tw(least),
        };
        let mut spans = vec![span(0, 3_064), span(1, second)];
        if !first_above {
            spans.reverse();
        }
        let profile = Profile::base()
            .with_variant(SpanBoundsOrder::InRowOrder)
            .with_variant(SpanShareRounding::NearestTwip);
        let table_rules = TableRules::of(&profile.with_variant(variant).quirks());
        let cap = span_min_cap(Some(tw(9_360)), tw(9_360));
        bounds_in_list_order(&mut specs, &spans, None, cap, &table_rules);
        specs.iter().map(|s| round_twip(s.min)).collect()
    }

    #[test]
    fn cells_over_columns_in_percents_take_their_shares_where_the_target_says() {
        // With the shares, the second cell gives the third column its half of 2,410 twips in
        // either order, whatever the first cell gave the second column.
        let shares = PercentSpanLeast::SharesPaidRightThenLeft;
        assert_eq!(
            percent_least_widths(shares, 2_410, true, 650),
            [1_532, 1_532, 1_205]
        );
        assert_eq!(
            percent_least_widths(shares, 2_410, false, 650),
            [1_532, 1_532, 1_205]
        );
        // Without them, after the first cell the third column takes only what the two lack of
        // 2,410 twips, as the second column holds 1,532 of them.
        let lack = PercentSpanLeast::WhatTheyLack;
        assert_eq!(
            percent_least_widths(lack, 2_410, true, 650),
            [1_532, 1_532, 878]
        );
        assert_eq!(
            percent_least_widths(lack, 2_410, false, 650),
            [1_532, 1_532, 1_205]
        );
    }

    #[test]
    fn shares_rounded_up_give_back_their_twips_from_the_last_and_grow_a_kept_column() {
        // The halves of 2,411 twips round up to 1,206 each, one twip more than the cell's least
        // width, which the last column gives back. Below the first cell, the second column keeps
        // its 1,532 twips, more than its share: it grows from its share of 1,206 by 1,532 less
        // 1,205.5, rounded up, to 1,533. Above it, no column keeps more than its share. The third
        // column is only 650 twips wide at its widest, so the twip is taken back in either order.
        let shares = PercentSpanLeast::SharesPaidRightThenLeft;
        assert_eq!(
            percent_least_widths(shares, 2_411, true, 650),
            [1_532, 1_533, 1_205]
        );
        assert_eq!(
            percent_least_widths(shares, 2_411, false, 650),
            [1_532, 1_532, 1_205]
        );
    }

    #[test]
    fn shares_rounded_up_keep_their_twips_where_each_column_is_as_wide_at_its_widest() {
        let shares = PercentSpanLeast::SharesPaidRightThenLeft;
        // Below the first cell, the second column is 1,532 twips wide at its widest. Where the
        // third is 1,206 wide, each column holds its share of 1,206, and the third keeps its
        // twip; where it is 1,205 wide, the third gives it back.
        assert_eq!(
            percent_least_widths(shares, 2_411, true, 1_206),
            [1_532, 1_533, 1_206]
        );
        assert_eq!(
            percent_least_widths(shares, 2_411, true, 1_205),
            [1_532, 1_533, 1_205]
        );
        // Above the first cell, the second column is only 650 twips wide at its widest, and the
        // third gives its twip back whatever its own widest width.
        assert_eq!(
            percent_least_widths(shares, 2_411, false, 1_206),
            [1_532, 1_532, 1_205]
        );
    }

    /// The least widths of two columns that ask for 3 and 1,274 fiftieths of a percent (6 and
    /// 2,355 twips), 6 and 1,324 twips wide at least and 10 and 5,352 at their widest, after a
    /// cell over both whose least width is 1,644 twips; the first column's least width from its
    /// cells of one column is `first_own` twips.
    fn floor_column_least_widths(first_own: i64) -> Vec<i64> {
        let column = |fiftieths: i64, width: i64, least: i64, widest: i64| ColumnSpec {
            min: tw(least),
            max: tw(widest),
            asked: AskedWidth::Percent {
                fiftieths,
                width: tw(width),
            },
            ..ColumnSpec::default()
        };
        let mut specs = vec![column(3, 6, 6, 10), column(1_274, 2_355, 1_324, 5_352)];
        let raw_mins = [tw(first_own), tw(1_324)];
        let span = SpanConstraint {
            first: 0,
            end: 2,
            dxa: None,
            pct: Some(1_277),
            min: tw(1_644),
            max: tw(1_644),
        };
        let shares = PercentSpanLeast::SharesPaidRightThenLeft;
        let rules = TableRules::of(&Profile::base().with_variant(shares).quirks());
        propagate_one_span_min(&mut specs, &raw_mins, span, Length::ZERO, &rules);
        specs.iter().map(|s| round_twip(s.min)).collect()
    }

    #[test]
    fn a_column_of_only_the_floor_keeps_it_and_does_not_grow_past_its_share() {
        // The shares of 1,644 twips round up to 4 and 1,641, and keep their twips, as each column
        // is that wide at its widest. The first column has no cell of its own, so its least width
        // is only the 6-twip floor: it keeps that floor over its share of 4 and does not grow.
        assert_eq!(floor_column_least_widths(0), [6, 1_641]);
        // With a cell of its own 6 twips wide, it grows from its share by 6 less its exact share
        // of 3.862, rounded up, to 7 twips.
        assert_eq!(floor_column_least_widths(6), [7, 1_641]);
    }

    #[test]
    fn apply_weighted_span_min_ceil_rounds_up_each_percent_column_share() {
        let mut specs = vec![
            ColumnSpec {
                asked: AskedWidth::Percent {
                    fiftieths: 435,
                    width: tw(833),
                },
                ..ColumnSpec::default()
            },
            ColumnSpec {
                asked: AskedWidth::Percent {
                    fiftieths: 26,
                    width: tw(50),
                },
                ..ColumnSpec::default()
            },
        ];
        apply_weighted_span_min_ceil(&mut specs, tw(898), &[435, 26]);
        assert_eq!(specs[0].min, tw(848));
        assert_eq!(specs[1].min, tw(51));
    }

    #[test]
    fn propagate_span_bounds_seeds_span_only_content_floor_before_span_min() {
        let mut specs = vec![
            ColumnSpec {
                asked: AskedWidth::Fixed {
                    width: tw(201),
                    from_span: true,
                },
                ..ColumnSpec::default()
            },
            ColumnSpec {
                asked: AskedWidth::Fixed {
                    width: tw(2389),
                    from_span: true,
                },
                ..ColumnSpec::default()
            },
        ];
        let spans = vec![SpanConstraint {
            first: 0,
            end: 2,
            dxa: Some(tw(2590)),
            pct: None,
            min: tw(1582),
            max: tw(2300),
        }];
        bounds_in_list_order(
            &mut specs,
            &spans,
            None,
            span_min_cap(None, tw(9352)),
            &TableRules::of(&Profile::base().quirks()),
        );
        assert_eq!(specs[0].min + specs[1].min, tw(1582));
        // Seeding the 6-twip content floor before sequential absorption gives the narrow
        // span-only column a higher share than starting from 0.
        assert!(specs[0].min >= tw(185));
    }

    /// What three columns with cells of their own of 300 twips ask for, after a cell over all
    /// three whose text may not wrap (2,200 twips) and a cell over the first two whose text is
    /// 2,000 twips wide, the first in a row above the second where `band_above`, with the bounds
    /// of the cells over several columns counted as `variant`.
    fn bounds_of_a_band_and_a_group(variant: SpanBoundsOrder, band_above: bool) -> [i64; 3] {
        let column = ColumnSpec {
            min: tw(300),
            max: tw(300),
            ..ColumnSpec::default()
        };
        let mut specs = vec![column, column, column];
        let band = SpanConstraint {
            first: 0,
            end: 3,
            dxa: None,
            pct: None,
            min: tw(2_200),
            max: tw(2_200),
        };
        let group = SpanConstraint {
            first: 0,
            end: 2,
            dxa: None,
            pct: None,
            min: tw(600),
            max: tw(2_000),
        };
        let spans = if band_above {
            [band, group]
        } else {
            [group, band]
        };
        bounds_in_list_order(
            &mut specs,
            &spans,
            None,
            span_min_cap(None, tw(9_000)),
            &TableRules::of(&Profile::base().with_variant(variant).quirks()),
        );
        [0, 1, 2].map(|j| round_twip(specs[j].span_asked()))
    }

    #[test]
    fn cells_over_several_columns_count_in_the_order_of_the_rows_where_the_target_says() {
        let in_rows = SpanBoundsOrder::InRowOrder;
        // The group's row first: it sets its columns' widths, and the band, which they then
        // hold, gives them nothing.
        assert_eq!(
            bounds_of_a_band_and_a_group(in_rows, false),
            [1_000, 1_000, 300]
        );
        // The band's row first: its least width raises all three columns before the group's
        // widest line is shared in proportion to the raised widths.
        assert_eq!(
            bounds_of_a_band_and_a_group(in_rows, true),
            [1_001, 999, 733]
        );
    }

    /// What three columns ask for, the first 1,000 twips and the other two nothing, each with
    /// cells of its own of 300 twips, after a cell over all three that asks for 2,500 twips and
    /// a cell over the last two whose text is 2,000 twips wide, the first in a row above the
    /// second where `twips_above`, with each cell counted in turn in the order of the rows.
    fn twips_of_a_cell_over_text(twips_above: bool) -> [i64; 3] {
        let column = |asked: AskedWidth| ColumnSpec {
            min: tw(300),
            max: tw(300),
            asked,
            ..ColumnSpec::default()
        };
        let known = AskedWidth::Fixed {
            width: tw(1_000),
            from_span: false,
        };
        let mut scanned = ScannedTable {
            specs: vec![
                column(known),
                column(AskedWidth::Auto),
                column(AskedWidth::Auto),
            ],
            raw_dxa: vec![Some(tw(1_000)), None, None],
            phantom_dxa: vec![None; 3],
            raw_pct: vec![None; 3],
            multi_spans: vec![
                SpanConstraint {
                    first: 0,
                    end: 3,
                    dxa: Some(tw(2_500)),
                    pct: None,
                    min: tw(300),
                    max: tw(300),
                },
                SpanConstraint {
                    first: 1,
                    end: 3,
                    dxa: None,
                    pct: None,
                    min: tw(600),
                    max: tw(2_000),
                },
            ],
            row_order: if twips_above { vec![0, 1] } else { vec![1, 0] },
            spacing: None,
        };
        let in_rows = SpanBoundsOrder::InRowOrder;
        let rules = TableRules::of(&Profile::base().with_variant(in_rows).quirks());
        let (pre_pct, in_turn) = propagate_span_widths(&mut scanned, None, false, &rules);
        let spans = scanned.multi_spans.clone();
        let rows = scanned.row_order.clone();
        propagate_span_bounds(
            &mut scanned.specs,
            &spans,
            &rows,
            &in_turn,
            pre_pct,
            span_min_cap(None, tw(9_000)),
            &rules,
        );
        [0, 1, 2].map(|j| round_twip(scanned.specs[j].span_asked()))
    }

    #[test]
    fn twips_of_a_cell_over_several_columns_count_in_the_order_of_the_rows() {
        // The text's row first: the last two columns hold 2,000 twips, so the cell's 2,500
        // give the first column, which asks for 1,000, nothing.
        let text_above = twips_of_a_cell_over_text(false);
        assert_eq!(text_above[0], 1_000);
        assert_eq!(text_above[1] + text_above[2], 2_000);
        // The twips' row first: they widen the first column too.
        assert!(twips_of_a_cell_over_text(true)[0] > 1_000);
    }

    /// What four columns ask for, the first two 1,300 twips each and the last two nothing with
    /// cells of their own of 900 twips, after a cell over all four that asks for 7,201 twips,
    /// each share of it rounded as `rounding` says.
    fn twips_shared_over_alike_columns(rounding: SpanShare) -> [i64; 4] {
        let asked = AskedWidth::Fixed {
            width: tw(1_300),
            from_span: false,
        };
        let known = ColumnSpec {
            min: tw(300),
            max: tw(300),
            asked,
            ..ColumnSpec::default()
        };
        let unasked = ColumnSpec {
            min: tw(900),
            max: tw(900),
            ..ColumnSpec::default()
        };
        let mut specs = vec![known, known, unasked, unasked];
        let span = SpanConstraint {
            first: 0,
            end: 4,
            dxa: Some(tw(7_201)),
            pct: None,
            min: tw(300),
            max: tw(300),
        };
        distribute_span_unknowns_only(&mut specs, span, tw(7_201), rounding);
        [0, 1, 2, 3].map(|j| round_twip(specs[j].span_asked()))
    }

    #[test]
    fn twips_of_a_cell_over_several_columns_go_to_the_nearest_twip_where_the_target_says() {
        // 7,201 twips in proportion to 1,300, 1,300, 900 and 900: 2,127.6 and 1,472.9 each.
        let nearest = twips_shared_over_alike_columns(SpanShare::NearestTwip);
        assert_eq!(nearest, [2_128, 2_128, 1_473, 1_473]);
        // In whole twips by the largest fractions the shares add up to the twips asked for, and
        // the two columns that ask for 1,300 twips get shares a twip apart.
        let largest = twips_shared_over_alike_columns(SpanShare::Nearest);
        assert_eq!(largest, [2_128, 2_127, 1_473, 1_473]);
    }

    /// The table rules of the base profile with each cell over several columns counted in the
    /// order of the rows and the cells over percent columns as `variant`.
    fn in_rows(variant: PercentSpanLeast) -> TableRules {
        TableRules::of(
            &Profile::base()
                .with_variant(SpanBoundsOrder::InRowOrder)
                .with_variant(variant)
                .quirks(),
        )
    }

    /// Two columns that ask for 50 % each of a table of 4,000 twips, whose own cells are 2,400
    /// and 100 twips at the least and at the widest.
    fn halves() -> Vec<ColumnSpec> {
        [2_400, 100]
            .into_iter()
            .map(|own| ColumnSpec {
                min: tw(own),
                max: tw(own),
                asked: AskedWidth::Percent {
                    fiftieths: 2_500,
                    width: tw(2_000),
                },
                ..ColumnSpec::default()
            })
            .collect()
    }

    /// A cell over both columns of `halves` whose least width and widest width are `least`
    /// twips.
    fn across_halves(least: i64) -> SpanConstraint {
        SpanConstraint {
            first: 0,
            end: 2,
            dxa: None,
            pct: Some(5_000),
            min: tw(least),
            max: tw(least),
        }
    }

    #[test]
    fn a_cell_across_percent_columns_waits_where_they_hold_it_or_where_it_passes_the_cap() {
        let rules = in_rows(PercentSpanLeast::SharesPaidRightThenLeft);
        let specs = halves();
        let own: Vec<Length> = specs.iter().map(|spec| spec.min).collect();
        // The columns hold 2,400 and 2,000 twips: their own least width where it passes their
        // percent width.
        assert!(holds_until_fit(
            &specs,
            &own,
            across_halves(4_400),
            tw(9_000),
            &rules
        ));
        assert!(!holds_until_fit(
            &specs,
            &own,
            across_halves(4_401),
            tw(9_000),
            &rules
        ));
        // A cell wider than the room's cap waits, and no cap is no wait.
        assert!(holds_until_fit(
            &specs,
            &own,
            across_halves(4_401),
            tw(4_000),
            &rules
        ));
        assert!(!holds_until_fit(
            &specs,
            &own,
            across_halves(4_401),
            Length::ZERO,
            &rules
        ));
        // A least width that another cell gave a column does not count in what it holds.
        let mut raised = halves();
        raised[1].min = tw(3_000);
        assert!(!holds_until_fit(
            &raised,
            &own,
            across_halves(4_401),
            tw(9_000),
            &rules
        ));
        // A column that asks for twips, or a target that raises every cell, never waits.
        let mut twips = halves();
        twips[1].asked = AskedWidth::Fixed {
            width: tw(2_000),
            from_span: false,
        };
        assert!(!holds_until_fit(
            &twips,
            &own,
            across_halves(1_000),
            tw(9_000),
            &rules
        ));
        let every_cell_raises = in_rows(PercentSpanLeast::WhatTheyLack);
        assert!(!holds_until_fit(
            &specs,
            &own,
            across_halves(1_000),
            tw(9_000),
            &every_cell_raises
        ));
    }

    /// The least widths of `halves` and the floors after the fit, after a cell over both that
    /// waits (2,601 twips) and a cell over both that raises them (4,601 twips), in the rows in
    /// the order of `rows` (0 the cell that waits, 1 the cell that raises).
    fn waiting_and_raising(rows: [usize; 2]) -> (Vec<i64>, Vec<SpreadCell>) {
        let mut specs = halves();
        let spans = [across_halves(2_601), across_halves(4_601)];
        let rules = in_rows(PercentSpanLeast::SharesPaidRightThenLeft);
        let spread = propagate_span_bounds(&mut specs, &spans, &rows, &[], None, tw(9_000), &rules);
        (
            specs.iter().map(|spec| round_twip(spec.min)).collect(),
            spread,
        )
    }

    #[test]
    fn a_cell_across_percent_columns_that_waits_spreads_at_its_turn_in_the_rows() {
        // The cell that waits comes first: its shares are 1,300 twips each, and the twip that
        // the rounding leaves goes to the first column at once, 2,401 twips. The cell that
        // raises then grows that column from 2,401: its share rounded up, 2,301, by 2,401 less
        // its exact share of 2,300.5, rounded up, 2,402.
        let (mins, spread) = waiting_and_raising([0, 1]);
        assert_eq!(mins, [2_402, 2_300]);
        assert_eq!(
            spread,
            [SpreadCell {
                first: 0,
                floors: vec![1_301, 1_300],
            }]
        );
        // The cell that raises comes first and grows the first column from 2,400 to 2,401; the
        // cell that waits is then no wider than its columns and spreads nothing.
        let (mins, spread) = waiting_and_raising([1, 0]);
        assert_eq!(mins, [2_401, 2_300]);
        assert_eq!(spread, []);
    }

    /// Five columns that ask for 10, 20, 20, 20 and 30 % with least widths of `mins` twips,
    /// under a cell across all whose least width is `least` twips.
    fn fifths(mins: [i64; 5], least: i64) -> (Vec<ColumnSpec>, SpanConstraint) {
        let specs = [500, 1_000, 1_000, 1_000, 1_500]
            .into_iter()
            .zip(mins)
            .map(|(fiftieths, min)| ColumnSpec {
                min: tw(min),
                max: tw(min),
                asked: AskedWidth::Percent {
                    fiftieths,
                    width: tw(fiftieths * 2),
                },
                ..ColumnSpec::default()
            })
            .collect();
        let sc = SpanConstraint {
            first: 0,
            end: 5,
            dxa: None,
            pct: Some(5_000),
            min: tw(least),
            max: tw(least),
        };
        (specs, sc)
    }

    /// The floors of the cells of `cells` that spread over `specs` in turn, as the pass over the
    /// rows spreads the cells that wait.
    fn spread_in_rows(specs: &mut [ColumnSpec], cells: &[SpanConstraint]) -> Vec<SpreadCell> {
        let mut widths = SpreadWidths::new(specs);
        cells
            .iter()
            .filter_map(|&sc| widths.spread_in_turn(specs, sc))
            .collect()
    }

    /// The least widths of `specs` in twips.
    fn least_twips(specs: &[ColumnSpec]) -> Vec<i64> {
        specs.iter().map(|spec| round_twip(spec.min)).collect()
    }

    #[test]
    fn the_least_width_of_a_cell_across_percent_columns_shares_rounded_down_with_their_leftover() {
        let (specs, sc) = fifths([100; 5], 5_599);
        let shares = least_shares(&specs, sc).unwrap();
        assert_eq!(shares.down, [559, 1_119, 1_119, 1_119, 1_679]);
        assert_eq!(shares.leftover, 4);
        let (specs, sc) = fifths([100; 5], 11_620);
        assert_eq!(least_shares(&specs, sc).unwrap().leftover, 0);
    }

    #[test]
    fn a_cell_wider_than_its_columns_largest_widths_gives_its_leftover_twips_from_its_first_column()
    {
        let (mut specs, sc) = fifths([1_546, 587, 587, 587, 587], 5_599);
        let spread = spread_in_rows(&mut specs, &[sc]);
        assert_eq!(least_twips(&specs), [1_547, 588, 588, 588, 587]);
        assert_eq!(
            spread,
            [SpreadCell {
                first: 0,
                floors: vec![560, 1_120, 1_120, 1_120, 1_679],
            }]
        );
        let (mut specs, sc) = fifths([1_546, 587, 587, 587, 587], 11_620);
        spread_in_rows(&mut specs, &[sc]);
        assert_eq!(round_twip(specs[0].min), 1_546);
    }

    #[test]
    fn a_cell_narrower_than_its_columns_largest_widths_gives_its_leftover_twips_to_the_growing_column()
     {
        // The first column's own cells are 1,939 twips wide without a break, so the columns'
        // largest widths come to 4,287 twips, wider than the cell's 3,957; the two twips that
        // the rounding leaves go to the first column, the only one that can grow.
        let (mut specs, sc) = fifths([1_546, 587, 587, 587, 587], 3_957);
        specs[0].own_max = tw(1_939);
        let spread = spread_in_rows(&mut specs, &[sc]);
        assert_eq!(least_twips(&specs), [1_548, 587, 587, 587, 587]);
        assert_eq!(
            spread,
            [SpreadCell {
                first: 0,
                floors: vec![397, 791, 791, 791, 1_187],
            }]
        );
        // A largest width that a cell across columns gave the column does not count.
        let (mut specs, sc) = fifths([1_546, 587, 587, 587, 587], 3_957);
        specs[0].max = tw(1_939);
        spread_in_rows(&mut specs, &[sc]);
        assert_eq!(round_twip(specs[0].min), 1_547);
    }

    #[test]
    fn the_growing_columns_take_the_leftover_twips_in_equal_parts_rounded_up() {
        let all = [true; 3];
        // Two columns that can grow take two of three twips each, whatever their room.
        assert_eq!(
            growth_takes(3, &[1_000, 500, 800], &[1_100, 500, 1_900], &all),
            [2, 0, 2]
        );
        assert_eq!(
            growth_takes(1, &[1_546, 1_149], &[1_939, 2_298], &all[..2]),
            [1, 1]
        );
        assert_eq!(
            growth_takes(4, &[1_546, 1_546], &[1_939, 1_939], &all[..2]),
            [2, 2]
        );
        // No column can grow: one each from the first.
        assert_eq!(
            growth_takes(2, &[1_000, 500, 800], &[1_000, 500, 800], &all),
            [1, 1, 0]
        );
        // A column that may take no twip does not grow, and the twips go one each from the
        // first column that may take them.
        let second_only = [false, true, true];
        assert_eq!(
            growth_takes(2, &[1_000, 500, 800], &[1_100, 500, 800], &second_only),
            [0, 1, 1]
        );
        // Where no column may take one, they go one each from the first.
        assert_eq!(first_takes(2, &[false; 3]), [1, 1, 0]);
    }

    #[test]
    fn cells_across_percent_columns_spread_only_when_wider_than_their_columns() {
        let (mut specs, sc) = fifths([1_546, 587, 587, 587, 587], 5_599);
        let short = SpanConstraint {
            min: tw(3_000),
            max: tw(3_000),
            ..sc
        };
        let asks_nothing = SpanConstraint { pct: None, ..sc };
        // The short cell fits its columns; after the first cell's shares the columns hold the
        // second cell, and the cell that asks for no width too.
        let spread = spread_in_rows(&mut specs, &[short, sc, sc, asks_nothing]);
        assert_eq!(spread.len(), 1);
        assert_eq!(least_twips(&specs), [1_547, 588, 588, 588, 587]);
    }

    #[test]
    fn a_cell_that_waits_spreads_from_the_least_widths_that_a_raise_before_it_left() {
        let (mut specs, sc) = fifths([1_546, 587, 587, 587, 587], 5_599);
        let mut widths = SpreadWidths::new(&specs);
        // A cell in an earlier row raised the columns to 1,600 twips each, wider together
        // than the cell that waits: it spreads nothing.
        for spec in &mut specs {
            spec.min = tw(1_600);
        }
        assert_eq!(widths.spread_in_turn(&mut specs, sc), None);
        assert_eq!(least_twips(&specs), [1_600; 5]);
    }

    #[test]
    fn the_floors_of_a_cell_that_waits_lose_each_column_s_part_of_the_cell_spacing() {
        let cell = SpreadCell {
            first: 1,
            floors: vec![500, 30],
        };
        assert_eq!(
            cell.without_spacing(&[tw(10), tw(40), tw(45)]),
            SpreadCell {
                first: 1,
                floors: vec![460, 0],
            }
        );
    }

    /// The widths of four columns that each ask for 20 % with least widths of 100 twips after
    /// the fit gave them `fitted`, under a cell across the first three that waited and spread
    /// a floor of 1,000 twips on each, in a room of `room` twips that the table shrinks to where
    /// `shrinks`.
    fn shared_widths(fitted: [i64; 4], room: i64, shrinks: bool) -> Vec<i64> {
        let specs: Vec<ColumnSpec> = (0..4)
            .map(|_| ColumnSpec {
                min: tw(100),
                max: tw(100),
                asked: AskedWidth::Percent {
                    fiftieths: 1_000,
                    width: tw(1_000),
                },
                ..ColumnSpec::default()
            })
            .collect();
        let spread = [SpreadCell {
            first: 0,
            floors: vec![1_000, 1_000, 1_000],
        }];
        let rules = in_rows(PercentSpanLeast::SharesPaidRightThenLeft);
        let widths = fitted.iter().map(|&w| tw(w)).collect();
        widen_to_shares(widths, &specs, &spread, (tw(room), shrinks), &rules)
            .into_iter()
            .map(round_twip)
            .collect()
    }

    #[test]
    fn a_column_under_its_share_of_a_cell_across_percent_columns_takes_it_from_after_then_before() {
        // The third column lies 200 twips under its share: the column after it pays.
        assert_eq!(
            shared_widths([1_300, 1_000, 800, 1_500], 9_000, true),
            [1_300, 1_000, 1_000, 1_300]
        );
        // The column after it pays 150 twips of 300 down to its own least width, and the columns
        // before it pay the rest in equal parts, each down to its share.
        assert_eq!(
            shared_widths([1_300, 1_000, 700, 250], 9_000, true),
            [1_150, 1_000, 1_000, 100]
        );
        assert_eq!(
            shared_widths([1_300, 1_100, 700, 100], 9_000, true),
            [1_100, 1_000, 1_000, 100]
        );
        // No column can pay: the table widens, or shrinks the widths to its room.
        let fitted = [1_000, 1_000, 800, 100];
        assert_eq!(
            shared_widths(fitted, 3_000, false),
            [1_000, 1_000, 1_000, 100]
        );
        assert_eq!(
            shared_widths(fitted, 3_100, true),
            [1_000, 1_000, 1_000, 100]
        );
        assert_eq!(shared_widths(fitted, 1_550, true), [500, 500, 500, 50]);
        // Without a cell that waited, the fitted widths stay.
        let rules = in_rows(PercentSpanLeast::SharesPaidRightThenLeft);
        let widths: Vec<Length> = fitted.iter().map(|&w| tw(w)).collect();
        assert_eq!(
            widen_to_shares(widths.clone(), &halves(), &[], (tw(9_000), true), &rules),
            widths
        );
    }
}
