//! Tab stops.

use f_office_units::{Length, div_round_i128, saturated};

use crate::params;
use crate::props::{TabKind, TabStop};

/// Whether a paragraph's sole decimal tab stop fires implicitly on each line (table cells).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DecimalTabMode {
    /// Only explicit `<w:tab/>` runs align to stops.
    #[default]
    ExplicitOnly,
    /// Table-cell paragraph whose sole non-clear tab mark is a decimal stop.
    ImplicitCell,
}

/// Paragraph reading direction for decimal-tab alignment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum TabDirection {
    /// Left-to-right paragraph (`w:bidi` unset or false).
    #[default]
    LeftToRight,
    /// Right-to-left paragraph (`w:bidi` true).
    RightToLeft,
}

/// The tab stops of one paragraph, measured from the left edge of the text column (or from
/// `origin` when a left floating wrap shifts custom and default tab stops before mode 15).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tabs {
    stops: Vec<TabStop>,
    default: Length,
    default_parts: Option<i64>,
    hanging: Option<Length>,
    origin: Length,
    indent_after_custom: bool,
    truncates_negative_default: bool,
    decimal_mode: DecimalTabMode,
    direction: TabDirection,
}

impl Tabs {
    /// Makes the stops of a paragraph from its custom stops, the default distance and, for a
    /// hanging indent, the left indent, which acts as one more stop.
    #[must_use]
    pub fn new(
        stops: impl IntoIterator<Item = TabStop>,
        default: Length,
        hanging: Option<Length>,
    ) -> Self {
        Self {
            stops: stops.into_iter().collect(),
            default,
            default_parts: None,
            hanging,
            origin: Length::ZERO,
            indent_after_custom: false,
            truncates_negative_default: false,
            decimal_mode: DecimalTabMode::ExplicitOnly,
            direction: TabDirection::LeftToRight,
        }
    }

    /// Whether `stop` is one of the paragraph's custom stops, and not its hanging indent or a
    /// default stop.
    #[must_use]
    pub fn is_custom(&self, stop: TabStop) -> bool {
        self.stops.iter().any(|&s| self.placed_custom(s) == stop)
    }

    /// The stop that a tab at `from` moves to, matching custom stops and the hanging indent
    /// inclusively (`position >= from`) when `inclusive` is true (for a list-label suffix tab),
    /// or strictly (`position > from`) otherwise. Default tab stops always strictly advance.
    #[must_use]
    pub fn next_stop_from(&self, from: Length, inclusive: bool) -> (TabStop, bool) {
        let reaches = |position: Length| {
            if inclusive {
                position >= from
            } else {
                position > from
            }
        };
        let custom = self
            .stops
            .iter()
            .map(|&s| self.placed_custom(s))
            .find(|s| reaches(s.position));
        let hanging = self
            .hanging
            .filter(|h| reaches(*h))
            .map(|position| TabStop {
                position,
                kind: TabKind::Left,
                leader: None,
            });
        let default = self.default_after(from);
        let nearest = match (custom, hanging) {
            (Some(c), Some(_)) if self.indent_after_custom => Some(c),
            (None, Some(h)) if self.indent_after_custom && default.position < h.position => None,
            (Some(c), Some(h)) => Some(if h.position < c.position { h } else { c }),
            (c, h) => c.or(h),
        };
        nearest.map_or((default, true), |stop| (stop, false))
    }

    /// Puts the hanging indent after the custom stops: a tab then moves to the next custom
    /// stop when there is one, also one beyond the indent, and else to the nearer of the
    /// indent and the next default stop. This is the tab after a list label in a document
    /// with `w:doNotUseIndentAsNumberingTabStop`.
    #[must_use]
    pub const fn with_indent_after_custom_stops(mut self) -> Self {
        self.indent_after_custom = true;
        self
    }

    /// Truncates `from / step` toward zero without adding 1 when `from < 0` (mode 15+), so
    /// exact negative multiples of the default tab step yield zero advance.
    #[must_use]
    pub(crate) const fn with_truncated_negative_default_tabs(mut self) -> Self {
        self.truncates_negative_default = true;
        self
    }

