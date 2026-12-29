//! The category labels below a plot area where the target's quirk `ChartPlotArea` is
//! `FontLines`. Each label is wrapped at its spaces into lines that fit in its category width,
//! the plot area's width over the number of categories, and each line is centered on its
//! category's middle. When a word of a label is wider than the category width, every label
//! stands on one line turned counterclockwise and its line box ends centered below its
//! category's middle: turned 45 degrees, or 90 degrees where the category width over the square
//! root of two is less than the labels' win line. Labels turned 45 degrees that would pass
//! their categories' middles by more than the room at the frame's left move the plot area's
//! left edge right.

use f_office_paint::{Glyph, GlyphRun, Item, Rgb, Turn};
use f_office_units::{Edges, Length};

use super::downward::DownwardLetters;
use super::labels::ChartText;
use super::order;
use super::wrap::{
    Overwide, SpacedWrap, WrapOutcome, WrapRules, WrappedLines, cut_with_ellipsis,
    trailing_space_shift, truncate_with_ellipsis, wrap_spaced_paragraphs, wrap_text,
};
use super::{LabelLines, category_props};
use crate::chart::{
    CategoryCross, CategoryKind, CategoryLevels, CategoryRotation, ChartGroup, Columns,
    LabelTurnedBy, PlotPlace,
};
use crate::layout::Layout;
use crate::params::{
    CHART_FIRST_LABEL_SHARE, CHART_FLOW_LABEL_REACH, CHART_LINES_OUTER_GAP, CHART_MULTI_LEVEL_PAD,
    CHART_TURNED_LABEL_CUT_SHARE,
};
use crate::props::RunProps;

/// Resolved form, skip interval, and widest upright line width for category labels below a plot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CategoryLayout {
    /// Orientation and per-category rows/widths.
    pub(super) form: CategoryForm,
    /// Interval between drawn category labels (`1` = every category, `n` = indices `0, n, 2n, ...`).
    pub(super) skip: usize,
    /// Per-category width of the widest line of an upright label, zero for a category without a
    /// drawn label, and of a label turned by its flow (`vert`) its whole length; empty for other
    /// turned labels.
    pub(super) upright_widths: Vec<Length>,
    /// Per-category leftward centering shift for upright labels ending in trailing ASCII spaces.
    pub(super) upright_shifts: Vec<Length>,
    /// Per-category text of a label turned 45 degrees that Word cuts short, its kept start and
    /// `'\u{2026}'`, or `None` for a label drawn whole; empty when no label is cut.
    pub(super) turned_cuts: Vec<Option<String>>,
    /// Whether this layout comes from a calendar-stepped `<c:dateAx>` (non-uniform tick mask)
    /// where `skip == 1` visits only non-empty major ticks while spacing spans multiple slots.
    pub(super) stepped_date: bool,
}

impl CategoryLayout {
    /// Extra vertical room beyond one upright line of `lines`.
    pub(super) fn room(&self, lines: LabelLines) -> Option<Length> {
        self.form.room(lines)
    }

    /// The shift to the left of the label of the category `idx` ([`Self::upright_shifts`]).
    pub(super) fn shift(&self, idx: usize) -> Length {
        (self.upright_shifts.get(idx).copied()).unwrap_or(Length::ZERO)
    }

    /// The categories of the labels `names` that show a label, each with the text drawn: every
    /// [`Self::skip`]th one with a name, whose kept start stands for it where Word cuts the
    /// label short ([`Self::turned_cuts`]).
    pub(super) fn shown<'a>(
        &'a self,
        names: &'a [String],
    ) -> impl Iterator<Item = (usize, &'a str)> {
        (names.iter().enumerate().step_by(self.skip.max(1)))
            .filter(|(_, name)| !name.is_empty())
            .map(|(idx, name)| {
                let cut = self.turned_cuts.get(idx).and_then(Option::as_deref);
                (idx, cut.unwrap_or(name))
            })
    }

    /// Left reach of drawn 45-degree labels past `frame.left`.
    pub(super) fn left_reach(&self, span: Length, cross: CategoryCross) -> Option<Length> {
        self.form.left_reach_with_skip(span, self.skip, cross)
    }

    /// How far the right edge of an automatic plot area moves to the left for its category labels
    /// when `skip > 1` or on a calendar-stepped `<c:dateAx>`: half the widest upright line of the
    /// drawn label at the right end, or `diagonal(line)` for a diagonal label, less half of
    /// `share`, the width from the frame's left edge to the plot area's right edge over the number
    /// of categories. It does not count whether that label's category is the last one. Labels
    /// `reversed` from right to left have the first category at the right end. Zero for `skip ==
    /// 1` (unstepped) and for vertical labels, except those turned by their flow ([`Self::flow_reach`]).
    pub(super) fn right_overhang(
        &self,
        share: Length,
        lines: LabelLines,
        reversed: bool,
    ) -> Option<Length> {
        if let Some(reach) = self.flow_reach(reversed)? {
            return Some((reach - share.div_toward_zero(2)).max(Length::ZERO));
        }
        if self.skip <= 1 && !self.stepped_date {
            return Some(Length::ZERO);
        }
        let reach = match &self.form {
            CategoryForm::Upright(_) if self.stepped_date => return Some(Length::ZERO),
            CategoryForm::Upright(_) => self.end_width(reversed).div_toward_zero(2),
            CategoryForm::Diagonal(_) => diagonal(lines.line)?,
            CategoryForm::Vertical(_) | CategoryForm::VerticalWrapped(..) => {
                return Some(Length::ZERO);
            }
        };
        Some((reach - share.div_toward_zero(2)).max(Length::ZERO))
    }
}

impl CategoryLayout {
    /// The width of the drawn label at the right end, or zero without one.
    fn end_width(&self, reversed: bool) -> Length {
        let mut drawn = (self.upright_widths.iter().copied()).filter(|width| *width > Length::ZERO);
        let end = if reversed {
            drawn.next()
        } else {
            drawn.next_back()
        };
        end.unwrap_or(Length::ZERO)
    }

    /// How far right of its category's middle Word counts the label at the right end when the
    /// labels' flow turns them: [`CHART_FLOW_LABEL_REACH`] of its length, as if it ran across the page from there.
    /// `Some(None)` for labels of another form, and `None` when a product overflows.
    #[expect(
        clippy::option_option,
        reason = "an overflow is no answer, and another form is one"
    )]
    fn flow_reach(&self, reversed: bool) -> Option<Option<Length>> {
        let turned = matches!(
            self.form,
            CategoryForm::Vertical(_) | CategoryForm::VerticalWrapped(..)
        );
        if !turned || self.upright_widths.is_empty() {
            return Some(None);
        }
        let (part, whole) = CHART_FLOW_LABEL_REACH;
        let reach = self.end_width(reversed).checked_mul(part)?;
        Some(Some(reach.div_toward_zero(whole)))
    }
}

/// Outcome of wrapping upright category labels at a candidate slot width.
enum UprightWrap {
    /// Every label wrapped cleanly into [`CategoryLayout`].
    Fit(CategoryLayout),
    /// A non-empty word exceeded the slot under [`Overwide::Fail`].
    Wider,
}

/// How Word sets a chart's category labels in their category width.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CategoryForm {
    /// Each label upright, on the lines into which it wraps: the lines of each label, none for
    /// an empty name.
    Upright(Vec<Vec<String>>),
    /// Every label on one line, turned 45 degrees counterclockwise: each label's width, zero
    /// for an empty name.
    Diagonal(Vec<Length>),
    /// Every label on one line, turned 90 degrees counterclockwise: the widest label's width.
    Vertical(Length),
    /// Labels turned 90 degrees counterclockwise and wrapped into side-by-side vertical lines to
    /// fit available vertical room: widest wrapped line across all labels, and each category's
    /// wrapped lines (empty when skipped or unnamed).
    VerticalWrapped(Length, Vec<WrappedLines>),
}

impl CategoryForm {
    /// How far the labels reach below the plot area beyond one upright line of `lines`: a line
    /// for each line beyond the first of the label with the most lines, or for turned labels
    /// the height of the widest label's turned line box less a line.
    pub(super) fn room(&self, lines: LabelLines) -> Option<Length> {
        match self {
            Self::Upright(rows) => {
                let most = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                lines.single_line.checked_mul(i64::try_from(most).ok()? - 1)
            }
            Self::Diagonal(widths) => {
                let widest = widths.iter().copied().max().unwrap_or(Length::ZERO);
                Some((diagonal(widest + lines.line)? - lines.line).max(Length::ZERO))
            }
            Self::Vertical(widest) | Self::VerticalWrapped(widest, _) => {
                Some((*widest - lines.line).max(Length::ZERO))
            }
        }
    }

    /// How far labels turned 45 degrees reach left of the frame's left edge, with the
    /// categories of a plot area `span` wide that starts there: the most by which a label's
    /// width over the square root of two passes its category's middle's distance from the
    /// edge. `None` for labels of another form.
    #[cfg(test)]
    pub(super) fn left_reach(&self, span: Length) -> Option<Length> {
        self.left_reach_with_skip(span, 1, CategoryCross::default())
    }

    /// How far drawn labels (`idx % skip == 0`) turned 45 degrees reach left of the frame's left
    /// edge, with the categories of a plot area `span` wide that starts there. `None` for labels
    /// of another form.
    pub(super) fn left_reach_with_skip(
        &self,
        span: Length,
        skip: usize,
        cross: CategoryCross,
    ) -> Option<Length> {
        let Self::Diagonal(widths) = self else {
            return None;
        };
        let step = skip.max(1);
        let count = i64::try_from(widths.len()).ok()?.max(1);
        let mut reach: Option<Length> = None;
        for (idx, width) in widths.iter().enumerate() {
            if idx % step != 0 || *width <= Length::ZERO {
                continue;
            }
            let index = i64::try_from(idx).ok()?;
            let middle = super::areas::category_offset(span, count, index, cross)?;
            let past = diagonal(*width)? - middle;
            reach = Some(reach.map_or(past, |reach| reach.max(past)));
        }
        reach
    }
}

/// Single-line unwrapped upright rows for every drawn non-empty category (`idx % skip == 0`),
/// used when multi-line wrapped upright labels exceed the room below a manual `inner` plot area.
fn single_line_upright(names: &[String], skip: usize) -> CategoryForm {
    let step = skip.max(1);
    let rows = names
        .iter()
        .enumerate()
        .map(|(idx, name)| {
            if idx % step == 0 && !name.is_empty() {
                vec![name.trim_end_matches(' ').to_owned()]
            } else {
                Vec::new()
            }
        })
        .collect();
    CategoryForm::Upright(rows)
}

/// The interval of the labels of `count` categories, each `width` wide, without a written
/// interval: the smallest at which the drawn labels, each taking `room` along the axis, find
/// place side by side on the whole axis. `None` when `width <= 0`.
fn auto_skip(width: Length, room: Length, count: usize) -> Option<usize> {
    if width <= Length::ZERO {
        return None;
    }
    let span = width.checked_mul(i64::try_from(count).ok()?)?;
    let most = usize::try_from(span.units() / room.units().max(1)).ok()?;
    Some(count.div_ceil(most.max(1)).max(1))
}

/// Whether multi-line upright or turned (45° or 90°) category labels are allowed for `chart`.
const fn allows_multiline_or_turned(chart: &Columns) -> bool {
    match chart.plot_place {
        PlotPlace::Automatic => true,
        PlotPlace::Manual(layout) => layout.inner,
        PlotPlace::Other => false,
    }
}

/// The room that a turned label of `chart` takes beside the next one: its win line `line`, and
/// for dates in a format without a space [`CHART_FIRST_LABEL_SHARE`] of it.
fn turned_line(chart: &Columns, line: Length) -> Option<Length> {
    if chart.axis_forms.category_kind != CategoryKind::UnspacedDates {
        return Some(line);
    }
    let (part, whole) = CHART_FIRST_LABEL_SHARE;
    Some(line.checked_mul(part)?.div_toward_zero(whole))
}

/// Outcome of computing the vertical height cap for `-90°` category labels.
enum VerticalCap {
    /// Single-line vertical labels already satisfy the plot area's limit.
    Fits,
    /// Wrap vertical labels into lines of height at most this cap.
    WrapAt(Length),
}

/// Minimum positive slot stride between consecutive major ticks of a calendar-stepped `<c:dateAx>`
/// whose tick mask already emptied non-tick labels (`category_label_skip` is `None`).
fn date_tick_stride(chart: &Columns) -> Option<usize> {
    if chart.axis_forms.category_label_skip.is_some() || chart.date_major_ticks.len() < 2 {
        return None;
    }
    chart
        .date_major_ticks
        .windows(2)
        .filter_map(|pair| {
            let [a, b] = *pair else { return None };
            let gap = b.checked_sub(a)?;
            (gap > 1).then_some(gap)
        })
        .min()
}