    /// Counts default tab stops as multiples of `parts` whole parts of
    /// `params::HEIGHT_PARTS_PER_POINT` of a point (`TwipLengthUnit::Nearest4096ths`), so a
    /// default tab interval that is not a multiple of 5 twips carries its 1/4096 pt rounding
    /// across stop multiples.
    #[must_use]
    pub(crate) const fn with_default_parts(mut self, parts: i64) -> Self {
        self.default_parts = Some(parts);
        self
    }

    /// Enables implicit decimal tab alignment at the start of every line (table-cell paragraph
    /// whose sole tab mark is a decimal stop).
    #[must_use]
    pub(crate) const fn with_implicit_decimal(mut self) -> Self {
        self.decimal_mode = DecimalTabMode::ImplicitCell;
        self
    }

    /// Marks the paragraph as right-to-left (`w:bidi`) so decimal tabs align LTR numeric
    /// segments against the stop from the right edge.
    #[must_use]
    pub(crate) const fn with_right_to_left(mut self) -> Self {
        self.direction = TabDirection::RightToLeft;
        self
    }

    /// Whether the paragraph is right-to-left (`w:bidi`).
    #[must_use]
    pub(crate) const fn is_right_to_left(&self) -> bool {
        matches!(self.direction, TabDirection::RightToLeft)
    }

    /// The implicit decimal stop (without leader, adjusted for any shifted origin) when this
    /// paragraph has implicit cell decimal alignment enabled.
    #[must_use]
    pub(crate) fn implicit_decimal_stop(&self) -> Option<TabStop> {
        if self.decimal_mode != DecimalTabMode::ImplicitCell {
            return None;
        }
        let [stop] = self.stops.as_slice() else {
            return None;
        };
        (stop.kind == TabKind::Decimal).then(|| TabStop {
            leader: None,
            ..self.placed_custom(*stop)
        })
    }

    /// The stop for an explicit `<w:tab/>` at `from`, treating an exact default tab stop as
    /// zero-advance when `at_implicit_decimal` is true (Word keeps an explicit tab at the stop
    /// when the implicit decimal stop lies on a default tab multiple, while advancing to the next
    /// default stop otherwise).
    #[must_use]
    pub(crate) fn next_stop_for_tab(
        &self,
        from: Length,
        inclusive: bool,
        at_implicit_decimal: bool,
    ) -> (TabStop, bool) {
        if at_implicit_decimal && self.is_default_stop(from) {
            return (
                TabStop {
                    position: from,
                    kind: TabKind::Left,
                    leader: None,
                },
                true,
            );
        }
        self.next_stop_from(from, inclusive)
    }

    /// Measures custom and default tab stops from `origin` (leaving the column-relative hanging
    /// indent stop unshifted) when a left floating wrap narrows a line before compatibility mode
    /// 15.
    pub(crate) const fn shift_origin(&mut self, origin: Length) {
        self.origin = origin;
    }

    fn placed_custom(&self, stop: TabStop) -> TabStop {
        TabStop {
            position: stop.position + self.origin,
            ..stop
        }
    }

    fn is_default_stop(&self, from: Length) -> bool {
        let rel = from - self.origin;
        if let Some(parts) = self.default_parts.filter(|&p| p > 0) {
            let per_point = i128::from(params::HEIGHT_PARTS_PER_POINT);
            let step_scaled = i128::from(parts) * i128::from(Length::UNITS_PER_POINT);
            let rel_scaled = i128::from(rel.units()) * per_point;
            let steps = rel_scaled.div_euclid(step_scaled);
            let units = div_round_i128(steps * step_scaled, per_point);
            units == i128::from(rel.units())
        } else if self.default > Length::ZERO {
            rel.units().rem_euclid(self.default.units()) == 0
        } else {
            false
        }
    }