impl Layout<'_> {
    /// Overhang past `plot.left` or `plot.right` for a `midCat` axis edge where category
    /// `edge_idx` is centered directly on that plot edge: half of its widest wrapped upright
    /// line, half of `lines.line` for vertical labels, or `diagonal(lines.line)` on the right
    /// edge for diagonal labels (diagonal left reach is handled by `CategoryLayout::left_reach`).
    pub(super) fn mid_cat_edge_overhang(
        &mut self,
        chart: &Columns,
        layout: Option<&CategoryLayout>,
        lines: LabelLines,
        edge_idx: usize,
        is_right: bool,
    ) -> Option<Length> {
        let layout = layout?;
        let names = chart.category_names.as_ref()?;
        if edge_idx >= names.len() {
            return Some(Length::ZERO);
        }
        if !edge_idx.is_multiple_of(layout.skip.max(1)) {
            return Some(Length::ZERO);
        }
        match &layout.form {
            CategoryForm::Upright(rows) => {
                let edge_rows = rows.get(edge_idx)?;
                let props = category_props(chart, chart.label_size);
                let mut widest = Length::ZERO;
                for row in edge_rows {
                    widest = widest.max(self.chart_text(&props, row)?.width());
                }
                Some(widest.div_toward_zero(2))
            }
            CategoryForm::Diagonal(_) if is_right => diagonal(lines.line),
            CategoryForm::Diagonal(_) => Some(Length::ZERO),
            CategoryForm::Vertical(_) | CategoryForm::VerticalWrapped(..) => {
                Some(lines.line.div_toward_zero(2))
            }
        }
    }

    /// The form and skip interval of the category labels of `chart` below a plot area `span` wide
    /// in `frame` ([`Self::category_form`] in the category width, the span over the number of
    /// categories). `None` for horizontal bars and scatter charts, whose labels below are
    /// values, for a chart without cached category names, and for labels turned 90 degrees that
    /// do not fit ([`Self::fit_vertical_layout`]). Below an automatic plot area, labels turned 45
    /// degrees whose turned line box (the label's width and its win line together over the
    /// square root of two) is taller than half of [`Layout::diagonal_label_height`] are cut short
    /// to the width whose box is that tall ([`Self::cut_diagonal_labels`]). Beside a manual plot
    /// area, where that limit is not known, labels turned 45 degrees whose room below the plot
    /// area is more than [`CHART_TURNED_LABEL_CUT_SHARE`] of the frame's height give `None`.
    pub(super) fn below_form(
        &mut self,
        chart: &Columns,
        span: Length,
        frame: Edges<Length>,
    ) -> Option<CategoryLayout> {
        self.below_form_at(chart, span, frame, None)
    }

    /// Like [`Self::below_form`], optionally taking an explicit category-axis `anchor` below which
    /// manual inner vertical labels are wrapped.
    pub(super) fn below_form_at(
        &mut self,
        chart: &Columns,
        span: Length,
        frame: Edges<Length>,
        anchor: Option<Length>,
    ) -> Option<CategoryLayout> {
        let (layout, width, lines) = self.unfitted_form(chart, span)?;
        if matches!(layout.form, CategoryForm::Upright(_)) {
            return Some(layout);
        }
        if let CategoryForm::Vertical(widest) = layout.form {
            return self.fit_vertical_layout(
                chart,
                layout,
                (widest, width, lines),
                (frame, anchor),
            );
        }
        self.fit_diagonal_layout(chart, layout, lines, (frame, anchor))
    }

    /// The form of the category labels of `chart` below a plot area `span` wide before turned
    /// labels are cut or wrapped, with the category width and the labels' lines.
    fn unfitted_form(
        &mut self,
        chart: &Columns,
        span: Length,
    ) -> Option<(CategoryLayout, Length, LabelLines)> {
        let (
            ChartGroup::Columns { .. }
            | ChartGroup::Columns3D { .. }
            | ChartGroup::Scene3D(_)
            | ChartGroup::Lines { .. }
            | ChartGroup::Areas { .. }
            | ChartGroup::Combo { .. },
            Some(names),
        ) = (&chart.group, &chart.category_names)
        else {
            return None;
        };
        let lines = self.label_lines(chart)?;
        let cross = chart.category_cross();
        let count = i64::try_from(names.len()).ok()?.max(1);
        let width = if cross.any_mid() && count > 1 {
            let halves = (count - 1)
                .checked_mul(2)?
                .checked_add(i64::from(!cross.start_mid) + i64::from(!cross.end_mid))?;
            span.checked_mul(2)?.div_toward_zero(halves)
        } else {
            span.div_toward_zero(count)
        };
        let layout = self.category_form(chart, width, lines.line)?;
        Some((layout, width, lines))
    }

    /// The labels turned 45 degrees of `layout` below `chart`'s plot area in `frame`. Below an
    /// automatic plot area, they are cut short ([`Self::cut_diagonal_labels`]) to the width whose
    /// turned line box is half of [`Layout::diagonal_label_height`]. Below a manual `inner` plot
    /// area, they are cut short to the width whose turned line box fits the smaller of the room
    /// below the labels' start and [`CHART_TURNED_LABEL_CUT_SHARE`] of the frame's height, less
    /// the top label gap with the labels' written distance ([`Self::label_offset_shift`]) and
    /// [`CHART_LINES_OUTER_GAP`], returning `None` when that limit is not
    /// positive or for an `outer` manual plot area. The labels start at the category axis
    /// `anchor` where it crosses inside the plot area, and else at the manual plot area's bottom,
    /// as below 3-D columns, whose front stands above it.
    fn fit_diagonal_layout(
        &mut self,
        chart: &Columns,
        layout: CategoryLayout,
        lines: LabelLines,
        (frame, anchor): (Edges<Length>, Option<Length>),
    ) -> Option<CategoryLayout> {
        let limit = match chart.plot_place {
            PlotPlace::Automatic => {
                let half = self.diagonal_label_height(chart, frame)?.div_toward_zero(2);
                square_diagonal(half)? - lines.line
            }
            PlotPlace::Manual(ml) if ml.inner => {
                let manual_bottom = self.resolve_plot_box(chart, ml.edges, frame)?.bottom;
                let (part, whole) = CHART_TURNED_LABEL_CUT_SHARE;
                let half_frame = (frame.bottom - frame.top)
                    .checked_mul(part)?
                    .div_toward_zero(whole);
                let flat = !matches!(
                    chart.group,
                    ChartGroup::Columns3D { .. } | ChartGroup::Scene3D(_)
                );
                let start = anchor
                    .filter(|_| flat)
                    .map_or(manual_bottom, |anchor| anchor.min(manual_bottom));
                let avail = (frame.bottom - start).min(half_frame);
                let start = lines.category_start()? + self.label_offset_shift(chart)?;
                let cap = avail - start - CHART_LINES_OUTER_GAP;
                if cap <= Length::ZERO {
                    return None;
                }
                let limit = square_diagonal(cap)? - lines.line;
                if limit <= Length::ZERO {
                    return None;
                }
                limit
            }
            PlotPlace::Manual(_) | PlotPlace::Other => return None,
        };
        self.cut_diagonal_labels(chart, layout, limit)
    }

    /// The labels turned 45 degrees of `layout` cut short to the width `limit`: each drawn label
    /// wider than `limit` keeps the longest start whose width with `'\u{2026}'` is at most
    /// `limit` ([`cut_with_ellipsis`]). The form keeps the width of each kept start without the
    /// ellipsis, which places the label and takes its room, and the layout the text with it.
    fn cut_diagonal_labels(
        &mut self,
        chart: &Columns,
        mut layout: CategoryLayout,
        limit: Length,
    ) -> Option<CategoryLayout> {
        let CategoryForm::Diagonal(widths) = &mut layout.form else {
            return Some(layout);
        };
        if widths.iter().all(|width| *width <= limit) {
            return Some(layout);
        }
        let props = category_props(chart, chart.label_size);
        let names = chart.category_names.as_ref()?;
        let mut cuts = vec![None; widths.len()];
        for ((width, cut), name) in widths.iter_mut().zip(&mut cuts).zip(names) {
            if *width <= limit {
                continue;
            }
            let text = cut_with_ellipsis(name, limit, |text| {
                self.chart_text(&props, text).map(|shaped| shaped.width())
            })?;
            let kept = text.strip_suffix('\u{2026}').unwrap_or(&text);
            *width = if kept.is_empty() {
                Length::ZERO
            } else {
                self.chart_text(&props, kept)?.width()
            };
            *cut = Some(text);
        }
        layout.turned_cuts = cuts;
        Some(layout)
    }

    /// Keeps single-line vertical category labels when they fit their vertical cap, or wraps them
    /// into side-by-side vertical lines (with slot-width line cap and ellipsis) when taller.
    fn fit_vertical_layout(
        &mut self,
        chart: &Columns,
        mut layout: CategoryLayout,
        (widest, width, lines): (Length, Length, LabelLines),
        (frame, anchor): (Edges<Length>, Option<Length>),
    ) -> Option<CategoryLayout> {
        let VerticalCap::WrapAt(cap) =
            self.vertical_label_cap(chart, &layout, (lines, frame, anchor))?
        else {
            return Some(layout);
        };
        if widest <= cap {
            return Some(layout);
        }
        if cap <= Length::ZERO {
            return None;
        }
        let eff_slot = width.checked_mul(i64::try_from(layout.skip.max(1)).ok()?)?;
        let max_lines = usize::try_from(eff_slot.units() / lines.single_line.units().max(1))
            .ok()?
            .max(1);
        let (wrapped_max, rows) =
            self.wrap_vertical_categories(chart, cap, (layout.skip, max_lines))?;
        layout.form = CategoryForm::VerticalWrapped(wrapped_max, rows);
        Some(layout)
    }

    /// Vertical height cap for wrapping `-90°` category labels, or `None` when unsupported or
    /// arithmetic fails.
    fn vertical_label_cap(
        &mut self,
        chart: &Columns,
        layout: &CategoryLayout,
        (lines, frame, anchor): (LabelLines, Edges<Length>, Option<Length>),
    ) -> Option<VerticalCap> {
        match chart.plot_place {
            PlotPlace::Manual(ml) if ml.inner => {
                let top_anchor = match anchor {
                    Some(y) => y,
                    None => self.resolve_plot_box(chart, ml.edges, frame)?.bottom,
                };
                let cap =
                    frame.bottom - top_anchor - lines.category_start()? - CHART_LINES_OUTER_GAP;
                Some(VerticalCap::WrapAt(cap))
            }
            PlotPlace::Automatic => self.auto_vertical_label_cap(chart, layout, lines, frame),
            PlotPlace::Manual(_) | PlotPlace::Other => None,
        }
    }

    /// Vertical height cap for `-90°` category labels below an automatic plot area:
    /// [`VerticalCap::Fits`] when single-line labels already satisfy
    /// [`CHART_TURNED_LABEL_CUT_SHARE`] of the frame height, otherwise half the available height
    /// below `plot.top` (and above any bottom legend) less the top label gap.
    fn auto_vertical_label_cap(
        &mut self,
        chart: &Columns,
        layout: &CategoryLayout,
        lines: LabelLines,
        frame: Edges<Length>,
    ) -> Option<VerticalCap> {
        let room = self.below_base(chart)?
            + layout.room(lines)?
            + self.legend_bottom(chart, lines, frame)?;
        let (part, whole) = CHART_TURNED_LABEL_CUT_SHARE;
        let limit = (frame.bottom - frame.top).checked_mul(part)?;
        if room.checked_mul(whole)? <= limit {
            return Some(VerticalCap::Fits);
        }
        let plot_top = self.auto_plot_top(chart, lines, frame)?;
        let bottom_legend =
            (self.legend_bottom(chart, lines, frame)? + lines.legend_room()?).max(Length::ZERO);
        let avail = frame.bottom - plot_top - bottom_legend;
        let cap = avail.checked_mul(part)?.div_toward_zero(whole) - lines.category_start()?;
        Some(VerticalCap::WrapAt(cap))
    }

    /// Top edge of an automatic plot area, accounting for chart title and non-overlay top legend.
    fn auto_plot_top(
        &mut self,
        chart: &Columns,
        lines: LabelLines,
        frame: Edges<Length>,
    ) -> Option<Length> {
        let sides = self.plot_side_lines(chart, lines)?;
        let mut plot_top = frame.top + self.title_room(chart, sides, frame)?;
        if chart.legend_reserves_room() && chart.legend == Some(crate::chart::LegendPlace::Top) {
            let legend = self.legend_lines(chart)?;
            plot_top += self.horizontal_legend_room(chart, legend, frame)?;
        }
        Some(plot_top)
    }

    /// Wraps every drawn category label of `chart` into vertical lines of height at most `cap`,
    /// truncating to `max_lines` with `'…'` when a label needs more lines than its band holds.
    fn wrap_vertical_categories(
        &mut self,
        chart: &Columns,
        cap: Length,
        (skip, max_lines): (usize, usize),
    ) -> Option<(Length, Vec<WrappedLines>)> {
        let names = chart.category_names.as_ref()?;
        let props = category_props(chart, chart.label_size);
        let step = skip.max(1);
        let mut rows = Vec::with_capacity(names.len());
        let mut widest = Length::ZERO;
        for (idx, name) in names.iter().enumerate() {
            if idx % step != 0 || name.is_empty() {
                rows.push(WrappedLines::default());
                continue;
            }
            let WrapOutcome::Lines(mut wrapped) =
                wrap_text(name, cap, WrapRules::VERTICAL_CATEGORY, |text| {
                    self.category_text(chart, &props, text)
                        .map(|shaped| shaped.width())
                })?
            else {
                return None;
            };
            truncate_with_ellipsis(&mut wrapped, max_lines, cap, |text| {
                self.category_text(chart, &props, text)
                    .map(|shaped| shaped.width())
            })?;
            widest = widest.max(wrapped.widest);
            rows.push(wrapped);
        }
        Some((widest, rows))
    }

    /// Resolves orientation, wrapped lines/widths, and label skip interval for `chart` in a
    /// single-category `width` with label win line `line`.
    fn category_form(
        &mut self,
        chart: &Columns,
        width: Length,
        line: Length,
    ) -> Option<CategoryLayout> {
        let explicit_skip = chart
            .axis_forms
            .category_label_skip
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n >= 1);
        match chart.axis_forms.category_rotation {
            CategoryRotation::Upright => {
                let skip = match explicit_skip {
                    Some(skip) => skip,
                    None => self.upright_skip(chart, width)?,
                };
                self.forced_upright_layout(chart, width, skip)
            }
            CategoryRotation::Diagonal => {
                self.forced_turned_layout(chart, width, line, explicit_skip, false)
            }
            CategoryRotation::Vertical | CategoryRotation::Downward | CategoryRotation::Stacked => {
                self.forced_turned_layout(chart, width, line, explicit_skip, true)
            }
            CategoryRotation::Auto => self.auto_category_layout(chart, width, line, explicit_skip),
        }
    }

    /// Automatic orientation and skip interval: tries upright wrapping in `base_skip * width`;
    /// falls back to turned labels ([`Self::auto_turned_layout`]) when a word overflows or the
    /// first of its date labels has too little room ([`Self::first_date_fits`]).
    fn auto_category_layout(
        &mut self,
        chart: &Columns,
        width: Length,
        line: Length,
        explicit_skip: Option<usize>,
    ) -> Option<CategoryLayout> {
        let date_stride = date_tick_stride(chart);
        let base_skip = explicit_skip.unwrap_or(1);
        let slot_stride = date_stride.unwrap_or(base_skip);
        let slot = width.checked_mul(i64::try_from(slot_stride).ok()?)?;
        if !self.first_date_fits(chart, slot)? {
            return self.auto_turned_layout(chart, width, line, explicit_skip);
        }
        match self.wrap_upright_rows(chart, slot, base_skip, Overwide::Fail)? {
            UprightWrap::Fit(mut layout) => {
                layout.stepped_date = date_stride.is_some();
                Some(layout)
            }
            UprightWrap::Wider => self.auto_turned_layout(chart, width, line, explicit_skip),
        }
    }

    /// Whether `slot` is at least [`CHART_FIRST_LABEL_SHARE`] of the width of the first label of
    /// `chart`'s dates in a format without a space. True for a chart with other categories.
    fn first_date_fits(&mut self, chart: &Columns, slot: Length) -> Option<bool> {
        let first = (chart.category_names.iter().flatten()).find(|name| !name.is_empty());
        let Some(first) =
            first.filter(|_| chart.axis_forms.category_kind == CategoryKind::UnspacedDates)
        else {
            return Some(true);
        };
        let props = category_props(chart, chart.label_size);
        let width = self.chart_text(&props, first)?.width();
        let (part, whole) = CHART_FIRST_LABEL_SHARE;
        Some(width.checked_mul(part)? <= slot.checked_mul(whole)?)
    }

    /// Turned fallback for automatic category labels when a word overflows its upright slot. A
    /// free interval gives the labels [`turned_line`] side by side; a given one stands as it is.
    fn auto_turned_layout(
        &mut self,
        chart: &Columns,
        width: Length,
        line: Length,
        explicit_skip: Option<usize>,
    ) -> Option<CategoryLayout> {
        let beside = turned_line(chart, line)?;
        let date_stride = date_tick_stride(chart);
        let (skip, eff_stride) = match (explicit_skip, date_stride) {
            (Some(n), _) => (n, n),
            (None, Some(stride)) => (1, stride),
            (None, None) => {
                let auto = auto_skip(width, beside, chart.category_names.as_ref()?.len())?;
                (auto, auto)
            }
        };
        if !allows_multiline_or_turned(chart) {
            return None;
        }
        let eff_slot = width.checked_mul(i64::try_from(eff_stride).ok()?)?;
        let form = self.turned_form(chart, eff_slot, (line, beside), skip)?;
        Some(CategoryLayout {
            form,
            skip,
            upright_widths: Vec::new(),
            upright_shifts: Vec::new(),
            turned_cuts: Vec::new(),
            stepped_date: date_stride.is_some(),
        })
    }

    /// The interval of labels that a written rotation of 0 keeps upright, without a written
    /// interval: the smallest at which the drawn labels, each as wide as the widest word of all
    /// the labels, also of those that the interval leaves out, find room side by side along the
    /// whole axis of categories `width` wide. 1 on a date axis whose major unit already chose
    /// the labels.
    fn upright_skip(&mut self, chart: &Columns, width: Length) -> Option<usize> {
        let names = chart.category_names.as_ref()?;
        if date_tick_stride(chart).is_some() {
            return Some(1);
        }
        let props = category_props(chart, chart.label_size);
        let mut widest = Length::ZERO;
        for word in names.iter().flat_map(|name| name.split_ascii_whitespace()) {
            widest = widest.max(self.chart_text(&props, word)?.width());
        }
        auto_skip(width, widest, names.len())
    }

    /// Explicit horizontal (`rot="0"`) category layout: keeps every drawn label upright (wrapping
    /// at `\n` and space runs when wider than `skip * width`, keeping single wide words intact).
    fn forced_upright_layout(
        &mut self,
        chart: &Columns,
        width: Length,
        skip: usize,
    ) -> Option<CategoryLayout> {
        let slot = width.checked_mul(i64::try_from(skip).ok()?)?;
        match self.wrap_upright_rows(chart, slot, skip, Overwide::Keep)? {
            UprightWrap::Fit(layout) => Some(layout),
            UprightWrap::Wider => None,
        }
    }

    /// Wraps upright category labels at `skip` under `overwide`. Returns [`UprightWrap::Wider`]
    /// when a word exceeds `slot` under [`Overwide::Fail`], or `None` when text shaping or
    /// placement fails.
    fn wrap_upright_rows(
        &mut self,
        chart: &Columns,
        slot: Length,
        skip: usize,
        overwide: Overwide,
    ) -> Option<UprightWrap> {
        let names = chart.category_names.as_ref()?;
        let props = category_props(chart, chart.label_size);
        let space_w = self.chart_text(&props, " ")?.width();
        let em_w = chart.label_size;
        let mut rows = Vec::with_capacity(names.len());
        let mut shifts = Vec::with_capacity(names.len());
        let mut widths = Vec::with_capacity(names.len());
        for (idx, name) in names.iter().enumerate() {
            if idx % skip != 0 || name.is_empty() {
                rows.push(Vec::new());
                widths.push(Length::ZERO);
                shifts.push(Length::ZERO);
                continue;
            }
            let SpacedWrap::Lines(spaced) = wrap_spaced_paragraphs(name, slot, overwide, |text| {
                self.chart_text(&props, text).map(|shaped| shaped.width())
            })?
            else {
                return Some(UprightWrap::Wider);
            };
            let shift = trailing_space_shift(name, &spaced, space_w, em_w)?;
            widths.push((spaced.iter().map(|line| line.width).max()).unwrap_or(Length::ZERO));
            rows.push(spaced.into_iter().map(|l| l.text).collect());
            shifts.push(shift);
        }
        if !(allows_multiline_or_turned(chart) || rows.iter().all(|lines| lines.len() <= 1)) {
            return None;
        }
        Some(UprightWrap::Fit(CategoryLayout {
            form: CategoryForm::Upright(rows),
            skip,
            upright_widths: widths,
            upright_shifts: shifts,
            turned_cuts: Vec::new(),
            stepped_date: false,
        }))
    }

    /// Explicit diagonal (`rot="-2700000"`) or vertical (`rot="-5400000"`) category layout.
    fn forced_turned_layout(
        &mut self,
        chart: &Columns,
        width: Length,
        line: Length,
        explicit_skip: Option<usize>,
        vertical: bool,
    ) -> Option<CategoryLayout> {
        let skip = if let Some(skip) = explicit_skip {
            skip
        } else {
            // A line turned by 45 degrees takes the square root of two of its height.
            let room = if vertical { line } else { diagonal(line)? * 2 };
            auto_skip(width, room, chart.category_names.as_ref()?.len())?
        };
        if !allows_multiline_or_turned(chart) {
            return None;
        }
        let widths = self.measured_category_widths(chart, skip)?;
        let flows = chart.axis_forms.category_turned_by == LabelTurnedBy::Flow;
        let (form, upright_widths) = if vertical {
            let widest = widths.iter().copied().max().unwrap_or(Length::ZERO);
            let lengths = if flows { widths } else { Vec::new() };
            (CategoryForm::Vertical(widest), lengths)
        } else {
            (CategoryForm::Diagonal(widths), Vec::new())
        };
        Some(CategoryLayout {
            form,
            skip,
            upright_widths,
            upright_shifts: Vec::new(),
            turned_cuts: Vec::new(),
            stepped_date: date_tick_stride(chart).is_some(),
        })
    }

    /// Measures widths of drawn categories (`idx % skip == 0`), setting skipped/empty slots to
    /// `Length::ZERO`.
    fn measured_category_widths(&mut self, chart: &Columns, skip: usize) -> Option<Vec<Length>> {
        let props = category_props(chart, chart.label_size);
        let step = skip.max(1);
        let mut widths = Vec::new();
        for (idx, name) in chart.category_names.iter().flatten().enumerate() {
            widths.push(if idx % step != 0 || name.is_empty() {
                Length::ZERO
            } else {
                self.category_text(chart, &props, name)?.width()
            });
        }
        Some(widths)
    }

    /// The turned form of the category labels of `chart` in an effective slot `width` wide, for
    /// labels of a win `line` that take `beside` side by side ([`turned_line`]): by 45 degrees, or
    /// by 90 where the slot width over the square root of two is less than `beside`. `None` when the effective slot is still less than `line`.
    fn turned_form(
        &mut self,
        chart: &Columns,
        width: Length,
        (line, beside): (Length, Length),
        skip: usize,
    ) -> Option<CategoryForm> {
        let widths = self.measured_category_widths(chart, skip)?;
        if width < line {
            None
        } else if diagonal(width)? < beside {
            let widest = widths.iter().copied().max().unwrap_or(Length::ZERO);
            Some(CategoryForm::Vertical(widest))
        } else {
            Some(CategoryForm::Diagonal(widths))
        }
    }

    /// The category labels below (or above when `above` is true) `anchor` in `frame` in their
    /// form ([`Self::below_form`]): upright, each line centered by its width at the label size on
    /// its category's middle, the first line's baseline [`LabelLines::category_baseline`] below
    /// `anchor` (or above `anchor` when `above` is true) and each next line's one single line of
    /// [`Self::drawn_category_lines`] lower;
    /// or turned ([`Self::turned_category`]).
    pub(super) fn category_labels(
        &mut self,
        chart: &Columns,
        (plot, anchor, frame, above): (Edges<Length>, Length, Edges<Length>, bool),
        lines: LabelLines,
    ) -> Option<Vec<Item>> {
        let names = chart.category_names.as_ref()?;
        let count = i64::try_from(names.len()).ok()?;
        let span = plot.right - plot.left;
        let color = self.label_color(chart.category_label_fill.as_ref());
        if let Some(levels) = chart.category_levels.as_ref().filter(|l| l.flattened) {
            return self.flattened_category_labels(chart, levels, (plot, anchor), (color, lines));
        }
        let (layout, drawn) =
            self.drawn_form(chart, names, ((plot.top, span), frame, anchor), lines)?;
        let anchor = self.offset_anchor(chart, anchor, above)?;
        let mut items = Vec::new();
        for (idx, name) in layout.shown(names) {
            let index = i64::try_from(idx).ok()?;
            let middle = super::areas::category_x(
                plot,
                count,
                index,
                chart.category_cross(),
                chart.axis_forms.is_reversed(),
            )?;
            let place = (middle - layout.shift(idx), anchor, drawn, above);
            items.extend(self.category_items(chart, (&layout.form, index, name), color, place)?);
        }
        if !above {
            self.paint_outer_category_levels(
                chart,
                (plot, anchor, layout.room(lines)?),
                (color, lines),
                &mut items,
            )?;
        }
        Some(items)
    }

    /// Where the category labels of `chart` hang from `anchor`: at the distance that the axis
    /// writes ([`Self::label_offset_shift`]), but at `anchor` itself for labels `above` it.
    fn offset_anchor(&mut self, chart: &Columns, anchor: Length, above: bool) -> Option<Length> {
        if above {
            return Some(anchor);
        }
        Some(anchor + self.label_offset_shift(chart)?)
    }

    /// Paints flattened multi-level category labels (`<c:noMultiLvlLbl val="1"/>`): each category
    /// stacks its non-empty level texts from innermost to outermost, stepping by `single_line`,
    /// with no divider lines.
    fn flattened_category_labels(
        &mut self,
        chart: &Columns,
        levels: &CategoryLevels,
        (plot, anchor): (Edges<Length>, Length),
        (color, lines): (Rgb, LabelLines),
    ) -> Option<Vec<Item>> {
        let rows = levels.flattened_rows(chart.categories);
        let count = i64::try_from(rows.len()).ok()?.max(1);
        let span = plot.right - plot.left;
        let first_baseline = anchor + lines.category_baseline()?;
        let mut items = Vec::new();
        for (idx, cat_rows) in rows.iter().enumerate() {
            if cat_rows.is_empty() {
                continue;
            }
            let index = i64::try_from(idx).ok()?;
            let middle = plot.left
                + span
                    .checked_mul(index.checked_mul(2)? + 1)?
                    .div_toward_zero(count * 2);
            for (row, text) in (0_i64..).zip(cat_rows) {
                let down = first_baseline + lines.single_line.checked_mul(row)?;
                items.extend(self.chart_label(chart, text, color, |width| {
                    Some((middle - width.div_toward_zero(2), down))
                })?);
            }
        }
        Some(items)
    }

    /// Paints outer multi-level category rows (`level = 1..L-1`) centered over their spanned
    /// categories and vertical axis divider strokes between group boundaries.
    fn paint_outer_category_levels(
        &mut self,
        chart: &Columns,
        (plot, anchor, inner_room): (Edges<Length>, Length, Length),
        (color, lines): (Rgb, LabelLines),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let Some(levels) = &chart.category_levels else {
            return Some(());
        };
        if levels.levels.len() < 2 {
            return Some(());
        }
        self.paint_outer_level_labels(
            chart,
            levels,
            (plot, anchor, inner_room),
            (color, lines),
            items,
        )?;
        self.paint_outer_level_dividers(chart, levels, (plot, anchor, inner_room), lines, items)
    }

    /// Paints the horizontal outer level text spans below the inner category labels.
    fn paint_outer_level_labels(
        &mut self,
        chart: &Columns,
        levels: &CategoryLevels,
        (plot, anchor, inner_room): (Edges<Length>, Length, Length),
        (color, lines): (Rgb, LabelLines),
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let count = chart.categories;
        let count_i64 = i64::try_from(count).ok()?.max(1);
        let span = plot.right - plot.left;
        let tier_h = multi_level_tier_height(lines);
        let first_baseline = anchor + lines.category_baseline()? + inner_room;
        for level in 1..levels.levels.len() {
            let level_i64 = i64::try_from(level).ok()?;
            let baseline = first_baseline + tier_h.checked_mul(level_i64)?;
            for (start, end, text) in levels.spans(level, count) {
                let start_i64 = i64::try_from(start).ok()?;
                let end_i64 = i64::try_from(end).ok()?;
                let middle = plot.left
                    + span
                        .checked_mul(start_i64 + end_i64)?
                        .div_toward_zero(count_i64 * 2);
                items.extend(self.chart_label(chart, text, color, |width| {
                    Some((middle - width.div_toward_zero(2), baseline))
                })?);
            }
        }
        Some(())
    }

    /// Paints the vertical divider strokes between outer category groups below the plot axis.
    fn paint_outer_level_dividers(
        &mut self,
        chart: &Columns,
        levels: &CategoryLevels,
        (plot, anchor, inner_room): (Edges<Length>, Length, Length),
        lines: LabelLines,
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let count = chart.categories;
        let count_i64 = i64::try_from(count).ok()?.max(1);
        let span = plot.right - plot.left;
        let tier_h = multi_level_tier_height(lines);
        let inner_tier_height = tier_h + inner_room;
        for edge in 0..=count {
            let Some(depth) = levels.boundary_depth(edge, count) else {
                continue;
            };
            let edge_i64 = i64::try_from(edge).ok()?;
            let depth_i64 = i64::try_from(depth).ok()?;
            let x = plot.left + span.checked_mul(edge_i64)?.div_toward_zero(count_i64);
            let bottom = anchor + inner_tier_height + tier_h.checked_mul(depth_i64)?;
            items.extend(self.chart_upright(&chart.axis, (anchor, bottom), x));
        }
        Some(())
    }

    /// Fits upright multi-line category labels inside the room below `anchor` for a manual `inner`
    /// plot area: unwraps them onto a single line when they exceed `frame.bottom - anchor`. Turned
    /// diagonal and vertical labels are already fitted by [`Self::fit_diagonal_layout`] and
    /// [`Self::fit_vertical_layout`].
    pub(super) fn fit_manual_below_layout(
        &mut self,
        chart: &Columns,
        names: &[String],
        mut layout: CategoryLayout,
        (anchor, frame): (Length, Edges<Length>),
        lines: LabelLines,
    ) -> Option<CategoryLayout> {
        if self.manual_below_fits(chart, &layout.form, (anchor, frame), lines)? {
            return Some(layout);
        }
        if !matches!(layout.form, CategoryForm::Upright(_)) {
            return None;
        }
        layout.form = single_line_upright(names, layout.skip);
        layout.upright_shifts.clear();
        Some(layout)
    }

    /// Whether multi-line upright category labels fit below `anchor` inside `frame` for a manual
    /// `inner` plot area.
    fn manual_below_fits(
        &mut self,
        chart: &Columns,
        form: &CategoryForm,
        (anchor, frame): (Length, Edges<Length>),
        lines: LabelLines,
    ) -> Option<bool> {
        if !matches!(chart.plot_place, PlotPlace::Manual(layout) if layout.inner)
            || !matches!(form, CategoryForm::Upright(_))
        {
            return Some(true);
        }
        let extra = form.room(lines)?;
        if extra <= Length::ZERO {
            return Some(true);
        }
        let room = self.below_base(chart)? + extra - lines.legend_room()?;
        Some(room <= frame.bottom - anchor)
    }

    /// The items of the label `name` of the category `index` in the form `form`, in `color`,
    /// below (or above when `above` is true) the category's `middle` and `anchor`.
    pub(super) fn category_items(
        &mut self,
        chart: &Columns,
        (form, index, name): (&CategoryForm, i64, &str),
        color: Rgb,
        (middle, anchor, lines, above): (Length, Length, LabelLines, bool),
    ) -> Option<Vec<Item>> {
        match form {
            CategoryForm::Upright(rows) => {
                let rows = rows.get(usize::try_from(index).ok()?)?;
                let baseline = upright_category_baseline(anchor, rows.len(), lines, above)?;
                self.upright_category(chart, rows, color, (middle, baseline, lines))
            }
            CategoryForm::Diagonal(widths) => {
                let width = *widths.get(usize::try_from(index).ok()?)?;
                self.turned_category(chart, (name, width), color, (middle, anchor, lines))
            }
            CategoryForm::Vertical(_) => {
                self.vertical_category(chart, name, color, (middle, anchor, lines))
            }
            CategoryForm::VerticalWrapped(_, rows) => {
                let rows = rows.get(usize::try_from(index).ok()?)?;
                self.vertical_category_stack(chart, rows, color, (middle, anchor, lines))
            }
        }
    }

    /// The lines of the row of category labels below the plot area: `lines`, the lines of the
    /// category axis' face, with a line as tall as the largest top and the largest descent of
    /// the labels. A label of Arabic or Hebrew letters gives the top and the descent of the
    /// faces that draw it ([`ChartText::heights`]), and every other label those of `lines`. The
    /// top of `lines`, from which the gaps around the row come, stays. The lines of wrapped labels
    /// step by the same height, without the leading of the axis' face. Without such a label the
    /// row has the lines of the face.
    pub(super) fn category_row(
        &mut self,
        chart: &Columns,
        lines: LabelLines,
    ) -> Option<LabelLines> {
        let Some(names) = chart.category_names.as_ref() else {
            return Some(lines);
        };
        let texts: Vec<&str> = names
            .iter()
            .flat_map(|name| name.split('\n'))
            .filter(|text| !text.trim().is_empty())
            .collect();
        let props = category_props(chart, chart.label_size);
        if !texts.iter().any(|text| order::holds_right_to_left(text)) {
            return Some(self.east_asian_row(&props, &texts, lines));
        }
        let mut row: Option<(Length, Length)> = None;
        for text in texts {
            let (top, descent) = match self.chart_text(&props, text).and_then(|t| t.heights) {
                Some(heights) => (heights.top, heights.descent),
                None => (lines.top, lines.line - lines.top),
            };
            row = Some(row.map_or((top, descent), |(most_top, most_descent)| {
                (most_top.max(top), most_descent.max(descent))
            }));
        }
        let (top, descent) = row?;
        Some(LabelLines {
            line: top + descent,
            single_line: top + descent,
            ..lines
        })
    }

    /// The form in which the category labels `names` are drawn below `anchor` in `frame`, along
    /// an axis `span` long of a plot area from `top`, fitted into the room of a manual plot area
    /// ([`Self::fit_manual_below_layout`]), and the lines by which they are drawn
    /// ([`Self::drawn_category_lines`]).
    pub(super) fn drawn_form(
        &mut self,
        chart: &Columns,
        names: &[String],
        ((top, span), frame, anchor): ((Length, Length), Edges<Length>, Length),
        lines: LabelLines,
    ) -> Option<(CategoryLayout, LabelLines)> {
        let layout = match self.moved_diagonal_form(chart, (top, span), (frame, anchor)) {
            Some(whole) => whole,
            None => self.below_form_at(chart, span, frame, Some(anchor))?,
        };
        let layout = self.fit_manual_below_layout(chart, names, layout, (anchor, frame), lines)?;
        let drawn = self.drawn_category_lines(chart, &layout.form, lines)?;
        Some((layout, drawn))
    }

    /// The labels of `chart` turned 45 degrees below a manual plot area from `top` that moved for
    /// them ([`Layout::moved_manual_plot`]) and `span` wide, where its axis at `anchor` leaves them
    /// their room: at most half a line of the value labels less than they take below it.
    fn moved_diagonal_form(
        &mut self,
        chart: &Columns,
        (top, span): (Length, Length),
        (frame, anchor): (Edges<Length>, Length),
    ) -> Option<CategoryLayout> {
        let PlotPlace::Manual(layout) = chart.plot_place else {
            return None;
        };
        if !layout.inner || !crate::layout::decisions::chart_manual_plot_moves(&self.context.quirks)
        {
            return None;
        }
        // A plot area that moved stands above its written place.
        let written = self.resolve_plot_box(chart, layout.edges, frame)?.top;
        if top >= written {
            return None;
        }
        let (whole, half_line) = self.whole_diagonal_form(chart, (top, span), frame)?;
        let room = self.diagonal_room(chart, &whole)?;
        (room - half_line <= frame.bottom - anchor).then_some(whole)
    }

    /// The labels of `chart` turned 45 degrees below a plot area `span` wide that moved for them, and
    /// half a line of its value labels. The labels show whole, or cut to the width whose turned
    /// line box is half of the height from the plot area's `top` to half a line above the frame's
    /// bottom. `None` for labels in another form.
    pub(super) fn whole_diagonal_form(
        &mut self,
        chart: &Columns,
        (top, span): (Length, Length),
        frame: Edges<Length>,
    ) -> Option<(CategoryLayout, Length)> {
        let (layout, _, lines) = self.unfitted_form(chart, span)?;
        if !matches!(layout.form, CategoryForm::Diagonal(_)) {
            return None;
        }
        let half_line = self.plot_side_lines(chart, lines)?.left_half_line();
        let half = (frame.bottom - half_line - top).div_toward_zero(2);
        let limit = square_diagonal(half)? - lines.line;
        Some((self.cut_diagonal_labels(chart, layout, limit)?, half_line))
    }

    /// The room that the labels of `chart` in the layout `layout` take from their axis to the
    /// frame's bottom beside a manual plot area when they are turned 45 degrees, and `None` in
    /// another form: [`CHART_LINES_OUTER_GAP`] and their turned line box.
    pub(super) fn diagonal_room(
        &mut self,
        chart: &Columns,
        layout: &CategoryLayout,
    ) -> Option<Length> {
        if !matches!(layout.form, CategoryForm::Diagonal(_)) {
            return None;
        }
        let lines = self.label_lines(chart)?;
        let below = self.plot_side_lines(chart, lines)?.below;
        let offset = self.label_offset_shift(chart)?;
        let line = CHART_LINES_OUTER_GAP + below.band() + below.top_part() + offset;
        Some(line + layout.form.room(below)?)
    }

    /// The lines by which the category labels in the form `form` are drawn: for upright labels
    /// those of their row ([`Self::category_row`]), so that wrapped labels in East Asian letters
    /// step by the faces that draw them, and else `lines`, those of the category axis' face.
    /// Labels with Arabic or Hebrew letters keep `lines`: how far apart Word puts their wrapped
    /// lines is not known.
    pub(super) fn drawn_category_lines(
        &mut self,
        chart: &Columns,
        form: &CategoryForm,
        lines: LabelLines,
    ) -> Option<LabelLines> {
        let right_to_left =
            (chart.category_names.iter().flatten()).any(|name| order::holds_right_to_left(name));
        if right_to_left || !matches!(form, CategoryForm::Upright(_)) {
            return Some(lines);
        }
        self.category_row(chart, lines)
    }

    /// The lines of a row of the category labels `texts` in the look `props`, none of which holds
    /// Arabic or Hebrew letters: `lines`, or with a label of which a font made for East Asian
    /// text draws a part, a line as tall as the largest top and the largest descent of the faces
    /// that draw them ([`ChartText::east_asian`]), by which their wrapped lines step too.
    fn east_asian_row(
        &mut self,
        props: &RunProps,
        texts: &[&str],
        lines: LabelLines,
    ) -> LabelLines {
        let mut tallest = None;
        for text in texts {
            let own = self.chart_text(props, text).and_then(|t| t.east_asian);
            tallest = match (own, tallest) {
                (Some(own), other) => Some(own.joined(other)),
                (None, other) => other,
            };
        }
        tallest.map_or(lines, |own: super::labels::TextHeights| own.row(lines))
    }

    /// The lines `rows` of an upright category label in `color`, each centered by its width at
    /// the label size on the category's `middle`, the first on the `baseline` and each next
    /// one single line of `lines` lower, which holds the face's external leading.
    fn upright_category(
        &mut self,
        chart: &Columns,
        rows: &[String],
        color: Rgb,
        (middle, baseline, lines): (Length, Length, LabelLines),
    ) -> Option<Vec<Item>> {
        let mut items = Vec::with_capacity(rows.len());
        for (row, text) in (0_i64..).zip(rows) {
            let down = baseline + lines.single_line.checked_mul(row)?;
            items.extend(self.category_label(chart, (text, lines), color, |width| {
                Some((middle - width.div_toward_zero(2), down))
            })?);
        }
        Some(items)
    }

    /// The category label `name` turned 45 degrees counterclockwise, in `color`: its line box,
    /// `width` wide at the label size by a win line of `lines`, turns about the middle of its
    /// end, which lies on the category's `middle` across, and the box's top corner lies where an
    /// upright label's line box starts, [`LabelLines::category_baseline`] less the top below
    /// the plot area's `bottom`. `width` is the text's own width, or for a label cut short the
    /// width of its kept start, whose `'\u{2026}'` then reaches past the end.
    fn turned_category(
        &mut self,
        chart: &Columns,
        (name, width): (&str, Length),
        color: Rgb,
        (middle, bottom, lines): (Length, Length, LabelLines),
    ) -> Option<Vec<Item>> {
        let shaped = self.chart_text(&category_props(chart, chart.label_size), name)?;
        let half = lines.line.div_toward_zero(2);
        let end_middle = bottom + lines.category_start()? + diagonal(half)?;
        // From the end's middle down the glyphs to the baseline, then back along the text.
        let to_baseline = diagonal(lines.top - half)?;
        let along = diagonal(width)?;
        let start = (
            middle + to_baseline - along,
            end_middle + to_baseline + along,
        );
        let part = diagonal_part()?;
        let turn = Turn {
            xx: part,
            yx: -part,
            xy: part,
            yy: part,
        };
        shaped.into_turned_items(start, (turn, color), |reached| {
            diagonal(reached).map(|step| (step, -step))
        })
    }

    /// The category label `name` turned 90 degrees, in `color`, to read upward, or downward where
    /// the axis says so ([`DownwardLetters`]), with its start in place of its end. Its line box,
    /// its width at the label size by a win line of `lines`, is centered across on the
    /// category's `middle`, and its end lies where an upright label's line box starts,
    /// [`LabelLines::category_baseline`] less the top below the plot area's `bottom`.
    fn vertical_category(
        &mut self,
        chart: &Columns,
        name: &str,
        color: Rgb,
        (middle, bottom, lines): (Length, Length, LabelLines),
    ) -> Option<Vec<Item>> {
        let shaped = self.category_text(chart, &category_props(chart, chart.label_size), name)?;
        let half = lines.line.div_toward_zero(2);
        if let Some(letters) = DownwardLetters::of(chart) {
            let start = (
                middle - (lines.top - half),
                bottom + lines.category_start()?,
            );
            let mut items = Vec::new();
            self.push_downward_items(shaped, start, (letters, color), &mut items)?;
            return Some(items);
        }
        let start = (
            middle + lines.top - half,
            bottom + lines.category_start()? + shaped.width(),
        );
        shaped.into_turned_items(start, (UPWARD, color), |reached| {
            Some((Length::ZERO, -reached))
        })
    }

    /// Emits the side-by-side wrapped vertical (`-90°`) lines of one category label, stepping
    /// horizontally by `lines.single_line` centered on `middle` and centering narrower lines
    /// vertically inside `rows.widest` below `bottom` (using each line's pre-ellipsis width so
    /// trailing `'…'` extends upward past `top`, matching Word). Lines that read downward
    /// ([`DownwardLetters`]) step from the right to the left.
    fn vertical_category_stack(
        &mut self,
        chart: &Columns,
        rows: &WrappedLines,
        color: Rgb,
        (middle, bottom, lines): (Length, Length, LabelLines),
    ) -> Option<Vec<Item>> {
        let count = i64::try_from(rows.lines.len()).ok()?;
        let props = category_props(chart, chart.label_size);
        let half = lines.line.div_toward_zero(2);
        let letters = DownwardLetters::of(chart);
        let base_x = match letters {
            Some(_) => middle - (lines.top - half),
            None => middle + lines.top - half,
        };
        let top = bottom + lines.category_start()?;
        let widest = rows.widest - rows.tail;
        let mut items = Vec::with_capacity(rows.lines.len());
        for (row, text) in (0_i64..).zip(&rows.lines) {
            let (shaped, pre_width) = self.stack_line(chart, &props, text)?;
            let across = lines
                .single_line
                .checked_mul(row.checked_mul(2)? - (count - 1))?
                .div_toward_zero(2);
            if let Some(letters) = letters {
                let start = (
                    base_x - across,
                    top + (widest - pre_width).div_toward_zero(2),
                );
                self.push_downward_items(shaped, start, (letters, color), &mut items)?;
                continue;
            }
            let x = base_x + across;
            let y = top + rows.tail + (widest + pre_width).div_toward_zero(2);
            shaped.push_turned_items(
                (x, y),
                (UPWARD, color),
                |reached| Some((Length::ZERO, -reached)),
                &mut items,
            )?;
        }
        Some(items)
    }
}

impl Layout<'_> {
    /// The line `text` of a wrapped vertical label, and its width without the `'\u{2026}'` that ends
    /// a line which Word cuts short.
    fn stack_line(
        &mut self,
        chart: &Columns,
        props: &RunProps,
        text: &str,
    ) -> Option<(ChartText, Length)> {
        let shaped = self.category_text(chart, props, text)?;
        let width = match text.strip_suffix('\u{2026}') {
            Some("") => Length::ZERO,
            Some(bare) => self.category_text(chart, props, bare)?.width(),
            None => shaped.width(),
        };
        Some((shaped, width))
    }
}

/// The turn of a text that reads upward: a quarter turn counterclockwise.
pub(super) const UPWARD: Turn = Turn {
    xx: 0,
    yx: -Turn::SCALE,
    xy: Turn::SCALE,
    yy: 0,
};

/// The turn of a text that reads downward: a quarter turn clockwise.
pub(super) const DOWNWARD: Turn = Turn {
    xx: 0,
    yx: Turn::SCALE,
    xy: -Turn::SCALE,
    yy: 0,
};

impl ChartText {
    /// Appends one rotated [`Item::Glyphs`] per contiguous face run of the text under `turn`, in
    /// `color`, its first glyph's origin at `(x, y)` and each next glyph's moved by `step` of the
    /// advances before it along the turned baseline.
    ///
    /// Text whose baseline runs along neither side of the page, as at 45 degrees, has glyphs
    /// that show no text: Word draws such chart text as glyph outlines without text, and keeps
    /// the text of upright text and of a quarter turn. The glyphs are drawn the same.
    pub(super) fn push_turned_items(
        self,
        (x, y): (Length, Length),
        (turn, color): (Turn, Rgb),
        mut step: impl FnMut(Length) -> Option<(Length, Length)>,
        items: &mut Vec<Item>,
    ) -> Option<()> {
        let keeps_text = turn.xx == 0 || turn.yx == 0;
        let mut reached = self.lead;
        for run in self.runs {
            let mut shown = String::new();
            let mut glyphs = Vec::with_capacity(run.glyphs.len());
            for ((id, text), advance) in run.glyphs.into_iter().zip(run.advances) {
                let (across, down) = step(reached)?;
                let text_start = u32::try_from(shown.len()).ok()?;
                if keeps_text {
                    shown.push_str(&text);
                }
                glyphs.push(Glyph {
                    id,
                    x: x + across,
                    y: y + down,
                    text_start,
                    text_end: u32::try_from(shown.len()).ok()?,
                });
                reached += advance;
            }
            items.push(Item::Glyphs(GlyphRun {
                font: run.font,
                size: run.size,
                color,
                text: shown,
                glyphs,
                outline: None,
                filled: true,
                effect: false,
                turn: Some(turn),
            }));
        }
        Some(())
    }