    fn default_after(&self, from: Length) -> TabStop {
        let rel = from - self.origin;
        let position = if let Some(parts) = self.default_parts.filter(|&p| p > 0) {
            let per_point = i128::from(params::HEIGHT_PARTS_PER_POINT);
            let step_scaled = i128::from(parts) * i128::from(Length::UNITS_PER_POINT);
            let rel_scaled = i128::from(rel.units()) * per_point;
            let truncates = self.truncates_negative_default && rel < Length::ZERO;
            let mut steps = if truncates {
                rel_scaled / step_scaled
            } else {
                rel_scaled.div_euclid(step_scaled) + 1
            };
            let mut units = div_round_i128(steps * step_scaled, per_point);
            if !truncates && units <= i128::from(rel.units()) {
                steps += 1;
                units = div_round_i128(steps * step_scaled, per_point);
            }
            self.origin + Length::from_units(saturated(units))
        } else {
            let step = self.default.max(Length::from_units(1));
            let steps = if self.truncates_negative_default && rel < Length::ZERO {
                rel.units() / step.units()
            } else {
                rel.units().div_euclid(step.units()) + 1
            };
            self.origin + step * steps
        };
        TabStop {
            position,
            kind: TabKind::Left,
            leader: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Tabs;
    use crate::props::{TabKind, TabStop};
    use f_office_units::Length;

    fn stop(position: i64, kind: TabKind) -> TabStop {
        TabStop {
            position: Length::from_units(position),
            kind,
            leader: None,
        }
    }

    #[test]
    fn custom_stops_come_before_defaults() {
        let tabs = Tabs::new([stop(250, TabKind::Right)], Length::from_units(100), None);
        assert_eq!(
            tabs.next_stop_from(Length::from_units(10), false)
                .0
                .position
                .units(),
            250
        );
        assert_eq!(
            tabs.next_stop_from(Length::from_units(10), false).0.kind,
            TabKind::Right
        );
        assert_eq!(
            tabs.next_stop_from(Length::from_units(250), false)
                .0
                .position
                .units(),
            300
        );
        assert_eq!(
            tabs.next_stop_from(Length::from_units(-5), false)
                .0
                .position
                .units(),
            250
        );
    }

    #[test]
    fn a_hanging_indent_is_a_stop() {
        let tabs = Tabs::new(
            [stop(500, TabKind::Left)],
            Length::from_units(100),
            Some(Length::from_units(300)),
        );
        assert_eq!(
            tabs.next_stop_from(Length::from_units(120), false)
                .0
                .position
                .units(),
            300
        );
        assert_eq!(
            tabs.next_stop_from(Length::from_units(320), false)
                .0
                .position
                .units(),
            500
        );
        let early = Tabs::new(
            [stop(200, TabKind::Left)],
            Length::from_units(100),
            Some(Length::from_units(300)),
        );
        assert_eq!(
            early
                .next_stop_from(Length::from_units(120), false)
                .0
                .position
                .units(),
            200
        );
        let none = Tabs::new([], Length::from_units(100), Some(Length::from_units(300)));
        assert_eq!(
            none.next_stop_from(Length::from_units(350), false)
                .0
                .position
                .units(),
            400
        );
    }

    #[test]
    fn a_hanging_indent_after_the_custom_stops_competes_with_the_default_stops() {
        let tabs = |stops: &[TabStop], default: i64| {
            Tabs::new(
                stops.iter().copied(),
                Length::from_units(default),
                Some(Length::from_units(300)),
            )
            .with_indent_after_custom_stops()
        };
        let next = |tabs: &Tabs, from: i64| tabs.next_stop_from(Length::from_units(from), false);
        // A custom stop beyond the indent wins over the indent.
        let custom = tabs(&[stop(500, TabKind::Left)], 100);
        assert_eq!(next(&custom, 220).0.position.units(), 500);
        // Without one, the nearer of the indent and the next default stop wins.
        let (stop_at, is_default) = next(&tabs(&[], 250), 220);
        assert_eq!((stop_at.position.units(), is_default), (250, true));
        let (stop_at, is_default) = next(&tabs(&[], 400), 220);
        assert_eq!((stop_at.position.units(), is_default), (300, false));
    }

    #[test]
    fn mode_15_truncates_negative_default_tab_steps_toward_zero() {
        let legacy = Tabs::new([], Length::from_units(720), None);
        let modern = legacy.clone().with_truncated_negative_default_tabs();
        // Exact negative multiples advance by one step before mode 15 and by zero in mode 15+.
        for (from, want_legacy, want_modern) in [
            (-1440, -720, -1440),
            (-1280, -720, -720),
            (-720, 0, -720),
            (-667, 0, 0),
            (0, 720, 720),
            (720, 1440, 1440),
        ] {
            let from = Length::from_units(from);
            assert_eq!(
                (
                    legacy.next_stop_from(from, false).0.position.units(),
                    modern.next_stop_from(from, false).0.position.units(),
                ),
                (want_legacy, want_modern),
            );
        }
    }

    #[test]
    fn shifted_origin_moves_custom_and_default_stops_but_not_hanging_indent() {
        let mut tabs = Tabs::new(
            [stop(720, TabKind::Left), stop(3000, TabKind::Right)],
            Length::from_units(708),
            Some(Length::from_units(2500)),
        );
        tabs.shift_origin(Length::from_units(1763));
        // Custom stops are measured from the shifted origin (1763 + 720 = 2483, 1763 + 3000 = 4763).
        let first = tabs.next_stop_from(Length::from_units(1800), false).0;
        assert_eq!(first.position.units(), 2483);
        assert!(tabs.is_custom(first));
        // Column-relative hanging indent (2500) is NOT shifted and wins between 2483 and 4763.
        let hang = tabs.next_stop_from(Length::from_units(2483), false).0;
        assert_eq!(hang.position.units(), 2500);
        assert!(!tabs.is_custom(hang));
        // Without custom stops, default stops step from origin (1763 + 708 = 2471, + 1416 = 3179).
        let mut plain = Tabs::new([], Length::from_units(708), Some(Length::from_units(714)));
        plain.shift_origin(Length::from_units(1763));
        assert_eq!(
            plain
                .next_stop_from(Length::from_units(2120), false)
                .0
                .position
                .units(),
            2471
        );
        assert_eq!(
            plain
                .next_stop_from(Length::from_units(2483), false)
                .0
                .position
                .units(),
            3179
        );
    }

    #[test]
    fn inclusive_label_tab_matches_exact_custom_or_hanging_stop_only() {
        let at = Length::from_units(360);
        let default = Length::from_units(420);

        let custom = Tabs::new([stop(360, TabKind::Left)], default, None);
        assert_eq!(
            custom.next_stop_from(at, true),
            (stop(360, TabKind::Left), false)
        );
        assert_eq!(
            custom.next_stop_from(at, false),
            (stop(420, TabKind::Left), true)
        );
        assert_eq!(
            custom.next_stop_from(Length::from_units(361), true),
            (stop(420, TabKind::Left), true)
        );

        let hanging = Tabs::new([], default, Some(at));
        assert_eq!(
            hanging.next_stop_from(at, true),
            (stop(360, TabKind::Left), false)
        );
        assert_eq!(
            hanging.next_stop_from(at, false),
            (stop(420, TabKind::Left), true)
        );

        // Exact default stop multiples still advance to the next default stop.
        let default_only = Tabs::new([], default, None);
        assert_eq!(
            default_only.next_stop_from(Length::from_units(840), true),
            (stop(1260, TabKind::Left), true)
        );
    }

    #[test]
    fn default_tab_parts_accumulate_4096th_point_rounding_and_strictly_advance() {
        // 14 twips = 2867.2 parts of 1/4096 pt -> 2867 parts (-0.2/4096 pt per stop).
        let d14 = Tabs::new([], Length::from_twips(14).unwrap(), None).with_default_parts(2_867);
        // Stop 288 lies 288 * 0.2/4096 pt = 0.28125 twips (~357 half-EMUs) below 288 * 14 twips.
        let exact_288 = 288 * 14 * Length::UNITS_PER_TWIP;
        let stop_288 = d14
            .next_stop_from(Length::from_units(exact_288 - 364), false)
            .0
            .position;
        assert_eq!(stop_288.units(), exact_288 - 357);
        // 354 half-EMUs below exact 288 * 14 is already past quantized stop 288, so it jumps to 289.
        let stop_289 = d14
            .next_stop_from(Length::from_units(exact_288 - 354), false)
            .0
            .position;
        assert_eq!(
            stop_289.units(),
            exact_288 + 14 * Length::UNITS_PER_TWIP - 358
        );
        // Consecutive default tabs always advance strictly even when a stop rounds down to half-EMUs.
        let mut at = d14
            .next_stop_from(Length::from_units(406 * 14 * Length::UNITS_PER_TWIP), false)
            .0
            .position;
        for _ in 0..4 {
            let next = d14.next_stop_from(at, false).0.position;
            assert!(next > at);
            at = next;
        }
        assert_eq!(at.units(), 411 * 14 * Length::UNITS_PER_TWIP - 510);

        // 12 twips = 2457.6 parts of 1/4096 pt -> 2458 parts (+0.4/4096 pt per stop).
        let d12 = Tabs::new([], Length::from_twips(12).unwrap(), None).with_default_parts(2_458);
        let stop_700 = d12
            .next_stop_from(
                Length::from_units(699 * 12 * Length::UNITS_PER_TWIP + 6000),
                false,
            )
            .0
            .position;
        assert_eq!(stop_700.units(), 700 * 12 * Length::UNITS_PER_TWIP + 1_736);

        // 15 twips = 3072.0 parts of 1/4096 pt (exact) has zero drift.
        let d15 = Tabs::new([], Length::from_twips(15).unwrap(), None).with_default_parts(3_072);
        let stop_851 = d15
            .next_stop_from(
                Length::from_units(850 * 15 * Length::UNITS_PER_TWIP + 6000),
                false,
            )
            .0
            .position;
        assert_eq!(stop_851.units(), 851 * 15 * Length::UNITS_PER_TWIP);
    }

    #[test]
    fn implicit_decimal_stop_strips_leader_and_handles_explicit_tab_at_default_multiple() {
        let dec = TabStop {
            position: Length::from_units(1440),
            kind: TabKind::Decimal,
            leader: Some('.'),
        };
        let mut tabs = Tabs::new([dec], Length::from_units(720), None).with_implicit_decimal();
        assert_eq!(
            tabs.implicit_decimal_stop(),
            Some(TabStop {
                position: Length::from_units(1440),
                kind: TabKind::Decimal,
                leader: None,
            })
        );
        // At an exact default multiple right after the implicit decimal stop, an explicit tab
        // stays at that position (advance 0); without `at_implicit_decimal` it advances to 2160.
        assert_eq!(
            tabs.next_stop_for_tab(Length::from_units(1440), false, true),
            (stop(1440, TabKind::Left), true)
        );
        assert_eq!(
            tabs.next_stop_for_tab(Length::from_units(1440), false, false),
            (stop(2160, TabKind::Left), true)
        );
        // At a non-default-multiple decimal stop (1000), an explicit tab advances to 1440.
        let non_mult = Tabs::new(
            [stop(1000, TabKind::Decimal)],
            Length::from_units(720),
            None,
        )
        .with_implicit_decimal();
        assert_eq!(
            non_mult.next_stop_for_tab(Length::from_units(1000), false, true),
            (stop(1440, TabKind::Left), true)
        );
        // Origin shifts apply to the implicit decimal stop too.
        tabs.shift_origin(Length::from_units(100));
        assert_eq!(
            tabs.implicit_decimal_stop().map(|s| s.position.units()),
            Some(1540)
        );
    }
}