    /// Returns the rotated glyph run item(s) of the text under `turn`, in `color`.
    pub(super) fn into_turned_items(
        self,
        start: (Length, Length),
        (turn, color): (Turn, Rgb),
        step: impl FnMut(Length) -> Option<(Length, Length)>,
    ) -> Option<Vec<Item>> {
        let mut items = Vec::with_capacity(self.runs.len());
        self.push_turned_items(start, (turn, color), step, &mut items)?;
        Some(items)
    }
}

/// `length` over the square root of two, toward zero: a side of the square whose diagonal it
/// is, the reach across or down of a step of that length at 45 degrees.
pub(super) fn diagonal(length: Length) -> Option<Length> {
    diagonal_units(length.units()).map(Length::from_units)
}

/// The entry of a turn by 45 degrees: [`Turn::SCALE`] over the square root of two, to the
/// nearest millionth, so that the turn keeps the em's height, as a reader of a PDF finds it.
fn diagonal_part() -> Option<i32> {
    let scale = i64::from(Turn::SCALE);
    let side = diagonal_units(scale)?;
    let next = side.checked_mul(2)? + 1;
    let nearest = if next.checked_mul(next)? < scale.checked_mul(scale)?.checked_mul(2)? {
        side + 1
    } else {
        side
    };
    i32::try_from(nearest).ok()
}

/// The diagonal of the square whose side is `side`: `side` times the square root of two, toward
/// zero.
fn square_diagonal(side: Length) -> Option<Length> {
    let units = i128::from(side.units());
    let diagonal = i64::try_from(units.checked_mul(units)?.checked_mul(2)?.isqrt()).ok()?;
    Some(Length::from_units(if units < 0 {
        -diagonal
    } else {
        diagonal
    }))
}

/// `units` over the square root of two, toward zero.
fn diagonal_units(units: i64) -> Option<i64> {
    let square = i128::from(units).checked_mul(i128::from(units))? / 2;
    let side = i64::try_from(square.isqrt()).ok()?;
    Some(if units < 0 { -side } else { side })
}

/// Height of one multi-level category tier below a vertical chart:
/// `win_line + 2 * top_part + CHART_MULTI_LEVEL_PAD` (`0.75 pt`).
pub(super) fn multi_level_tier_height(lines: LabelLines) -> Length {
    lines.line + lines.top_part() + lines.top_part() + CHART_MULTI_LEVEL_PAD
}

/// Extra bottom room below `below_base` for `chart`'s category labels, accounting for multi-level
/// categories (`<c:multiLvlStrRef>`) with `noMultiLvlLbl="0"` or `"1"`.
pub(super) fn multi_level_bottom_extra(
    chart: &Columns,
    inner_room: Length,
    lines: LabelLines,
) -> Option<Length> {
    if chart.group.is_horizontal_bars() {
        return Some(inner_room);
    }
    let Some(levels) = &chart.category_levels else {
        return Some(inner_room);
    };
    if levels.levels.len() < 2 {
        return Some(inner_room);
    }
    if levels.flattened {
        let most = levels
            .flattened_rows(chart.categories)
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(1)
            .max(1);
        let extra = lines
            .single_line
            .checked_mul(i64::try_from(most).ok()? - 1)?;
        return Some(if most > 1 {
            extra - CHART_MULTI_LEVEL_PAD
        } else {
            Length::ZERO
        });
    }
    let tier_h = multi_level_tier_height(lines);
    let extra_tiers = i64::try_from(levels.levels.len() - 1).ok()?;
    Some(inner_room + tier_h.checked_mul(extra_tiers)? - CHART_MULTI_LEVEL_PAD)
}

/// Baseline of the first upright category label line relative to `anchor` (above or below).
fn upright_category_baseline(
    anchor: Length,
    row_count: usize,
    lines: LabelLines,
    above: bool,
) -> Option<Length> {
    if above {
        let last = anchor - lines.category_baseline()? + lines.value_baseline()?.checked_mul(2)?;
        let extra = i64::try_from(row_count.saturating_sub(1)).ok()?;
        Some(last - lines.single_line.checked_mul(extra)?)
    } else {
        Some(anchor + lines.category_baseline()?)
    }
}

#[cfg(test)]
pub(super) fn wrapped_lines(
    text: &str,
    width: Length,
    measure: impl FnMut(&str) -> Option<Length>,
) -> Option<Vec<String>> {
    match wrap_text(text, width, WrapRules::CATEGORY_OR_DATA, measure)? {
        WrapOutcome::Lines(wrapped) => Some(wrapped.lines),
        WrapOutcome::Wider => None,
    }
}
