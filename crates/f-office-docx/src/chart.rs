//! Charts (`c:chart`). Word saves a chart in a chart part (`c:chartSpace`), with the values of
//! its series in caches (`c:numCache`). F-Office reads each chart part whose plot area holds
//! only bar, line, scatter and pie groups into its chart model ([`ChartModel`]), draws the
//! charts of the model's drawn cases ([`Part::of`]), and keeps every other chart as its empty
//! frame.

use f_office_drawingml::color::{DrawColor, SchemeSlot};
use f_office_drawingml::effect::{OuterShadow, ShapeBevel};
use f_office_drawingml::gradient::LinearGradient;
use f_office_drawingml::pattern::PatternFill;
use f_office_drawingml::shape::{CompoundLine, Geometry, ShapeLook};
use f_office_units::scale::{PERCENT, QUARTER_TURN, TENTHS, THOUSANDTHS};
use f_office_units::{Edges, Length};
use f_office_warnings::{Warned, Warnings};
use f_office_xml::enumeration::{Values, own};
use f_office_xml::{Document, NodeId};

use crate::body::{Block, DrawingMut, visit_drawings};
use crate::floating::{Floating, body_insets};
use crate::lengths::KernedSize;
use crate::ns::{A, C, C15, R};
use crate::params::{
    CHART_CORNER_RADIUS, CHART_DATA_LABEL_INSETS, CHART_DOWN_BAR_FILL, CHART_EXPONENT_LIMIT,
    CHART_GAP_WIDTH, CHART_LABEL_OFFSET_MOST, CHART_LARGEST_GAP, CHART_OVERLAP,
    CHART_QUOTIENT_DIGITS, CHART_STYLE_C14_OFFSET, CHART_STYLE_COLUMNS, CHART_STYLE_DARK_TINTS,
    CHART_STYLE_FLAT_ROWS, CHART_STYLE_LINE_TINT, CHART_STYLE_MAX, CHART_STYLE_MINOR_GRID_TINT,
    CHART_STYLE_ROW4_OUTLINE_SHADE, CHART_STYLE_ROW4_PLOT_TINT, CHART_STYLE_ROW5_DARK_TINTS,
    CHART_STYLE_ROW5_PLOT_TINT, CHART_STYLE_SHADE_FLOOR, CHART_STYLE_THEME_STYLE_INDEX,
    CHART_TEXT_SIZE, CHART_TITLE_KERN, CHART_TITLE_TEXT_SCALE, CHART_UP_BAR_FILL, MAX_CHART_POINTS,
};
use crate::props::{EastAsianLanguage, FontRef, SmallCapsForm};
use crate::reader::PartReader;
use crate::reader::settings::PlotRules;
use crate::smartart::Parts;
use crate::warnings::{ChartReason, DrawingMlFeature, DrawingMlWarning};
use inversions::Inversions;

/// Multi-level category labels from `<c:multiLvlStrRef>` when a chart has 2 or more levels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CategoryLevels {
    /// Levels ordered innermost (`levels[0]`) to outermost (`levels[k - 1]`), each of length
    /// equal to the chart's category count, where `Some(text)` marks a label starting at that
    /// category index.
    pub levels: Vec<Vec<Option<String>>>,
    /// Whether `<c:noMultiLvlLbl val="1"/>` flattens the levels into stacked single-level labels
    /// with no divider lines.
    pub flattened: bool,
}

impl CategoryLevels {
    /// Spans `(start, end, text)` of non-empty labels at outer level `level` over `count`
    /// categories. Each non-empty entry at `start` extends until the next entry or `count`.
    #[must_use]
    pub fn spans(&self, level: usize, count: usize) -> Vec<(usize, usize, &str)> {
        let Some(entries) = self.levels.get(level) else {
            return Vec::new();
        };
        let starts: Vec<(usize, &str)> = entries
            .iter()
            .take(count)
            .enumerate()
            .filter_map(|(idx, text)| text.as_deref().map(|s| (idx, s)))
            .collect();
        let mut out = Vec::with_capacity(starts.len());
        for (pos, &(start, text)) in starts.iter().enumerate() {
            let end = starts.get(pos + 1).map_or(count, |&(next, _)| next);
            if !text.is_empty() && end > start {
                out.push((start, end, text));
            }
        }
        out
    }

    /// The highest outer level (`1..levels.len()`) that has a group boundary at category edge
    /// `edge` (`0..=count`), or `None` when no outer level starts at `edge`. Outer edges `0` and
    /// `count` always reach the outermost level `levels.len() - 1`.
    #[must_use]
    pub fn boundary_depth(&self, edge: usize, count: usize) -> Option<usize> {
        if self.levels.len() < 2 {
            return None;
        }
        if edge == 0 || edge == count {
            return Some(self.levels.len() - 1);
        }
        let mut max_level = None;
        for level in 1..self.levels.len() {
            if self
                .levels
                .get(level)
                .and_then(|entries| entries.get(edge))
                .is_some_and(Option::is_some)
            {
                max_level = Some(level);
            }
        }
        max_level
    }

    /// Flattened stacked lines per category for `<c:noMultiLvlLbl val="1"/>`: collects every
    /// non-empty level string at index `i` from innermost to outermost, keeping one trailing
    /// space on the last line for each empty outer level (matching Word's centering of flattened
    /// labels like `"Q2 "`).
    #[must_use]
    pub fn flattened_rows(&self, count: usize) -> Vec<Vec<String>> {
        (0..count)
            .map(|idx| {
                let mut rows: Vec<String> = Vec::new();
                let mut trailing_empty = 0_usize;
                for entries in &self.levels {
                    match entries.get(idx).and_then(Option::as_deref) {
                        Some(text) if !text.is_empty() => {
                            rows.push(text.to_owned());
                            trailing_empty = 0;
                        }
                        _ if !rows.is_empty() => trailing_empty += 1,
                        _ => {}
                    }
                }
                if let Some(last) = rows.last_mut() {
                    for _ in 0..trailing_empty {
                        last.push(' ');
                    }
                }
                rows
            })
            .collect()
    }

    /// Single-line legend label for category `index` across `count` categories: joins each active
    /// level's non-empty label from outermost to innermost with ASCII spaces (e.g. `"2025 Q1"`).
    #[must_use]
    pub fn flattened_name(&self, index: usize, count: usize) -> String {
        let mut parts: Vec<&str> = Vec::with_capacity(self.levels.len());
        for level in (0..self.levels.len()).rev() {
            if level == 0 {
                if let Some(text) = self
                    .levels
                    .first()
                    .and_then(|entries| entries.get(index))
                    .and_then(Option::as_deref)
                    .filter(|s| !s.is_empty())
                {
                    parts.push(text);
                }
            } else if let Some((_, _, text)) = self
                .spans(level, count)
                .into_iter()
                .find(|&(start, end, _)| index >= start && index < end)
            {
                parts.push(text);
            }
        }
        parts.join(" ")
    }
}

/// Per-point variation of a single-series bar, 3-D column, line, or scatter chart whose
/// `<c:varyColors>` is on or omitted (ECMA-376 default `true`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaryPoints {
    /// Style-palette color of each point index (`0..N`) for varying line/scatter markers (and
    /// bare line/scatter segments); empty for bar/column charts whose bar fills live in
    /// [`SeriesFill`].
    pub colors: Vec<DrawColor>,
    /// Whether a bare single-series line or scatter chart also strokes each line segment
    /// `(prev -> k)` and legend line key `k` in `colors[k]`.
    pub vary_line: bool,
    /// Formatted raw data-point labels for the legend when a varied single-series `<c:dateAx>`
    /// expands onto a wider calendar slot grid; empty for regular category/scatter charts.
    pub legend_names: Vec<String>,
}

/// The chart of a drawing: the relationship ID of its part (`r:id` of `c:chart`) and, once the
/// part is read, the chart when F-Office draws its kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chart {
    /// The relationship ID of the chart part.
    pub id: String,
    /// The clustered column chart of the part.
    pub columns: Option<Box<Columns>>,
    /// The shapes over the chart (`c:userShapes`), each with its offset from the top left
    /// corner of the chart's frame, in the order that they are drawn after the chart.
    pub shapes: Parts,
    /// Effective theme merged with this chart part's `themeOverride` relationship
    /// (`word/theme/themeOverride*.xml`, ECMA-376 Part 1, 14.2.8), or `None` when the chart
    /// uses the document's theme unchanged.
    pub theme: Option<Box<crate::styles::Theme>>,
}

/// A clustered column chart (`c:barChart` with `c:barDir val="col"`) with both axes shown, or
/// with the forms of the axes that the target draws ([`AxisForms`]): the drawn case of the
/// chart model, which each target's quirk `ChartPlotArea` draws in its own
/// part (`chart::Part::of`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Columns {
    /// The series in their order, each with its fill and its values.
    pub series: Vec<Series>,
    /// The number of categories.
    pub categories: usize,
    /// What the plot area draws of the series: clustered columns or lines.
    pub group: ChartGroup,
    /// The title, or `None` for a chart whose automatic title is deleted
    /// (`c:autoTitleDeleted`) and that has no title of its own.
    pub title: Option<Title>,
    /// Where the legend stands, or `None` for a chart without a legend.
    pub legend: Option<LegendPlace>,
    /// The box that the legend's entries stand in.
    pub legend_box: LegendBox,
    /// Whether the legend overlays the plot area (`c:overlay val="1"`), reserving no room from an
    /// automatic plot area.
    pub legend_overlay: bool,
    /// The size of the category axis' labels: the size that their own text
    /// sets, else the chart text's ([`ChartText`]).
    pub label_size: Length,
    /// The size of the legend's entries: the size that the legend's own text
    /// sets, else the chart text's.
    pub legend_size: Length,
    /// The size of the value axis' labels: the size that their own text sets,
    /// else the chart text's; [`Self::label_size`] when the value axis is deleted.
    pub value_label_size: Length,
    /// The size of the chart text ([`ChartText`], `c:txPr` of `c:chartSpace`): the
    /// size that it sets, else 10 pt.
    pub text_size: Length,
    /// The font of the chart text: the face that it names, else the theme's body font.
    pub text_font: FontRef,
    /// The font of the value axis' labels (`a:latin` of their `a:defRPr`), the theme's body font
    /// when they name none (or the category axis' font when the value axis is deleted).
    pub font: FontRef,
    /// The font of the category axis' (or scatter x-axis') labels when it differs from
    /// [`Self::font`], or `None` when both axes share [`Self::font`].
    pub category_font: Option<FontRef>,
    /// The face of the complex script text of the category axis' labels (`a:cs` of their
    /// `a:defRPr`, else of the chart text's), or `None` when neither names one.
    pub(crate) category_complex_font: Option<FontRef>,
    /// Bold and italic emphasis of the category axis' and value axis' labels.
    pub axis_styles: AxisStyles,
    /// The line of the value axis' major gridlines (`c:majorGridlines/c:spPr`), or `None`
    /// without them.
    pub gridlines: Option<ShapeLook>,
    /// The line of the value axis' minor gridlines (`c:minorGridlines/c:spPr`), or `None`
    /// without them.
    pub minor_gridlines: Option<ShapeLook>,
    /// The line of the category axis' (or scatter x-axis') major gridlines
    /// (`c:majorGridlines/c:spPr`), or `None` without them.
    pub x_gridlines: Option<ShapeLook>,
    /// The line of a scatter chart's x-axis minor gridlines (`c:minorGridlines/c:spPr`), or
    /// `None` without them.
    pub x_minor_gridlines: Option<ShapeLook>,
    /// The line of the category axis (`c:spPr` of `c:catAx`).
    pub axis: ShapeLook,
    /// The line of the value axis (`c:spPr` of `c:valAx`), which only a target that draws the
    /// style look draws (`PlotRules::draws_style_look`); without a line on the others.
    pub value_axis: ShapeLook,
    /// Major and minor tick marks drawn on the category (or scatter x) and value axes, on a
    /// target that draws the style look.
    pub ticks: ChartTicks,
    /// Where the plot area stands: the automatic place or a manual layout.
    pub plot_place: PlotPlace,
    /// What the value axis sets of its scale.
    pub scale: SetScale,
    /// Where the category axis crosses the value axis (`None` when the target does not draw the
    /// chart's axis crossings, giving `ChartReason::SetCrossing` on `FontLines`).
    pub category_crossing: Option<CategoryCrossing>,
    /// Where the value axis crosses the category axis (`Start`, `Max`, or explicit `At(k)`).
    pub value_crossing: ValueCrossing,
    /// The titles of the axes (`c:title` of `c:catAx` or `c:valAx`).
    pub axis_titles: AxisTitles,
    /// The label format of the value axis' labels: the axis' own, else that of the series'
    /// caches when every series' gives the same, or `None` for a format that the target does
    /// not write.
    pub value_format: Option<LabelFormat>,
    /// The label format of a scatter or bubble chart's x axis (`None` for category charts).
    pub x_format: Option<LabelFormat>,
    /// The text of each category's label, from the first series' categories as
    /// [`category_texts`] reads them, or `None` when they give no text for each category.
    pub category_names: Option<Vec<String>>,
    /// Multi-level category labels (`<c:multiLvlStrRef>`) when the chart has 2+ levels.
    pub category_levels: Option<CategoryLevels>,
    /// The fill of the value axis' labels (`a:solidFill` of their `a:defRPr`), or `None` for
    /// the automatic color.
    pub value_label_fill: Option<DrawColor>,
    /// The fill of the category axis' labels, as for [`Columns::value_label_fill`].
    pub category_label_fill: Option<DrawColor>,
    /// The font of the legend's names (`a:latin` of the legend's `a:defRPr`), the theme's
    /// body font when it names none.
    pub legend_font: FontRef,
    /// The face of the complex script text of the legend's names (`a:cs` of the legend's
    /// `a:defRPr`, else of the chart text's), or `None` when neither names one.
    pub(crate) legend_complex_font: Option<FontRef>,
    /// The fill of the legend's names, as for [`Columns::value_label_fill`].
    pub legend_fill: Option<DrawColor>,
    /// What else the legend's text sets.
    pub legend_text: LegendText,
    /// Whether a series shows data labels in a form that F-Office does not draw
    /// ([`SeriesLabels::Other`]), or data labels of a line chart.
    pub other_labels: bool,
    /// Whether the value axis is deleted and where the category labels stand.
    pub axis_forms: AxisForms,
    /// Secondary right value axis of a combination chart (`valAx` at `axPos="r"`), when its line
    /// group plots on an independent right scale.
    pub secondary_axis: Option<Box<SecondaryValueAxis>>,
    /// Data table (`c:dTable`) drawn beneath the plot area on a target that draws the style look.
    pub data_table: Option<Box<DataTable>>,
    /// The display units of the value axis (`c:dispUnits`), or `None` without them.
    pub display_units: Option<DisplayUnits>,
    /// The unit label of the value axis (`c:dispUnitsLbl`) in a form that F-Office draws, laid
    /// out as an automatic value axis title that stands at the top of the axis
    /// ([`TitleAlong::BelowTop`]), or `None`.
    pub unit_label: Option<Box<AxisTitle>>,
    /// Whether the target's `ChartUnitLabel` quirk enabled drawing the chart's display unit
    /// labels ([`Self::unit_label`] and [`SecondaryValueAxis::unit_label`]).
    pub draw_unit_labels: bool,
    /// Plot area fill and border (`c:spPr` of `c:plotArea`), drawn under `ChartStyleLook::StyleTwo`.
    pub plot_area_look: Option<Box<ShapeLook>>,
    /// The picture that fills the plot area, in place of the fill of [`Self::plot_area_look`].
    pub plot_area_picture: Option<Box<PictureFill>>,
    /// The picture that fills the chart's frame.
    pub area_picture: Option<Box<PictureFill>>,
    /// Legend box fill and border (`c:spPr` of `c:legend`), drawn under `ChartStyleLook::StyleTwo`.
    pub legend_box_look: Option<Box<ShapeLook>>,
    /// Optional explicit `<c:ser><c:spPr><a:ln>` outline for each bar/column series, in series
    /// order, drawn under `ChartStyleLook::StyleTwo`.
    pub series_outlines: Vec<Option<ShapeLook>>,
    /// How each bar series inverts its bars, in series order, on a target that draws the series'
    /// outlines; empty for a chart whose series invert none.
    pub(crate) series_inversions: Vec<Option<Inversions>>,
    /// The outer shadows that each series and its points write ([`SeriesShadows`]), in series
    /// order; empty for a chart whose series write none.
    pub series_shadows: Vec<SeriesShadows>,
    /// 2-D shape bevel overrides (`<a:sp3d><a:bevelT>`) per series and per point; empty when all
    /// series inherit the chart style's theme bevel.
    pub(crate) series_bevels: Vec<SeriesBevels>,
    /// Whether each series (and its points) received an automatic chart-style fill eligible for
    /// theme `a:fillStyleLst` gradients under style rows 2, 3, and 5.
    pub(crate) series_auto_fills: Vec<SeriesAutoFills>,
    /// 1-based `a:fillStyleLst` index (`1..=3`) for style-colored filled chart geometry (`Some(3)`
    /// for Office 2007 style rows 2, 3, and 5), or `None` for flat rows.
    pub(crate) style_fill_index: Option<usize>,
    /// 1-based `a:effectStyleLst` index (`1..=3`) for chart style shadows and bevels (`Some(1)`
    /// for row 1, `Some(2)` for row 2, `Some(3)` for rows 3 and 5), or `None` for rows 0 and 4.
    pub(crate) style_effect_index: Option<usize>,
    /// Per-series resolved error bars (`<c:ser><c:errBars>`), in series order, drawn under
    /// `ChartStyleLook::StyleTwo`.
    pub series_error_bars: Vec<Option<ErrorBars>>,
    /// Per-series resolved trendlines (`<c:ser><c:trendline>`), in series order, drawn under
    /// `ChartStyleLook::StyleTwo`.
    pub(crate) series_trendlines: Vec<Vec<Trendline>>,
    /// Empty category slots prepended on the left of a category chart by `<c:backward>`
    /// (`floor(backward)`). Series values and category labels are shifted right by this count,
    /// while category tick marks start at slot `backward_categories`.
    pub(crate) backward_categories: usize,
    /// Per-series mask of unpopulated calendar slots expanded from a serial numeric `<c:dateAx>`,
    /// used so line series connect across calendar gaps while still breaking on explicit blank
    /// values. Empty for non-date axes.
    pub empty_date_slots: Vec<Vec<bool>>,
    /// Major tick boundary slot indices (`0..=categories`) for a stepped serial numeric
    /// `<c:dateAx>`; empty for regular category axes or unstepped date axes.
    pub date_major_ticks: Vec<usize>,
    /// Per-point variation of a single-series bar, 3-D column, line, or scatter chart whose
    /// `<c:varyColors>` is on or omitted (ECMA-376 default `true`).
    pub vary_points: Option<VaryPoints>,
    /// Whether `<c:dispBlanksAs val="span"/>` connects line/scatter segments across blank points.
    pub span_blanks: BlankSpan,
    /// Whether a scatter or bubble chart's X or Y `<c:valAx>` explicitly sets
    /// `<c:crossBetween val="between"/>`, shifting the axis crossing by `-0.5` in data units.
    pub scatter_cross_between: ScatterCrossBetween,
    /// Optional depth-axis (`<c:serAx>`) label settings for 3-D depth-series and surface charts.
    pub(crate) series_axis: Option<Box<SeriesAxis>>,
}

/// Whether line/scatter segments break at blank points or span across them (`<c:dispBlanksAs>`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlankSpan {
    /// Blank points break the series polyline (`dispBlanksAs="gap"` or `"zero"`).
    #[default]
    Gap,
    /// Blank points are bridged directly (`dispBlanksAs="span"`).
    Span,
}

impl BlankSpan {
    const fn from_blanks(blanks: BlankPoints) -> Self {
        if matches!(blanks, BlankPoints::Span) {
            Self::Span
        } else {
            Self::Gap
        }
    }

    /// Whether blank points are bridged directly by the series polyline.
    #[must_use]
    pub const fn is_span(self) -> bool {
        matches!(self, Self::Span)
    }
}

/// How the axes of a scatter or bubble chart cross: which `<c:valAx>` axes write
/// `<c:crossBetween val="between"/>` (shifting that axis's own crossing along the perpendicular
/// axis by `-0.5` when crossing 0), and where the y axis crosses the x axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScatterCrossBetween {
    /// X-axis (`axPos="b"`) wrote `crossBetween="between"`, shifting the horizontal axis along Y.
    pub x_between: bool,
    /// Y-axis (`axPos="l"`) wrote `crossBetween="between"`, shifting the vertical axis along X.
    pub y_between: bool,
    /// Where the y axis crosses the x axis; [`Columns::category_crossing`] is where the x axis
    /// crosses the y axis.
    pub y_crossing: CategoryCrossing,
}

impl Columns {
    /// The font of the category axis' (or scatter x-axis') labels: [`Self::category_font`] when
    /// it differs from the value axis', else [`Self::font`].
    #[must_use]
    pub(crate) fn category_font(&self) -> &FontRef {
        self.category_font.as_ref().unwrap_or(&self.font)
    }

    /// Whether a value axis of the chart, the value axis or the secondary one, writes display
    /// units.
    #[must_use]
    pub(crate) fn writes_display_units(&self) -> bool {
        self.display_units.is_some()
            || self
                .secondary_axis
                .as_ref()
                .is_some_and(|axis| axis.display_units.is_some())
    }

    /// Whether a value axis of the chart shows its unit's label (`c:dispUnitsLbl`).
    #[must_use]
    pub(crate) fn shows_unit_label(&self) -> bool {
        let shows = |units: Option<DisplayUnits>| units.is_some_and(|units| units.label);
        shows(self.display_units)
            || shows(
                self.secondary_axis
                    .as_ref()
                    .and_then(|axis| axis.display_units),
            )
    }

    /// Whether the chart's legend reserves automatic room along its side of the plot area: false
    /// when `<c:overlay val="1"/>` is set or when a manual legend carries an explicit
    /// `<c:layoutTarget>` (Word stops reserving legend room in both cases).
    #[must_use]
    pub(crate) fn legend_reserves_room(&self) -> bool {
        !self.legend_overlay && !self.legend_box.has_layout_target()
    }

    /// Enables drawing the parsed display unit labels ([`Columns::unit_label`] and
    /// [`SecondaryValueAxis::unit_label`]) on an automatic plot area when every value axis that
    /// shows a unit label has one in a supported form; returns whether every shown unit label
    /// will be drawn.
    pub(crate) fn label_units_at_top(&mut self) -> bool {
        if self.plot_place != PlotPlace::Automatic {
            return false;
        }
        let primary_shows = self.display_units.is_some_and(|units| units.label);
        let secondary_shows = self
            .secondary_axis
            .as_ref()
            .and_then(|axis| axis.display_units)
            .is_some_and(|units| units.label);
        let primary_ok = !primary_shows
            || (matches!(self.axis_titles, AxisTitles::Drawn { .. })
                && !self.group.is_horizontal_bars()
                && self.unit_label.is_some());
        let secondary_ok = !secondary_shows
            || self
                .secondary_axis
                .as_ref()
                .is_some_and(|axis| axis.unit_label.is_some());
        if !(primary_ok && secondary_ok) {
            return false;
        }
        self.draw_unit_labels = primary_shows || secondary_shows;
        true
    }

    /// How category positions align with the plot area's start and end edges
    /// (`<c:valAx><c:crossBetween>`).
    pub(crate) const fn category_cross(&self) -> CategoryCross {
        match self.group {
            ChartGroup::Areas { mid_cat, .. } => CategoryCross::symmetric(mid_cat),
            _ => self.axis_forms.category_cross,
        }
    }

    /// The same chart in the display units of its value axes: the values of each series divided
    /// by the unit of the axis that it stands on ([`Self::on_secondary_axis`]), each axis' set scale divided by its unit, and a crossing
    /// of the category axis at a value divided by the value axis' unit; `None` when a quotient
    /// leaves the range of a [`Decimal`].
    #[must_use]
    pub(crate) fn in_display_units(&self) -> Option<Self> {
        let primary = self.display_units.map(|units| units.unit);
        let secondary = self
            .secondary_axis
            .as_ref()
            .and_then(|axis| axis.display_units)
            .map(|units| units.unit);
        let mut chart = self.clone();
        for index in 0..chart.series.len() {
            let unit = if self.on_secondary_axis(index) {
                secondary
            } else {
                primary
            };
            if let Some(series) = chart.series.get_mut(index) {
                series.divide_by(unit)?;
            }
            chart.divide_series_extras(index, unit)?;
        }
        chart.divide_axes_by(primary, secondary)?;
        Some(chart)
    }

    /// Whether the series `index` stands on the chart's secondary value axis.
    pub(crate) fn on_secondary_axis(&self, index: usize) -> bool {
        self.secondary_axis.is_some()
            && self
                .group
                .secondary_start()
                .is_some_and(|start| (index >= start) != self.group.bars_on_secondary())
    }

    fn divide_series_extras(&mut self, index: usize, unit: Option<Decimal>) -> Option<()> {
        if let Some(Some(eb)) = self.series_error_bars.get_mut(index) {
            eb.divide_by(unit)?;
        }
        if let Some(tls) = self.series_trendlines.get_mut(index) {
            for tl in tls {
                tl.divide_by(unit)?;
            }
        }
        Some(())
    }

    /// Divides the set scale of the value axis and a crossing of the category axis at a value by
    /// the value axis' display unit `primary`, and the set scale of the secondary axis by its
    /// unit `secondary`, each where the axis has one; `None` when a quotient leaves the range of
    /// a [`Decimal`].
    fn divide_axes_by(
        &mut self,
        primary: Option<Decimal>,
        secondary: Option<Decimal>,
    ) -> Option<()> {
        if let Some(unit) = primary {
            self.scale = self.scale.divided_by(unit)?;
            if let Some(CategoryCrossing::At(value)) = &mut self.category_crossing {
                *value = value.divided_by(unit)?;
            }
        }
        if let (Some(unit), Some(axis)) = (secondary, self.secondary_axis.as_mut()) {
            axis.scale = axis.scale.divided_by(unit)?;
        }
        Some(())
    }
}

/// Which border grid lines a chart data table (`c:dTable`) draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DataTableBorders {
    /// Whether interior horizontal gridlines between series rows are drawn (`c:showHorzBorder`).
    pub horz: bool,
    /// Whether interior vertical gridlines between category columns are drawn (`c:showVertBorder`).
    pub vert: bool,
    /// Whether the outer frame and header/stub dividers are drawn (`c:showOutline`).
    pub outline: bool,
}

/// A chart's data table (`c:dTable`, ECMA-376 Part 1, 21.2.2.54) drawn directly beneath the plot
/// area of a column, line, or combination chart on a target that draws the style look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataTable {
    /// Which border grid lines (`c:showHorzBorder`, `c:showVertBorder`, `c:showOutline`) are drawn.
    pub borders: DataTableBorders,
    /// Whether each series row shows its legend key swatch before the series name (`c:showKeys`).
    pub keys: bool,
    /// Border line look (`c:spPr`, defaulting to the chart style's line look).
    pub border: ShapeLook,
    /// Text size (`c:txPr`, defaulting to the chart text size).
    pub text_size: Length,
    /// Text font (`c:txPr`, defaulting to the chart text font).
    pub text_font: FontRef,
    /// Text fill color (`c:txPr`), or `None` for automatic black.
    pub text_fill: Option<DrawColor>,
    /// Whether table text is bold (`b` of `c:txPr`'s `a:defRPr`).
    pub bold: bool,
    /// Whether table text is italic (`i` of `c:txPr`'s `a:defRPr`).
    pub italic: bool,
    /// The capitals of table text (`cap` of `c:txPr`'s `a:defRPr`, else of the chart text's).
    pub caps: TextCaps,
}

/// Secondary right value axis of a combination chart (`c:valAx` at `axPos="r"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecondaryValueAxis {
    /// Explicit scale (`c:min`, `c:max`, `c:majorUnit`).
    pub scale: SetScale,
    /// Label format of the secondary right value axis.
    pub format: LabelFormat,
    /// Label size.
    pub label_size: Length,
    /// Label font of the secondary right value axis.
    pub font: FontRef,
    /// Bold and italic emphasis of the secondary right value axis' labels.
    pub style: AxisTextStyle,
    /// Label fill color, or `None` for automatic black.
    pub label_fill: Option<DrawColor>,
    /// Axis line look (`c:spPr`).
    pub line: ShapeLook,
    /// Major and minor tick marks drawn on the secondary right value axis.
    pub ticks: AxisTicks,
    /// Whether secondary axis labels are hidden (`c:delete val="1"` or `c:tickLblPos val="none"`).
    pub labels_hidden: bool,
    /// The display units of the secondary axis (`c:dispUnits`), or `None` without them.
    pub display_units: Option<DisplayUnits>,
    /// The title of the secondary right value axis (`c:title`), when drawn.
    pub title: Option<AxisTitle>,
    /// The display unit label of the secondary right value axis (`c:dispUnitsLbl`), when parsed
    /// in a supported form.
    pub unit_label: Option<Box<AxisTitle>>,
    /// Major gridlines of the secondary right value axis (`c:majorGridlines/c:spPr`), or `None`.
    pub gridlines: Option<ShapeLook>,
    /// Where the secondary category axis crosses the secondary value axis.
    pub category_crossing: CategoryCrossing,
}

/// Explicit category-axis label orientation from `<c:catAx><c:txPr><a:bodyPr rot="..."/>`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CategoryRotation {
    /// Automatic orientation (attribute omitted or Word's sentinel `-60000000`).
    #[default]
    Auto,
    /// Horizontal upright labels (`rot="0"`).
    Upright,
    /// 45 degrees counterclockwise (`rot="-2700000"`).
    Diagonal,
    /// 90 degrees counterclockwise (`rot="-5400000"`, or `rot="0"` with `vert="vert270"`).
    Vertical,
    /// 90 degrees clockwise (`rot="5400000"`, or `rot="0"` with `vert="vert"`).
    Downward,
    /// 90 degrees clockwise with the East Asian letters upright (`rot="0"` with
    /// `vert="eaVert"`).
    Stacked,
}

/// Which attribute of the `<a:bodyPr>` of the category labels turns them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LabelTurnedBy {
    /// Their rotation (`rot`), or none.
    #[default]
    Rotation,
    /// The flow of their text (`vert`).
    Flow,
}

/// Order of categories along the category axis (`<c:catAx><c:scaling><c:orientation>`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CategoryOrder {
    /// Normal order (`minMax`).
    #[default]
    Normal,
    /// Reversed order (`maxMin`) on a 2-D Cartesian chart under `ChartStyleLook::StyleTwo`,
    /// also moving the perpendicular value axis to the opposite side.
    Reversed,
}

/// Where the first and last categories sit relative to the plot area edges
/// (`<c:valAx><c:crossBetween>`, ECMA-376 Part 1, 21.2.2.38): `false` leaves a half-band margin
/// (`between`), while `true` places that end's category directly on the plot edge (`midCat`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CategoryCross {
    /// Whether the first category sits on the starting plot edge (`midCat`).
    pub start_mid: bool,
    /// Whether the last category sits on the ending plot edge (`midCat`). Equals `start_mid`
    /// when there is no secondary value axis.
    pub end_mid: bool,
}

impl CategoryCross {
    /// Symmetric `midCat` (`true`) or `between` (`false`) on both ends.
    #[must_use]
    pub(crate) const fn symmetric(mid_cat: bool) -> Self {
        Self {
            start_mid: mid_cat,
            end_mid: mid_cat,
        }
    }

    /// Whether either end sits at category midpoints (`midCat`).
    #[must_use]
    pub(crate) const fn any_mid(self) -> bool {
        self.start_mid || self.end_mid
    }

    /// Whether both ends sit at category midpoints (`midCat`).
    #[must_use]
    pub(crate) const fn both_mid(self) -> bool {
        self.start_mid && self.end_mid
    }

    /// Whether the category drawn at `plot.left` sits directly on `plot.left`.
    #[must_use]
    pub(crate) const fn left_mid(self, reversed: bool) -> bool {
        if reversed {
            self.end_mid
        } else {
            self.start_mid
        }
    }

    /// Whether the category drawn at `plot.right` sits directly on `plot.right`.
    #[must_use]
    pub(crate) const fn right_mid(self, reversed: bool) -> bool {
        if reversed {
            self.start_mid
        } else {
            self.end_mid
        }
    }
}

/// The forms of a drawn chart's axes besides both axes shown with their labels next to them,
/// each on a target that draws it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AxisForms {
    /// What the value axis shows of its labels ([`ValueLabels`]).
    pub value_labels: ValueLabels,
    /// Whether the category (or scatter x) axis draws no labels (`c:delete val="1"` or
    /// `c:tickLblPos val="none"`), on a target that draws it (`PlotRules::draws_deleted_axis`):
    /// the plot area takes the room of its labels. When `c:delete val="1"` is set, its line and
    /// tick marks are omitted too.
    pub category_hidden: bool,
    /// Whether the category labels stand at the value axis' lowest value
    /// (`c:tickLblPos val="low"` of `c:catAx`), on a target that draws them
    /// (`PlotRules::draws_low_labels`): below/left of the plot area wherever the category axis
    /// crosses.
    pub low_labels: bool,
    /// Whether the category labels stand at the value axis' highest value
    /// (`c:tickLblPos val="high"` of `c:catAx`), above/right of the plot area.
    pub high_labels: bool,
    /// Explicit category label interval (`c:tickLblSkip` on `c:catAx`, `>= 1`), or `None` for
    /// automatic spacing.
    pub category_label_skip: Option<u32>,
    /// What the category labels are.
    pub category_kind: CategoryKind,
    /// Explicit category label orientation from `<c:catAx><c:txPr><a:bodyPr rot="..."/>`.
    pub category_rotation: CategoryRotation,
    /// What turns the category labels.
    pub category_turned_by: LabelTurnedBy,
    /// The distance of the category labels from their axis (`c:lblOffset`), in hundredths of the
    /// default distance, or `None` for the default.
    pub category_label_offset: Option<i64>,
    /// Category axis ordering (`Normal` for `minMax`, `Reversed` for `maxMin`).
    pub category_order: CategoryOrder,
    /// Category alignment at the plot area's start and end edges (`<c:valAx><c:crossBetween>`).
    pub category_cross: CategoryCross,
}

/// What the category labels of a drawn chart are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CategoryKind {
    /// Texts, numbers, dates in a format with a space, or none.
    #[default]
    Other,
    /// Dates of a date axis (`c:dateAx`) in a format without a space, such as `mmm-yy`, whose
    /// first label decides whether the labels stand level.
    UnspacedDates,
}

/// What a drawn chart's value axis shows of its labels, on a target that draws a value axis
/// without them (`PlotRules::draws_deleted_axis`): where it draws none, the plot area takes the
/// room of the labels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ValueLabels {
    /// The labels stand next to the axis (`c:tickLblPos val="nextTo"`).
    #[default]
    Shown,
    /// The labels stand at the low end of the category axis (`c:tickLblPos val="low"`).
    Low,
    /// The labels stand at the high end of the category axis (`c:tickLblPos val="high"`).
    High,
    /// The labels are none (`c:tickLblPos val="none"` on `c:valAx`), and the axis keeps its
    /// line and tick marks.
    Hidden,
    /// The axis is deleted (`c:delete val="1"` on `c:valAx`): no labels, no line and no tick
    /// marks.
    Deleted,
}

impl ValueLabels {
    /// Whether the value axis draws no labels, hidden or deleted.
    #[must_use]
    pub const fn absent(self) -> bool {
        matches!(self, Self::Hidden | Self::Deleted)
    }
}

impl AxisForms {
    /// Whether categories run in reversed (`maxMin`) order.
    #[must_use]
    pub const fn is_reversed(self) -> bool {
        matches!(self.category_order, CategoryOrder::Reversed)
    }
}

/// Where the category axis crosses the value axis on a target that draws explicit crossings, and
/// where each axis of a scatter or bubble chart crosses the other one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CategoryCrossing {
    /// At zero, clamped to `[low, high]` (`c:crosses val="autoZero"`).
    #[default]
    AutoZero,
    /// At the value axis' lowest value (`c:crosses val="min"`).
    Min,
    /// At the value axis' highest value (`c:crosses val="max"`).
    Max,
    /// At an explicit value (`c:crossesAt`), clamped to `[low, high]`.
    At(Decimal),
}

/// Where the value axis crosses the category axis (`c:valAx/c:crosses` or `c:crossesAt`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ValueCrossing {
    /// At category 1 (the plot area's start edge: `autoZero`, `min`, or `crossesAt <= 1`).
    #[default]
    Start,
    /// At the far edge of the category axis (`c:crosses val="max"`), moving the value axis line to
    /// the far edge and flipping `nextTo` value labels to the outside far edge.
    Max,
    /// At an explicit category index `k > 1` (`c:crossesAt="k"`), clamped to the plot span,
    /// keeping `nextTo` value labels on the start side of the shifted axis line.
    At(Decimal),
}

/// The titles of a drawn chart's axes (`c:title` of `c:catAx` or `c:valAx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AxisTitles {
    /// The titles that the target draws ([`PlotRules::draws_axis_titles`]), each `None` for an
    /// axis without a title: the value axis' title reads upward at the plot area's left, and
    /// the category axis' title stands upright below it.
    Drawn {
        /// The value axis' title.
        value: Option<Box<AxisTitle>>,
        /// The category axis' title.
        category: Option<Box<AxisTitle>>,
    },
    /// An axis shows a title that F-Office does not draw on this target.
    Other,
}

impl AxisTitles {
    /// No axis shows a title.
    pub const NONE: Self = Self::Drawn {
        value: None,
        category: None,
    };

    /// The `(left, bottom)` axis titles for `group`, or `None` when the target leaves out the
    /// chart's axis titles. On horizontal bars, the category axis stands at the left and the
    /// value axis across the bottom; on every other group, the value axis stands at the left and
    /// the category (or x) axis across the bottom.
    pub fn sides(&self, group: &ChartGroup) -> Option<(Option<&AxisTitle>, Option<&AxisTitle>)> {
        let Self::Drawn { value, category } = self else {
            return None;
        };
        if group.is_horizontal_bars() {
            Some((category.as_deref(), value.as_deref()))
        } else {
            Some((value.as_deref(), category.as_deref()))
        }
    }
}

/// An axis title that the target draws: one line of text at its size, at the automatic place or
/// at the corner of a manual layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AxisTitle {
    /// The size.
    pub size: Length,
    /// The text: its one line ([`TitleText::lines`]), font, bold, italic and fill.
    pub text: TitleText,
    /// The top-left corner of a manual layout in the edge mode (`c:manualLayout`), or `None` for
    /// the automatic place.
    pub corner: Option<LayoutCorner>,
    /// How it reads, or `None` when it reads as the title of its side usually does: level below
    /// the plot area, and upward beside it.
    pub turn: Option<AxisTitleTurn>,
    /// Where an automatic title stands along its side of the plot area.
    pub along: TitleAlong,
    /// Whether `<c:overlay val="1"/>` (or omitted `<c:overlay>` under `MissingFlags::On`) lays
    /// the axis title over the plot area without reserving plot room.
    pub overlay: bool,
}

/// How the text of an axis title reads (`rot` and `vert` of `a:bodyPr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxisTitleTurn {
    /// Level.
    Level,
    /// Turned a quarter counterclockwise by its rotation.
    Upward,
    /// Turned a quarter clockwise by its rotation.
    Downward,
    /// Turned a quarter counterclockwise by its flow.
    FlowUpward,
    /// Turned a quarter clockwise by its flow.
    FlowDownward,
    /// Turned a quarter clockwise by its flow, with its East Asian letters upright.
    Stacked,
}

impl AxisTitleTurn {
    /// Whether the flow of the text turns it, inside a box that stays upright.
    #[must_use]
    pub const fn by_flow(self) -> bool {
        matches!(self, Self::FlowUpward | Self::FlowDownward | Self::Stacked)
    }

    /// Whether the text reads upward.
    #[must_use]
    pub const fn reads_upward(self) -> bool {
        matches!(self, Self::Upward | Self::FlowUpward)
    }

    /// Whether the text reads downward.
    #[must_use]
    pub const fn reads_downward(self) -> bool {
        matches!(self, Self::Downward | Self::FlowDownward | Self::Stacked)
    }
}

/// Where an automatic title beside the plot area stands along its side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleAlong {
    /// Centered on the plot area's side: an axis title.
    Middle,
    /// Its text ending [`CHART_UNIT_LABEL_END`](crate::params::CHART_UNIT_LABEL_END) below the
    /// plot area's top: the unit label of a value axis at the plot area's left, which reads
    /// upward.
    BelowTop,
}

/// How the bars of a drawn bar or column chart share a category (`c:grouping`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarStacking {
    /// Side by side (`clustered`).
    Clustered,
    /// Stacked cumulatively (`stacked`).
    Stacked,
    /// Stacked as shares of each category's sum of magnitudes (`percentStacked`).
    PercentStacked,
}

/// How a bar or column group assigns style colors to bare series ([`PlotRules::bar_color_mode`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BarColorMode {
    /// Do not assign style colors when `c:varyColors` is not explicitly off.
    None,
    /// Assign each bare series the style color of its series index (`0..series_count`).
    BySeries,
    /// Single-series bar chart with varied colors: color each bar by its point fill or category
    /// style color (`0..category_count`) and list categories in the legend.
    ByCategory,
}

/// How far a pie's slices are pulled out (`c:explosion`), in percent of slice radius.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PieExplosion {
    /// Series-level `c:ser/c:explosion` (`0` when absent), which shrinks a 2-D pie's radius.
    pub series: u32,
    /// Per-slice resolved explosion in the order of the points (point override or series value).
    pub slices: Vec<u32>,
}

/// The leader lines of a chart's data labels, which join each label that a manual layout moves to
/// its point: a pie's (`c:showLeaderLines` on, ECMA-376 Part 1, 21.2.2.189), and those of a bar,
/// column or line chart that the labels' extension shows (`c15:showLeaderLines` on).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaderLines {
    /// The look of the lines (`c:leaderLines/c:spPr`, read as a line's), or `None` when the part
    /// writes no line (`a:ln`) for them, so that they take the target's own look.
    pub look: Option<ShapeLook>,
    /// The preset dash of the lines (`a:prstDash`), or `None` for a solid line, a dash of their
    /// own (`a:custDash`) or a preset that does not read.
    pub dash: Option<LineDash>,
}

/// The outline of a pie's slice: the line (`a:ln`) of the shape properties (`c:spPr`) of its
/// point (`c:dPt`), or of its series' when the point writes none, which a target may stroke
/// along the slice's edge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SliceOutline {
    /// The shape properties whose line it is, read as a line's.
    pub look: ShapeLook,
    /// How the line turns at the slice's corners.
    pub join: LineJoin,
    /// Whether the line writes a dash other than a solid line (`a:prstDash`, `a:custDash`).
    pub dashed: bool,
    /// Whether the line writes its fill as one color (`a:solidFill`), rather than a gradient,
    /// a pattern or no fill element.
    pub solid_fill: bool,
}

/// How a line turns at a corner (`a:round`, `a:miter`, `a:bevel` of `a:ln`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineJoin {
    /// No join is written.
    Unwritten,
    /// `a:round`.
    Round,
    /// `a:miter`.
    Miter,
    /// `a:bevel`.
    Bevel,
}

/// The second chart group paired with vertical columns in [`ChartGroup::Combo`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComboSecond {
    /// Trailing `<c:lineChart>` or `<c:stockChart>` series (`Columns::series[bar_count..]`).
    Lines {
        /// The line look of each trailing line series.
        looks: Vec<LineLook>,
        /// How the line group stacks its trailing line series.
        stacking: BarStacking,
        /// Optional drop lines, high-low lines, and up-down bars of the trailing line/stock group.
        extras: Option<Box<LineExtras>>,
    },
    /// Trailing `<c:areaChart>` series (`Columns::series[bar_count..]`), always painted behind the
    /// column group.
    Areas {
        /// How the area group stacks its trailing area series.
        stacking: BarStacking,
        /// Optional explicit outline stroke (`c:spPr/a:ln`) for each area series.
        outlines: Vec<Option<ShapeLook>>,
        /// Drop lines, when present (`c:dropLines`).
        drop_lines: Option<Box<ShapeLook>>,
        /// Whether the area series precede the column series in the legend (true when `areaChart`
        /// precedes `barChart` on shared axes or the two groups stand on two value axes).
        areas_first_in_legend: bool,
    },
}

/// What a drawn chart draws of its series in the plot area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChartGroup {
    /// Columns (`c:barChart` with `c:barDir val="col"`): each series' bars in its fill, side by
    /// side or stacked as `stacking` says.
    Columns {
        /// The gap between the clusters, as a percentage of a bar's width (`c:gapWidth`).
        gap: i64,
        /// How far the bars of a cluster overlap, as a percentage of a bar's width
        /// (`c:overlap`); below zero, they keep apart.
        overlap: i64,
        /// Whether the series' bars stand side by side, stacked, or 100%-stacked.
        stacking: BarStacking,
    },
    /// Horizontal bars (`c:barChart` with `c:barDir val="bar"`), on a target that draws
    /// them (`PlotRules::draws_horizontal_bars`): the bars of [`ChartGroup::Columns`] turned,
    /// with the categories up the plot area's left side and the values across its bottom.
    Bars {
        /// The gap between the clusters, as a percentage of a bar's thickness (`c:gapWidth`).
        gap: i64,
        /// How far the bars of a cluster overlap, as a percentage of a bar's thickness
        /// (`c:overlap`); below zero, they keep apart.
        overlap: i64,
        /// Whether the series' bars stand side by side, stacked, or 100%-stacked.
        stacking: BarStacking,
    },
    /// Lines (`c:lineChart` with `standard`, `stacked`, or `percentStacked` grouping): each series
    /// one line through its values in its line's color ([`Series::fill`]), with round caps and
    /// round joins, in the form of its look ([`LineForm`]), and markers at its points when its
    /// look has them.
    Lines {
        /// The look of each series, in the order of the series.
        looks: Vec<LineLook>,
        /// How the line series stack (`Clustered` for standard unstacked, `Stacked`, or
        /// `PercentStacked`).
        stacking: BarStacking,
        /// Drop lines and high-low lines, when present (`c:dropLines`, `c:hiLowLines`).
        extras: Option<Box<LineExtras>>,
        /// Secondary line group `(first_secondary_index, secondary_stacking)` when `<c:plotArea>`
        /// holds two `<c:lineChart>` groups.
        secondary: Option<(usize, BarStacking)>,
    },
    /// 2-D areas (`c:areaChart` with `standard`, `stacked`, or `percentStacked` grouping): each
    /// series a filled polygon closed against the category-axis crossing (or stacked onto the
    /// previous series), with optional per-series outlines and drop lines.
    Areas {
        /// How the area series stack (`Clustered` for standard unstacked, `Stacked`, or
        /// `PercentStacked`).
        stacking: BarStacking,
        /// Whether categories sit at tick edges (`midCat`, Word's default for area charts) or at
        /// band centers (`between`).
        mid_cat: bool,
        /// Optional explicit outline stroke (`c:spPr/a:ln`) for each series, in series order.
        outlines: Vec<Option<ShapeLook>>,
        /// Drop lines, when present (`c:dropLines`).
        drop_lines: Option<Box<ShapeLook>>,
    },
    /// Scatter points of lines and markers (`c:scatterChart` with
    /// `c:scatterStyle val="lineMarker"`, or `smoothMarker` on a target that draws smooth lines):
    /// each series' points at their x values across and
    /// their values up ([`Series::values`]), joined in their order by a line as
    /// [`ChartGroup::Lines`] draws it, and with markers at them when its look has them.
    Scatter {
        /// The look of each series, in the order of the series.
        looks: Vec<LineLook>,
        /// The x values of each series (`c:xVal`), one for each of its values, in the order of
        /// the series, `None` for a point without one, which shows nothing.
        x_values: Vec<Vec<Option<Decimal>>>,
        /// What the x value axis sets of its scale (`c:min`, `c:max` and `c:majorUnit`).
        x_scale: SetScale,
    },
    /// 2-D bubble chart (`c:bubbleChart`, ECMA-376 Part 1, 21.2.2.20): two numeric value axes
    /// plotting circles at `(x, y)` scaled by `<c:bubbleSize>`.
    Bubble(Box<BubbleGroup>),
    /// A pie (`c:pieChart`), on a target that draws it (`PlotRules::draws_pies`), or a 3-D pie
    /// (`c:pie3DChart`, `PlotRules::draws_pies_3d`): the first series' points as slices of one
    /// circle, clockwise in their order.
    Pie {
        /// Where the first slice starts, in degrees clockwise from the top
        /// (`c:firstSliceAng`, or the turn of a 3-D pie's view).
        first_angle: i64,
        /// The view of a 3-D pie, `None` for a 2-D pie.
        view: Option<pie::PieView>,
        /// The fill of each point's slice, in the order of the points.
        fills: Vec<SliceFill>,
        /// The outline of each point's slice, in the order of the points, or `None` for a slice
        /// without one.
        outlines: Vec<Option<SliceOutline>>,
        /// Where the first series' data labels stand.
        labels: PieLabelPlace,
        /// How far the series and each point's slice are pulled out (`c:explosion`).
        explosion: PieExplosion,
        /// The leader lines of the first series' data labels, or `None` when they show none.
        leaders: Option<Box<LeaderLines>>,
    },
    /// Clustered, stacked, or 100%-stacked columns or horizontal bars of box shape, or clustered
    /// columns of another shape, in 3-D (`c:bar3DChart` with `c:barDir` `col` or `bar`), seen
    /// with right-angle axes, on a target that draws them (`PlotRules::draws_columns_3d`): each
    /// series' columns or bars side by side or stacked as [`ChartGroup::Columns`] /
    /// [`ChartGroup::Bars`] place their fronts, with their depth, on a floor between walls, all
    /// in one picture.
    Columns3D {
        /// Whether the bars run horizontally (`c:barDir val="bar"`) instead of vertically (`col`).
        horizontal: bool,
        /// The gap between the clusters, as a percentage of a column's width (`c:gapWidth`).
        gap: i64,
        /// The gap in depth in front of and behind the columns, as a percentage of a
        /// column's depth (`c:gapDepth`).
        gap_depth: i64,
        /// Whether the series' columns stand side by side, stacked, or 100%-stacked.
        stacking: BarStacking,
        /// Whether series stand in separate depth rows (`c:grouping val="standard"`).
        depth_series: bool,
        /// The view.
        view: ColumnView,
        /// The floor, side wall, and back wall fills and outlines (`[floor, sideWall, backWall]`).
        walls: Box<[WallLook; 3]>,
        /// The shape of each series' columns, in the order of the series.
        shapes: Vec<BarShape>,
    },
    /// A 3-D line (`c:line3DChart`), 3-D area (`c:area3DChart`), 3-D surface (`c:surface3DChart`),
    /// or top-down 2-D surface (`c:surfaceChart`) group drawn in a single 3-D scene picture.
    Scene3D(Box<Scene3DGroup>),
    /// A doughnut (`c:doughnutChart`), on a target that draws it (`PlotRules::doughnut_group`):
    /// one concentric annular ring per series from inside (`hole_size` percent of the outer
    /// radius) out to the outer circle, each ring's slices colored by its `SeriesFill::Points`.
    Doughnut {
        /// Where the first slice starts, in degrees clockwise from the top (`c:firstSliceAng`).
        first_angle: i64,
        /// The inner hole diameter as a percentage (`0..=99`) of the outer diameter (`c:holeSize`),
        /// `0` when the part omits `c:holeSize`.
        hole_size: u32,
        /// Per-ring slice outlines, one vector per series (each entry its own ring's explicit or
        /// style-derived outline).
        ring_outlines: Vec<Vec<Option<ShapeLook>>>,
    },
    /// A pie-of-pie or bar-of-pie (`c:ofPieChart`, ECMA-376 Part 1, 21.2.2.126): splits a single
    /// series into a primary pie (with an aggregated "Other" slice centered at 3 o'clock) and a
    /// secondary pie or stacked bar.
    OfPie(Box<OfPieGroup>),
    /// A 2-D radar chart (`c:radarChart`, ECMA-376 Part 1, 21.2.2.153): `standard`, `marker`, or
    /// `filled` polar chart plotted around N spokes clockwise from 12 o'clock.
    Radar(Box<RadarGroup>),
    /// A combination chart (`c:barChart` vertical columns + `c:lineChart`, `c:stockChart`, or
    /// `c:areaChart`), on a target that draws it (`PlotRules::combo_group`): the first `bar_count`
    /// entries of `Columns::series` are columns and the remaining entries belong to `second`.
    Combo {
        /// The column group's gap width (`c:gapWidth`), in percent of one bar's width.
        gap: i64,
        /// The column group's overlap (`c:overlap`), in percent of one bar's width.
        overlap: i64,
        /// How the column group stacks its series (`Clustered`, `Stacked`, or `PercentStacked`).
        stacking: BarStacking,
        /// How many leading entries of `Columns::series` belong to the column group.
        bar_count: usize,
        /// The paired line or area group (`Columns::series[bar_count..]`).
        second: ComboSecond,
        /// Whether the columns stand on the secondary right value axis and `second` on the
        /// primary one, in a chart that has both.
        bars_on_secondary: bool,
    },
}

impl ChartGroup {
    /// Whether this group draws inside a 3-D scene picture (`Columns3D` or `Scene3D`).
    pub(crate) const fn is_3d(&self) -> bool {
        matches!(self, Self::Columns3D { .. } | Self::Scene3D(_))
    }

    /// Whether a chart of this group draws a blank point of a series, as its `c:dispBlanksAs`
    /// says, where the target draws blank points.
    const fn has_blank_points(&self) -> bool {
        match self {
            Self::Columns { .. }
            | Self::Bars { .. }
            | Self::Columns3D { .. }
            | Self::Scene3D(_)
            | Self::Lines { .. }
            | Self::Areas { .. }
            | Self::Scatter { .. }
            | Self::Bubble(_)
            | Self::Pie { .. }
            | Self::Doughnut { .. }
            | Self::OfPie(_)
            | Self::Radar(_)
            | Self::Combo { .. } => true,
        }
    }

    /// Whether this group has two numeric value axes (`Scatter` or `Bubble`).
    pub(crate) const fn is_xy_values(&self) -> bool {
        matches!(self, Self::Scatter { .. } | Self::Bubble(_))
    }

    /// How a bar, column, or combination group stacks its bar series, or `None` for another chart
    /// group.
    pub(crate) const fn stacking(&self) -> Option<BarStacking> {
        match *self {
            Self::Columns { stacking, .. }
            | Self::Bars { stacking, .. }
            | Self::Columns3D { stacking, .. }
            | Self::Combo { stacking, .. } => Some(stacking),
            Self::Scene3D(ref scene) => match scene.kind {
                Scene3DKind::Areas { stacking } => Some(stacking),
                Scene3DKind::Lines | Scene3DKind::Surface { .. } => None,
            },
            Self::Lines { .. }
            | Self::Areas { .. }
            | Self::Scatter { .. }
            | Self::Bubble(_)
            | Self::Pie { .. }
            | Self::Doughnut { .. }
            | Self::OfPie(_)
            | Self::Radar(_) => None,
        }
    }

    /// How a line, area, or combination group stacks its line/area series (`Clustered` for
    /// standard unstacked, `Stacked`, or `PercentStacked`), or `None` for another chart group.
    pub(crate) const fn line_stacking(&self) -> Option<BarStacking> {
        match self {
            Self::Lines { stacking, .. }
            | Self::Areas { stacking, .. }
            | Self::Combo {
                second: ComboSecond::Lines { stacking, .. } | ComboSecond::Areas { stacking, .. },
                ..
            } => Some(*stacking),
            Self::Columns { .. }
            | Self::Bars { .. }
            | Self::Columns3D { .. }
            | Self::Scene3D(_)
            | Self::Scatter { .. }
            | Self::Bubble(_)
            | Self::Pie { .. }
            | Self::Doughnut { .. }
            | Self::OfPie(_)
            | Self::Radar(_) => None,
        }
    }

    /// Whether this group draws horizontal bars (`ChartGroup::Bars` or horizontal `Columns3D`)
    /// with category labels on the left and value labels along the bottom.
    pub(crate) const fn is_horizontal_bars(&self) -> bool {
        matches!(
            *self,
            Self::Bars { .. }
                | Self::Columns3D {
                    horizontal: true,
                    ..
                }
        )
    }

    /// Index of the first secondary-group series in `Columns::series` for a two-group chart
    /// (`Combo` or dual `Lines`), or `None` for a single-group chart.
    pub(crate) const fn secondary_start(&self) -> Option<usize> {
        match *self {
            Self::Combo { bar_count, .. } => Some(bar_count),
            Self::Lines {
                secondary: Some((start, _)),
                ..
            } => Some(start),
            _ => None,
        }
    }

    /// Whether the columns of a combination chart stand on its secondary value axis.
    pub(crate) const fn bars_on_secondary(&self) -> bool {
        matches!(
            self,
            Self::Combo {
                bars_on_secondary: true,
                ..
            }
        )
    }

    /// The series of `series`, one entry for each series of the chart, that stand on the
    /// secondary value axis when `secondary` is set, and on the primary one otherwise.
    fn axis_series<'a, T>(&self, series: &'a [T], secondary: bool) -> &'a [T] {
        let start = self.secondary_start().unwrap_or(series.len());
        let range = if secondary == self.bars_on_secondary() {
            series.get(..start)
        } else {
            series.get(start..)
        };
        range.unwrap_or_default()
    }

    /// Stacking of the secondary line/area group in a `Combo` or dual `Lines` chart.
    pub(crate) const fn secondary_line_stacking(&self) -> Option<BarStacking> {
        match self {
            Self::Combo {
                second: ComboSecond::Lines { stacking, .. } | ComboSecond::Areas { stacking, .. },
                ..
            }
            | Self::Lines {
                secondary: Some((_, stacking)),
                ..
            } => Some(*stacking),
            _ => None,
        }
    }
}

/// What a point label (a data point's own `c:dLbl`) takes where it writes no separator or no
/// number format of its own, as a target's plot rules give it
/// ([`PlotRules::point_label_defaults`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PointLabelDefaults {
    /// The separator that joins its parts where neither it nor its labels write one, or `None`
    /// for the labels' default ([`DataLabelParts::effective_separator`]).
    pub(crate) separator: Option<&'static str>,
    /// Whether its percent takes its labels' own number format.
    pub(crate) labels_format: bool,
}

/// Where a drawn pie's data labels stand, which also decides the room of its circle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieLabelPlace {
    /// No labels, or labels at the center of their slices: the largest circle.
    Center,
    /// Labels at the inner end of their slices: the largest circle.
    InnerEnd,
    /// Labels at the outer end of their slices: a smaller circle.
    OuterEnd,
    /// Labels at the best fit, which is also a pie's default position: a smaller circle.
    BestFit,
}

impl PieLabelPlace {
    /// Whether the labels may stand outside the circle, which makes it smaller.
    #[must_use]
    pub const fn outside(self) -> bool {
        matches!(self, Self::OuterEnd | Self::BestFit)
    }
}

/// How a series of a drawn line or scatter chart draws its line and its markers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineLook {
    /// The width of its line, or `None` for a series of a scatter group whose line has no fill
    /// (`a:noFill`), which draws its markers alone.
    pub width: Option<StyleWidth>,
    /// The marker at each of its points, or `None` for none.
    pub marker: Option<Marker>,
    /// The form of its line between its points.
    pub form: LineForm,
    /// The preset dash of its line, or `None` for a solid line.
    pub dash: Option<LineDash>,
    /// The compound type with which its line is drawn ([`PlotRules::compound_line`]).
    pub compound: CompoundLine,
}

/// A preset dash of a series line (`a:prstDash`) other than `solid`, which a target draws
/// when [`PlotRules::fills_line_strokes`] holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineDash {
    /// `dot`.
    Dot,
    /// `dash`.
    Dash,
    /// `lgDash`.
    LongDash,
    /// `dashDot`.
    DashDot,
    /// `lgDashDot`.
    LongDashDot,
    /// `lgDashDotDot`.
    LongDashDotDot,
    /// `sysDash`.
    SystemDash,
    /// `sysDot`.
    SystemDot,
    /// `sysDashDot`.
    SystemDashDot,
    /// `sysDashDotDot`.
    SystemDashDotDot,
}

impl LineDash {
    /// The dashes and the gaps of the preset in turn, from its first dash, in widths of the
    /// line (ECMA-376 Part 1, 20.1.10.48).
    #[must_use]
    pub const fn pattern(self) -> &'static [i64] {
        use crate::params::{
            PRESET_DASH_WIDTHS as DASH, PRESET_DOT_WIDTHS as DOT, PRESET_GAP_WIDTHS as GAP,
            PRESET_LONG_DASH_WIDTHS as LONG, PRESET_SYSTEM_DASH_WIDTHS as SYSTEM,
            PRESET_SYSTEM_GAP_WIDTHS as SYSTEM_GAP,
        };
        match self {
            Self::Dot => &[DOT, GAP],
            Self::Dash => &[DASH, GAP],
            Self::LongDash => &[LONG, GAP],
            Self::DashDot => &[DASH, GAP, DOT, GAP],
            Self::LongDashDot => &[LONG, GAP, DOT, GAP],
            Self::LongDashDotDot => &[LONG, GAP, DOT, GAP, DOT, GAP],
            Self::SystemDash => &[SYSTEM, SYSTEM_GAP],
            Self::SystemDot => &[DOT, SYSTEM_GAP],
            Self::SystemDashDot => &[SYSTEM, SYSTEM_GAP, DOT, SYSTEM_GAP],
            Self::SystemDashDotDot => &[SYSTEM, SYSTEM_GAP, DOT, SYSTEM_GAP, DOT, SYSTEM_GAP],
        }
    }
}

/// The form of a series' line between its points (`c:smooth`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineForm {
    /// Straight pieces from each point to the next.
    Straight,
    /// A smooth curve through the points (`c:smooth` true), on a target that draws one
    /// ([`PlotRules::draws_smooth_lines`]).
    Smooth,
}

/// A width that a series sets (`w` of an `a:ln`), or that the chart's style gives it from the
/// theme's first line style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleWidth {
    /// Set in the chart part.
    Set(Length),
    /// The chart style's: a series line [`CHART_STYLE_LINE_STYLES`] times the theme's first
    /// line style, and a marker's outline that line style itself.
    ///
    /// [`CHART_STYLE_LINE_STYLES`]: crate::params::CHART_STYLE_LINE_STYLES
    Automatic,
}

/// The fill of one slice of a pie chart (`c:pieChart` or `c:pie3DChart`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SliceFill {
    /// A solid color fill (`a:solidFill` or chart-style color).
    Color(DrawColor),
    /// A linear gradient fill (`a:gradFill` with `a:lin`), evaluated over the slice's tight box.
    Gradient(LinearGradient),
    /// A preset pattern fill (`a:pattFill`).
    Pattern(PatternFill),
}

/// A marker at each point of a line chart's series (`c:marker`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    /// Its shape.
    pub symbol: MarkerSymbol,
    /// Its size across (`c:size`, in points), or `None` for the chart style's size:
    /// [`CHART_STYLE_MARKER_BASE`] and [`CHART_STYLE_MARKER_LINES`] times the theme's first
    /// line style, cut to a whole point.
    ///
    /// [`CHART_STYLE_MARKER_BASE`]: crate::params::CHART_STYLE_MARKER_BASE
    /// [`CHART_STYLE_MARKER_LINES`]: crate::params::CHART_STYLE_MARKER_LINES
    pub size: Option<Length>,
    /// Its solid fill (`a:solidFill` of its `c:spPr`), or `None` for the series' color (or
    /// `gradient` when set).
    pub fill: Option<DrawColor>,
    /// Its linear gradient fill (`a:gradFill` with `a:lin` of its `c:spPr`), taking precedence
    /// over `fill` when present.
    pub gradient: Option<LinearGradient>,
    /// Its outline, or `None` for a marker without one (an `a:ln` of `a:noFill`).
    pub outline: Option<MarkerOutline>,
    /// The chart style's automatic color for this series (`style_color_for`), used for any
    /// unwritten marker fill or outline color when the series writes a different explicit line
    /// color, or `None` to fall back to the series' own color.
    pub style_color: Option<DrawColor>,
}

/// The outline of a [`Marker`], with flat ends and round joins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkerOutline {
    /// Its color (`a:solidFill` of the `a:ln` of the marker's `c:spPr`), or `None` for the
    /// series' color.
    pub color: Option<DrawColor>,
    /// Its width.
    pub width: StyleWidth,
}

impl MarkerOutline {
    /// The chart style's outline: the series' color, as wide as the theme's first line style.
    pub const STYLE: Self = Self {
        color: None,
        width: StyleWidth::Automatic,
    };
}

/// `ST_MarkerStyle`, the shapes of a marker that F-Office draws, each in the box of the
/// marker's size around its point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerSymbol {
    /// A circle (`circle`).
    Circle,
    /// A square standing on a corner, its corners on the box's middle lines (`diamond`).
    Diamond,
    /// A square (`square`).
    Square,
    /// A triangle with its apex at the middle of the box's top and its base on the box's
    /// bottom (`triangle`).
    Triangle,
    /// The box's two diagonals, without a fill (`x`).
    X,
    /// The box's two diagonals and its vertical middle line, without a fill (`star`).
    Star,
    /// A horizontal bar spanning the full box width and one fifth of its height (`dash`).
    Dash,
    /// A short horizontal bar spanning the right half of the box and one fifth of its height
    /// (`dot`).
    Dot,
    /// The box's horizontal and vertical middle lines, without a fill (`plus`).
    Plus,
}

/// The symbols of the chart style's automatic markers, for the series in turn.
pub(crate) const AUTOMATIC_SYMBOLS: [MarkerSymbol; 9] = [
    MarkerSymbol::Diamond,
    MarkerSymbol::Square,
    MarkerSymbol::Triangle,
    MarkerSymbol::X,
    MarkerSymbol::Star,
    MarkerSymbol::Circle,
    MarkerSymbol::Plus,
    MarkerSymbol::Dot,
    MarkerSymbol::Dash,
];

/// Returns the automatic chart-style marker symbol for `index`, cycling across all 9 symbols.
pub(crate) fn automatic_symbol(index: usize) -> MarkerSymbol {
    AUTOMATIC_SYMBOLS
        .get(index % AUTOMATIC_SYMBOLS.len())
        .copied()
        .unwrap_or(MarkerSymbol::Diamond)
}

/// A marker's symbol (`c:symbol`) as F-Office reads it.
#[derive(Clone, Copy)]
enum SymbolCase {
    /// A symbol that F-Office draws.
    Drawn(MarkerSymbol),
    /// No marker (`none`).
    Hidden,
    /// A symbol that F-Office does not draw.
    Other,
}

/// `ST_MarkerStyle` (ECMA-376 Part 1, 21.2.3.27).
const MARKER_SYMBOLS: &Values<SymbolCase> = &Values::new(&[
    own("circle", SymbolCase::Drawn(MarkerSymbol::Circle)),
    own("diamond", SymbolCase::Drawn(MarkerSymbol::Diamond)),
    own("square", SymbolCase::Drawn(MarkerSymbol::Square)),
    own("triangle", SymbolCase::Drawn(MarkerSymbol::Triangle)),
    own("x", SymbolCase::Drawn(MarkerSymbol::X)),
    own("star", SymbolCase::Drawn(MarkerSymbol::Star)),
    own("none", SymbolCase::Hidden),
    own("auto", SymbolCase::Other),
    own("dash", SymbolCase::Drawn(MarkerSymbol::Dash)),
    own("dot", SymbolCase::Drawn(MarkerSymbol::Dot)),
    own("picture", SymbolCase::Other),
    own("plus", SymbolCase::Drawn(MarkerSymbol::Plus)),
]);

/// Per-entry `<c:txPr>` overrides for a single `<c:legendEntry>` (ECMA-376 Part 1, 21.2.2.92).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LegendEntryStyle {
    /// Font size (`a:defRPr/@sz`), if explicitly set.
    pub size: Option<Length>,
    /// Bold flag (`a:defRPr/@b`), if explicitly set.
    pub bold: Option<bool>,
    /// Italic flag (`a:defRPr/@i`), if explicitly set.
    pub italic: Option<bool>,
    /// Capitals (`a:defRPr/@cap`), if explicitly set.
    pub caps: Option<TextCaps>,
    /// Solid text fill (`a:defRPr/a:solidFill`), if explicitly set.
    pub fill: Option<DrawColor>,
    /// Font reference (`a:defRPr/a:latin`), if explicitly set.
    pub font: Option<FontRef>,
}

/// One `<c:legendEntry>` override inside `<c:legend>` (ECMA-376 Part 1, 21.2.2.92).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegendEntry {
    /// 0-based index into the legend's displayed entries (`<c:idx val="..."/>`).
    pub index: usize,
    /// Whether `<c:delete val="1"/>` removes this entry from the legend.
    pub deleted: bool,
    /// Optional per-entry text override (`<c:txPr>`).
    pub style: Option<LegendEntryStyle>,
}

/// What a chart's legend sets of its names beyond their font, size and fill.
/// Bold and italic emphasis and the capitals of one chart axis' labels (`b`, `i` and `cap` of
/// its `a:defRPr`, with `b` and `cap` inheriting from `<c:chartSpace><c:txPr>` when omitted).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AxisTextStyle {
    /// Whether the axis' labels are bold.
    pub bold: bool,
    /// Whether the axis' labels are italic.
    pub italic: bool,
    /// The capitals of the axis' labels.
    pub caps: TextCaps,
}

/// Emphasis of a chart's category (or scatter x) axis and primary value axis labels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AxisStyles {
    /// Emphasis of the category axis' (or scatter x-axis') labels.
    pub category: AxisTextStyle,
    /// Emphasis of the primary value axis' labels.
    pub value: AxisTextStyle,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LegendText {
    /// Whether its names are bold (`b` of the legend's `a:defRPr`).
    pub bold: bool,
    /// Whether its names are italic (`i` of the legend's `a:defRPr`).
    pub italic: bool,
    /// The capitals of its names: `cap` of the legend's `a:defRPr`, else of the chart text's.
    pub caps: TextCaps,
    /// Parsed `<c:legendEntry>` overrides (deletion and/or per-entry `c:txPr`).
    pub entries: Vec<LegendEntry>,
    /// Whether any `<c:legendEntry>` carries a form F-Office does not draw (missing/invalid
    /// `c:idx` or an unrecognized child element).
    pub unsupported_entries: bool,
}

impl LegendText {
    /// What the `c:legend` element `legend` sets of its names and entries.
    fn read(reader: &mut PartReader, legend: NodeId) -> Self {
        let doc = reader.doc;
        let run = default_run(doc, legend);
        let on = |name| {
            run.and_then(|run| doc.attribute(run, None, name))
                .is_some_and(f_office_drawingml::boolean)
        };
        let mut entries = Vec::new();
        let mut unsupported_entries = false;
        for child in doc
            .child_elements(legend)
            .filter(|&n| doc.is(n, C, "legendEntry"))
        {
            match read_legend_entry(reader, child) {
                Some(entry) => entries.push(entry),
                None => unsupported_entries = true,
            }
        }
        Self {
            bold: on("b"),
            italic: on("i"),
            // The chart text's capitals take part, so `drawn_legend` sets them.
            caps: TextCaps::None,
            entries,
            unsupported_entries,
        }
    }

    /// Returns the last `<c:legendEntry>` matching display index `index`, if any.
    pub(crate) fn entry(&self, index: usize) -> Option<&LegendEntry> {
        self.entries.iter().rev().find(|e| e.index == index)
    }
}

/// Parses one `<c:legendEntry>` element, returning `None` if `c:idx` is missing/invalid or an
/// unsupported child element is present.
fn read_legend_entry(reader: &mut PartReader, node: NodeId) -> Option<LegendEntry> {
    let doc = reader.doc;
    let allowed = |child: NodeId| {
        ["idx", "delete", "txPr", "extLst"]
            .iter()
            .any(|name| doc.is(child, C, name))
    };
    if !doc.child_elements(node).all(allowed) {
        return None;
    }
    let idx_val = read_value(reader, node, "idx", |v| v.parse::<usize>().ok())?;
    let deleted = Flag::of(doc, node, "delete").is_on();
    let style = (!deleted && doc.child(node, C, "txPr").is_some()).then(|| {
        let run = default_run(doc, node);
        LegendEntryStyle {
            size: text_size(reader, node),
            bold: run_flag(doc, run, "b"),
            italic: run_flag(doc, run, "i"),
            caps: run.and_then(|run| TextCaps::read(doc, run)),
            fill: text_fill(doc, node).value,
            font: text_font(doc, node),
        }
    });
    Some(LegendEntry {
        index: idx_val,
        deleted,
        style,
    })
}

/// The rule that places the plot area of a drawn chart ([`Columns::default_chart_rule`],
/// [`Columns::font_lines_rule`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlotRule {
    /// The plot area of Word's default chart in Calibri, from that chart's numbers.
    DefaultChart,
    /// The plot area from the lines and the ascent of the labels' font, with the axis labels,
    /// the title and the legend.
    FontLines,
}

impl Columns {
    /// The bar/column series of this chart: all series for `Columns`/`Bars`, the leading
    /// `bar_count` series for `Combo`, and empty otherwise.
    #[must_use]
    pub(crate) fn bar_series(&self) -> &[Series] {
        match self.group {
            ChartGroup::Columns { .. }
            | ChartGroup::Bars { .. }
            | ChartGroup::Columns3D { .. }
            | ChartGroup::Scene3D(_) => &self.series,
            ChartGroup::Combo { bar_count, .. } => self.series.get(..bar_count).unwrap_or_default(),
            ChartGroup::Lines { .. }
            | ChartGroup::Areas { .. }
            | ChartGroup::Scatter { .. }
            | ChartGroup::Bubble(_)
            | ChartGroup::Pie { .. }
            | ChartGroup::Doughnut { .. }
            | ChartGroup::OfPie(_)
            | ChartGroup::Radar(_) => &[],
        }
    }

    /// The line or area series of this chart: all series for `Lines`/`Areas`/`Scatter`/`Radar`,
    /// the trailing series after `bar_count` for `Combo`, and empty otherwise.
    #[must_use]
    pub(crate) fn line_series(&self) -> &[Series] {
        match self.group {
            ChartGroup::Lines { .. }
            | ChartGroup::Areas { .. }
            | ChartGroup::Scatter { .. }
            | ChartGroup::Radar(_) => &self.series,
            ChartGroup::Combo { bar_count, .. } => self.series.get(bar_count..).unwrap_or_default(),
            ChartGroup::Columns { .. }
            | ChartGroup::Bars { .. }
            | ChartGroup::Columns3D { .. }
            | ChartGroup::Scene3D(_)
            | ChartGroup::Bubble(_)
            | ChartGroup::Pie { .. }
            | ChartGroup::Doughnut { .. }
            | ChartGroup::OfPie(_) => &[],
        }
    }

    /// The rule of Word's default chart for the chart's plot area, or why it does not draw the
    /// chart: the first condition that the chart does not meet. It draws only Word's default
    /// chart with a title, the legend at the bottom, the automatic scale and no value below
    /// zero, at the automatic place whatever manual layout the part gives.
    pub fn default_chart_rule(&self) -> Result<PlotRule, ChartReason> {
        let other_group = match self.group {
            ChartGroup::Scatter { .. } => ChartReason::Scatter,
            ChartGroup::Bars { .. } => ChartReason::HorizontalBars,
            ChartGroup::Bubble(_)
            | ChartGroup::Pie { .. }
            | ChartGroup::Doughnut { .. }
            | ChartGroup::OfPie(_)
            | ChartGroup::Radar(_)
            | ChartGroup::Columns3D { .. }
            | ChartGroup::Scene3D(_)
            | ChartGroup::Areas { .. } => ChartReason::OtherGroup,
            ChartGroup::Combo { .. } => ChartReason::NotOneGroup,
            ChartGroup::Columns {
                stacking: BarStacking::Stacked | BarStacking::PercentStacked,
                ..
            } => ChartReason::NotClustered,
            ChartGroup::Columns { .. } | ChartGroup::Lines { .. } => ChartReason::Lines,
        };
        meets([
            (
                matches!(
                    self.group,
                    ChartGroup::Columns {
                        stacking: BarStacking::Clustered,
                        ..
                    }
                ),
                other_group,
            ),
            (self.title.is_some(), ChartReason::Untitled),
            (
                self.legend != Some(LegendPlace::TopRight),
                ChartReason::LegendTopRight,
            ),
            (
                self.legend == Some(LegendPlace::Bottom),
                ChartReason::LegendNotAtBottom,
            ),
            (self.scale == SetScale::default(), ChartReason::SetScale),
            (
                self.series
                    .iter()
                    .flat_map(|s| s.values.iter().flatten())
                    .all(|v| !v.digits.is_negative()),
                ChartReason::NegativeValue,
            ),
            (self.data_table.is_none(), ChartReason::DataTable),
        ])
        .map(|()| PlotRule::DefaultChart)
    }

    /// Whether the rule of the labels' font lines draws the chart's axis titles: a chart without
    /// one, or one whose titles the target draws ([`AxisTitles::Drawn`]) without an unknown plot
    /// area layout.
    fn draws_axis_titles(&self) -> bool {
        match self.axis_titles {
            AxisTitles::Drawn { .. } if self.axis_titles == AxisTitles::NONE => true,
            AxisTitles::Drawn { .. } => self.plot_place != PlotPlace::Other,
            AxisTitles::Other => false,
        }
    }

    /// The rule of the labels' font lines for the chart's plot area, or why it does not draw
    /// the chart. It places each chart whose axes cross at the automatic zero, with the
    /// automatic place or a manual layout in the edge mode, with a name for each series when
    /// the legend stands at the left or the right, without an axis title that the target does
    /// not draw ([`AxisTitles::Other`]) and with value labels in a label format that the target
    /// writes, the scope of the rule; any other chart that the default chart's rule draws
    /// keeps that rule ([`Columns::default_chart_rule`]), so that the narrower scope leaves no
    /// chart out.
    pub fn font_lines_rule(&self) -> Result<PlotRule, ChartReason> {
        let side = matches!(
            self.legend,
            Some(LegendPlace::Left | LegendPlace::Right | LegendPlace::TopRight)
        );
        // A pie's, doughnut's, or of-pie's legend names its points, and none has value labels.
        if matches!(
            self.group,
            ChartGroup::Pie { .. } | ChartGroup::Doughnut { .. } | ChartGroup::OfPie(_)
        ) {
            return meets([
                (
                    self.plot_place != PlotPlace::Other,
                    ChartReason::OtherPlotPlace,
                ),
                (
                    !(side && self.category_names.is_none()),
                    ChartReason::UnnamedSeriesBesideLegend,
                ),
            ])
            .map(|()| PlotRule::FontLines);
        }
        let missing_legend_name = match self.series.as_slice() {
            [one]
                if self.series_trendlines.iter().all(Vec::is_empty)
                    && (self.vary_points.is_some()
                        || matches!(
                            one.fill,
                            SeriesFill::Points(_)
                                | SeriesFill::BarPoints {
                                    vary_legend: true,
                                    ..
                                }
                        )) =>
            {
                match &self.group {
                    ChartGroup::Scatter { x_values, .. } => x_values.is_empty(),
                    ChartGroup::Bubble(b) => b.x_values.is_empty(),
                    _ => self.category_names.is_none(),
                }
            }
            _ => self.series.iter().any(|s| s.name.is_none()),
        };
        meets([
            (self.category_crossing.is_some(), ChartReason::SetCrossing),
            (
                self.plot_place != PlotPlace::Other,
                ChartReason::OtherPlotPlace,
            ),
            (
                !(side && missing_legend_name),
                ChartReason::UnnamedSeriesBesideLegend,
            ),
            (self.draws_axis_titles(), ChartReason::AxisTitle),
            (self.value_format.is_some(), ChartReason::OtherNumberFormat),
        ])
        .map(|()| PlotRule::FontLines)
        .or_else(|reason| self.default_chart_rule().map_err(|_| reason))
    }
}

/// The data label properties that show a label's text (ECMA-376 Part 1, 21.2.2.49): a value,
/// a percentage, a category name, a series name or a bubble size.
const SHOWN_LABEL_PARTS: [&str; 5] = [
    "showVal",
    "showPercent",
    "showCatName",
    "showSerName",
    "showBubbleSize",
];

/// A boolean element of a chart part (the schema's `CT_Boolean`, ECMA-376 Part 1, 21.2.2), such
/// as `c:delete`, `c:showVal`, `c:smooth` or `c:varyColors`, as the part writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flag {
    /// Written with `1` or `true`.
    On,
    /// Written with another `val`, such as `0` or `false`.
    Off,
    /// Written without a value.
    Bare,
    /// Not written.
    Missing,
}

impl Flag {
    /// The boolean child `name` of `node`.
    fn of(doc: &Document, node: NodeId, name: &str) -> Self {
        match doc.child(node, C, name) {
            None => Self::Missing,
            Some(flag) => match doc.attribute(flag, None, "val") {
                None => Self::Bare,
                Some(value) if f_office_drawingml::boolean(value) => Self::On,
                Some(_) => Self::Off,
            },
        }
    }

    /// Whether the element is on: written on or without a value; a missing element reads as off.
    const fn is_on(self) -> bool {
        matches!(self, Self::On | Self::Bare)
    }

    /// Whether the element is on, one that is missing or has no value read as `missing` says.
    /// Where that reading is not known, one without a value is on, and a missing one reads as
    /// `unknown`: F-Office's earlier reading of the element.
    const fn reads_on(self, missing: MissingFlags, unknown: bool) -> bool {
        match (self, missing) {
            (Self::On, _)
            | (Self::Bare | Self::Missing, MissingFlags::On)
            | (Self::Bare, MissingFlags::Unknown) => true,
            (Self::Off, _) | (Self::Bare | Self::Missing, MissingFlags::Off) => false,
            (Self::Missing, MissingFlags::Unknown) => unknown,
        }
    }
}

/// How a chart part reads a **chart flag** that it does not write ([`Flag::Missing`]), as the
/// target decides it for the document's saving application.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MissingFlags {
    /// Not known: each flag keeps F-Office's earlier reading of it.
    #[default]
    Unknown,
    /// A missing flag reads as on.
    On,
    /// A missing flag reads as off.
    Off,
}

/// Whether the data labels `labels` (`c:dLbls`, or `c:dLbl` of one point) show a part of a
/// label's text and are not deleted (`c:delete`), with a part whose flag they do not write read
/// as `missing` says.
fn shows_labels(doc: &Document, labels: NodeId, missing: MissingFlags) -> bool {
    !Flag::of(doc, labels, "delete").is_on()
        && SHOWN_LABEL_PARTS
            .iter()
            .any(|name| Flag::of(doc, labels, name).reads_on(missing, false))
}

/// Where a series' data labels stand (`c:dLblPos`, ECMA-376 Part 1, 21.2.2.48), as the part
/// writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataLabelPosition {
    /// Not written: where the chart's type puts them.
    Default,
    /// `bestFit`.
    BestFit,
    /// `ctr`.
    Center,
    /// `inBase`.
    InsideBase,
    /// `inEnd`.
    InsideEnd,
    /// `outEnd`.
    OutsideEnd,
    /// `t` (above a line point).
    Top,
    /// `b` (below a line point).
    Bottom,
    /// `l` (left of a line point).
    Left,
    /// `r` (right of a line point).
    Right,
    /// A value that does not read, or a label of one point (`c:dLbl`) at a position of its own.
    Other,
}

/// The positions of `c:dLblPos` that F-Office reads by their values.
const DATA_LABEL_POSITIONS: [(&str, DataLabelPosition); 9] = [
    ("bestFit", DataLabelPosition::BestFit),
    ("ctr", DataLabelPosition::Center),
    ("inBase", DataLabelPosition::InsideBase),
    ("inEnd", DataLabelPosition::InsideEnd),
    ("outEnd", DataLabelPosition::OutsideEnd),
    ("t", DataLabelPosition::Top),
    ("b", DataLabelPosition::Bottom),
    ("l", DataLabelPosition::Left),
    ("r", DataLabelPosition::Right),
];

/// The positions at which a clustered bar or column chart draws its data labels.
const COLUMN_LABEL_POSITIONS: [DataLabelPosition; 5] = [
    DataLabelPosition::Default,
    DataLabelPosition::OutsideEnd,
    DataLabelPosition::Center,
    DataLabelPosition::InsideEnd,
    DataLabelPosition::InsideBase,
];

/// The positions at which a stacked or 100%-stacked bar or column chart draws its data labels.
const STACKED_LABEL_POSITIONS: [DataLabelPosition; 4] = [
    DataLabelPosition::Default,
    DataLabelPosition::Center,
    DataLabelPosition::InsideEnd,
    DataLabelPosition::InsideBase,
];

/// The positions at which a line chart (or the line series of a combo chart) draws its data
/// labels.
const LINE_LABEL_POSITIONS: [DataLabelPosition; 6] = [
    DataLabelPosition::Default,
    DataLabelPosition::Center,
    DataLabelPosition::Top,
    DataLabelPosition::Bottom,
    DataLabelPosition::Left,
    DataLabelPosition::Right,
];

impl DataLabelPosition {
    /// The position written on `node` itself (`c:dLbls` or `c:dLbl`), or `Default` when omitted.
    fn own(doc: &Document, node: NodeId) -> Self {
        value(doc, node, "dLblPos").map_or(Self::Default, |written| {
            DATA_LABEL_POSITIONS
                .iter()
                .find(|(name, _)| *name == written)
                .map_or(Self::Other, |&(_, position)| position)
        })
    }

    /// The position of the data labels `labels` (`c:dLbls`): their own, or
    /// [`DataLabelPosition::Other`] when a label of one point writes another.
    fn of(doc: &Document, labels: NodeId) -> Self {
        let position = Self::own(doc, labels);
        let agreed = doc
            .child_elements(labels)
            .filter(|&node| doc.is(node, C, "dLbl") && doc.child(node, C, "dLblPos").is_some())
            .all(|point| Self::own(doc, point) == position);
        if agreed { position } else { Self::Other }
    }

    /// The pie-room position of a pie's data labels (`c:dLbls` and every non-deleted `c:dLbl`
    /// override): preserves the shared position when all agree or when any `c:dLbl` is deleted
    /// (`delete="1"`, in which case Word decides the circle shrink from `c:dLbls/c:dLblPos`
    /// alone); otherwise, when known pie positions are mixed, returns `BestFit` (shrunk) if every
    /// position is outside-capable (`Default`, `BestFit`, or `OutsideEnd`) and `Center` (full
    /// radius) if any position is inside (`Center` or `InsideEnd`). Returns `Other` if any
    /// position is outside the pie positions.
    fn for_pie(doc: &Document, labels: NodeId) -> Self {
        let series = Self::own(doc, labels);
        let has_deleted = doc
            .child_elements(labels)
            .any(|node| doc.is(node, C, "dLbl") && Flag::of(doc, node, "delete").is_on());
        let points = doc.child_elements(labels).filter(|&node| {
            doc.is(node, C, "dLbl")
                && !Flag::of(doc, node, "delete").is_on()
                && doc.child(node, C, "dLblPos").is_some()
        });
        let positions: Vec<Self> = std::iter::once(series)
            .chain(points.map(|point| Self::own(doc, point)))
            .collect();
        if positions.iter().any(|pos| {
            !matches!(
                pos,
                Self::Default | Self::BestFit | Self::Center | Self::InsideEnd | Self::OutsideEnd
            )
        }) {
            Self::Other
        } else if has_deleted || positions.iter().all(|&pos| pos == series) {
            series
        } else if positions
            .iter()
            .any(|pos| matches!(pos, Self::Center | Self::InsideEnd))
        {
            Self::Center
        } else {
            Self::BestFit
        }
    }
}

/// Whether `<c:showPercent>` is requested before format resolution.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MarkupPercent {
    Hidden,
    Shown,
}

/// Which text parts and separator a series' `<c:dLbls>` asks for before format resolution.
struct MarkupLabelParts {
    /// Whether the labels show the legend key (`c:showLegendKey`).
    legend_key: LabelKeyMode,
    show_ser_name: bool,
    show_cat_name: bool,
    show_val: bool,
    percent: MarkupPercent,
    separator: Option<String>,
    own_format: Option<FormatCode>,
}

/// Per-point `<c:dLbl>` markup before format/font resolution.
enum MarkupPointLabel {
    Deleted,
    Custom(Box<MarkupPointSpec>),
}

/// Unresolved per-point `<c:dLbl>` properties.
struct MarkupPointSpec {
    position: DataLabelPosition,
    turn: DataLabelTurn,
    size: Option<Length>,
    font: Option<FontRef>,
    fill: Box<Look<Option<DrawColor>>>,
    insets: Edges<Length>,
    format: FormatCode,
    source_format: FormatCode,
    parts: MarkupLabelParts,
    /// Whether the label shows the bubble size (`c:showBubbleSize`), which a drawn chart does
    /// not have.
    bubble_size: bool,
    /// The labels' own number format (`c:numFmt` of the series' `c:dLbls`), which the point's
    /// percent takes where the target's rules say so ([`PlotRules::point_label_defaults`]).
    labels_format: Option<FormatCode>,
    emphasis: Emphasis,
    rich_lines: Option<Vec<RichLabelParagraph>>,
    layout: PointLabelLayout,
    manual_size: Option<PointLabelSize>,
    text_align: DataLabelTextAlign,
    box_look: Option<DataLabelBox>,
}

/// The capitals of a run's properties: `(caps, small_caps, small_caps_form)`.
pub(crate) type RunCaps = (Option<bool>, Option<bool>, Option<SmallCapsForm>);

/// The **capitals** of a chart text: how it draws its letters, as `cap` of its run properties
/// (`a:defRPr` or `a:rPr`) writes it (`ST_TextCapsType`, ECMA-376 Part 1, 20.1.10.64).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextCaps {
    /// Each letter as written (`none`), the default.
    #[default]
    None,
    /// Each small letter as its capital (`all`).
    All,
    /// Each small letter as a small capital (`small`).
    Small,
}

impl TextCaps {
    /// What the run properties `props` write of `cap`, or `None` when they write no value that
    /// reads.
    fn read(doc: &Document, props: NodeId) -> Option<Self> {
        match doc.attribute(props, None, "cap")? {
            "none" => Some(Self::None),
            "all" => Some(Self::All),
            "small" => Some(Self::Small),
            _ => None,
        }
    }

    /// The capitals of a text whose own places write `own`, else of the chart text that
    /// writes `chart`, else [`Self::None`].
    fn drawn(own: Option<Self>, chart: Option<Self>) -> Self {
        own.or(chart).unwrap_or_default()
    }

    /// Whether a run in these capitals draws its small letters as capitals and as small
    /// capitals, and the rules of its small capitals, a chart's: `(caps, small_caps,
    /// small_caps_form)` of its run properties.
    pub(crate) const fn run_caps(self) -> RunCaps {
        match self {
            Self::None => (None, None, None),
            Self::All => (Some(true), None, None),
            Self::Small => (None, Some(true), Some(SmallCapsForm::Chart)),
        }
    }
}

/// Whether a chart element's text is bold and italic (`b` and `i` of its `a:defRPr`), and its
/// capitals (`cap`), each where it says so.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Emphasis {
    bold: Option<bool>,
    italic: Option<bool>,
    caps: Option<TextCaps>,
}

impl Emphasis {
    /// What the text properties of the chart element `node` write.
    fn read(doc: &Document, node: NodeId) -> Self {
        let run = default_run(doc, node);
        let flag = |name| {
            run.and_then(|run| doc.attribute(run, None, name))
                .map(f_office_drawingml::boolean)
        };
        Self {
            bold: flag("b"),
            italic: flag("i"),
            caps: run.and_then(|run| TextCaps::read(doc, run)),
        }
    }

    /// This emphasis, with `other`'s where this one says nothing.
    const fn or(self, other: Self) -> Self {
        Self {
            bold: match self.bold {
                Some(bold) => Some(bold),
                None => other.bold,
            },
            italic: match self.italic {
                Some(italic) => Some(italic),
                None => other.italic,
            },
            caps: match self.caps {
                Some(caps) => Some(caps),
                None => other.caps,
            },
        }
    }

    /// The capitals of the text, with the chart text's `chart` where it says nothing of its
    /// own ([`TextCaps::drawn`]).
    fn capitals(self, chart: Option<TextCaps>) -> TextCaps {
        TextCaps::drawn(self.caps, chart)
    }

    /// Whether the text is bold and italic, with the chart text's bold `chart_bold` where it
    /// says nothing of its own.
    fn drawn(self, chart_bold: Option<bool>) -> (bool, bool) {
        (
            self.bold.or(chart_bold).unwrap_or(false),
            self.italic.unwrap_or(false),
        )
    }
}

/// What a series' data labels are, as the part writes them: before the chart text gives the
/// size and the font that they leave open.
enum LabelMarkup {
    /// No data labels.
    Hidden,
    /// One or more supported label parts at a position that F-Office reads ([`SeriesLabels::Values`]
    /// where the chart draws them there), optionally with per-point `<c:dLbl>` overrides.
    Values {
        /// Whether points without a `<c:dLbl>` override show the series-level label.
        show_default: bool,
        /// Whether that label shows the bubble size (`c:showBubbleSize`), which a drawn chart
        /// does not have.
        bubble_size: bool,
        /// Where they stand.
        position: DataLabelPosition,
        /// Quarter-turn orientation from `<c:txPr><a:bodyPr rot="..." vert="..."/>`.
        turn: DataLabelTurn,
        /// The size that their text sets.
        size: Option<Length>,
        /// The font that their text sets.
        font: Option<FontRef>,
        /// The fill of their text, kept apart as the largest part.
        fill: Box<Look<Option<DrawColor>>>,
        /// Whether their text is bold and italic.
        emphasis: Emphasis,
        /// The insets of their text box.
        insets: Box<Edges<Length>>,
        /// Their number format code (own `c:numFmt`, else cached source format).
        format: FormatCode,
        /// The cached source format of the series' values (`c:numCache/c:formatCode`).
        source_format: FormatCode,
        /// Which text parts and separator to show, plus own non-source-linked format code.
        parts: Box<MarkupLabelParts>,
        /// Sparse per-point `<c:pt formatCode="...">` overrides when series labels are source-linked.
        point_formats: Vec<(usize, FormatCode)>,
        /// Sparse per-point overrides (`(point_index, override)`).
        point_overrides: Vec<(usize, MarkupPointLabel)>,
        /// The leader lines that the labels' extension shows ([`extension_leader_lines`]).
        leader_lines: Option<Box<Look<LeaderLines>>>,
        /// Optional shape box (`c:spPr`: fill, border, outer shadow) painted behind each label.
        box_look: Option<Box<DataLabelBox>>,
        /// Vertical anchor, horizontal alignment, and `anchorCtr` of the label's text body.
        text_align: DataLabelTextAlign,
    },
    /// Another form ([`SeriesLabels::Other`]).
    Other,
}

impl LabelMarkup {
    /// The series' labels in a drawn chart, with the size and the font that `text` gives
    /// where their own text leaves them open, the label format that `rules` give their format
    /// code, and the warnings of their fill in `warnings`. F-Office draws the labels only at
    /// the positions `drawn_at` that its chart's rules place, percentages only where
    /// `allow_percent` holds (pies and doughnuts), and no labels in a format that the target
    /// does not write. Labels that show the legend key are drawn only where `rules` draw the
    /// keys of their series' kind, which draws square keys where `square_keys` holds
    /// ([`PlotRules::draws_label_keys`]). Labels that show a bubble size, or a percent where
    /// `allow_percent` does not hold, are drawn without it where `rules` draw labels without the
    /// parts that their chart does not have ([`PlotRules::draws_without_absent_parts`]), and are
    /// left out elsewhere.
    fn drawn(
        self,
        (drawn_at, allow_percent, allow_bubble, square_keys, rules): (
            &[DataLabelPosition],
            bool,
            bool,
            bool,
            PlotRules,
        ),
        text: &ChartText,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> SeriesLabels {
        match self {
            Self::Hidden => SeriesLabels::Hidden,
            Self::Other => SeriesLabels::Other,
            Self::Values {
                show_default,
                bubble_size,
                position,
                turn,
                size,
                font,
                fill,
                emphasis,
                insets,
                format,
                source_format,
                parts,
                point_formats,
                point_overrides,
                leader_lines,
                box_look,
                text_align,
            } => {
                let label_ctx = (drawn_at, allow_percent, allow_bubble, square_keys, rules);
                let show_bubble = show_default && bubble_size && allow_bubble;
                let bad_bubble = show_default
                    && bubble_size
                    && !allow_bubble
                    && !rules.draws_without_absent_parts();
                if (show_default && !drawn_at.contains(&position)) || bad_bubble {
                    return SeriesLabels::Other;
                }
                let legend_key = LabelKeyMode::of(show_default && parts.legend_key.is_shown());
                if !legend_key.drawn(square_keys, rules) {
                    return SeriesLabels::Other;
                }
                let Some((val_format, percent, parts_sep, show_ser, show_cat, show_val)) =
                    resolve_series_parts(
                        show_default,
                        *parts,
                        (&format, &source_format),
                        (allow_percent, show_bubble, rules),
                    )
                else {
                    return SeriesLabels::Other;
                };
                let Some(resolved_points) =
                    resolve_point_overrides(point_overrides, position, label_ctx, text, warnings)
                else {
                    return SeriesLabels::Other;
                };
                let Some(resolved_formats) = resolve_point_formats(
                    point_formats,
                    &resolved_points,
                    show_default && show_val,
                    rules,
                ) else {
                    return SeriesLabels::Other;
                };
                let fill = *fill;
                warnings.extend(fill.warnings, std::convert::identity);
                let leader_lines = leader_lines.map(|look| {
                    warnings.extend(look.warnings, std::convert::identity);
                    look.value
                });
                let (bold, italic) = emphasis.drawn(text.bold);
                SeriesLabels::Values(Box::new(DataLabelText {
                    position,
                    turn,
                    size: text.size(size),
                    font: text.font(font),
                    bold,
                    italic,
                    caps: emphasis.capitals(text.caps),
                    fill: fill.value,
                    insets: *insets,
                    format: val_format,
                    point_formats: resolved_formats,
                    parts: DataLabelParts {
                        legend_key,
                        show_ser_name: show_ser,
                        show_cat_name: show_cat,
                        show_val,
                        bubble_size: if show_bubble {
                            BubbleSizeMode::Shown
                        } else {
                            BubbleSizeMode::Hidden
                        },
                        percent,
                        separator: parts_sep,
                    },
                    show_default,
                    point_overrides: resolved_points,
                    leader_lines,
                    box_look: box_look.filter(|_| rules.draws_style_look()),
                    text_align,
                    manual_size: None,
                }))
            }
        }
    }
}

/// Resolves value and percentage formats for series-level `parts` (when `active` is false, returns
/// benign placeholders because only per-point overrides are displayed). A percent where
/// `allow_percent` does not hold is not shown where `rules` draw labels without the parts that
/// their chart does not have, and leaves the labels out elsewhere or when no other part is shown.
/// When a pie/doughnut label shows a percentage and carries an explicit percentage `c:numFmt`,
/// that percentage format applies to the percentage while the raw value keeps `source_format`.
fn resolve_series_parts(
    active: bool,
    mut parts: MarkupLabelParts,
    (format, source_format): (&FormatCode, &FormatCode),
    (allow_percent, show_bubble, rules): (bool, bool, PlotRules),
) -> Option<(LabelFormat, PercentMode, Option<String>, bool, bool, bool)> {
    if !active {
        return Some((
            LabelFormat::all_digits(),
            PercentMode::Hidden,
            parts.separator,
            false,
            false,
            false,
        ));
    }
    if parts.percent == MarkupPercent::Shown && !allow_percent {
        let other_part =
            parts.show_val || parts.show_cat_name || parts.show_ser_name || show_bubble;
        if !rules.draws_without_absent_parts() || !other_part {
            return None;
        }
        parts.percent = MarkupPercent::Hidden;
    }
    if !parts.show_val
        && !parts.show_cat_name
        && !parts.show_ser_name
        && !show_bubble
        && parts.percent == MarkupPercent::Hidden
    {
        return None;
    }
    let val_code = if parts.percent == MarkupPercent::Shown
        && parts.own_format.as_ref().is_some_and(|f| f.0.contains('%'))
    {
        source_format
    } else {
        format
    };
    let val_format = if parts.show_val {
        val_code.decided(rules, LabelPlace::Data)?
    } else {
        LabelFormat::all_digits()
    };
    let percent = resolved_percent_mode(parts.percent, parts.own_format.as_ref(), rules)?;
    Some((
        val_format,
        percent,
        parts.separator,
        parts.show_ser_name,
        parts.show_cat_name,
        parts.show_val,
    ))
}

/// Resolves value and percentage formats required by dynamic `<a:fld>` fields inside custom
/// `rich` paragraphs (`VALUE` and `PERCENTAGE`).
fn resolve_rich_field_formats(
    rich: &[RichLabelParagraph],
    parts: &MarkupLabelParts,
    (format, source_format): (&FormatCode, &FormatCode),
    (allow_percent, rules): (bool, PlotRules),
) -> Option<(LabelFormat, PercentMode)> {
    let has_value = rich.iter().any(|p| p.parts.contains(&RichLabelPart::Value));
    let has_percent = rich
        .iter()
        .any(|p| p.parts.contains(&RichLabelPart::Percentage));
    if has_percent && !allow_percent {
        return None;
    }
    let val_code = if allow_percent
        && (has_percent || parts.percent == MarkupPercent::Shown)
        && parts.own_format.as_ref().is_some_and(|f| f.0.contains('%'))
    {
        source_format
    } else {
        format
    };
    let val_format = if has_value {
        val_code.decided(rules, LabelPlace::Data)?
    } else {
        LabelFormat::all_digits()
    };
    let percent = if has_percent {
        resolved_percent_mode(MarkupPercent::Shown, parts.own_format.as_ref(), rules)?
    } else {
        PercentMode::Hidden
    };
    Some((val_format, percent))
}

/// Resolves every parsed `<c:dLbl>` override into [`PointLabelOverride`], returning `None` if any
/// point uses an unsupported position, format, or percentage mode, or shows a legend key that
/// `rules` do not draw ([`PlotRules::draws_label_keys`]). Where `rules` draw a point's label
/// without the parts that its chart does not have ([`PlotRules::draws_without_absent_parts`]),
/// its bubble size and, outside a pie or a doughnut (`allow_percent`), its percent are not
/// shown; else a point that shows them leaves the series' labels out.
fn resolve_point_overrides(
    overrides: Vec<(usize, MarkupPointLabel)>,
    series_position: DataLabelPosition,
    (drawn_at, allow_percent, allow_bubble, square_keys, rules): (
        &[DataLabelPosition],
        bool,
        bool,
        bool,
        PlotRules,
    ),
    text: &ChartText,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Option<Vec<(usize, PointLabelOverride)>> {
    let mut out = Vec::with_capacity(overrides.len());
    for (idx, item) in overrides {
        match item {
            MarkupPointLabel::Deleted => out.push((idx, PointLabelOverride::Deleted)),
            MarkupPointLabel::Custom(spec) => {
                let spec = *spec;
                let effective_pos = if spec.position == DataLabelPosition::Default
                    && !drawn_at.contains(&DataLabelPosition::Default)
                {
                    series_position
                } else {
                    spec.position
                };
                if !drawn_at.contains(&effective_pos) {
                    return None;
                }
                let show_bubble = spec.bubble_size && allow_bubble;
                let parts = drawn_point_parts(
                    spec.parts,
                    (spec.bubble_size && !allow_bubble, spec.labels_format),
                    (allow_percent, square_keys, rules),
                )?;
                let legend_key = parts.legend_key;
                let (val_format, percent, sep, show_ser, show_cat, show_val) =
                    if let Some(rich) = spec.rich_lines.as_deref() {
                        let (val_format, percent) = resolve_rich_field_formats(
                            rich,
                            &parts,
                            (&spec.format, &spec.source_format),
                            (allow_percent, rules),
                        )?;
                        (val_format, percent, parts.separator, false, false, false)
                    } else {
                        resolve_series_parts(
                            true,
                            parts,
                            (&spec.format, &spec.source_format),
                            (allow_percent, show_bubble, rules),
                        )?
                    };
                let fill = *spec.fill;
                warnings.extend(fill.warnings, std::convert::identity);
                let (bold, italic) = spec.emphasis.drawn(text.bold);
                out.push((
                    idx,
                    PointLabelOverride::Custom(Box::new(PointLabelSpec {
                        label: DataLabelText {
                            position: effective_pos,
                            turn: spec.turn,
                            size: text.size(spec.size),
                            font: text.font(spec.font),
                            bold,
                            italic,
                            caps: spec.emphasis.capitals(text.caps),
                            fill: fill.value,
                            insets: spec.insets,
                            format: val_format,
                            point_formats: Vec::new(),
                            parts: DataLabelParts {
                                legend_key,
                                show_ser_name: show_ser,
                                show_cat_name: show_cat,
                                show_val,
                                bubble_size: if show_bubble {
                                    BubbleSizeMode::Shown
                                } else {
                                    BubbleSizeMode::Hidden
                                },
                                percent,
                                separator: sep,
                            },
                            show_default: true,
                            point_overrides: Vec::new(),
                            leader_lines: None,
                            box_look: spec
                                .box_look
                                .filter(|_| rules.draws_style_look())
                                .map(Box::new),
                            text_align: spec.text_align,
                            manual_size: spec.manual_size,
                        },
                        rich_lines: spec.rich_lines,
                        layout: spec.layout,
                    })),
                ));
            }
        }
    }
    Some(out)
}

/// The parts of a point's own label, `parts`, as `rules` draw them: `None` when the label shows
/// a legend key that `rules` do not draw for the series' kind (`square_keys`), or a bubble size
/// (`bubble_size`) that they do not leave out. Where `rules` draw a point's label without the
/// parts that its chart does not have ([`PlotRules::draws_without_absent_parts`]), its bubble
/// size and, outside a pie or a doughnut (`allow_percent`), its percent are not shown. A label
/// without its own separator takes the default of `rules`, and one without its own number format
/// takes the labels' format (`labels_format`) where `rules` say so.
fn drawn_point_parts(
    mut parts: MarkupLabelParts,
    (bubble_size, labels_format): (bool, Option<FormatCode>),
    (allow_percent, square_keys, rules): (bool, bool, PlotRules),
) -> Option<MarkupLabelParts> {
    let absent_parts = rules.draws_without_absent_parts();
    if !parts.legend_key.drawn(square_keys, rules) || (bubble_size && !absent_parts) {
        return None;
    }
    if absent_parts && !allow_percent {
        parts.percent = MarkupPercent::Hidden;
    }
    let defaults = rules.point_label_defaults();
    if parts.separator.is_none() {
        parts.separator = defaults.separator.map(str::to_owned);
    }
    if defaults.labels_format && parts.own_format.is_none() {
        parts.own_format = labels_format;
    }
    Some(parts)
}

/// Resolves how `c:showPercent` formats slice shares: `PercentMode::Hidden` when off,
/// `PercentMode::Integer` when Word shows whole percents that it moves toward a sum of 100
/// (omitted, source-linked, `"0%"`, or a non-percentage format), `PercentMode::Format(fmt)` for an explicit
/// decimal percentage format such as `"0.0%"`, or `None` when an explicit percentage format is
/// unsupported by `rules`.
fn resolved_percent_mode(
    percent: MarkupPercent,
    own_format: Option<&FormatCode>,
    rules: PlotRules,
) -> Option<PercentMode> {
    if percent == MarkupPercent::Hidden {
        return Some(PercentMode::Hidden);
    }
    let Some(own) = own_format else {
        return Some(PercentMode::Integer);
    };
    let trimmed = own.0.trim();
    if !trimmed.contains('%') || trimmed == "0%" {
        return Some(PercentMode::Integer);
    }
    own.decided(rules, LabelPlace::Data)
        .map(PercentMode::Format)
}

/// Reads non-source-linked `<c:numFmt formatCode="..."/>` on `node`, if present.
fn own_num_fmt(doc: &Document, node: NodeId) -> Option<FormatCode> {
    doc.child(node, C, "numFmt")
        .filter(|&own| {
            !doc.attribute(own, None, "sourceLinked")
                .is_some_and(f_office_drawingml::boolean)
        })
        .map(|own| {
            FormatCode(
                doc.attribute(own, None, "formatCode")
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
}

/// Result of reading `<c15:layout><c:manualLayout>` on a per-point `<c:dLbl>`.
enum ManualSizeRead {
    /// No `<c15:layout><c:manualLayout>` size written.
    Absent,
    /// Positive `(w, h)` fractions of the chart frame.
    Size(PointLabelSize),
    /// A `c15:layout` size was written with a missing or non-positive width or height, which
    /// collapses the label box to zero area in Word.
    Empty,
}

/// Reads `<c15:layout><c:manualLayout><c:w>/<c:h>` inside `<c:dLbl><c:extLst><c:ext>`.
fn read_point_manual_size(reader: &mut PartReader, point: NodeId) -> ManualSizeRead {
    let doc = reader.doc;
    let Some(extensions) = doc.child(point, C, "extLst") else {
        return ManualSizeRead::Absent;
    };
    let Some(manual) = doc
        .child_elements(extensions)
        .filter(|&ext| doc.is(ext, C, "ext"))
        .find_map(|ext| {
            let layout = doc.child(ext, C15, "layout")?;
            doc.child(layout, C, "manualLayout")
        })
    else {
        return ManualSizeRead::Absent;
    };
    let parsed = ManualLayout::read(reader, manual);
    match parsed.edges {
        [_, _, None, None] => ManualSizeRead::Absent,
        [_, _, Some(width), Some(height)] if width > Decimal::ZERO && height > Decimal::ZERO => {
            ManualSizeRead::Size(PointLabelSize { width, height })
        }
        _ => ManualSizeRead::Empty,
    }
}

/// Reads `<c:layout>` on a per-point `<c:dLbl>` into [`PointLabelLayout`], or `None` if an
/// unsupported manual-layout mode is written.
fn read_point_layout(reader: &mut PartReader, point: NodeId) -> Option<PointLabelLayout> {
    let doc = reader.doc;
    let Some(layout) = doc.child(point, C, "layout") else {
        return Some(PointLabelLayout::Automatic);
    };
    let Some(manual) = doc.child(layout, C, "manualLayout") else {
        return Some(PointLabelLayout::Automatic);
    };
    let parsed = ManualLayout::read(reader, manual);
    let [x, y, _, _] = parsed.edges;
    match parsed.modes {
        [LayoutMode::Edge, LayoutMode::Edge] => Some(PointLabelLayout::Edge { x: x?, y: y? }),
        [LayoutMode::Factor, LayoutMode::Factor] => Some(PointLabelLayout::Offset {
            dx: x.unwrap_or(Decimal::ZERO),
            dy: y.unwrap_or(Decimal::ZERO),
        }),
        _ => None,
    }
}

/// Outcome of reading `<c:tx>` on a per-point `<c:dLbl>`.
enum RichTextRead {
    Absent,
    Lines(Vec<RichLabelParagraph>),
    Unsupported,
}

/// Reads `<c:tx>` on a per-point `<c:dLbl>`: `Absent` when missing, `Lines` for `<c:tx><c:rich>`
/// with one [`RichLabelParagraph`] per `<a:p>` (supporting `<a:r>`, `<a:br/>`, and dynamic
/// `<a:fld>` of types `VALUE`, `CATEGORYNAME`, `PERCENTAGE`, `SERIESNAME`), and `Unsupported`
/// for any other `<c:tx>` or unknown field type.
fn read_point_rich_lines(doc: &Document, point: NodeId) -> RichTextRead {
    let Some(tx) = doc.child(point, C, "tx") else {
        return RichTextRead::Absent;
    };
    let Some(rich) = doc.child(tx, C, "rich") else {
        return RichTextRead::Unsupported;
    };
    let mut lines = Vec::new();
    for para in doc.child_elements(rich).filter(|&n| doc.is(n, A, "p")) {
        let mut parts = Vec::new();
        for child in doc.child_elements(para) {
            if doc.is(child, A, "fld") {
                let part = match doc.attribute(child, None, "type") {
                    Some("VALUE") => RichLabelPart::Value,
                    Some("CATEGORYNAME") => RichLabelPart::CategoryName,
                    Some("PERCENTAGE") => RichLabelPart::Percentage,
                    Some("SERIESNAME") => RichLabelPart::SeriesName,
                    _ => return RichTextRead::Unsupported,
                };
                parts.push(part);
            } else if doc.is(child, A, "br") {
                push_rich_text(&mut parts, "\n");
            } else if doc.is(child, A, "r")
                && let Some(t) = doc.child(child, A, "t")
            {
                let text = doc.text_content(t);
                if !text.is_empty() {
                    push_rich_text(&mut parts, &text);
                }
            }
        }
        lines.push(RichLabelParagraph { parts });
    }
    if lines.iter().all(|p| p.parts.is_empty()) {
        RichTextRead::Unsupported
    } else {
        RichTextRead::Lines(lines)
    }
}

/// Appends literal text `text` to `parts`, coalescing adjacent `RichLabelPart::Text` runs.
fn push_rich_text(parts: &mut Vec<RichLabelPart>, text: &str) {
    if let Some(RichLabelPart::Text(prev)) = parts.last_mut() {
        prev.push_str(text);
    } else {
        parts.push(RichLabelPart::Text(text.to_owned()));
    }
}

/// Resolves per-point `<c:pt formatCode="...">` overrides for points drawn by series-level
/// value labels (skipping points already overridden or deleted in `overrides`).
fn resolve_point_formats(
    point_formats: Vec<(usize, FormatCode)>,
    overrides: &[(usize, PointLabelOverride)],
    active: bool,
    rules: PlotRules,
) -> Option<Vec<(usize, LabelFormat)>> {
    if !active || point_formats.is_empty() {
        return Some(Vec::new());
    }
    let mut resolved = Vec::with_capacity(point_formats.len());
    for (idx, code) in point_formats {
        if overrides.iter().any(|(i, _)| *i == idx) {
            continue;
        }
        resolved.push((idx, code.decided(rules, LabelPlace::Data)?));
    }
    Some(resolved)
}

/// Series-level `<c:dLbls>` defaults inherited by `<c:dLbl>` overrides when omitted.
struct SeriesLabelDefaults<'a> {
    format: &'a FormatCode,
    source_format: &'a FormatCode,
    point_formats: &'a [(usize, FormatCode)],
    own_format: Option<&'a FormatCode>,
    separator: Option<&'a str>,
    emphasis: Emphasis,
    turn: DataLabelTurn,
    size: Option<Length>,
    font: Option<&'a FontRef>,
    insets: Edges<Length>,
    box_look: Option<&'a DataLabelBox>,
    text_align: DataLabelTextAlign,
    node: NodeId,
}

/// Reads one `<c:dLbl>` child of `<c:dLbls>`, inheriting text properties and format from the
/// series-level `dLbls` where omitted. Returns `None` if the `<c:dLbl>` uses an unsupported
/// feature (a legend key flag that it does not write, a legend key beside rich text or without a
/// part, unknown position, unsupported layout, or non-rich `c:tx`).
/// The legend key of the point's own label `point`, with a missing flag read as `missing` says,
/// or `None` when the label does not write its key flag where that reading is not known, which
/// leaves its series' labels out.
fn point_label_key(doc: &Document, point: NodeId, missing: MissingFlags) -> Option<LabelKeyMode> {
    match Flag::of(doc, point, "showLegendKey") {
        Flag::Missing if missing == MissingFlags::Unknown => None,
        flag => Some(LabelKeyMode::of(flag.reads_on(missing, false))),
    }
}

/// Resolves a per-point `<c:dLbl>` box look: replaces `<c:dLbls><c:spPr>` wholesale when
/// `<c:dLbl>` writes its own `<c:spPr>`, and inherits `fallback` when `<c:dLbl>` omits `<c:spPr>`.
fn point_box_look(
    doc: &Document,
    point: NodeId,
    fallback: Option<&DataLabelBox>,
) -> Option<DataLabelBox> {
    match doc.child(point, C, "spPr") {
        Some(sp_pr) => read_label_box(doc, sp_pr),
        None => fallback.cloned(),
    }
}

/// Resolves a per-point `<c:dLbl>`'s `(own_format, effective_format, source_format)`.
fn point_label_formats(
    doc: &Document,
    point: NodeId,
    idx: usize,
    series: &SeriesLabelDefaults<'_>,
) -> (Option<FormatCode>, FormatCode, FormatCode) {
    let own_format = own_num_fmt(doc, point);
    let explicitly_linked = doc.child(point, C, "numFmt").is_some_and(|n| {
        doc.attribute(n, None, "sourceLinked")
            .is_some_and(f_office_drawingml::boolean)
    });
    let pt_source = series
        .point_formats
        .iter()
        .find(|(i, _)| *i == idx)
        .map_or(series.source_format, |(_, code)| code);
    let format = own_format.clone().unwrap_or_else(|| {
        if explicitly_linked || series.own_format.is_none() {
            pt_source.clone()
        } else {
            series.format.clone()
        }
    });
    (own_format, format, pt_source.clone())
}

fn read_point_label(
    reader: &mut PartReader,
    point: NodeId,
    series: &SeriesLabelDefaults<'_>,
) -> Option<(usize, MarkupPointLabel)> {
    let doc = reader.doc;
    let idx = read_value(reader, point, "idx", |v| v.parse::<usize>().ok())?;
    if Flag::of(doc, point, "delete").is_on() {
        return Some((idx, MarkupPointLabel::Deleted));
    }
    // A point's own label shows a part whose flag it does not write, where the reading of
    // missing flags is not known.
    let missing = reader.missing_chart_flags();
    let shown = |name| Flag::of(doc, point, name).reads_on(missing, true);
    let bubble_size = shown("showBubbleSize");
    let legend_key = point_label_key(doc, point, missing)?;
    let position = DataLabelPosition::own(doc, point);
    if position == DataLabelPosition::Other {
        return None;
    }
    let layout = read_point_layout(reader, point)?;
    let manual_size = match read_point_manual_size(reader, point) {
        ManualSizeRead::Absent => None,
        ManualSizeRead::Size(size) => Some(size),
        ManualSizeRead::Empty => return Some((idx, MarkupPointLabel::Deleted)),
    };
    let rich_lines = match read_point_rich_lines(doc, point) {
        RichTextRead::Absent => None,
        RichTextRead::Lines(lines) => Some(lines),
        RichTextRead::Unsupported => return None,
    };
    let show_val = shown("showVal");
    let show_cat_name = shown("showCatName");
    let show_ser_name = shown("showSerName");
    let show_percent = shown("showPercent");
    let any_part = show_val || show_cat_name || show_ser_name || show_percent || bubble_size;
    if legend_key.is_shown() && (rich_lines.is_some() || !any_part) {
        return None;
    }
    if rich_lines.is_none() && !any_part {
        return Some((idx, MarkupPointLabel::Deleted));
    }
    let (own_format, format, source_format) = point_label_formats(doc, point, idx, series);
    let separator = doc
        .child(point, C, "separator")
        .map(|sep| doc.text_content(sep))
        .or_else(|| series.separator.map(str::to_owned));
    let body = doc
        .child(point, C, "txPr")
        .and_then(|text| doc.child(text, A, "bodyPr"));
    let turn = DataLabelTurn::of_point(doc, point, body, series.turn);
    let insets = body.map_or(series.insets, |_| {
        body_insets(reader, body, CHART_DATA_LABEL_INSETS)
    });
    let own_fill = text_fill(doc, point);
    let fill = if own_fill.value.is_some() {
        own_fill
    } else {
        text_fill(doc, series.node)
    };
    let box_look = point_box_look(doc, point, series.box_look);
    let text_align = DataLabelTextAlign::of_point(doc, point, series.text_align);
    Some((
        idx,
        MarkupPointLabel::Custom(Box::new(MarkupPointSpec {
            position,
            turn,
            size: text_size(reader, point).or(series.size),
            font: text_font(doc, point).or_else(|| series.font.cloned()),
            fill: Box::new(fill),
            insets,
            format,
            source_format,
            parts: MarkupLabelParts {
                legend_key,
                show_ser_name,
                show_cat_name,
                show_val,
                percent: if show_percent {
                    MarkupPercent::Shown
                } else {
                    MarkupPercent::Hidden
                },
                separator,
                own_format,
            },
            bubble_size,
            labels_format: series.own_format.cloned(),
            emphasis: Emphasis::read(doc, point).or(series.emphasis),
            rich_lines,
            layout,
            manual_size,
            text_align,
            box_look,
        })),
    ))
}

/// The data labels `labels` of a series (its own `c:dLbls`, else its group's) whose cached
/// values have the format code `source`. Supports any non-empty combination of `c:showSerName`,
/// `c:showCatName`, `c:showVal`, and `c:showPercent`, with the legend key (`c:showLegendKey`),
/// optional `<c:separator>` and per-point `<c:dLbl>` overrides when F-Office reads the position
/// ([`DataLabelPosition`]), and with the bubble size that they show; their number format code is their `c:numFmt`'s, else
/// `source` when it is linked to the source or missing. Labels that are deleted and show no
/// point are hidden.
/// Reads the display flags and separator of a series `<c:dLbls>` element, returning
/// `(parts, show_bubble, any_part)`.
fn read_series_label_parts(
    doc: &Document,
    labels: NodeId,
    missing: MissingFlags,
    own_format: Option<FormatCode>,
) -> (MarkupLabelParts, bool, bool) {
    let shown = |name| Flag::of(doc, labels, name).reads_on(missing, false);
    let show_val = shown("showVal");
    let show_cat_name = shown("showCatName");
    let show_ser_name = shown("showSerName");
    let show_percent = shown("showPercent");
    let show_bubble = shown("showBubbleSize");
    let any_part = show_val || show_cat_name || show_ser_name || show_percent || show_bubble;
    let parts = MarkupLabelParts {
        legend_key: LabelKeyMode::of(shown("showLegendKey")),
        show_ser_name,
        show_cat_name,
        show_val,
        percent: if show_percent {
            MarkupPercent::Shown
        } else {
            MarkupPercent::Hidden
        },
        separator: doc
            .child(labels, C, "separator")
            .map(|sep| doc.text_content(sep)),
        own_format,
    };
    (parts, show_bubble, any_part)
}

fn label_markup(
    reader: &mut PartReader,
    labels: Option<NodeId>,
    source: &FormatCode,
    point_formats: &[(usize, FormatCode)],
) -> LabelMarkup {
    let doc = reader.doc;
    let Some(labels) = labels else {
        return LabelMarkup::Hidden;
    };
    let points: Vec<NodeId> = doc
        .child_elements(labels)
        .filter(|&node| doc.is(node, C, "dLbl"))
        .collect();
    let missing = reader.missing_chart_flags();
    let show_default = shows_labels(doc, labels, missing);
    if !show_default
        && !points
            .iter()
            .any(|&point| shows_labels(doc, point, missing))
    {
        return LabelMarkup::Hidden;
    }
    let own_format = own_num_fmt(doc, labels);
    let format = own_format.clone().unwrap_or_else(|| source.clone());
    let (parts, show_bubble, any_part) = read_series_label_parts(doc, labels, missing, own_format);
    let position = DataLabelPosition::own(doc, labels);
    if show_default && (!any_part || position == DataLabelPosition::Other) {
        return LabelMarkup::Other;
    }
    let body = doc
        .child(labels, C, "txPr")
        .and_then(|text| doc.child(text, A, "bodyPr"));
    let turn = DataLabelTurn::of_body(doc, body).unwrap_or_default();
    let size = text_size(reader, labels);
    let font = text_font(doc, labels);
    let insets = body_insets(reader, body, CHART_DATA_LABEL_INSETS);
    let emphasis = Emphasis::read(doc, labels);
    let box_look = doc
        .child(labels, C, "spPr")
        .and_then(|s| read_label_box(doc, s));
    let text_align = DataLabelTextAlign::of_container(
        doc,
        doc.child(labels, C, "txPr"),
        DataLabelTextAlign::default(),
    );
    let defaults = SeriesLabelDefaults {
        format: &format,
        source_format: source,
        point_formats,
        own_format: parts.own_format.as_ref(),
        separator: parts.separator.as_deref(),
        emphasis,
        turn,
        size,
        font: font.as_ref(),
        insets,
        box_look: box_look.as_ref(),
        text_align,
        node: labels,
    };
    let Some(point_overrides) = points
        .into_iter()
        .map(|point| read_point_label(reader, point, &defaults))
        .collect::<Option<Vec<_>>>()
    else {
        return LabelMarkup::Other;
    };
    let linked_point_formats = if parts.own_format.is_none() {
        point_formats.to_vec()
    } else {
        Vec::new()
    };
    LabelMarkup::Values {
        show_default,
        bubble_size: show_bubble,
        position,
        turn,
        size,
        font,
        fill: Box::new(text_fill(doc, labels)),
        emphasis,
        insets: Box::new(insets),
        format,
        source_format: source.clone(),
        parts: Box::new(parts),
        point_formats: linked_point_formats,
        point_overrides,
        leader_lines: extension_leader_lines(reader, labels).map(Box::new),
        box_look: box_look.map(Box::new),
        text_align,
    }
}

/// Reads the visible shape box (`c:spPr`) of a `<c:dLbls>` or `<c:dLbl>` element: solid or pattern
/// fill, linear gradient fill, perimeter outline, and optional outer shadow. Returns `None` when
/// `<c:spPr>` paints neither a fill nor a border (such as `<a:noFill/><a:ln><a:noFill/></a:ln>`).
fn read_label_box(doc: &Document, sp_pr: NodeId) -> Option<DataLabelBox> {
    let look = columns_area(ShapeLook::read(
        doc,
        (Some(sp_pr), None),
        &mut Warnings::new(),
    ));
    let has_solid = doc.child(sp_pr, A, "solidFill").is_some();
    let gradient = (!has_solid)
        .then(|| {
            doc.child(sp_pr, A, "gradFill")
                .and_then(|grad| LinearGradient::read(doc, grad, &mut Warnings::new()))
        })
        .flatten();
    let has_fill = has_solid || look.pattern().is_some() || gradient.is_some();
    let has_line = doc.child(sp_pr, A, "ln").is_some_and(|ln| {
        doc.child(ln, A, "solidFill").is_some() || doc.child(ln, A, "pattFill").is_some()
    });
    if !has_fill && !has_line {
        return None;
    }
    let shadow = f_office_drawingml::effect::effects(doc, sp_pr, &mut Warnings::new());
    Some(DataLabelBox {
        look,
        gradient,
        shadow,
    })
}

/// The leader lines that the extension of the data labels `labels` (`c:dLbls/c:extLst/c:ext`)
/// shows, which Word draws in bar, column and line charts: `None` unless its flag
/// (`c15:showLeaderLines`) is on, else the look of its `c15:leaderLines`.
fn extension_leader_lines(reader: &PartReader, labels: NodeId) -> Option<Look<LeaderLines>> {
    let doc = reader.doc;
    let extensions = doc.child(labels, C, "extLst")?;
    doc.child_elements(extensions)
        .filter(|&extension| doc.is(extension, C, "ext"))
        .find_map(|extension| {
            let flag = doc.child(extension, C15, "showLeaderLines")?;
            doc.attribute(flag, None, "val")
                .is_none_or(f_office_drawingml::boolean)
                .then(|| pie::leader_look(reader, doc.child(extension, C15, "leaderLines")))
        })
}

/// `Ok` when each condition holds, else the reason of the first that does not.
fn meets<const N: usize>(conditions: [(bool, ChartReason); N]) -> Result<(), ChartReason> {
    conditions
        .into_iter()
        .find(|&(holds, _)| !holds)
        .map_or(Ok(()), |(_, reason)| Err(reason))
}

/// Where the plot area of a drawn chart stands (`c:layout` of `c:plotArea`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlotPlace {
    /// Where the application puts it: the part gives no manual layout.
    Automatic,
    /// The box of a manual layout in the edge mode.
    Manual(PlotLayout),
    /// A manual layout in another mode, or one without its whole box.
    Other,
}

/// A number format code as a chart part writes it: the `formatCode` of a `c:numFmt`, or the
/// `c:formatCode` of a series' cache (`c:numCache`), which a format linked to the source takes.
/// The reader's plot rules decide the label format that it gives ([`PlotRules::label_format`]).
#[derive(Clone, Debug, PartialEq, Eq)]
struct FormatCode(String);

impl FormatCode {
    /// The code `General`, of a cache that writes none.
    fn general() -> Self {
        Self("General".to_owned())
    }

    /// Whether the code is `General`, whose case does not count.
    fn is_general(&self) -> bool {
        self.0.trim().eq_ignore_ascii_case("General")
    }

    /// The label format that the code gives under `rules` to a label at `place`, or `None`
    /// for a format that the target does not write.
    fn decided(&self, rules: PlotRules, place: LabelPlace) -> Option<LabelFormat> {
        rules.label_format(&self.0, place)
    }
}

/// Where the legend of a drawn chart stands (`c:legendPos`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegendPlace {
    /// Below the plot area (`b`).
    Bottom,
    /// Above the plot area (`t`).
    Top,
    /// At the left (`l`).
    Left,
    /// At the right (`r`).
    Right,
    /// At the top right corner (`tr`).
    TopRight,
}

/// The manual layout of a plot area (ECMA-376 Part 1, 21.2.2.95).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlotLayout {
    /// Whether the box is the plot area itself (`inner`), or the plot area with its tick
    /// labels (`outer`, the default).
    pub inner: bool,
    /// The box.
    pub edges: LayoutBox,
}

/// The box of a manual layout (ECMA-376 Part 1, 21.2.2.95), as parts of the chart's width and
/// height under each axis's position and size mode (`edge` or `factor`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutBox {
    /// The horizontal position (`c:x`).
    pub x: Decimal,
    /// The vertical position (`c:y`).
    pub y: Decimal,
    /// The width or right edge (`c:w`).
    pub w: Decimal,
    /// The height or bottom edge (`c:h`).
    pub h: Decimal,
    /// How `x` and `y` count (`c:xMode`, `c:yMode`).
    pub modes: [LayoutMode; 2],
    /// How `w` and `h` count (`c:wMode`, `c:hMode`).
    pub size_modes: [LayoutMode; 2],
}

impl LayoutBox {
    /// A manual layout box in the classic `edge` position and `factor` size mode.
    #[cfg(test)]
    #[must_use]
    pub const fn edge(x: Decimal, y: Decimal, w: Decimal, h: Decimal) -> Self {
        Self {
            x,
            y,
            w,
            h,
            modes: [LayoutMode::Edge; 2],
            size_modes: [LayoutMode::Factor; 2],
        }
    }

    /// Whether either `x` or `y` is offset in `factor` mode relative to the element's automatic
    /// position.
    #[must_use]
    pub fn has_factor_pos(self) -> bool {
        self.modes[0] == LayoutMode::Factor || self.modes[1] == LayoutMode::Factor
    }
}

/// The manual layout of a legend (`c:layout` of `c:legend`), carrying both its box and whether
/// `<c:layoutTarget>` was written explicitly (which stops Word from reserving automatic legend
/// room on the plot area).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegendLayout {
    /// The box.
    pub edges: LayoutBox,
    /// Whether `<c:layoutTarget>` was explicitly present on the legend's `<c:manualLayout>`.
    pub has_target: bool,
}

/// The box that a drawn chart's legend stands in (`c:layout` of `c:legend`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegendBox {
    /// The application's box at the legend's place: the part gives no manual layout.
    Automatic,
    /// The box of a manual layout.
    Manual(LegendLayout),
    /// A manual layout without its whole box.
    Other,
}

impl LegendBox {
    /// Whether `<c:layoutTarget>` was explicitly present on a manual legend layout.
    #[must_use]
    pub fn has_layout_target(self) -> bool {
        matches!(
            self,
            Self::Manual(LegendLayout {
                has_target: true,
                ..
            })
        )
    }
}

/// What a value axis sets of its scale (`c:scaling`, `c:majorUnit`, and `c:minorUnit`), each
/// `None` when the application chooses it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SetScale {
    /// The lowest value (`c:min`).
    pub min: Option<Decimal>,
    /// The highest value (`c:max`).
    pub max: Option<Decimal>,
    /// The step between two major gridlines (`c:majorUnit`), above zero.
    pub major_unit: Option<Decimal>,
    /// The step between two minor gridlines (`c:minorUnit`), above zero.
    pub minor_unit: Option<Decimal>,
    /// The base of a logarithmic value scale (`c:scaling/c:logBase`), in `[2, 1000]`.
    pub log_base: Option<Decimal>,
    /// Whether the value axis runs in reverse (`c:scaling/c:orientation val="maxMin"`).
    pub reversed: bool,
}

impl SetScale {
    /// The same scale in the display units `unit`: each set value divided by it, or `None` when
    /// a quotient leaves the range of a [`Decimal`].
    fn divided_by(self, unit: Decimal) -> Option<Self> {
        let divided = |value: Option<Decimal>| match value {
            Some(value) => value.divided_by(unit).map(Some),
            None => Some(None),
        };
        Some(Self {
            min: divided(self.min)?,
            max: divided(self.max)?,
            major_unit: divided(self.major_unit)?,
            minor_unit: divided(self.minor_unit)?,
            log_base: self.log_base,
            reversed: self.reversed,
        })
    }
}

/// The display units of a value axis (`c:dispUnits`): the unit that the values of the series on
/// the axis are divided by, for its scale, its labels and the data labels, and whether the axis
/// shows the unit's label (`c:dispUnitsLbl`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DisplayUnits {
    /// The unit, above zero: the power of ten of a built-in unit (`c:builtInUnit`), or a unit of
    /// the axis' own (`c:custUnit`).
    pub unit: Decimal,
    /// Whether the axis shows the unit's label (`c:dispUnitsLbl`).
    pub label: bool,
}

impl DisplayUnits {
    /// Reads the display units of the value axis `axis` (`c:dispUnits`), with the title of their
    /// label (`c:dispUnitsLbl`) when the axis shows one, whose text without its own (`c:tx`) is
    /// the unit's automatic name: `None` without them, and when its unit does not read or is not
    /// above zero, which counts as missing with a warning. A built-in unit without a value is
    /// thousands, the schema's default.
    fn read(reader: &mut PartReader, axis: NodeId) -> Option<(Self, Option<OwnTitle>)> {
        let doc = reader.doc;
        let units = doc.child(axis, C, "dispUnits")?;
        let (unit, name) = if doc.child(units, C, "custUnit").is_some() {
            let unit = read_value(reader, units, "custUnit", |text| {
                Decimal::parse(text).filter(|unit| unit.is_positive())
            })?;
            (unit, custom_unit_name(unit))
        } else {
            let built_in = doc.child(units, C, "builtInUnit")?;
            let (text, name) = if doc.attribute(built_in, None, "val").is_some() {
                val_case(reader, units, "builtInUnit", BUILT_IN_UNITS)?
            } else {
                THOUSANDS
            };
            (Decimal::parse(text)?, Some(name.to_owned()))
        };
        let label = doc.child(units, C, "dispUnitsLbl");
        let title = label.map(|label| {
            let placeholder = name.map_or(OwnText::Undrawn, |name| OwnText::Lines(vec![name]));
            OwnTitle {
                turn: TitleTurn::of_unit_label(doc, label),
                ..shown_title(reader, label, placeholder)
            }
        });
        let units = Self {
            unit,
            label: label.is_some(),
        };
        Some((units, title))
    }
}

/// The automatic name of the custom unit `unit` in a unit label: `x` and the unit as a whole
/// number, or `None` for a unit that is not whole or whose digits do not fit in 64 bits.
fn custom_unit_name(unit: Decimal) -> Option<String> {
    let unit = unit.normalized();
    let exponent = u32::try_from(unit.exponent).ok()?;
    let whole = unit.digits.checked_mul(TENTHS.checked_pow(exponent)?)?;
    Some(format!("x {whole}"))
}

/// The unit `thousands` of `ST_BuiltInUnit`, the default of `c:builtInUnit`, with its automatic
/// name, as in [`BUILT_IN_UNITS`].
const THOUSANDS: (&str, &str) = ("1E3", "Thousands");

/// `ST_BuiltInUnit` (ECMA-376 Part 1, 21.2.3.6): the number that each built-in unit divides the
/// values by, as decimal text, and the automatic name of the unit that its label shows.
const BUILT_IN_UNITS: &Values<(&str, &str)> = &Values::new(&[
    own("hundreds", ("1E2", "Hundreds")),
    own("thousands", THOUSANDS),
    own("tenThousands", ("1E4", "x 10000")),
    own("hundredThousands", ("1E5", "x 100000")),
    own("millions", ("1E6", "Millions")),
    own("tenMillions", ("1E7", "x 10000000")),
    own("hundredMillions", ("1E8", "x 100000000")),
    own("billions", ("1E9", "Billions")),
    own("trillions", ("1E12", "Trillions")),
]);

/// The title of a chart (`c:title`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Title {
    /// The number of its lines: of its paragraphs, or one for an automatic title.
    pub lines: usize,
    /// Its size.
    pub size: Length,
    /// The font of its face: the first that its places name, or else the chart text's.
    pub font: FontRef,
    /// Its text, where the target draws it ([`PlotRules::draws_title_text`]).
    pub text: Option<TitleText>,
    /// The top left corner of its manual layout, or `None` at the automatic place.
    pub corner: Option<LayoutCorner>,
    /// Whether `<c:overlay val="1"/>` (or omitted `<c:overlay>` under `MissingFlags::On`) lays
    /// the title over the plot area without reserving top plot or legend room.
    pub overlay: bool,
}

/// The top left corner or offset that a manual layout gives for a title (ECMA-376 Part 1,
/// 21.2.2.95), as parts of the chart's width and height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutCorner {
    /// The horizontal position or offset (`c:x`).
    pub x: Decimal,
    /// The vertical position or offset (`c:y`).
    pub y: Decimal,
    /// Optional vertical height (`c:h`) used only when `yMode` is `factor`.
    pub h: Option<Decimal>,
    /// How `x` and `y` count (`c:xMode`, `c:yMode`).
    pub modes: [LayoutMode; 2],
}

impl LayoutCorner {
    /// A manual corner in the classic `edge` mode.
    #[cfg(test)]
    #[must_use]
    pub const fn edge(x: Decimal, y: Decimal) -> Self {
        Self {
            x,
            y,
            h: None,
            modes: [LayoutMode::Edge; 2],
        }
    }
}

/// The text of a chart's own title or axis title that F-Office draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TitleText {
    /// The plain text of each line: of each paragraph, or the cached text of a reference.
    pub lines: Vec<String>,
    /// The font of its face (first run / title default).
    pub font: FontRef,
    /// Whether its default face is bold.
    pub bold: bool,
    /// Whether its default face is italic.
    pub italic: bool,
    /// Its default capitals.
    pub caps: TextCaps,
    /// Its default fill, or `None` when it sets none.
    pub fill: Option<DrawColor>,
    /// The smallest size at which its characters are kerned, in half-points: the `kern` of the
    /// first of its places that writes one, else of the chart's text, else 12 pt; 0 kerns no
    /// size.
    pub kern: i64,
    /// Per-line styled runs when runs differ in size, bold, italic, font, or fill (`None` when
    /// all runs share the uniform properties above and the title's `size`).
    pub(crate) styled_lines: Option<Vec<TitleParagraph>>,
    /// What its first place that says so writes of its complex script text.
    pub(crate) complex: ComplexText,
}

/// What the text properties of a chart element's text write of its complex script text: the
/// face that they name for it (`a:cs`) and the language of the run (`lang` of `a:rPr`), and the
/// script of its East Asian text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ComplexText {
    /// The face that the properties name for complex script text, or `None`.
    pub(crate) font: Option<FontRef>,
    /// The language of the run, or `None` for text without a run, such as a cached text.
    pub(crate) lang: Option<String>,
    /// The language by which its East Asian letters break: the first East Asian one of the run's
    /// language and its other language (`altLang`), or `None` for a run that names no language.
    pub(crate) breaks_as: Option<EastAsianLanguage>,
}

/// One paragraph (or newline-split line) of a mixed-format chart or axis title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TitleParagraph {
    /// The styled runs of the line (empty for a blank paragraph).
    pub(crate) runs: Vec<TitleRun>,
    /// The paragraph's resolved default size, used for blank lines.
    pub(crate) default_size: Length,
}

/// One styled run inside a [`TitleParagraph`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TitleRun {
    /// The text of the run (containing no `\n`).
    pub(crate) text: String,
    /// The run's resolved size.
    pub(crate) size: Length,
    /// The run's resolved font.
    pub(crate) font: FontRef,
    /// What the run writes of its complex script text, its own or else its paragraph's.
    pub(crate) complex: ComplexText,
    /// Whether the run is bold.
    pub(crate) bold: bool,
    /// Whether the run is italic.
    pub(crate) italic: bool,
    /// The run's capitals.
    pub(crate) caps: TextCaps,
    /// The run's fill, or `None` when it sets none.
    pub(crate) fill: Option<DrawColor>,
    /// The smallest size at which the run's characters are kerned, in half-points; 0 kerns no
    /// size.
    pub(crate) kern: i64,
    /// Baseline shift in thousandths of a percent (`a:rPr/@baseline`, ECMA-376 Part 1, 21.1.2.3.9),
    /// e.g. `30_000` for superscript or `-25_000` for subscript; `0` for normal baseline.
    pub(crate) baseline: i64,
}

/// Effect override on a chart series or point (`a:outerShdw` or `a:sp3d/a:bevelT`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PointEffect<T> {
    /// Point has no `<c:spPr>`: inherit the series' effect.
    Series,
    /// Inherit the chart style's theme effect from `a:effectStyleLst`.
    #[default]
    Theme,
    /// Explicit effect element on `<c:ser>` or `<c:dPt>`: its effect, or `None` when empty.
    Own(Option<T>),
}

/// Explicit effect overrides for one series and its points.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeriesEffects<T> {
    /// Series-level override (`Theme` when `<c:ser><c:spPr>` omits the effect element).
    pub series: PointEffect<T>,
    /// Point-level overrides keyed by point index (only points that write `<c:spPr>`).
    pub points: Vec<(usize, PointEffect<T>)>,
}

impl<T> Default for SeriesEffects<T> {
    fn default() -> Self {
        Self {
            series: PointEffect::Theme,
            points: Vec::new(),
        }
    }
}

impl<T: Clone + PartialEq> SeriesEffects<T> {
    /// Builds overrides for a series whose own override is `series` and whose point overrides come
    /// from `points`, or `None` when both inherit from the chart style's theme.
    fn from_points<P>(
        series: PointEffect<T>,
        points: &[P],
        index: impl Fn(&P) -> usize,
        get: impl Fn(&P) -> &PointEffect<T>,
    ) -> Option<Self> {
        let points: Vec<(usize, PointEffect<T>)> = points
            .iter()
            .filter_map(|p| match get(p) {
                PointEffect::Series => None,
                other => Some((index(p), other.clone())),
            })
            .collect();
        (series != PointEffect::Theme || !points.is_empty()).then_some(Self { series, points })
    }
}

impl<T> SeriesEffects<T> {
    /// Effective series-level effect falling back to `theme` unless the series wrote an explicit
    /// override.
    pub(crate) fn resolved_series<'a>(&'a self, theme: Option<&'a T>) -> Option<&'a T> {
        match &self.series {
            PointEffect::Own(own) => own.as_ref(),
            PointEffect::Theme | PointEffect::Series => theme,
        }
    }

    /// Effective effect of point `index`, falling back to [`Self::resolved_series`] when the point
    /// wrote no `<c:spPr>`.
    pub(crate) fn resolved_point<'a>(
        &'a self,
        index: usize,
        theme: Option<&'a T>,
    ) -> Option<&'a T> {
        match self.points.iter().find(|(at, _)| *at == index) {
            Some((_, PointEffect::Own(own))) => own.as_ref(),
            Some((_, PointEffect::Theme)) => theme,
            Some((_, PointEffect::Series)) | None => self.resolved_series(theme),
        }
    }

    /// Effective series-level effect for slot `series` of `list`, falling back to `theme`.
    pub(crate) fn resolve_series<'a>(
        list: &'a [Self],
        series: usize,
        theme: Option<&'a T>,
    ) -> Option<&'a T> {
        match list.get(series) {
            Some(item) => item.resolved_series(theme),
            None => theme,
        }
    }

    /// Effective point-level effect for `(series, point)` of `list`, falling back to `theme`.
    pub(crate) fn resolve_point<'a>(
        list: &'a [Self],
        series: usize,
        point: usize,
        theme: Option<&'a T>,
    ) -> Option<&'a T> {
        match list.get(series) {
            Some(item) => item.resolved_point(point, theme),
            None => theme,
        }
    }

    /// The effect of point `index` without a theme fallback: its own when explicitly written, else
    /// the series' own.
    #[cfg(test)]
    #[must_use]
    pub fn of_point(&self, index: usize) -> Option<&T> {
        self.resolved_point(index, None)
    }
}

/// Outer shadow overrides (`a:outerShdw`) for one series and its points.
pub type SeriesShadows = SeriesEffects<OuterShadow>;

/// 2-D shape bevel overrides (`a:sp3d/a:bevelT`) for one series and its points.
pub(crate) type SeriesBevels = SeriesEffects<ShapeBevel>;

/// Collects per-series effect overrides, keeping the list empty when every series inherits theme.
fn series_effects<T>(items: Vec<Option<SeriesEffects<T>>>) -> Vec<SeriesEffects<T>> {
    if items.iter().all(Option::is_none) {
        return Vec::new();
    }
    items.into_iter().map(Option::unwrap_or_default).collect()
}

/// Resolved chart-style outer shadow and 2-D shape bevel from a theme's `a:effectStyleLst`.
pub(crate) struct StyleEffects {
    /// Theme outer shadow for the chart's style row, if any.
    pub(crate) shadow: Option<OuterShadow>,
    /// Theme 2-D shape bevel for the chart's style row, if any.
    pub(crate) bevel: Option<ShapeBevel>,
}

/// Tracks whether a series and its points received automatic style fills (no explicit XML fill).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SeriesAutoFills {
    pub(crate) series: bool,
    pub(crate) overridden: Vec<usize>,
}

impl SeriesAutoFills {
    fn of(fill_written: bool, no_fill: bool, points: &[pie::PointFill]) -> Self {
        let series = !fill_written && !no_fill;
        let overridden = if series {
            points
                .iter()
                .filter(|p| p.written)
                .map(|p| p.index)
                .collect()
        } else {
            Vec::new()
        };
        Self { series, overridden }
    }

    pub(crate) fn is_series_auto(&self) -> bool {
        self.series
    }

    pub(crate) fn is_point_auto(&self, index: usize) -> bool {
        self.series && !self.overridden.contains(&index)
    }
}

impl Columns {
    /// Chart-style outer shadow and 2-D shape bevel from `theme`'s `a:effectStyleLst` for this
    /// chart's style row.
    pub(crate) fn style_effects(
        &self,
        theme: &f_office_drawingml::theme::ShapeTheme,
    ) -> StyleEffects {
        StyleEffects {
            shadow: self
                .style_effect_index
                .and_then(|idx| theme.effect_style_shadow(idx, None)),
            bevel: self
                .style_effect_index
                .and_then(|idx| theme.effect_style_bevel(idx)),
        }
    }

    /// Whether `series` received an automatic chart-style fill.
    pub(crate) fn is_series_auto_fill(&self, series: usize) -> bool {
        self.series_auto_fills
            .get(series)
            .is_some_and(SeriesAutoFills::is_series_auto)
    }

    /// Whether point `point` of `series` received an automatic chart-style fill.
    pub(crate) fn is_point_auto_fill(&self, series: usize, point: usize) -> bool {
        self.series_auto_fills
            .get(series)
            .is_some_and(|fills| fills.is_point_auto(point))
    }
}

/// A series of a column or line chart (`c:ser`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Series {
    /// The fill of its bars and of its legend key, or the color of its line.
    pub fill: SeriesFill,
    /// Its values, one for each category, `None` at a blank point that draws nothing.
    pub values: Vec<Option<Decimal>>,
    /// Its name (`c:tx`), which the legend shows, when the part caches one.
    pub name: Option<String>,
    /// What its data labels show.
    pub labels: SeriesLabels,
}

impl Series {
    /// Divides each value of the series by the display unit `unit` of its axis, where the axis
    /// has one, or gives `None` when a quotient leaves the range of a [`Decimal`].
    fn divide_by(&mut self, unit: Option<Decimal>) -> Option<()> {
        let Some(unit) = unit else {
            return Some(());
        };
        for value in self.values.iter_mut().flatten() {
            *value = value.divided_by(unit)?;
        }
        Some(())
    }
}

/// One bar point's resolved fill inside [`SeriesFill::BarPoints`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BarPointFill {
    /// A solid color fill.
    Color(DrawColor),
    /// A preset pattern fill.
    Pattern(PatternFill),
    /// Transparent / no fill (`a:noFill`).
    None,
}

/// The paint of a drawn series ([`Series`]): the fill of its bars and of its legend key, or the
/// color of its line.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SeriesFill {
    /// A color: the solid fill of its bars (`a:solidFill` of its `c:spPr`) or of its line
    /// (`a:solidFill` of the `a:ln` of its `c:spPr`), or its chart style's color.
    Color(DrawColor),
    /// A gradient fill of its bars (`a:gradFill` of its `c:spPr`) that F-Office paints.
    Gradient(LinearGradient),
    /// A preset pattern fill of its bars (`a:pattFill` of its `c:spPr`).
    Pattern(PatternFill),
    /// No fill (`a:noFill`): bars/lines draw no filled shape while keeping stack/cluster slots
    /// and legend text without a swatch.
    None,
    /// Per-category solid fills of a single-series bar/column or doughnut ring whose colors vary
    /// by point (listing category names in a single-series bar chart's legend).
    Points(Vec<DrawColor>),
    /// Per-point solid/pattern/noFill overrides on a bar/column series, keeping the series `base`
    /// fill for its legend swatch (or listing categories when `vary_legend` is set).
    BarPoints {
        /// The series' base fill for its legend swatch.
        base: Box<BarPointFill>,
        /// The resolved fill of each category's bar.
        points: Vec<BarPointFill>,
        /// Whether a single-series bar chart lists categories in its legend using `points`.
        vary_legend: bool,
    },
}

impl SeriesFill {
    /// Its color, or `None` for a gradient, pattern, no fill, or per-point fills.
    #[cfg(test)]
    #[must_use]
    pub fn color(&self) -> Option<&DrawColor> {
        match self {
            Self::Color(color) => Some(color),
            Self::Gradient(_)
            | Self::Pattern(_)
            | Self::None
            | Self::Points(_)
            | Self::BarPoints { .. } => None,
        }
    }
}

/// The data labels of a series of a drawn chart: its own `c:dLbls`, else its chart group's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SeriesLabels {
    /// No data labels.
    Hidden,
    /// Its values alone, at the default position or the outer end of its bars
    /// (`c:dLblPos val="outEnd"`), in General: the form that F-Office draws where the target's
    /// quirk `ChartDataLabels` says so.
    Values(Box<DataLabelText>),
    /// Data labels in another form, which F-Office does not draw: other parts of a label's text,
    /// a label of one point (`c:dLbl`), another position or number format, or a legend key.
    Other,
}

/// Whether a drawn data label shows its point's legend key left of its text
/// (`c:showLegendKey`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LabelKeyMode {
    /// No key.
    #[default]
    Hidden,
    /// The key, in the point's fill.
    Shown,
}

impl LabelKeyMode {
    /// The mode of a key that is shown where `shown` says so.
    #[must_use]
    pub const fn of(shown: bool) -> Self {
        if shown { Self::Shown } else { Self::Hidden }
    }

    /// Whether the label shows the key.
    #[must_use]
    pub const fn is_shown(self) -> bool {
        matches!(self, Self::Shown)
    }

    /// Whether `rules` draw a label with this key for a series whose kind draws square keys
    /// where `square_keys` says so ([`PlotRules::draws_label_keys`]); a label without a key is
    /// drawn.
    const fn drawn(self, square_keys: bool, rules: PlotRules) -> bool {
        match self {
            Self::Hidden => true,
            Self::Shown => rules.draws_label_keys(square_keys),
        }
    }
}

/// How a pie or doughnut data label formats its share percentage (`c:showPercent`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PercentMode {
    /// Percentage is not displayed.
    #[default]
    Hidden,
    /// Integer `0%`: whole percents that Word moves toward a sum of 100 in double precision.
    Integer,
    /// Explicit decimal percentage format (such as `0.0%`), rounded independently per slice.
    Format(LabelFormat),
}

impl PercentMode {
    /// Whether the label includes a percentage part.
    #[must_use]
    pub const fn is_shown(&self) -> bool {
        !matches!(self, Self::Hidden)
    }
}

/// Whether a bubble chart's data label includes the bubble size (`c:showBubbleSize`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BubbleSizeMode {
    /// Bubble size is omitted from the label text.
    #[default]
    Hidden,
    /// Bubble size is included in the label text.
    Shown,
}

/// Which text parts and separator a series' drawn data labels display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataLabelParts {
    /// Whether to show the legend key left of the text (`c:showLegendKey`).
    pub legend_key: LabelKeyMode,
    /// Whether to include the series name (`c:showSerName`).
    pub show_ser_name: bool,
    /// Whether to include the category name (`c:showCatName`).
    pub show_cat_name: bool,
    /// Whether to include the formatted point value (`c:showVal`).
    pub show_val: bool,
    /// Whether to include the bubble size (`c:showBubbleSize`, bubble charts).
    pub bubble_size: BubbleSizeMode,
    /// Whether and how to include the point's share percentage (`c:showPercent`, pies/doughnuts).
    pub percent: PercentMode,
    /// Explicit `<c:separator>` text, or `None` when omitted (Word defaults to `"\n"` only when
    /// `showCatName` and `percent` are the sole displayed parts, else `", "`).
    pub separator: Option<String>,
}

impl Default for DataLabelParts {
    fn default() -> Self {
        Self {
            legend_key: LabelKeyMode::Hidden,
            show_ser_name: false,
            show_cat_name: false,
            show_val: true,
            bubble_size: BubbleSizeMode::Hidden,
            percent: PercentMode::Hidden,
            separator: None,
        }
    }
}

impl DataLabelParts {
    /// Whether the label shows only the formatted value (`c:showVal` alone).
    #[must_use]
    pub const fn is_value_only(&self) -> bool {
        self.show_val
            && !self.show_ser_name
            && !self.show_cat_name
            && matches!(self.bubble_size, BubbleSizeMode::Hidden)
            && !self.percent.is_shown()
    }

    /// The separator placed between consecutive displayed parts.
    #[must_use]
    pub fn effective_separator(&self) -> &str {
        self.separator.as_deref().unwrap_or(
            if self.percent.is_shown()
                && self.show_cat_name
                && !self.show_ser_name
                && !self.show_val
                && matches!(self.bubble_size, BubbleSizeMode::Hidden)
            {
                "\n"
            } else {
                ", "
            },
        )
    }
}

/// Explicit box size of one point's data label (`c:dLbl/c:extLst/c:ext/c15:layout/c:manualLayout`)
/// in fractions of the chart frame's width and height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointLabelSize {
    /// Box width fraction of the chart frame's width (`c:w`).
    pub width: Decimal,
    /// Box height fraction of the chart frame's height (`c:h`).
    pub height: Decimal,
}

/// Vertical text anchoring inside a data label's box (`a:bodyPr/@anchor`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DataLabelAnchor {
    /// Top of the box's inner height (`t`).
    Top,
    /// Vertically centered in the box's inner height (`ctr`), the default.
    #[default]
    Center,
    /// Bottom of the box's inner height (`b`).
    Bottom,
}

/// Horizontal paragraph alignment inside a data label's text block or box (`a:pPr/@algn`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DataLabelAlign {
    /// Left-aligned (`l`).
    Left,
    /// Horizontally centered (`ctr`), the default.
    #[default]
    Center,
    /// Right-aligned (`r`).
    Right,
}

/// Text anchoring and paragraph alignment of a chart data label (`a:bodyPr` and `a:pPr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataLabelTextAlign {
    /// Vertical anchor (`a:bodyPr/@anchor`).
    pub vertical: DataLabelAnchor,
    /// Horizontal paragraph alignment (`a:pPr/@algn`).
    pub horizontal: DataLabelAlign,
    /// Whether the text block as a whole is centered horizontally inside the inner box
    /// (`a:bodyPr/@anchorCtr`, default `true` on chart data labels).
    pub anchor_center: bool,
}

impl Default for DataLabelTextAlign {
    fn default() -> Self {
        Self {
            vertical: DataLabelAnchor::Center,
            horizontal: DataLabelAlign::Center,
            anchor_center: true,
        }
    }
}

impl DataLabelTextAlign {
    /// Reads vertical anchor, `anchorCtr`, and horizontal paragraph alignment from a text
    /// container (`c:txPr` or `c:tx/c:rich`), inheriting `fallback` for any omitted attribute.
    fn of_container(doc: &Document, container: Option<NodeId>, fallback: Self) -> Self {
        let Some(container) = container else {
            return fallback;
        };
        let body = doc.child(container, A, "bodyPr");
        let vertical = body
            .and_then(|b| doc.attribute(b, None, "anchor"))
            .and_then(|v| match v {
                "t" => Some(DataLabelAnchor::Top),
                "ctr" => Some(DataLabelAnchor::Center),
                "b" => Some(DataLabelAnchor::Bottom),
                _ => None,
            })
            .unwrap_or(fallback.vertical);
        let anchor_center = body
            .and_then(|b| doc.attribute(b, None, "anchorCtr"))
            .map_or(fallback.anchor_center, f_office_drawingml::boolean);
        let horizontal = doc
            .child(container, A, "p")
            .and_then(|p| doc.child(p, A, "pPr"))
            .and_then(|ppr| doc.attribute(ppr, None, "algn"))
            .and_then(|v| match v {
                "l" => Some(DataLabelAlign::Left),
                "ctr" => Some(DataLabelAlign::Center),
                "r" => Some(DataLabelAlign::Right),
                _ => None,
            })
            .unwrap_or(fallback.horizontal);
        Self {
            vertical,
            horizontal,
            anchor_center,
        }
    }

    /// Reads text alignment on a per-point `<c:dLbl>` from its `<c:txPr>` and `<c:tx><c:rich>`,
    /// inheriting `fallback` from the series `<c:dLbls>`.
    fn of_point(doc: &Document, point: NodeId, fallback: Self) -> Self {
        let from_rich = Self::of_container(
            doc,
            doc.child(point, C, "tx")
                .and_then(|tx| doc.child(tx, C, "rich")),
            fallback,
        );
        Self::of_container(doc, doc.child(point, C, "txPr"), from_rich)
    }
}

/// Manual placement of one point's data label (`c:dLbl/c:layout/c:manualLayout`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointLabelLayout {
    /// Automatic placement from the label's position.
    #[default]
    Automatic,
    /// Relative shift `(dx, dy)` in fractions of the chart frame's width and height
    /// (`xMode`/`yMode` omitted or `factor`).
    Offset {
        /// Horizontal shift fraction of the chart frame's width (`c:x`).
        dx: Decimal,
        /// Vertical shift fraction of the chart frame's height (`c:y`).
        dy: Decimal,
    },
    /// Absolute top-left `(x, y)` in fractions of the chart frame's width and height
    /// (`xMode="edge"` and `yMode="edge"`).
    Edge {
        /// Left edge fraction of the chart frame's width (`c:x`).
        x: Decimal,
        /// Top edge fraction of the chart frame's height (`c:y`).
        y: Decimal,
    },
}

/// Per-point override of a series' data labels (`c:dLbl` inside `c:dLbls`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PointLabelOverride {
    /// `<c:delete val="1"/>` — hides this point's label.
    Deleted,
    /// Custom settings for this point.
    Custom(Box<PointLabelSpec>),
}

/// One piece of a per-point custom rich-text data label (`c:dLbl/c:tx/c:rich`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RichLabelPart {
    /// Literal run text (`a:r/a:t` or `a:br`).
    Text(String),
    /// Dynamic `<a:fld type="VALUE"/>` — point value in its effective number format.
    Value,
    /// Dynamic `<a:fld type="CATEGORYNAME"/>` — point category name (or 1-based index).
    CategoryName,
    /// Dynamic `<a:fld type="PERCENTAGE"/>` — pie/doughnut slice percentage.
    Percentage,
    /// Dynamic `<a:fld type="SERIESNAME"/>` — series name.
    SeriesName,
}

/// One `<a:p>` paragraph of a per-point rich-text data label; an empty `parts` vector still
/// occupies one line height in Word's vertical centering without emitting glyphs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RichLabelParagraph {
    /// Text runs and dynamic field references in paragraph order.
    pub parts: Vec<RichLabelPart>,
}

impl RichLabelParagraph {
    /// A single literal-text paragraph, for tests.
    #[cfg(test)]
    pub(crate) fn literal(text: impl Into<String>) -> Self {
        Self {
            parts: vec![RichLabelPart::Text(text.into())],
        }
    }
}

/// Resolved settings for one point's `<c:dLbl>` override.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointLabelSpec {
    /// Text look, position, format, and parts for this point.
    pub label: DataLabelText,
    /// Optional custom rich-text paragraphs (`c:tx/c:rich`), one entry per `<a:p>`.
    pub rich_lines: Option<Vec<RichLabelParagraph>>,
    /// Manual offset or edge placement from `c:layout/c:manualLayout`.
    pub layout: PointLabelLayout,
}

/// Quarter-turn orientation of a data label's text (`rot` or `vert` of `<c:txPr><a:bodyPr>`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DataLabelTurn {
    /// Upright horizontal text (default, `rot="0"`, or `vert="horz"`).
    #[default]
    None,
    /// Turned 90 degrees counterclockwise (`rot="-5400000"` or `vert="vert270"`), reading upward.
    Upward,
    /// Turned 90 degrees clockwise (`rot="5400000"` or `vert="vert"`), reading downward.
    Downward,
}

impl DataLabelTurn {
    /// Reads the quarter-turn orientation of a data label text body `body` (`<a:bodyPr>`),
    /// returning `None` when `body` is absent or sets neither `vert` nor a recognized `rot`.
    fn of_body(doc: &Document, body: Option<NodeId>) -> Option<Self> {
        let body = body?;
        match doc.attribute(body, None, "vert") {
            Some("vert270") => return Some(Self::Upward),
            Some("vert") => return Some(Self::Downward),
            Some("horz") | None => {}
            Some(_) => return Some(Self::None),
        }
        match doc
            .attribute(body, None, "rot")
            .and_then(f_office_drawingml::integer)
        {
            Some(TITLE_UPWARD_TURN) => Some(Self::Upward),
            Some(TITLE_DOWNWARD_TURN) => Some(Self::Downward),
            Some(0) => Some(Self::None),
            Some(_) | None => None,
        }
    }

    /// Reads a per-point `<c:dLbl>` turn from its `<c:txPr><a:bodyPr>` or `<c:tx><c:rich><a:bodyPr>`,
    /// falling back to `fallback` when neither sets a turn.
    fn of_point(doc: &Document, point: NodeId, body: Option<NodeId>, fallback: Self) -> Self {
        let rich_body = doc
            .child(point, C, "tx")
            .and_then(|tx| doc.child(tx, C, "rich"))
            .and_then(|rich| doc.child(rich, A, "bodyPr"));
        Self::of_body(doc, body)
            .or_else(|| Self::of_body(doc, rich_body))
            .unwrap_or(fallback)
    }
}

/// The shape box (`c:spPr`) painted behind a chart data label (`c:dLbls` or per-point `c:dLbl`):
/// solid or preset pattern fill and perimeter outline (`look`), optional linear gradient fill
/// (`gradient`), and optional outer shadow (`shadow`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataLabelBox {
    /// Solid or preset pattern fill and perimeter border from `<c:spPr>`.
    pub look: ShapeLook,
    /// Optional linear gradient fill (`<a:gradFill>`) when `<c:spPr>` has no solid fill.
    pub gradient: Option<LinearGradient>,
    /// Optional outer shadow (`<a:effectLst><a:outerShdw>`) cast by the label's box.
    pub shadow: Option<OuterShadow>,
}

/// What the data labels that show a series' values set of their text: their own `a:defRPr`, else
/// the chart text's ([`ChartText`]), the insets of their text box, their leader lines, and their
/// shape box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataLabelText {
    /// Where the labels stand (`c:dLblPos`).
    pub position: DataLabelPosition,
    /// Quarter-turn orientation (`rot` or `vert` of `<c:txPr><a:bodyPr>`).
    pub turn: DataLabelTurn,
    /// The size.
    pub size: Length,
    /// The font.
    pub font: FontRef,
    /// Whether their text is bold: `b` of their own `a:defRPr`, else of the chart text's.
    pub bold: bool,
    /// Whether their text is italic: `i` of their own `a:defRPr`.
    pub italic: bool,
    /// Their capitals: `cap` of their own `a:defRPr`, else of the chart text's.
    pub caps: TextCaps,
    /// The fill of their text, or `None` for the automatic color.
    pub fill: Option<DrawColor>,
    /// The insets of each label's text box (`a:bodyPr` of their `c:txPr`), each missing one
    /// Word's own (`params::CHART_DATA_LABEL_INSETS`).
    pub insets: Edges<Length>,
    /// The label format in which they write their values: their own `c:numFmt`, else that of
    /// the series' cache.
    pub format: LabelFormat,
    /// Sparse per-point `<c:pt formatCode="...">` overrides for source-linked series value labels.
    pub point_formats: Vec<(usize, LabelFormat)>,
    /// Which text parts and separator to display.
    pub parts: DataLabelParts,
    /// Whether points without an entry in `point_overrides` draw the series-level label.
    pub show_default: bool,
    /// Sparse per-point `<c:dLbl>` overrides indexed by point index (`c:idx`).
    pub point_overrides: Vec<(usize, PointLabelOverride)>,
    /// The leader lines that their extension shows (`c15:showLeaderLines`), which join each label
    /// that a manual layout moves to its point in a bar, column or line chart; `None` in a
    /// point's own label, which takes its series'.
    pub leader_lines: Option<LeaderLines>,
    /// Optional visible shape box (`c:spPr`: fill, border, outer shadow) painted behind each label.
    pub box_look: Option<Box<DataLabelBox>>,
    /// Text anchoring and paragraph alignment (`a:bodyPr/@anchor`, `anchorCtr`, `a:pPr/@algn`).
    pub text_align: DataLabelTextAlign,
    /// Optional explicit manual box size (`c15:layout/c:manualLayout/c:w,c:h`), per-point only.
    pub manual_size: Option<PointLabelSize>,
}

impl DataLabelText {
    /// Returns the effective value format for point `index` (per-point `<c:pt formatCode>` when
    /// source-linked and present, else the series-level `self.format`).
    #[must_use]
    pub(crate) fn format_for(&self, index: usize) -> &LabelFormat {
        self.point_formats
            .iter()
            .find(|(idx, _)| *idx == index)
            .map_or(&self.format, |(_, format)| format)
    }
}

/// A number as Word writes it in a cache (`c:v`): `digits` × 10^`exponent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decimal {
    /// The digits, with the sign.
    pub digits: i64,
    /// The power of ten that they are multiplied by.
    pub exponent: i32,
}

impl Decimal {
    /// The number zero.
    pub(crate) const ZERO: Self = Self {
        digits: 0,
        exponent: 0,
    };

    /// Reads a number such as `4.3`, `-12` or `1.5E-3`. Digits that do not fit in 64 bits
    /// are left out, so very long numbers lose their last digits. A number whose digits carry
    /// a power of ten beyond [`CHART_EXPONENT_LIMIT`] gives `None`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (mantissa, exponent) = match text.split_once(['E', 'e']) {
            Some((mantissa, exponent)) => (mantissa, exponent.parse::<i32>().ok()?),
            None => (text, 0),
        };
        let negative = mantissa.starts_with('-');
        let mantissa = mantissa.trim_start_matches(['-', '+']);
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        if whole.is_empty() && fraction.is_empty() {
            return None;
        }
        let exponent = exponent.checked_sub(i32::try_from(fraction.len()).ok()?)?;
        let (digits, exponent) = digits_of(whole.chars().chain(fraction.chars()), exponent)?;
        if !(-CHART_EXPONENT_LIMIT..=CHART_EXPONENT_LIMIT).contains(&i64::from(exponent)) {
            return None;
        }
        let digits = if negative { -digits } else { digits };
        Some(Self { digits, exponent }.normalized())
    }

    /// The same number without trailing zeros in its digits.
    #[must_use]
    pub fn normalized(self) -> Self {
        let mut out = self;
        while out.digits != 0 && out.digits % TENTHS == 0 {
            out.digits /= TENTHS;
            out.exponent += 1;
        }
        if out.digits == 0 {
            out.exponent = 0;
        }
        out
    }

    /// Whether the number is above zero.
    #[must_use]
    pub const fn is_positive(self) -> bool {
        self.digits > 0
    }

    /// The number divided by `unit`, which is above zero: exact when `unit` is a power of ten,
    /// else to [`CHART_QUOTIENT_DIGITS`] significant digits, rounded half away from zero; `None`
    /// for a `unit` that is not above zero, and when the quotient's power of ten leaves
    /// [`CHART_EXPONENT_LIMIT`].
    #[must_use]
    pub(crate) fn divided_by(self, unit: Self) -> Option<Self> {
        let unit = unit.normalized();
        if !unit.is_positive() {
            return None;
        }
        let (digits, shift) = if unit.digits == 1 {
            (self.digits, 0)
        } else {
            let numerator = i128::from(self.digits);
            let denominator = i128::from(unit.digits);
            let count = |value: i128| {
                value
                    .unsigned_abs()
                    .checked_ilog10()
                    .map_or(1, |log| log + 1)
            };
            let shift =
                (CHART_QUOTIENT_DIGITS + count(denominator)).saturating_sub(count(numerator));
            let scaled = numerator.checked_mul(i128::from(TENTHS).checked_pow(shift)?)?;
            let half = denominator * scaled.signum();
            let quotient = (2 * scaled + half) / (2 * denominator);
            (i64::try_from(quotient).ok()?, i64::from(shift))
        };
        let exponent = i64::from(self.exponent) - i64::from(unit.exponent) - shift;
        if !(-CHART_EXPONENT_LIMIT..=CHART_EXPONENT_LIMIT).contains(&exponent) {
            return None;
        }
        Some(
            Self {
                digits,
                exponent: i32::try_from(exponent).ok()?,
            }
            .normalized(),
        )
    }
}

/// The decimal digits `chars` as a number, with `exponent` raised by one for each digit that
/// does not fit in 64 bits, or `None` for a character that is not a digit.
fn digits_of(chars: impl Iterator<Item = char>, mut exponent: i32) -> Option<(i64, i32)> {
    let radix = u32::try_from(TENTHS).ok()?;
    let mut digits: i64 = 0;
    for ch in chars {
        let digit = i64::from(ch.to_digit(radix)?);
        match digits
            .checked_mul(TENTHS)
            .and_then(|d| d.checked_add(digit))
        {
            Some(next) => digits = next,
            None => exponent = exponent.checked_add(1)?,
        }
    }
    Some((digits, exponent))
}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Decimal {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let low = self.exponent.min(other.exponent);
        let wide = |d: Self| {
            let shift = u32::try_from(d.exponent - low).unwrap_or(u32::MAX);
            i128::from(d.digits).saturating_mul(i128::from(TENTHS).saturating_pow(shift))
        };
        wide(*self).cmp(&wide(*other))
    }
}

/// The chart that a drawing's `a:graphicData` holds (`c:chart`), before its part is read.
#[must_use]
pub fn reference(doc: &Document, graphic_data: NodeId) -> Option<Chart> {
    let chart = doc.child(graphic_data, C, "chart")?;
    Some(Chart {
        id: doc.attribute(chart, Some(R), "id")?.to_owned(),
        columns: None,
        shapes: Vec::new(),
        theme: None,
    })
}

/// Gives each chart of the blocks, also inside tables, text boxes and groups, its part and the
/// shapes over it, from `find`, which reads the chart part that a relationship ID names for a
/// frame of a width and a height. A chart that F-Office does not draw keeps no columns, and
/// keeps the shapes over it.
pub fn attach_charts(blocks: &mut [Block], find: &mut dyn FnMut(&str, (Length, Length)) -> Found) {
    visit_drawings(blocks, &mut |drawing| {
        if let DrawingMut::Floating(floating) = drawing {
            attach(floating, find);
        }
    });
}

fn attach(floating: &mut Floating, find: &mut dyn FnMut(&str, (Length, Length)) -> Found) {
    let frame = (floating.width, floating.height);
    let Some(chart) = floating.chart.as_mut() else {
        return;
    };
    let found = find(&chart.id, frame);
    chart.shapes = found.shapes;
    chart.theme = found.theme;
    let Some(columns) = found.part else {
        return;
    };
    // The chart area's fill and line frame the chart.
    let mut look = columns.area.clone();
    look.geometry = columns.corners.geometry(frame);
    floating.look = Some(look);
    chart.columns = Some(Box::new(columns.columns));
}

/// What a chart part gives the chart of a drawing: the chart when F-Office draws its kind, and
/// the shapes over the chart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The chart, or `None` when F-Office does not draw its kind or the part does not read.
    pub part: Option<Part>,
    /// The shapes over the chart, each with its offset from the top left corner of the frame.
    pub shapes: Parts,
    /// Effective theme merged with the chart part's `themeOverride` relationship, if any.
    pub theme: Option<Box<crate::styles::Theme>>,
}

/// A chart part's clustered column chart with the fill and line of its chart area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// The chart area's fill and line (`c:spPr` of `c:chartSpace`).
    pub area: ShapeLook,
    /// The corners of the chart's frame.
    pub corners: Corners,
    /// The chart.
    pub columns: Columns,
}

/// The corners of a chart's frame (`c:roundedCorners` of `c:chartSpace`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Corners {
    /// Square.
    #[default]
    Square,
    /// Round, with the radius [`CHART_CORNER_RADIUS`].
    Round,
}

impl Corners {
    /// The corners of the frame of the chart space `space`: square on a target whose reading of
    /// missing chart flags is not known.
    fn read(reader: &PartReader, space: NodeId) -> Self {
        match reader.missing_chart_flags() {
            MissingFlags::Unknown => Self::Square,
            missing if Flag::of(reader.doc, space, "roundedCorners").reads_on(missing, false) => {
                Self::Round
            }
            MissingFlags::On | MissingFlags::Off => Self::Square,
        }
    }

    /// The outline of a frame of the width and height `frame`.
    fn geometry(self, (width, height): (Length, Length)) -> Geometry {
        let shorter = width.min(height).units();
        match self {
            Self::Round if shorter > 0 => Geometry::RoundRect(f_office_units::div_round(
                CHART_CORNER_RADIUS.units() * f_office_units::scale::DRAWING_WHOLE,
                shorter,
            )),
            Self::Round | Self::Square => Geometry::Rect,
        }
    }
}

/// The chart area as a rectangle.
fn columns_area(mut look: ShapeLook) -> ShapeLook {
    look.geometry = Geometry::Rect;
    look
}

/// Reads a chart part (`c:chartSpace`) into its [`ChartModel`], and gives the part that
/// F-Office draws of it ([`Part::of`], or [`pie::part`] for a pie) when the target's plot rules `rules` draw its columns
/// ([`PlotRules::rule`]), or why F-Office does not draw the chart. The looks of a chart that
/// F-Office draws warn, and a value that does not read warns in every chart that has a model.
pub(crate) fn read(
    reader: &mut PartReader,
    space: NodeId,
    rules: PlotRules,
) -> Result<Part, ChartReason> {
    let mut model = ChartModel::read(reader, space)?;
    model.title = model.title.decided(rules);
    let mut drawn = match model.groups.as_slice() {
        [Group::Pie(_)] => pie::part(reader.doc, model, rules)?,
        [Group::Doughnut(_)] => pie::doughnut_part(reader.doc, model, rules)?,
        [Group::OfPie(_)] => of_pie::part(reader.doc, model, rules)?,
        _ => Part::of(reader.doc, model, rules)?,
    };
    rules.rule(&drawn.value.columns)?;
    drawn.value.corners = Corners::read(reader, space);
    reader
        .drawing_warnings()
        .extend(drawn.warnings, std::convert::identity);
    Ok(drawn.value)
}

/// A look of a chart, such as a fill or a line, with the warnings of its reading, which count
/// only when F-Office draws the look.
type Look<T> = Warned<T, DrawingMlWarning>;

/// The model of a chart part (`c:chartSpace`, ECMA-376 Part 1, 21.2) whose plot area holds
/// only bar and line groups, as the part writes it, before F-Office decides what it draws:
/// its groups, axes, legend, title and chart area.
struct ChartModel {
    /// The chart groups of the plot area, in their order.
    groups: Vec<Group>,
    /// The axes of the plot area, in their order.
    axes: Vec<Axis>,
    /// The legend (`c:legend`).
    legend: Option<Legend>,
    /// The title, as [`title`] reads it.
    title: TitleState,
    /// The manual layout of the plot area (`c:manualLayout` of its `c:layout`).
    plot_layout: Option<ManualLayout>,
    /// Data table (`c:dTable`), when present in the plot area.
    data_table: Option<DataTableMarkup>,
    /// How the chart shows the blank points of its series.
    blanks: BlankPoints,
    /// The chart area's fill and line (`c:spPr` of `c:chartSpace`).
    area: ElementLook,
    /// Optional `<c:spPr>` node of `<c:plotArea>` for resolving explicit or style plot fill/border.
    plot_area_props: Option<NodeId>,
    /// Normalized Office chart style (`1..=48`, with omitted style defaulting to `2` and
    /// Office 2010 `c14:style` `101..=148` mapped by subtracting 100) plus whether the part
    /// writes only a non-2 Office 2007 `c:style` without `c14:style` (`legacy_lines`), in which
    /// case Word draws bare axes and gridlines in untinted `dk1` (`#000000`) rather than tinted
    /// `CHART_STYLE_LINE_TINT` (`#868686`). `None` if malformed or conflicting.
    style: Option<ChartStyleInfo>,
    /// The chart text: the size and font that the chart space's text sets for every element.
    text: ChartText,
    /// Whether `<c:date1904>` is turned on in `<c:chartSpace>`.
    date_1904: bool,
}

/// The text properties that a chart part sets for all of its elements (`c:txPr` of
/// `c:chartSpace`, ECMA-376 Part 1, 21.2.2.216): an element whose own text sets no size or font
/// takes these, and without them the size [`CHART_TEXT_SIZE`] and the theme's body font
/// (ECMA-376 Part 1, 21.2.3.46).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ChartText {
    /// The size, as [`text_size`] reads it.
    size: Option<Length>,
    /// The font, as [`text_font`] reads it.
    font: Option<FontRef>,
    /// The face of its complex script text, as [`text_complex_font`] reads it.
    complex_font: Option<FontRef>,
    /// Whether it is bold (`b` of its `a:defRPr`), when it says so.
    bold: Option<bool>,
    /// Its capitals (`cap` of its `a:defRPr`), when it says so.
    caps: Option<TextCaps>,
    /// The smallest kerned size of its `a:defRPr`, as [`PartReader::kerned_size`] reads it.
    kern: Option<KernedSize>,
    /// Whether the part names its chart style in Word's form: `c14:style` in its
    /// `mc:AlternateContent`, whatever the number.
    styled: bool,
}

impl ChartText {
    /// The size of an element whose own text sets `own`.
    fn size(&self, own: Option<Length>) -> Length {
        own.or(self.size).unwrap_or(CHART_TEXT_SIZE)
    }

    /// The size of a title that writes none in a chart whose text writes none either, where the target draws a title's text: delegated to
    /// [`PlotRules::default_title_size`] (18 pt when `<c14:style>` is present or Word 2007 or
    /// earlier saved the document, else the chart text's default).
    fn title_size(&self, rules: PlotRules) -> Length {
        rules.default_title_size(self.styled, self.size(None))
    }

    /// The size of a chart's own title that writes none, where the target draws a title's text:
    /// `1.2 * S` ([`CHART_TITLE_TEXT_SCALE`]) when the chart space's text writes a positive size
    /// `S`, else [`Self::title_size`].
    fn scaled_title_size(&self, rules: PlotRules) -> Length {
        let (num, den) = CHART_TITLE_TEXT_SCALE;
        self.size.filter(|size| *size > Length::ZERO).map_or_else(
            || self.title_size(rules),
            |size| (size * num).div_round(den),
        )
    }

    /// The smallest kerned size of a title whose places write `own`, in half-points: its own,
    /// else the chart text's, else [`CHART_TITLE_KERN`] when neither writes one. 0 kerns no
    /// size.
    fn title_kern(&self, own: Option<KernedSize>) -> i64 {
        own.or(self.kern)
            .map_or(CHART_TITLE_KERN, KernedSize::half_points)
    }

    /// The font of an element whose own text names `own`.
    fn font(&self, own: Option<FontRef>) -> FontRef {
        own.or_else(|| self.font.clone())
            .unwrap_or(FontRef::MinorLatin)
    }

    /// The face of the complex script text of an element whose own text names `own`, or `None`
    /// when neither names one.
    fn complex_font(&self, own: Option<FontRef>) -> Option<FontRef> {
        own.or_else(|| self.complex_font.clone())
    }

    /// What a title whose places are `places` writes of its complex script text: the face and
    /// the language of the first of its places that names one, the face else the chart text's.
    fn complex_text(&self, places: &[TitleProps]) -> ComplexText {
        ComplexText {
            font: self.complex_font(places.iter().find_map(|place| place.complex_font.clone())),
            lang: places.iter().find_map(|place| place.lang.clone()),
            breaks_as: places.iter().find_map(|place| place.breaks_as),
        }
    }
}

impl TitleState {
    /// The state on a target whose plot rules are `rules`: an automatic title that the target
    /// is known to hide is none ([`PlotRules::hides_automatic_title`]), and another automatic
    /// title is unknown.
    fn decided(self, rules: PlotRules) -> Self {
        match self {
            Self::Automatic(title) if rules.hides_automatic_title(title) => Self::Deleted,
            Self::Automatic(_) => Self::Unknown,
            other => other,
        }
    }

    /// The state, or `None` for an unknown title, which F-Office does not draw.
    fn known(self) -> Option<Self> {
        match self {
            Self::Unknown | Self::Automatic(_) => None,
            known => Some(known),
        }
    }

    /// The own title that the chart shows, if any.
    fn shown(self) -> Option<OwnTitle> {
        match self {
            Self::Shown(title) => Some(*title),
            Self::Deleted | Self::Automatic(_) | Self::Unknown => None,
        }
    }
}

/// Whether a chart shows a title, as `c:title` and `c:autoTitleDeleted` give it.
enum TitleState {
    /// The chart's own title (`c:title`), shown.
    Shown(Box<OwnTitle>),
    /// No title: the automatic title is deleted and the chart has no title of its own, or the
    /// target hides the automatic title ([`TitleState::decided`]).
    Deleted,
    /// The automatic title: the chart has no title of its own and does not delete its automatic
    /// title (`c:autoTitleDeleted` missing or `0`); the target decides whether it shows.
    Automatic(AutomaticTitle),
    /// A title that F-Office does not know: an automatic title that the target does not hide.
    Unknown,
}

/// A chart's own title (`c:title`), as its part writes it.
struct OwnTitle {
    /// The number of its lines: of the paragraphs of its rich text, or one.
    lines: usize,
    /// What its first run with run properties, the default run properties of its rich text's
    /// first paragraph and its own text properties (`c:txPr`) write, in this order.
    places: [TitleProps; 3],
    /// Its text, as [`shown_title`] reads it.
    text: OwnText,
    /// The top left corner of its manual layout ([`ManualLayout::corner`]).
    corner: Option<LayoutCorner>,
    /// How its rich text turns ([`TitleTurn::of`]).
    turn: TitleTurn,
    /// Whether `<c:overlay>` lays the title over the plot area without reserving room.
    overlay: bool,
    /// The warnings of the fills of its places.
    warnings: Warnings<DrawingMlWarning>,
}

/// How a title's rich text turns its text (`rot` and `vert` of the `a:bodyPr` of its
/// `c:rich`), as its part writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TitleTurn {
    /// No turn: neither `rot` nor `vert`, or `vert="horz"` alone, whose element's default turn
    /// applies.
    Default,
    /// The turn that it writes.
    Written(AxisTitleTurn),
    /// Any other turn, or a title without rich text.
    Other,
}

impl TitleTurn {
    /// How the rich text of the title `node` turns its text.
    fn of(doc: &Document, node: NodeId) -> Self {
        let Some(rich) = doc
            .child(node, C, "tx")
            .and_then(|tx| doc.child(tx, C, "rich"))
        else {
            return Self::Other;
        };
        Self::of_body(doc, doc.child(rich, A, "bodyPr"))
    }

    /// How a unit label `node` turns its text: by the text body of its rich text, else of its
    /// text properties (`c:txPr`), else by its element's default turn.
    fn of_unit_label(doc: &Document, node: NodeId) -> Self {
        let rich = doc
            .child(node, C, "tx")
            .and_then(|tx| doc.child(tx, C, "rich"));
        let body = rich
            .or_else(|| doc.child(node, C, "txPr"))
            .and_then(|text| doc.child(text, A, "bodyPr"));
        Self::of_body(doc, body)
    }

    /// How the text body `body` (`a:bodyPr`) turns its text, `Default` without one.
    fn of_body(doc: &Document, body: Option<NodeId>) -> Self {
        let attribute = |name| body_attribute(doc, body, name);
        let rotation = attribute("rot").map(f_office_drawingml::integer);
        let flow = attribute("vert").filter(|vert| *vert != "horz");
        let turn = match (rotation, flow) {
            (None, None) => return Self::Default,
            (Some(Some(TITLE_UPWARD_TURN)), None) => AxisTitleTurn::Upward,
            (Some(Some(TITLE_DOWNWARD_TURN)), None) => AxisTitleTurn::Downward,
            (Some(Some(0)), None) => AxisTitleTurn::Level,
            (None | Some(Some(0)), Some("vert270")) => AxisTitleTurn::FlowUpward,
            (None | Some(Some(0)), Some("vert")) => AxisTitleTurn::FlowDownward,
            (None | Some(Some(0)), Some("eaVert")) => AxisTitleTurn::Stacked,
            _ => return Self::Other,
        };
        Self::Written(turn)
    }
}

/// The turn of a title's rich text that reads upward, in 60,000ths of a degree (`rot` of
/// `a:bodyPr`, ECMA-376 Part 1, 21.1.2.1.1): a quarter turn counterclockwise.
const TITLE_UPWARD_TURN: i64 = -QUARTER_TURN;

/// The turn of a title's rich text that reads downward, in 60,000ths of a degree (`rot` of
/// `a:bodyPr`, ECMA-376 Part 1, 21.1.2.1.1): a quarter turn clockwise.
const TITLE_DOWNWARD_TURN: i64 = QUARTER_TURN;

/// One run of a rich-text title line before the chart's text defaults are applied.
struct RawTitleRun {
    text: String,
    props: TitleProps,
}

/// One paragraph or newline-split line of a mixed-format title before the chart's text defaults.
struct RawTitleLine {
    runs: Vec<RawTitleRun>,
    default_size: Option<Length>,
}

/// The text of a chart's own title, as its part writes it.
enum OwnText {
    /// Uniform lines whose runs share identical resolved properties ([`title_lines`]).
    Lines(Vec<String>),
    /// Mixed-format lines whose runs differ in size, bold, italic, font, or fill.
    Styled(Vec<RawTitleLine>),
    /// No text of its own (`c:tx`): the target's placeholder for the chart's series
    /// ([`PlotRules::title_placeholder`]).
    Placeholder(TitleSeries),
    /// Text that F-Office does not draw.
    Undrawn,
}

/// Plain lines and optional per-run styled paragraphs resolved from [`OwnText`].
type ResolvedTitleLines = (Vec<String>, Option<Vec<TitleParagraph>>);

impl OwnText {
    /// Resolves `self` into plain lines and optional styled paragraphs for a chart's own title
    /// under `rules` and `text`, using `ChartText::scaled_title_size` (`1.2 * S` when `text`
    /// sets a size) for runs that omit their own size.
    fn resolve_chart(self, rules: PlotRules, text: &ChartText) -> Option<ResolvedTitleLines> {
        match self {
            Self::Lines(lines) => Some((lines, None)),
            Self::Styled(raw) => {
                let fallback = text.scaled_title_size(rules);
                Some(resolve_styled_lines(raw, text, fallback))
            }
            Self::Placeholder(series) => rules
                .title_placeholder(series.automatic, series.first_name.as_deref())
                .map(|line| (vec![line], None)),
            Self::Undrawn => None,
        }
    }
}

/// Resolves mixed-format [`RawTitleLine`]s against chart text defaults `text` and the size
/// `fallback` of a run that writes none, returning both the plain concatenated lines and the styled paragraphs.
fn resolve_styled_lines(
    raw: Vec<RawTitleLine>,
    text: &ChartText,
    fallback: Length,
) -> ResolvedTitleLines {
    let default_bold = text.bold.unwrap_or(true);
    let mut plain = Vec::with_capacity(raw.len());
    let mut styled = Vec::with_capacity(raw.len());
    for line in raw {
        let mut joined = String::new();
        let mut runs = Vec::with_capacity(line.runs.len());
        for run in line.runs {
            joined.push_str(&run.text);
            runs.push(TitleRun {
                text: run.text,
                size: run.props.size.unwrap_or(fallback),
                font: text.font(run.props.font),
                complex: ComplexText {
                    font: text.complex_font(run.props.complex_font),
                    lang: run.props.lang,
                    breaks_as: run.props.breaks_as,
                },
                bold: run.props.bold.unwrap_or(default_bold),
                italic: run.props.italic.unwrap_or(false),
                caps: TextCaps::drawn(run.props.caps, text.caps),
                fill: run.props.fill,
                kern: text.title_kern(run.props.kern),
                baseline: run.props.baseline.unwrap_or(0),
            });
        }
        plain.push(joined);
        styled.push(TitleParagraph {
            runs,
            default_size: line.default_size.unwrap_or(fallback),
        });
    }
    (plain, Some(styled))
}

/// The series of a chart that a placeholder title depends on.
struct TitleSeries {
    /// The number of series in all of its groups and whether the first has a name.
    automatic: AutomaticTitle,
    /// The cached name of the first series ([`series_name`]).
    first_name: Option<String>,
}

/// What one place of a title's text properties (`a:rPr` or `a:defRPr`) writes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct TitleProps {
    /// The size (`sz`).
    size: Option<Length>,
    /// Whether it is bold (`b`).
    bold: Option<bool>,
    /// Whether it is italic (`i`).
    italic: Option<bool>,
    /// Its capitals (`cap`).
    caps: Option<TextCaps>,
    /// The font (`a:latin`).
    font: Option<FontRef>,
    /// The face of complex script text (`a:cs`).
    complex_font: Option<FontRef>,
    /// The language of the run (`lang`).
    lang: Option<String>,
    /// The language by which its East Asian letters break (`lang`, `altLang`).
    breaks_as: Option<EastAsianLanguage>,
    /// The fill (`a:solidFill`).
    fill: Option<DrawColor>,
    /// The smallest kerned size (`kern`), as [`PartReader::kerned_size`] reads it.
    kern: Option<KernedSize>,
    /// Baseline shift (`baseline`), in thousandths of a percent (`ST_Percentage`).
    baseline: Option<i64>,
}

impl TitleProps {
    /// What the run properties `props` write, with the warnings of their fill in `warnings`.
    fn read(
        reader: &mut PartReader,
        props: NodeId,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Self {
        let doc = reader.doc;
        let flag = |name| {
            doc.attribute(props, None, name)
                .map(f_office_drawingml::boolean)
        };
        Self {
            size: reader
                .or_missing_in(props, (None, "sz"), f_office_drawingml::integer)
                .map(size_of_hundredths),
            bold: flag("b"),
            italic: flag("i"),
            caps: TextCaps::read(doc, props),
            font: doc
                .child(props, A, "latin")
                .and_then(|latin| doc.attribute(latin, None, "typeface"))
                .map(FontRef::of_typeface),
            complex_font: doc
                .child(props, A, "cs")
                .and_then(|complex| doc.attribute(complex, None, "typeface"))
                .map(FontRef::of_typeface),
            lang: doc.attribute(props, None, "lang").map(str::to_owned),
            breaks_as: ["lang", "altLang"]
                .into_iter()
                .filter_map(|name| doc.attribute(props, None, name))
                .map(EastAsianLanguage::of)
                .reduce(|own, other| if own.script().is_some() { own } else { other }),
            fill: doc
                .child(props, A, "solidFill")
                .and_then(|solid| DrawColor::read(doc, solid, warnings)),
            kern: reader.kerned_size(props),
            baseline: reader.or_missing_in(
                props,
                (None, "baseline"),
                f_office_drawingml::color::percentage,
            ),
        }
    }

    /// Fills any unspecified field of `self` from `fallback`.
    fn or(self, fallback: &Self) -> Self {
        Self {
            size: self.size.or(fallback.size),
            bold: self.bold.or(fallback.bold),
            italic: self.italic.or(fallback.italic),
            caps: self.caps.or(fallback.caps),
            font: self.font.or_else(|| fallback.font.clone()),
            complex_font: self.complex_font.or_else(|| fallback.complex_font.clone()),
            lang: self.lang.or_else(|| fallback.lang.clone()),
            breaks_as: self.breaks_as.or(fallback.breaks_as),
            fill: self.fill.or_else(|| fallback.fill.clone()),
            kern: self.kern.or(fallback.kern),
            baseline: self.baseline.or(fallback.baseline),
        }
    }
}

impl OwnTitle {
    /// The title on a target whose plot rules are `rules`, in a chart whose text is `text`, or
    /// [`ChartReason::UnknownTitle`] when its size is not known.
    ///
    /// Where the target does not draw a title's text, its size is that of its first run, else
    /// of its own text properties. Where it does ([`PlotRules::draws_title_text`]), its size,
    /// bold, italic, font and fill are those of the first of its places that writes them, and
    /// a title that writes no size has [`ChartText::title_size`] when the chart's text writes
    /// none either; when it does, the size is not known. A title that writes no bold takes the
    /// chart text's `b` when set, else bold. Its font is the chart text's font when no place
    /// names one.
    fn decided(self, rules: PlotRules, text: &ChartText) -> Result<Look<Title>, ChartReason> {
        let Self {
            lines,
            places,
            text: shown,
            corner,
            turn: _,
            overlay,
            warnings,
        } = self;
        let [run, _, own] = &places;
        let font = text.font(places.iter().find_map(|place| place.font.clone()));
        if !rules.draws_title_text() {
            let size = run.size.or(own.size).ok_or(ChartReason::UnknownTitle)?;
            let title = Title {
                lines,
                size,
                font,
                text: None,
                corner,
                overlay,
            };
            return Ok(Warned::new(title, Warnings::new()));
        }
        // quirk: ChartTitleText::Drawn (src/quirks.rs)
        let size = places
            .iter()
            .find_map(|place| place.size)
            .unwrap_or_else(|| text.scaled_title_size(rules));
        let bold = places
            .iter()
            .find_map(|place| place.bold)
            .unwrap_or_else(|| text.bold.unwrap_or(true));
        let italic = places.iter().find_map(|place| place.italic);
        let fill = places.iter().find_map(|place| place.fill.clone());
        let resolved = shown.resolve_chart(rules, text);
        let title = Title {
            lines,
            size,
            font: font.clone(),
            text: resolved.map(|(lines, styled_lines)| TitleText {
                lines,
                font,
                bold,
                italic: italic.unwrap_or(false),
                caps: TextCaps::drawn(places.iter().find_map(|place| place.caps), text.caps),
                fill,
                kern: text.title_kern(places.iter().find_map(|place| place.kern)),
                styled_lines,
                complex: text.complex_text(&places),
            }),
            corner,
            overlay,
        };
        Ok(Warned::new(title, warnings))
    }

    /// The title as an axis title that F-Office draws in a chart whose text is `text`, whose
    /// rich text turns as one of `turns` or not at all, with the warnings of its fills added to
    /// `warnings`; `None` for a title that it does not draw: one with an unsupported manual
    /// layout or that overlaps the plot area, one without text of its own or whose text it does
    /// not draw ([`OwnText::Undrawn`]), one with no non-empty line, or one turned otherwise. Its
    /// size, bold, italic, font and fill are those of the first of its places that writes them;
    /// a title that writes no size has the chart text's ([`ChartText::size`]), and one that
    /// writes no bold takes the chart text's `b` when set, else bold, as the chart's title does
    /// ([`Self::decided`]).
    fn axis_title(
        self,
        turns: &[AxisTitleTurn],
        text: &ChartText,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Option<AxisTitle> {
        let Self {
            lines: _,
            places,
            text: shown,
            corner,
            turn: written,
            overlay,
            warnings: own,
        } = self;
        let turn = match written {
            TitleTurn::Default => None,
            TitleTurn::Written(turn) if turns.contains(&turn) => Some(turn),
            TitleTurn::Written(_) | TitleTurn::Other => return None,
        };
        let (lines, styled_lines) = match shown {
            OwnText::Lines(lines) => (lines, None),
            OwnText::Styled(raw) => resolve_styled_lines(raw, text, text.size(None)),
            OwnText::Placeholder(_) | OwnText::Undrawn => return None,
        };
        if lines.is_empty() {
            return None;
        }
        let bold = places
            .iter()
            .find_map(|place| place.bold)
            .unwrap_or_else(|| text.bold.unwrap_or(true));
        warnings.extend(own, std::convert::identity);
        Some(AxisTitle {
            size: text.size(places.iter().find_map(|place| place.size)),
            text: TitleText {
                lines,
                font: text.font(places.iter().find_map(|place| place.font.clone())),
                bold,
                italic: places
                    .iter()
                    .find_map(|place| place.italic)
                    .unwrap_or(false),
                caps: TextCaps::drawn(places.iter().find_map(|place| place.caps), text.caps),
                fill: places.iter().find_map(|place| place.fill.clone()),
                kern: text.title_kern(places.iter().find_map(|place| place.kern)),
                styled_lines,
                complex: text.complex_text(&places),
            },
            corner,
            turn,
            along: TitleAlong::Middle,
            overlay,
        })
    }

    /// The title as the unit label of a value axis at the plot area's left that F-Office draws,
    /// in a chart whose text is `text`, with the warnings of its fills added to `warnings`: an
    /// axis title ([`Self::axis_title`]) that reads upward, at the corner of its manual layout or
    /// with an automatic layout, whose text then ends at the top of the axis; `None` for a label
    /// in another form.
    fn unit_label(
        self,
        text: &ChartText,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Option<AxisTitle> {
        let title = self.axis_title(&[AxisTitleTurn::Upward], text, warnings)?;
        if title.text.lines.len() != 1 || title.text.lines.iter().all(String::is_empty) {
            return None;
        }
        Some(AxisTitle {
            along: TitleAlong::BelowTop,
            ..title
        })
    }

    /// The title as a secondary right value-axis title that F-Office draws: reading upward
    /// (`rot="-5400000"` or omitted) or downward (`rot="5400000"`), else `None`.
    fn secondary_axis_title(
        self,
        text: &ChartText,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Option<AxisTitle> {
        let turns = [AxisTitleTurn::Upward, AxisTitleTurn::Downward];
        self.axis_title(&turns, text, warnings)
    }
}

/// What a target's automatic title depends on: the chart's series in all of its groups, and
/// whether the chart writes that its automatic title is not deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AutomaticTitle {
    /// The number of series (`c:ser`).
    pub(crate) series: usize,
    /// Whether the first series has a name (`c:tx`).
    pub(crate) named: bool,
    /// Whether the chart writes `c:autoTitleDeleted`, which is off where this is read.
    pub(crate) marked: bool,
}

/// A manual layout of a chart element (`c:manualLayout`, ECMA-376 Part 1, 21.2.2.95), as the
/// part writes it.
struct ManualLayout {
    /// Which box the layout explicitly targets (`c:layoutTarget`), or `None` when omitted
    /// (defaulting to `outer` for plot areas and keeping automatic room reservation on legends).
    target: Option<LayoutTarget>,
    /// How `x` and `y` count (`c:xMode`, `c:yMode`).
    modes: [LayoutMode; 2],
    /// How `w` and `h` count (`c:wMode`, `c:hMode`).
    size_modes: [LayoutMode; 2],
    /// The box: `c:x`, `c:y`, `c:w` and `c:h`, when the layout sets them.
    edges: [Option<Decimal>; 4],
}

/// `ST_LayoutTarget`, which box of a plot area a manual layout gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayoutTarget {
    /// The plot area without its tick labels (`inner`).
    Inner,
    /// The plot area with its tick labels (`outer`), the default.
    Outer,
}

/// `ST_LayoutTarget` of ECMA-376 Part 1.
const LAYOUT_TARGET: &Values<LayoutTarget> = &Values::new(&[
    own("inner", LayoutTarget::Inner),
    own("outer", LayoutTarget::Outer),
]);

/// `ST_LayoutMode`, how a value of a manual layout counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutMode {
    /// As the place of an edge, a part of the chart's size from its top left corner (`edge`).
    Edge,
    /// As a part of the chart's size from the element's automatic place or size (`factor`),
    /// the default.
    Factor,
}

/// `ST_LayoutMode` of ECMA-376 Part 1.
const LAYOUT_MODE: &Values<LayoutMode> = &Values::new(&[
    own("edge", LayoutMode::Edge),
    own("factor", LayoutMode::Factor),
]);

/// A chart group of a plot area.
enum Group {
    /// A bar chart (`c:barChart`).
    Bars(Bars),
    /// A line chart (`c:lineChart`).
    Lines(Lines),
    /// A 2-D area chart (`c:areaChart`).
    Areas(Areas),
    /// A scatter chart (`c:scatterChart`).
    Scatter(Scatter),
    /// A 2-D bubble chart (`c:bubbleChart`).
    Bubble(bubble::Bubble),
    /// A pie chart (`c:pieChart`).
    Pie(pie::PieGroup),
    /// A doughnut chart (`c:doughnutChart`).
    Doughnut(pie::DoughnutGroup),
    /// A pie-of-pie or bar-of-pie chart (`c:ofPieChart`).
    OfPie(of_pie::OfPieMarkup),
    /// A 2-D radar chart (`c:radarChart`).
    Radar(radar::RadarMarkup),
    /// A 3-D line, 3-D area, 3-D surface, or 2-D surface chart.
    Scene3D(columns_3d::Scene3DMarkup),
}

/// A 2-D area chart (`c:areaChart`, ECMA-376 Part 1, 21.2.2.4).
struct Areas {
    /// How the series stack (`standard` -> `Clustered`, `stacked`, `percentStacked`), `None` for
    /// another grouping value.
    grouping: Option<BarStacking>,
    /// Optional `<c:dropLines>` look.
    drop_lines: Option<ElementLook>,
    /// The series in document order.
    series: Vec<ChartSeries>,
    /// Per-series explicit `<c:spPr><a:ln>` outline look, in series order.
    outlines: Vec<ElementLook>,
    /// Axis identifiers referenced by `<c:axId val="..."/>` children.
    ax_ids: Vec<String>,
}

/// A scatter chart (`c:scatterChart`, ECMA-376 Part 1, 21.2.2.161).
struct Scatter {
    /// Its style (`c:scatterStyle`), `None` when it does not read.
    style: Option<ScatterStyle>,
    /// Whether the group writes that the colors of its points do not vary
    /// (`c:varyColors` of `0` or `false`).
    uniform_colors: bool,
    /// Whether a series adds a trendline or error bars (`c:trendline`, `c:errBars`).
    extras: bool,
    /// The series' lines and markers, read as those of a standard line chart that shows the
    /// chart style's markers, with each series' y values (`c:yVal`) as its values.
    lines: Lines,
    /// The cached x values of each series (`c:xVal`), as [`cached_values`] reads them, in the
    /// order of the series.
    x_values: Vec<Option<Vec<Option<Decimal>>>>,
    /// The format code of each series' cached x values, General without one.
    x_formats: Vec<FormatCode>,
}

/// `ST_ScatterStyle`, what a scatter chart draws of its series.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScatterStyle {
    /// No line and no marker (`none`).
    Nothing,
    /// Straight lines (`line`).
    Line,
    /// Straight lines and markers (`lineMarker`).
    LineMarker,
    /// Markers (`marker`).
    Marker,
    /// Smooth lines (`smooth`).
    Smooth,
    /// Smooth lines and markers (`smoothMarker`).
    SmoothMarker,
}

/// `ST_ScatterStyle` (ECMA-376 Part 1, 21.2.3.40).
const SCATTER_STYLE: &Values<ScatterStyle> = &Values::new(&[
    own("none", ScatterStyle::Nothing),
    own("line", ScatterStyle::Line),
    own("lineMarker", ScatterStyle::LineMarker),
    own("marker", ScatterStyle::Marker),
    own("smooth", ScatterStyle::Smooth),
    own("smoothMarker", ScatterStyle::SmoothMarker),
]);

/// What a series of a line or scatter group draws whose line has no fill (`a:noFill`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum HiddenLine {
    /// No chart, as in a line group: the series has no color ([`ChartReason::SeriesFill`]).
    NoColor,
    /// Its markers alone, in their own look, as in a scatter group.
    MarkersAlone,
}

/// Up-down bars (`c:upDownBars`, ECMA-376 Part 1, 21.2.2.218) drawn between the first and last
/// series of a `<c:lineChart>` or `<c:stockChart>` at each category.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpDownBars {
    /// Gap width between bars as a percentage of one bar's width (`c:gapWidth`, default `150`).
    pub gap_width: i64,
    /// Fill and outline of rising bars (`close > open`, `<c:upBars>`).
    pub up: ShapeLook,
    /// Fill and outline of falling/flat bars (`close <= open`, `<c:downBars>`).
    pub down: ShapeLook,
}

/// Drop lines (`c:dropLines`), high-low lines (`c:hiLowLines`), and up-down bars
/// (`c:upDownBars`) of a line or stock chart, each in its resolved look (`ShapeLook`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineExtras {
    /// Drop lines from each category's plotted values to the category axis crossing (`c:dropLines`).
    pub drop_lines: Option<ShapeLook>,
    /// High-low lines spanning the lowest and highest plotted values at each category
    /// (`c:hiLowLines`).
    pub hi_low_lines: Option<ShapeLook>,
    /// Up-down bars between the first (Open) and last (Close) series at each category
    /// (`c:upDownBars`).
    pub up_down_bars: Option<UpDownBars>,
}

/// A line chart extra (`c:dropLines`, `c:hiLowLines`, or `c:serLines`) as read from the chart part.
pub(super) struct LineExtraMarkup {
    /// Line look from `c:spPr`, and whether `c:spPr` was written.
    look: ElementLook,
    /// Whether `c:spPr/a:ln` writes a dash, compound line, or non-solid fill that is not drawn.
    unsupported: bool,
}

impl LineExtraMarkup {
    /// Reads `<c:dropLines>`, `<c:hiLowLines>`, or `<c:serLines>` properties and checks for
    /// unsupported stroke features.
    pub(super) fn read(doc: &Document, node: NodeId) -> Self {
        let look = line_look(doc, node);
        let unsupported = doc
            .child(node, C, "spPr")
            .and_then(|sp| doc.child(sp, A, "ln"))
            .is_some_and(|ln| {
                if doc.child(ln, A, "noFill").is_some() {
                    return false;
                }
                let has_dash = doc
                    .child(ln, A, "prstDash")
                    .and_then(|d| doc.attribute(d, None, "val"))
                    .is_some_and(|v| v != "solid")
                    || doc.child(ln, A, "custDash").is_some();
                let has_compound = doc.attribute(ln, None, "cmpd").is_some_and(|v| v != "sng");
                let non_solid_fill = ["gradFill", "blipFill", "pattFill", "grpFill"]
                    .iter()
                    .any(|name| doc.child(ln, A, name).is_some());
                has_dash || has_compound || non_solid_fill
            });
        Self { look, unsupported }
    }

    /// Resolves `self` to a drawable [`ShapeLook`], failing closed on unsupported stroke features.
    pub(super) fn resolve(
        self,
        doc: &Document,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Result<ShapeLook, ChartReason> {
        if self.unsupported {
            return Err(ChartReason::LineExtras);
        }
        let resolved = self
            .look
            .drawn(doc, StyleLineMode::LegacyDarkAxes, (Geometry::Line, None));
        warnings.extend(resolved.warnings, std::convert::identity);
        Ok(resolved.value)
    }
}

/// Up-down bars (`c:upDownBars`) as read from a `<c:lineChart>` or `<c:stockChart>` group.
struct UpDownBarsMarkup {
    gap_width: i64,
    up: Option<ShapeLook>,
    down: Option<ShapeLook>,
}

impl UpDownBarsMarkup {
    fn read(doc: &Document, node: NodeId) -> Self {
        let gap_width = value(doc, node, "gapWidth")
            .and_then(f_office_drawingml::chart_percent)
            .filter(|&v| (0..=CHART_LARGEST_GAP).contains(&v))
            .unwrap_or(CHART_GAP_WIDTH);
        let up = doc
            .child(node, C, "upBars")
            .and_then(|n| read_box_sppr(doc, n));
        let down = doc
            .child(node, C, "downBars")
            .and_then(|n| read_box_sppr(doc, n));
        Self {
            gap_width,
            up,
            down,
        }
    }

    fn resolve(self) -> UpDownBars {
        let default_box = |fill: f_office_paint::Rgb| {
            ShapeLook::plain(
                Geometry::Rect,
                Some(fill),
                Some((
                    f_office_paint::Rgb::BLACK,
                    Length::from_units(Length::UNITS_PER_POINT / 2),
                )),
            )
        };
        UpDownBars {
            gap_width: self.gap_width,
            up: self.up.unwrap_or_else(|| default_box(CHART_UP_BAR_FILL)),
            down: self
                .down
                .unwrap_or_else(|| default_box(CHART_DOWN_BAR_FILL)),
        }
    }
}

/// Drop lines (`c:dropLines`), high-low lines (`c:hiLowLines`), and up-down bars (`c:upDownBars`)
/// as read from a line or stock chart group.
#[derive(Default)]
struct LineExtrasMarkup {
    drops: Option<LineExtraMarkup>,
    hi_lows: Option<LineExtraMarkup>,
    up_down_bars: Option<UpDownBarsMarkup>,
}

impl LineExtrasMarkup {
    /// Reads `<c:dropLines>`, `<c:hiLowLines>`, and `<c:upDownBars>` children of `node`.
    fn read(doc: &Document, node: NodeId) -> Self {
        Self {
            drops: doc
                .child(node, C, "dropLines")
                .map(|child| LineExtraMarkup::read(doc, child)),
            hi_lows: doc
                .child(node, C, "hiLowLines")
                .map(|child| LineExtraMarkup::read(doc, child)),
            up_down_bars: doc
                .child(node, C, "upDownBars")
                .map(|child| UpDownBarsMarkup::read(doc, child)),
        }
    }

    /// Resolves drop lines, high-low lines, and up-down bars when allowed by `rules`.
    fn resolve(
        self,
        doc: &Document,
        allowed: bool,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Result<Option<Box<LineExtras>>, ChartReason> {
        let has_any = self.drops.is_some() || self.hi_lows.is_some() || self.up_down_bars.is_some();
        if has_any && !allowed {
            return Err(ChartReason::LineExtras);
        }
        let drop_lines = self.drops.map(|e| e.resolve(doc, warnings)).transpose()?;
        let hi_low_lines = self.hi_lows.map(|e| e.resolve(doc, warnings)).transpose()?;
        let up_down_bars = self.up_down_bars.map(UpDownBarsMarkup::resolve);
        Ok(
            (drop_lines.is_some() || hi_low_lines.is_some() || up_down_bars.is_some()).then(|| {
                Box::new(LineExtras {
                    drop_lines,
                    hi_low_lines,
                    up_down_bars,
                })
            }),
        )
    }
}

/// A line chart (`c:lineChart`, ECMA-376 Part 1, 21.2.2.97).
struct Lines {
    /// How the series stack (`c:grouping`: `"standard"` or omitted -> `Clustered`, `"stacked"` ->
    /// `Stacked`, `"percentStacked"` -> `PercentStacked`, unknown -> `None`).
    grouping: Option<BarStacking>,
    /// Drop lines, high-low lines, and up-down bars of this line group.
    extras: LineExtrasMarkup,
    /// Whether the group shows the chart style's markers on the series that set none
    /// (`c:marker val="1"` of the `c:lineChart`).
    shows_markers: bool,
    /// Whether the group writes that the colors of its points do not vary (`c:varyColors` of
    /// `0` or `false`), so that each series has one color.
    uniform_colors: bool,
    /// The series (`c:ser`), in their order, each with its line's color as its fill.
    series: Vec<ChartSeries>,
    /// What each series sets of its line and its points, in the same order.
    settings: Vec<SeriesLine>,
    /// Axis IDs (`c:axId`) referenced by this line group.
    ax_ids: Vec<String>,
}

/// What a series of a line chart sets of its line and its points.
struct SeriesLine {
    /// Whether it has no properties (`c:spPr`), so that the chart's style gives its line and
    /// its color.
    styled: bool,
    /// The width of its line (`w` of the `a:ln` of its `c:spPr`), when it reads.
    width: Option<Length>,
    /// The caps and the joins that its line writes.
    ends: LineEnds,
    /// The dash that its line writes.
    dash: SeriesDash,
    /// Whether its line has no fill (`a:noFill` of its `a:ln`).
    hidden: bool,
    /// Its markers as its `c:marker` sets them.
    marker: SeriesMarker,
    /// Whether its line is smoothed (`c:smooth` true).
    smooth: bool,
}

/// The caps and the joins that a series line writes (`cap` and the join of its `a:ln`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LineEnds {
    /// Round caps and round joins (`cap="rnd"` and `a:round`).
    Round,
    /// Each of the cap and the join round or not written, and one of them not written.
    Unwritten,
    /// Another cap or join (`flat`, `sq`, `a:miter` or `a:bevel`).
    Other,
}

/// The dash that a series line writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SeriesDash {
    /// None, or `a:prstDash` `solid`.
    Solid,
    /// Another preset dash.
    Preset(LineDash),
    /// A dash of its own (`a:custDash`) or a preset that does not read.
    Other,
}

/// The preset dashes of a series line by their value of `a:prstDash`.
const PRESET_DASHES: &Values<SeriesDash> = &Values::new(&[
    own("solid", SeriesDash::Solid),
    own("dot", SeriesDash::Preset(LineDash::Dot)),
    own("dash", SeriesDash::Preset(LineDash::Dash)),
    own("lgDash", SeriesDash::Preset(LineDash::LongDash)),
    own("dashDot", SeriesDash::Preset(LineDash::DashDot)),
    own("lgDashDot", SeriesDash::Preset(LineDash::LongDashDot)),
    own("lgDashDotDot", SeriesDash::Preset(LineDash::LongDashDotDot)),
    own("sysDash", SeriesDash::Preset(LineDash::SystemDash)),
    own("sysDot", SeriesDash::Preset(LineDash::SystemDot)),
    own("sysDashDot", SeriesDash::Preset(LineDash::SystemDashDot)),
    own(
        "sysDashDotDot",
        SeriesDash::Preset(LineDash::SystemDashDotDot),
    ),
]);

/// The markers of a line chart's series as its `c:marker` sets them.
enum SeriesMarker {
    /// No `c:marker`: the chart's style gives the markers when the group shows them.
    Styled,
    /// No marker (`c:symbol val="none"`).
    None,
    /// A marker that F-Office can draw, as [`Lines::drawn`] decides under the target's rules: a
    /// symbol that it draws or none, a size or none, and a look that it reads or none.
    Drawn {
        /// Its shape, or `None` for no `c:symbol`.
        symbol: Option<MarkerSymbol>,
        /// Its size (`c:size`), or `None` for the chart style's.
        size: Option<Length>,
        /// Its look (`c:spPr`), or `None` for no `c:spPr`.
        look: Option<MarkerLook>,
    },
    /// A marker that F-Office does not draw: a symbol that it does not draw, or a look with
    /// another fill, an outline of another fill, effects or a 3-D look.
    Other,
}

/// The look of a series' marker as its `c:spPr` writes it.
struct MarkerLook {
    /// Its solid fill (`a:solidFill`), or `None` for no solid fill element.
    fill: Option<DrawColor>,
    /// Its linear gradient fill (`a:gradFill` with `a:lin`), when it has no solid fill.
    gradient: Option<LinearGradient>,
    /// Its outline (`a:ln`).
    outline: WrittenOutline,
    /// Whether `c:spPr` also carries `<a:scene3d>` or `<a:sp3d>`, drawn flat under `StyleParts`.
    has_3d: bool,
}

/// A marker's outline as the `a:ln` of its `c:spPr` writes it.
enum WrittenOutline {
    /// No `a:ln`.
    Unwritten,
    /// An `a:ln` of `a:noFill`.
    Hidden,
    /// An `a:ln` with an explicit solid fill (or `None` when the fill child is omitted so the
    /// outline inherits the chart style's color) and its width (`w`) or none.
    Solid(Option<DrawColor>, Option<Length>),
}

/// Resolved marker paint and outline returned by [`MarkerLook::parts`].
type MarkerParts = (
    Option<DrawColor>,
    Option<LinearGradient>,
    Option<MarkerOutline>,
);

impl MarkerLook {
    /// The marker's fill, gradient, and outline, each `None` as [`Marker`] reads it: the look's
    /// own when it writes them whole (a solid fill, and an outline of a solid fill with its
    /// width), else, when `fills` holds ([`PlotRules::fills_marker_looks`]), the chart style's for
    /// each part that it leaves out, a linear gradient fill when written, and no outline for an
    /// outline of `a:noFill`. `None` when `fills` does not hold and the look is not whole.
    fn parts(&self, fills: bool) -> Option<MarkerParts> {
        if (self.gradient.is_some() || self.has_3d) && !fills {
            return None;
        }
        let outline = match &self.outline {
            WrittenOutline::Solid(Some(color), Some(width)) => Some(MarkerOutline {
                color: Some(color.clone()),
                width: StyleWidth::Set(*width),
            }),
            _ if !fills => return None,
            WrittenOutline::Solid(color, width) => Some(MarkerOutline {
                color: color.clone(),
                width: width.map_or(StyleWidth::Automatic, StyleWidth::Set),
            }),
            WrittenOutline::Unwritten => Some(MarkerOutline::STYLE),
            WrittenOutline::Hidden => None,
        };
        (self.fill.is_some() || fills).then(|| (self.fill.clone(), self.gradient.clone(), outline))
    }
}

/// A bar chart (`c:barChart`, ECMA-376 Part 1, 21.2.2.16).
struct Bars {
    /// Which way the bars stand (`c:barDir`).
    direction: BarDirection,
    /// How the series' bars share a category (`c:grouping`).
    grouping: BarGrouping,
    /// The gap between the clusters, as a percentage of a bar's width (`c:gapWidth`).
    gap: i64,
    /// How far the bars of a cluster overlap, as a percentage of a bar's width (`c:overlap`).
    overlap: i64,
    /// Whether the group writes that the colors of its points do not vary
    /// (`c:varyColors` of `0` or `false`), so that each series has one color.
    uniform_colors: bool,
    /// The series (`c:ser`), in their order.
    series: Vec<ChartSeries>,
    /// The identifiers of its axes (`c:axId`).
    ax_ids: Vec<String>,
    /// What a 3-D bar group (`c:bar3DChart`) adds, `None` for a 2-D bar group.
    solid: Option<columns_3d::Solid>,
}

/// A series of a bar or line chart (`c:ser`).
struct ChartSeries {
    /// The series index written in `c:idx`, used for style-2 color indexing across combo groups.
    index: Option<usize>,
    /// The solid fill of its bars (`a:solidFill` of its `c:spPr`), or of a line chart's line
    /// (`a:solidFill` of the `a:ln` of its `c:spPr`), with the warnings of its gradient too.
    fill: Look<Option<DrawColor>>,
    /// The gradient fill of the element whose solid fill is its color (`a:gradFill`), when it
    /// has no solid fill and F-Office paints the gradient ([`LinearGradient::read`]): a bar
    /// series' fill.
    gradient: Option<LinearGradient>,
    /// The preset pattern fill (`a:pattFill`) of a bar series when it has no solid or gradient
    /// fill.
    pattern: Option<PatternFill>,
    /// Whether its properties name a fill of any kind for its bars, such as `a:solidFill`,
    /// `a:gradFill` or `a:noFill`; a bar series without one takes its chart style's color.
    fill_written: bool,
    /// Whether its fill is explicitly `a:noFill` (transparent spacer bar or unmarked hidden line).
    no_fill: bool,
    /// Per-point `<c:dPt>` fills read from bar/column series.
    point_fills: Vec<pie::PointFill>,
    /// Optional `<c:spPr>` node on `<c:ser>` for inheriting style bar/area outlines.
    sppr: Option<NodeId>,
    /// Optional explicit `<c:spPr><a:ln>` outline for bar/column series.
    outline: Option<ShapeLook>,
    /// How it inverts its bars, for a bar series that does.
    inversions: Option<Inversions>,
    /// Outer shadow override from `<c:ser><c:spPr><a:effectLst>`.
    shadow: PointEffect<OuterShadow>,
    /// 2-D shape bevel override from `<c:ser><c:spPr><a:sp3d>`.
    bevel: PointEffect<ShapeBevel>,
    /// Unresolved `<c:errBars>` children on this series.
    error_bars: Vec<error_bars::ErrorBarsMarkup>,
    /// Unresolved `<c:trendline>` children on this series.
    trendlines: Vec<trendlines::TrendlineMarkup>,
    /// Its name, as [`series_name`] reads it.
    name: Option<String>,
    /// Its cached values (`c:numCache` of `c:val`), as [`cached_values`] reads them.
    values: CachedValues,
    /// The format code of its cached values (`c:formatCode` of the cache), General without
    /// one.
    format: FormatCode,
    /// Sparse per-point `<c:pt formatCode="...">` overrides differing from `format`.
    point_formats: Vec<(usize, FormatCode)>,
    /// The categories of its points, as [`category_texts`] reads them.
    categories: CategoryCache,
    /// Its data labels, as [`label_markup`] reads them.
    labels: LabelMarkup,
}

impl ChartSeries {
    /// Effective source format for a source-linked value axis: the first non-blank point's
    /// `<c:pt formatCode="...">` override when present, else the cache header `self.format`.
    fn axis_format(&self) -> &FormatCode {
        let first_idx = match &self.values {
            CachedValues::Points(points) => points.iter().position(Option::is_some).unwrap_or(0),
            CachedValues::Uncached | CachedValues::Unread => 0,
        };
        self.point_formats
            .iter()
            .find(|(idx, _)| *idx == first_idx)
            .map_or(&self.format, |(_, code)| code)
    }
}

/// The categories read from a series' `<c:cat>` element.
#[derive(Clone, Debug, PartialEq, Eq)]
enum CategoryCache {
    /// String categories (`c:strRef/c:strCache` or `c:strLit`), each `None` for a blank point.
    Strings(Vec<Option<String>>),
    /// Numeric categories (`c:numRef/c:numCache` or `c:numLit`), with cache `formatCode` and
    /// each point's parsed [`Decimal`] (`None` for a blank point).
    Numbers {
        /// The cache's `c:formatCode` (General when omitted).
        format: FormatCode,
        /// The cached numeric points in index order.
        points: Vec<Option<Decimal>>,
    },
    /// No `<c:cat>` element on the series (Word falls back to 1-based category numbers on
    /// non-scatter charts).
    Omitted,
    /// Multi-level string categories (`c:multiLvlStrRef/c:multiLvlStrCache`), ordered innermost
    /// (`levels[0]`) to outermost (`levels[k - 1]`).
    MultiLevel(Vec<Vec<Option<String>>>),
    /// Uncached reference or unreadable category points.
    Other,
}

/// `ST_BarDir`, which way the bars of a bar chart stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BarDirection {
    /// Across the plot area, from the value axis at its side (`bar`).
    Horizontal,
    /// Up the plot area, as columns (`col`).
    Vertical,
}

/// `ST_BarDir` (ECMA-376 Part 1, 21.2.3.3).
const BAR_DIRECTION: &Values<BarDirection> = &Values::new(&[
    own("bar", BarDirection::Horizontal),
    own("col", BarDirection::Vertical),
]);

/// `ST_BarGrouping`, how the bars of a bar chart's series share a category.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BarGrouping {
    /// Side by side (`clustered`), the default.
    Clustered,
    /// One on another (`stacked`).
    Stacked,
    /// One on another, as shares of the category's sum (`percentStacked`).
    PercentStacked,
    /// One behind another, in 3-D (`standard`).
    Standard,
}

/// `ST_BarGrouping` (ECMA-376 Part 1, 21.2.3.4).
const BAR_GROUPING: &Values<BarGrouping> = &Values::new(&[
    own("clustered", BarGrouping::Clustered),
    own("stacked", BarGrouping::Stacked),
    own("percentStacked", BarGrouping::PercentStacked),
    own("standard", BarGrouping::Standard),
]);

/// An axis of a plot area (`c:catAx`, `c:valAx`, `c:dateAx` or `c:serAx`).
struct Axis {
    /// Which axis it is.
    kind: AxisKind,
    /// The axis' identifier (`c:axId`), if written.
    id: Option<String>,
    /// The side of the plot area that it stands at (`c:axPos`), `None` when it does not read.
    place: Option<AxisPlace>,
    /// The line of its minor gridlines (`c:minorGridlines`), `None` without them.
    minor_gridlines: Option<ElementLook>,
    /// Whether the axis is deleted (`c:delete`), as [`Flag::is_on`] reads it.
    deleted: bool,
    /// Its scale's bounds and direction (`c:scaling`).
    scaling: Scaling,
    /// The distance between two major tick marks (`c:majorUnit`), when the axis sets it.
    major_unit: Option<Decimal>,
    /// The distance between two minor tick marks (`c:minorUnit`), when the axis sets it.
    minor_unit: Option<Decimal>,
    /// Where its labels stand (`c:tickLblPos`).
    labels: LabelPosition,
    /// Explicit label skip interval (`c:tickLblSkip`, `>= 1`), or `None` when automatic.
    label_skip: Option<u32>,
    /// How it turns its labels.
    label_turn: LabelTurn,
    /// The distance of its labels from the axis (`c:lblOffset`), from 0 to 1000.
    label_offset: Option<i64>,
    /// The size of its labels, as [`text_size`] reads it.
    label_size: Option<Length>,
    /// The font of its labels, as [`text_font`] reads it.
    label_font: Option<FontRef>,
    /// The face of the complex script text of its labels, as [`text_complex_font`] reads it.
    label_complex_font: Option<FontRef>,
    /// Bold and italic attributes of its labels (`c:txPr/a:p/a:pPr/a:defRPr`).
    label_emphasis: Emphasis,
    /// The fill of its labels, as [`text_fill`] reads it.
    label_fill: Look<Option<DrawColor>>,
    /// The line of its major gridlines (`c:majorGridlines/c:spPr`), or `None` without them.
    gridlines: Option<ElementLook>,
    /// The line of the axis itself (`c:spPr`).
    line: ElementLook,
    /// Major and minor tick marks (`c:majorTickMark`, `c:minorTickMark`). When omitted or empty,
    /// Word 2007 (`MissingFlags::Off`) defaults to `(Outside, None)`, later/other writers
    /// (`MissingFlags::On`) default to ECMA-376 `(Cross, Cross)`, and `MissingFlags::Unknown`
    /// keeps `(None, None)`.
    tick_marks: AxisTicks,
    /// Where the axis crosses the other axis (`c:crosses` or `c:crossesAt`).
    crosses: Crossing,
    /// The title that the axis shows (`c:title`), as its part writes it.
    title: Option<OwnTitle>,
    /// The number format code of its labels when the axis sets one of its own (`c:numFmt`
    /// whose `sourceLinked` is off), or `None` when it sets none or takes the source's, the
    /// format code of the series' caches.
    own_format: Option<FormatCode>,
    /// The raw `formatCode` attribute of `<c:numFmt>`, even when `sourceLinked` is on (fallback
    /// for `<c:dateAx>` when the category cache writes `"General"`).
    raw_format: Option<FormatCode>,
    /// `<c:baseTimeUnit>` of a `<c:dateAx>`, if written.
    base_time_unit: Option<date_axis::TimeUnit>,
    /// `<c:majorTimeUnit>` of a `<c:dateAx>`, if written.
    major_time_unit: Option<date_axis::TimeUnit>,
    /// Its display units (`c:dispUnits`), as [`DisplayUnits::read`] reads them.
    display_units: Option<DisplayUnits>,
    /// The label of its display units (`c:dispUnitsLbl`) as a title, as [`DisplayUnits::read`]
    /// reads it.
    unit_label: Option<OwnTitle>,
    /// Whether `<c:noMultiLvlLbl val="1"/>` flattens multi-level category labels on a category axis.
    no_multi_lvl_lbl: bool,
    /// `<c:crossBetween>` on a value axis: `Some(true)` for `"midCat"`, `Some(false)` for
    /// `"between"`, `None` when omitted.
    cross_between: Option<bool>,
}

impl Axis {
    /// Explicit bounds and major unit carried by this axis.
    const fn set_scale(&self) -> SetScale {
        SetScale {
            min: self.scaling.min,
            max: self.scaling.max,
            major_unit: self.major_unit,
            minor_unit: self.minor_unit,
            log_base: self.scaling.log_base,
            reversed: self.is_reversed(),
        }
    }

    /// Whether the values or categories of this axis run in reverse.
    const fn is_reversed(&self) -> bool {
        matches!(self.scaling.orientation, Orientation::MaxMin)
    }
}

/// Where an axis crosses the axis that it stands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Crossing {
    /// At zero, or at the end of the other axis nearer to zero when zero is not on it
    /// (`autoZero`), the default.
    AutoZero,
    /// At the other axis' highest value (`max`).
    Max,
    /// At the other axis' lowest value (`min`).
    Min,
    /// At a value that `c:crossesAt` sets (`None` when the attribute cannot be parsed).
    At(Option<Decimal>),
}

/// `ST_Crosses` of ECMA-376 Part 1.
const CROSSES: &Values<Crossing> = &Values::new(&[
    own("autoZero", Crossing::AutoZero),
    own("max", Crossing::Max),
    own("min", Crossing::Min),
]);

/// Which axis of a plot area an axis is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AxisKind {
    /// A category axis (`c:catAx`).
    Category,
    /// A value axis (`c:valAx`).
    Value,
    /// A date axis (`c:dateAx`).
    Date,
    /// A series axis of a 3-D chart (`c:serAx`).
    Series,
}

/// `ST_AxPos`, the side of the plot area that an axis stands at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AxisPlace {
    /// Below it (`b`).
    Bottom,
    /// At its left (`l`).
    Left,
    /// At its right (`r`).
    Right,
    /// Above it (`t`).
    Top,
}

/// `ST_AxPos` (ECMA-376 Part 1, 21.2.3.2).
const AXIS_PLACE: &Values<AxisPlace> = &Values::new(&[
    own("b", AxisPlace::Bottom),
    own("l", AxisPlace::Left),
    own("r", AxisPlace::Right),
    own("t", AxisPlace::Top),
]);

/// The elements of a plot area's axes, each with its kind.
const AXES: [(&str, AxisKind); 4] = [
    ("catAx", AxisKind::Category),
    ("valAx", AxisKind::Value),
    ("dateAx", AxisKind::Date),
    ("serAx", AxisKind::Series),
];

/// The scale of an axis (`c:scaling`, ECMA-376 Part 1, 21.2.2.195).
struct Scaling {
    /// The lowest value of the axis (`c:min`), when the axis sets it.
    min: Option<Decimal>,
    /// The highest value of the axis (`c:max`), when the axis sets it.
    max: Option<Decimal>,
    /// The base of a logarithmic scale (`c:logBase`), for a logarithmic axis.
    log_base: Option<Decimal>,
    /// Which way the values run (`c:orientation`).
    orientation: Orientation,
}

/// `ST_Orientation`, which way the values of an axis run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Orientation {
    /// From the lowest value (`minMax`), the default.
    MinMax,
    /// From the highest value (`maxMin`).
    MaxMin,
}

/// `ST_Orientation` (ECMA-376 Part 1, 21.2.3.30).
const ORIENTATION: &Values<Orientation> = &Values::new(&[
    own("minMax", Orientation::MinMax),
    own("maxMin", Orientation::MaxMin),
]);

/// `ST_TickLblPos`, where the labels of an axis stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LabelPosition {
    /// At the side of the plot area where the other axis has its highest value (`high`).
    High,
    /// At the side where the other axis has its lowest value (`low`).
    Low,
    /// Next to the axis (`nextTo`), the default.
    NextTo,
    /// Not shown (`none`).
    None,
}

impl LabelPosition {
    /// The side of the plot area that the position names, as the position on an axis that is not
    /// reversed: the ends of the other axis are exchanged when that is `reversed`.
    const fn beside(self, reversed: bool) -> Self {
        match (self, reversed) {
            (Self::High, true) => Self::Low,
            (Self::Low, true) => Self::High,
            (place, _) => place,
        }
    }
}

/// `ST_TickLblPos` (ECMA-376 Part 1, 21.2.3.48).
const LABEL_POSITION: &Values<LabelPosition> = &Values::new(&[
    own("high", LabelPosition::High),
    own("low", LabelPosition::Low),
    own("nextTo", LabelPosition::NextTo),
    own("none", LabelPosition::None),
]);

/// `ST_TickMark`, where an axis draws its tick marks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TickMark {
    /// Across the axis line (`cross`).
    Cross,
    /// Inside the plot area (`in`).
    Inside,
    /// None (`none`).
    #[default]
    None,
    /// Outside the plot area (`out`).
    Outside,
}

/// `ST_TickMark` (ECMA-376 Part 1, 21.2.3.48 to 21.2.3.50, the simple types of the axes).
const TICK_MARK: &Values<TickMark> = &Values::new(&[
    own("cross", TickMark::Cross),
    own("in", TickMark::Inside),
    own("none", TickMark::None),
    own("out", TickMark::Outside),
]);

/// Major and minor tick mark placements on one chart axis (`c:majorTickMark`, `c:minorTickMark`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AxisTicks {
    /// Major tick mark placement.
    pub major: TickMark,
    /// Minor tick mark placement.
    pub minor: TickMark,
}

impl AxisTicks {
    /// No major or minor tick marks.
    pub const NONE: Self = Self {
        major: TickMark::None,
        minor: TickMark::None,
    };

    /// Whether either major or minor tick marks are drawn.
    pub const fn is_drawn(self) -> bool {
        !matches!((self.major, self.minor), (TickMark::None, TickMark::None))
    }
}

/// Major and minor tick marks drawn on a chart's primary category (or scatter x) and value axes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChartTicks {
    /// The category axis (or a scatter chart's x axis).
    pub category: AxisTicks,
    /// The primary value axis.
    pub value: AxisTicks,
}

/// The lines that a drawn chart takes from its elements, each in the look that
/// [`ElementLook::drawn`] gives it.
struct DrawnLines {
    /// The chart area: its outline and its fill.
    area: ShapeLook,
    /// The major gridlines of the value axis, or `None` without them.
    gridlines: Option<ShapeLook>,
    /// The minor gridlines of the value axis, or `None` without them.
    minor_gridlines: Option<ShapeLook>,
    /// The major gridlines of the category axis (or scatter chart's x axis), or `None` without
    /// them.
    x_gridlines: Option<ShapeLook>,
    /// The minor gridlines of a scatter chart's x axis, or `None` without them.
    x_minor_gridlines: Option<ShapeLook>,
    /// The line of the category axis.
    axis: ShapeLook,
    /// The line of the value axis, without a line when the target does not draw it.
    value_axis: ShapeLook,
    /// The major and minor tick marks drawn on the primary axes.
    ticks: ChartTicks,
}

/// Parsed chart style metadata from `<c:style>` / `<c14:style>` elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ChartStyleInfo {
    /// Normalized style number (`1..=48`; omitted defaults to `2`).
    pub(super) number: u32,
    /// `true` when the part writes a non-2 Office 2007 `<c:style>` without a `<c14:style>`
    /// override, which draws bare axes and gridlines in untinted `Dark1` (`#000000`).
    pub(super) legacy_lines: bool,
}

/// How bare chart lines (axes and gridlines) and chart area / data table defaults behave under
/// the chart style look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StyleLineMode {
    /// No style look applied to bare elements.
    None,
    /// Office 2010+ / default light-background style look (rows 0–4): `Dark1` tinted to
    /// `CHART_STYLE_LINE_TINT` (`#868686`).
    Tinted,
    /// Office 2007 non-2 `<c:style>` without `<c14:style>` (rows 0–4): bare axes and gridlines
    /// use untinted `Dark1` (`#000000`), while the chart area border stays tinted.
    LegacyDarkAxes,
    /// Row 5 dark-background `<c14:style>` (`141..=148`): bare chart area fills in `Dark1` with
    /// no border, default text and data-table borders use `Light1`, and bare axes/gridlines use
    /// `Dark1` tinted to `CHART_STYLE_LINE_TINT`.
    DarkTinted,
    /// Row 5 dark-background plain Office 2007 `<c:style>` (`41..=48` without `<c14:style>`):
    /// bare chart area fills in `Dark1` with no border, default text and data-table borders use
    /// `Light1`, and bare axes/gridlines use untinted `Dark1`.
    DarkLegacyAxes,
}

impl StyleLineMode {
    /// Whether this mode is a row-5 dark-background style (`41..=48` / `141..=148`).
    pub(super) const fn is_dark(self) -> bool {
        matches!(self, Self::DarkTinted | Self::DarkLegacyAxes)
    }

    /// Whether bare axes and major gridlines draw in untinted `Dark1` (Office 2007 plain style).
    const fn uses_legacy_dark_axes(self) -> bool {
        matches!(self, Self::LegacyDarkAxes | Self::DarkLegacyAxes)
    }
}

/// Visual row of an Office chart style (`1..=48`) in the 6×8 gallery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StyleRow {
    /// Row 0 (`1..=8`): flat solid fills on a light background, no theme effects.
    Flat,
    /// Row 1 (`9..=16`): flat fills with `Light1` (`lnStyleLst[0]`) outlines and
    /// `effectStyleLst[0]` shadows on bars, areas, pies, and doughnuts.
    LightOutline,
    /// Row 2 (`17..=24`): `fillStyleLst[2]` gradient fills and `effectStyleLst[1]` shadows.
    GradientShadow,
    /// Row 3 (`25..=32`): `fillStyleLst[2]` gradient fills and `effectStyleLst[2]` shadows and
    /// 2-D bevels.
    Bevel,
    /// Row 4 (`33..=40`): flat fills with darkened (`lnStyleLst[0]`) outlines and a 20%-tinted
    /// Cartesian plot-area fill.
    DarkOutline,
    /// Row 5 (`41..=48`): `Dark1` chart area (no border), 95%-tinted `Dark1` Cartesian plot area,
    /// `Light1` default text and data-table borders, `fillStyleLst[2]` fills, and
    /// `effectStyleLst[2]` shadows and 2-D bevels.
    DarkBackground,
}

impl StyleRow {
    /// Resolves the gallery row of `style` when `draws_style_look` is active, else [`Self::Flat`].
    pub(super) fn of(style: Option<ChartStyleInfo>, draws_style_look: bool) -> Self {
        if !draws_style_look {
            return Self::Flat;
        }
        let Some(number) = style.map(|s| s.number) else {
            return Self::Flat;
        };
        let Some(zero_based) = number.checked_sub(1) else {
            return Self::Flat;
        };
        let rows = CHART_STYLE_MAX / CHART_STYLE_COLUMNS;
        let row = zero_based / CHART_STYLE_COLUMNS;
        if row == CHART_STYLE_FLAT_ROWS[0] {
            Self::Flat
        } else if row == 1 {
            Self::LightOutline
        } else if row == CHART_STYLE_FLAT_ROWS[1] {
            Self::GradientShadow
        } else if row == CHART_STYLE_FLAT_ROWS[2] {
            Self::Bevel
        } else if row + 2 == rows {
            Self::DarkOutline
        } else if row + 1 == rows {
            Self::DarkBackground
        } else {
            Self::Flat
        }
    }

    /// 1-based `a:fillStyleLst` index (`1..=3`) for style-colored filled chart geometry (`Some(3)`
    /// for rows 2, 3, and 5; `None` for flat rows 0, 1, and 4).
    pub(super) const fn fill_style_index(self) -> Option<usize> {
        match self {
            Self::GradientShadow | Self::Bevel | Self::DarkBackground => {
                Some(CHART_STYLE_THEME_STYLE_INDEX)
            }
            Self::Flat | Self::LightOutline | Self::DarkOutline => None,
        }
    }

    /// 1-based `a:effectStyleLst` index (`1..=3`) for chart style shadows and bevels (`Some(1)`
    /// for row 1, `Some(2)` for row 2, `Some(3)` for rows 3 and 5; `None` for rows 0 and 4).
    pub(super) const fn effect_style_index(self) -> Option<usize> {
        match self {
            Self::LightOutline => Some(1),
            Self::GradientShadow => Some(2),
            Self::Bevel | Self::DarkBackground => Some(CHART_STYLE_THEME_STYLE_INDEX),
            Self::Flat | Self::DarkOutline => None,
        }
    }
}

impl DrawnLines {
    /// The lines of a chart's `area`, of its `category` axis (its major gridlines when drawn,
    /// line, and tick marks) and of its `value` axis (its gridlines, line and tick marks): each
    /// element without properties in the style look when `style` is active, and the value axis'
    /// line and the tick marks only when the target draws them (`axis_lines`). Their warnings go
    /// to `warnings`.
    fn of(
        doc: &Document,
        area: ElementLook,
        category: (
            Option<ElementLook>,
            Option<ElementLook>,
            ElementLook,
            AxisTicks,
        ),
        value: (
            Option<ElementLook>,
            Option<ElementLook>,
            ElementLook,
            AxisTicks,
        ),
        (axis_lines, style): (bool, StyleLineMode),
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Self {
        let area = if style.is_dark() {
            let look = area.drawn_dark_area(doc);
            warnings.extend(look.warnings, std::convert::identity);
            look.value
        } else {
            let look = area.drawn_tinted(
                doc,
                style,
                (Geometry::Rect, Some(DrawColor::scheme(SchemeSlot::Light1))),
                CHART_STYLE_LINE_TINT,
            );
            warnings.extend(look.warnings, std::convert::identity);
            look.value
        };
        let mut drawn_with = |look: ElementLook, fill: Option<DrawColor>, tint: i64| {
            let geometry = if fill.is_some() {
                Geometry::Rect
            } else {
                Geometry::Line
            };
            let look = look.drawn_tinted(doc, style, (geometry, fill), tint);
            warnings.extend(look.warnings, std::convert::identity);
            look.value
        };
        let gridlines = value
            .0
            .map(|look| drawn_with(look, None, CHART_STYLE_LINE_TINT));
        let minor_gridlines = value
            .1
            .map(|look| drawn_with(look, None, CHART_STYLE_MINOR_GRID_TINT));
        let x_gridlines = category
            .0
            .map(|look| drawn_with(look, None, CHART_STYLE_LINE_TINT));
        let x_minor_gridlines = category
            .1
            .map(|look| drawn_with(look, None, CHART_STYLE_MINOR_GRID_TINT));
        let axis = drawn_with(category.2, None, CHART_STYLE_LINE_TINT);
        let value_axis = if axis_lines {
            drawn_with(value.2, None, CHART_STYLE_LINE_TINT)
        } else {
            ShapeLook::plain(Geometry::Line, None, None)
        };
        let ticks_of = |marks: AxisTicks| if axis_lines { marks } else { AxisTicks::NONE };
        Self {
            area,
            gridlines,
            minor_gridlines,
            x_gridlines,
            x_minor_gridlines,
            axis,
            value_axis,
            ticks: ChartTicks {
                category: ticks_of(category.3),
                value: ticks_of(value.3),
            },
        }
    }
}

/// The fills of the properties of a shape (`EG_FillProperties`, ECMA-376 Part 1, 20.1.8).
const FILLS: [&str; 6] = [
    "noFill",
    "solidFill",
    "gradFill",
    "blipFill",
    "pattFill",
    "grpFill",
];

/// How a chart element's properties (`c:spPr`) relate to its chart style defaults.
enum ElementSource {
    /// Element draws no line regardless of style (e.g. a deleted axis).
    Suppressed,
    /// Element's optional `<c:spPr>` node, merged over the chart style look when resolved.
    Props(Option<NodeId>),
}

/// The look of a chart element as its properties (`c:spPr`) give it, together with its optional
/// `<c:spPr>` node so omitted fill or line properties inherit the chart style's look on a target
/// that draws the style look ([`ElementLook::drawn`]).
struct ElementLook {
    /// The look that its properties give, or the look without properties.
    look: Look<ShapeLook>,
    /// Optional `<c:spPr>` node (or suppressed) for resolving missing style properties.
    source: ElementSource,
    /// Element-level warnings (e.g. chart area shadow or picture fill) kept when resolving style.
    extra_warnings: Warnings<DrawingMlWarning>,
}

impl ElementLook {
    /// The look of an element that draws no line, such as a deleted axis.
    fn none() -> Self {
        Self {
            look: Warned::new(
                ShapeLook::plain(Geometry::Line, None, None),
                Warnings::new(),
            ),
            source: ElementSource::Suppressed,
            extra_warnings: Warnings::new(),
        }
    }

    /// The look of an element without `<c:spPr>`, which adopts the chart style's default line.
    fn bare() -> Self {
        Self {
            look: Warned::new(
                ShapeLook::plain(Geometry::Line, None, None),
                Warnings::new(),
            ),
            source: ElementSource::Props(None),
            extra_warnings: Warnings::new(),
        }
    }

    /// Whether the element wrote `<c:spPr>`.
    const fn is_written(&self) -> bool {
        matches!(self.source, ElementSource::Props(Some(_)))
    }

    /// The look that the element draws: its own, or, in the style look (`style`), its properties
    /// merged over the theme's first line style in the text color tinted to
    /// [`CHART_STYLE_LINE_TINT`] (or untinted `Dark1` for axes/gridlines under
    /// [`StyleLineMode::LegacyDarkAxes`]), filled with `fill` or not filled, as a shape of
    /// `geometry`.
    fn drawn(
        self,
        doc: &Document,
        style: StyleLineMode,
        (geometry, fill): (Geometry, Option<DrawColor>),
    ) -> Look<ShapeLook> {
        self.drawn_tinted(doc, style, (geometry, fill), CHART_STYLE_LINE_TINT)
    }

    /// Resolves a row-5 dark-background chart area: `Dark1` fill with no border when bare, while
    /// preserving explicit `<c:spPr>` fill/noFill and `<a:ln>` overrides.
    fn drawn_dark_area(mut self, doc: &Document) -> Look<ShapeLook> {
        let ElementSource::Props(props) = self.source else {
            self.look
                .warnings
                .extend(self.extra_warnings, std::convert::identity);
            return self.look;
        };
        let mut warnings = Warnings::new();
        let look = ShapeLook::read_over_line_style(
            doc,
            props,
            (Geometry::Rect, Some(DrawColor::scheme(SchemeSlot::Dark1))),
            (DrawColor::scheme(SchemeSlot::Dark1), 0),
            &mut warnings,
        );
        warnings.extend(self.extra_warnings, std::convert::identity);
        Warned::new(look, warnings)
    }

    /// Resolves `self` over the theme's first line style in `color` (used for row-5 data-table
    /// borders in `Light1` and row-1/row-4 series outlines).
    fn drawn_in_color(mut self, doc: &Document, color: DrawColor) -> Look<ShapeLook> {
        let ElementSource::Props(props) = self.source else {
            self.look
                .warnings
                .extend(self.extra_warnings, std::convert::identity);
            return self.look;
        };
        let mut warnings = Warnings::new();
        let look = ShapeLook::read_over_line_style(
            doc,
            props,
            (Geometry::Line, None),
            (color, 1),
            &mut warnings,
        );
        warnings.extend(self.extra_warnings, std::convert::identity);
        Warned::new(look, warnings)
    }

    /// Like [`Self::drawn`], using linear-light tint `tint` for bare tinted lines (e.g.
    /// [`CHART_STYLE_LINE_TINT`] for axes/major gridlines, [`CHART_STYLE_MINOR_GRID_TINT`] for
    /// minor gridlines).
    fn drawn_tinted(
        mut self,
        doc: &Document,
        style: StyleLineMode,
        (geometry, fill): (Geometry, Option<DrawColor>),
        tint: i64,
    ) -> Look<ShapeLook> {
        let ElementSource::Props(props) = self.source else {
            self.look
                .warnings
                .extend(self.extra_warnings, std::convert::identity);
            return self.look;
        };
        if style == StyleLineMode::None {
            self.look
                .warnings
                .extend(self.extra_warnings, std::convert::identity);
            return self.look;
        }
        let color =
            if fill.is_none() && tint == CHART_STYLE_LINE_TINT && style.uses_legacy_dark_axes() {
                DrawColor::scheme(SchemeSlot::Dark1)
            } else {
                DrawColor::scheme(SchemeSlot::Dark1).tinted(tint)
            };
        let mut warnings = Warnings::new();
        // The first line style of the theme's format scheme.
        let look = ShapeLook::read_over_line_style(
            doc,
            props,
            (geometry, fill),
            (color, 1),
            &mut warnings,
        );
        warnings.extend(self.extra_warnings, std::convert::identity);
        Warned::new(look, warnings)
    }
}

/// A data table (`c:dTable`) as read from the chart part before resolving against chart text and
/// chart style defaults.
struct DataTableMarkup {
    borders: DataTableBorders,
    keys: bool,
    border: ElementLook,
    size: Option<Length>,
    font: Option<FontRef>,
    fill: Look<Option<DrawColor>>,
    bold: Option<bool>,
    italic: Option<bool>,
    caps: Option<TextCaps>,
}

impl DataTableMarkup {
    /// Reads `<c:dTable>` flags, border look (`c:spPr`), and text properties (`c:txPr`).
    fn read(reader: &mut PartReader, node: NodeId) -> Self {
        let doc = reader.doc;
        let run = default_run(doc, node);
        let missing = reader.missing_chart_flags();
        let shown = |name| Flag::of(doc, node, name).reads_on(missing, false);
        Self {
            borders: DataTableBorders {
                horz: shown("showHorzBorder"),
                vert: shown("showVertBorder"),
                outline: shown("showOutline"),
            },
            keys: shown("showKeys"),
            border: line_look(doc, node),
            size: text_size(reader, node),
            font: text_font(doc, node),
            fill: text_fill(doc, node),
            bold: run_flag(doc, run, "b"),
            italic: run_flag(doc, run, "i"),
            caps: run.and_then(|run| TextCaps::read(doc, run)),
        }
    }

    /// Resolves `self` against chart text defaults and `style`, appending any look/fill warnings.
    fn resolve(
        self,
        doc: &Document,
        text: &ChartText,
        style: StyleLineMode,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> DataTable {
        let border = if style.is_dark() {
            self.border
                .drawn_in_color(doc, DrawColor::scheme(SchemeSlot::Light1))
        } else {
            let border_style = match style {
                StyleLineMode::None => StyleLineMode::None,
                StyleLineMode::Tinted
                | StyleLineMode::LegacyDarkAxes
                | StyleLineMode::DarkTinted
                | StyleLineMode::DarkLegacyAxes => StyleLineMode::Tinted,
            };
            self.border.drawn(doc, border_style, (Geometry::Line, None))
        };
        extend_warnings(warnings, [border.warnings, self.fill.warnings]);
        let dark_text = style
            .is_dark()
            .then_some(DrawColor::scheme(SchemeSlot::Light1));
        DataTable {
            borders: self.borders,
            keys: self.keys,
            border: border.value,
            text_size: text.size(self.size),
            text_font: text.font(self.font),
            text_fill: self.fill.value.or(dark_text),
            bold: self.bold.unwrap_or_else(|| text.bold.unwrap_or(false)),
            italic: self.italic.unwrap_or(false),
            caps: TextCaps::drawn(self.caps, text.caps),
        }
    }
}

/// The legend of a chart (`c:legend`).
struct Legend {
    /// Where it stands (`c:legendPos`).
    position: LegendPosition,
    /// The size of its entries, as [`text_size`] reads it.
    label_size: Option<Length>,
    /// The font of its entries, as [`text_font`] reads it.
    font: Option<FontRef>,
    /// The face of the complex script text of its entries, as [`text_complex_font`] reads it.
    complex_font: Option<FontRef>,
    /// The fill of its entries, as [`text_fill`] reads it.
    fill: Look<Option<DrawColor>>,
    /// What else its text sets.
    text: LegendText,
    /// The capitals of its entries (`cap` of its `a:defRPr`), when it writes them.
    caps: Option<TextCaps>,
    /// Its manual layout (`c:layout`), when it has one.
    layout: Option<ManualLayout>,
    /// Whether `<c:overlay>` lays the legend over the plot area without reserving plot room.
    overlay: bool,
    /// Optional legend box fill and border (`c:spPr` of `c:legend`).
    box_look: Option<ShapeLook>,
}

impl Legend {
    /// Where the legend of the drawn case stands.
    const fn drawn_place(&self) -> LegendPlace {
        match self.position {
            LegendPosition::Bottom => LegendPlace::Bottom,
            LegendPosition::Top => LegendPlace::Top,
            LegendPosition::Left => LegendPlace::Left,
            LegendPosition::Right => LegendPlace::Right,
            LegendPosition::TopRight => LegendPlace::TopRight,
        }
    }
}

/// `ST_LegendPos`, where a chart's legend stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LegendPosition {
    /// Below the plot area (`b`).
    Bottom,
    /// At the top right corner (`tr`).
    TopRight,
    /// At the left (`l`).
    Left,
    /// At the right (`r`), the default.
    Right,
    /// Above the plot area (`t`).
    Top,
}

/// `ST_LegendPos` (ECMA-376 Part 1, 21.2.3.24).
const LEGEND_POSITION: &Values<LegendPosition> = &Values::new(&[
    own("b", LegendPosition::Bottom),
    own("tr", LegendPosition::TopRight),
    own("l", LegendPosition::Left),
    own("r", LegendPosition::Right),
    own("t", LegendPosition::Top),
]);

impl ChartModel {
    /// Reads a chart part whose plot area holds only bar and line groups, or gives why it has
    /// no model: a part without a plot area, a chart group of another kind, or a bar group
    /// without a direction that reads (`c:barDir`, which the schema requires).
    fn read(reader: &mut PartReader, space: NodeId) -> Result<Self, ChartReason> {
        let doc = reader.doc;
        let plot = doc
            .child(space, C, "chart")
            .and_then(|chart| doc.child(chart, C, "plotArea").map(|plot| (chart, plot)));
        let (chart, plot) = plot.ok_or(ChartReason::NoPlotArea)?;
        let groups: Vec<NodeId> = doc
            .child_elements(plot)
            .filter(|&node| {
                doc.element(node)
                    .is_some_and(|e| e.name.local.ends_with("Chart"))
            })
            .collect();
        let series: Vec<NodeId> = groups
            .iter()
            .flat_map(|&group| doc.child_elements(group).filter(|&n| doc.is(n, C, "ser")))
            .collect();
        let first_name = series.first().and_then(|&first| series_name(doc, first));
        let automatic = AutomaticTitle {
            series: series.len(),
            named: series
                .first()
                .is_some_and(|&first| doc.child(first, C, "tx").is_some()),
            marked: doc.child(chart, C, "autoTitleDeleted").is_some(),
        };
        let scene = (
            doc.child(chart, C, "view3D"),
            columns_3d::read_walls(doc, chart),
        );
        let groups = groups
            .into_iter()
            .map(|node| Group::read(reader, node, (&scene.0, &scene.1)))
            .collect::<Result<Vec<_>, _>>()?;
        let axes: Vec<(NodeId, AxisKind)> = doc
            .child_elements(plot)
            .filter_map(|node| {
                AXES.into_iter()
                    .find(|(name, _)| doc.is(node, C, name))
                    .map(|(_, kind)| (node, kind))
            })
            .collect();
        let axes = axes
            .into_iter()
            .map(|(node, kind)| Axis::read(reader, node, kind))
            .collect();
        let legend = doc
            .child(chart, C, "legend")
            .map(|node| read_legend_markup(reader, node));
        let plot_area_props = doc.child(plot, C, "spPr");
        let area_props = doc.child(space, C, "spPr");
        let mut warnings = Warnings::new();
        let area = ShapeLook::read(doc, (area_props, None), &mut warnings);
        // F-Office does not draw the shadow of a chart area.
        let mut extra_warnings = Warnings::new();
        if area.shadow().is_some() {
            extra_warnings.push(DrawingMlWarning::FeatureNotSupported {
                feature: DrawingMlFeature::Shadow,
            });
        }
        let area = ElementLook {
            look: Warned::new(area, warnings),
            source: ElementSource::Props(area_props),
            extra_warnings,
        };
        Ok(Self {
            style: read_style_info(doc, space),
            text: ChartText {
                size: text_size(reader, space),
                font: text_font(doc, space),
                complex_font: text_complex_font(doc, space),
                bold: default_run(doc, space)
                    .and_then(|run| doc.attribute(run, None, "b"))
                    .map(f_office_drawingml::boolean),
                caps: default_run(doc, space).and_then(|run| TextCaps::read(doc, run)),
                kern: default_run(doc, space).and_then(|run| reader.kerned_size(run)),
                styled: style_nodes(doc, space).any(|node| !doc.is(node, C, "style")),
            },
            groups,
            axes,
            legend,
            title: title(reader, chart, (automatic, first_name)),
            plot_layout: doc
                .child(plot, C, "layout")
                .and_then(|layout| doc.child(layout, C, "manualLayout"))
                .map(|manual| ManualLayout::read(reader, manual)),
            data_table: doc
                .child(plot, C, "dTable")
                .map(|table| DataTableMarkup::read(reader, table)),
            blanks: BlankPoints::read(doc, chart),
            area,
            plot_area_props,
            date_1904: Flag::of(doc, space, "date1904") != Flag::Off,
        })
    }
}

/// Reads an element's optional `<c:spPr>` fill and line without emitting chart warnings.
fn read_box_sppr(doc: &Document, parent: NodeId) -> Option<ShapeLook> {
    doc.child(parent, C, "spPr")
        .map(|p| columns_area(ShapeLook::read(doc, (Some(p), None), &mut Warnings::new())))
}

/// Reads a `<c:legend>` element's placement, text style, manual layout, and box `<c:spPr>`.
fn read_legend_markup(reader: &mut PartReader, legend: NodeId) -> Legend {
    let doc = reader.doc;
    Legend {
        position: val_case(reader, legend, "legendPos", LEGEND_POSITION)
            .unwrap_or(LegendPosition::Right),
        label_size: text_size(reader, legend),
        font: text_font(doc, legend),
        complex_font: text_complex_font(doc, legend),
        fill: text_fill(doc, legend),
        text: LegendText::read(reader, legend),
        caps: default_run(doc, legend).and_then(|run| TextCaps::read(doc, run)),
        layout: doc
            .child(legend, C, "layout")
            .and_then(|layout| doc.child(layout, C, "manualLayout"))
            .map(|manual| ManualLayout::read(reader, manual)),
        overlay: Flag::of(doc, legend, "overlay").reads_on(reader.missing_chart_flags(), false),
        box_look: read_box_sppr(doc, legend),
    }
}

impl Group {
    /// Reads a chart group with the chart's view `view` and its floor and walls `walls`, or gives
    /// why it has no model: a group other than a bar (2-D or 3-D), line, scatter, pie or doughnut
    /// chart, or a bar chart without a direction that reads.
    fn read(
        reader: &mut PartReader,
        node: NodeId,
        (&view, walls): (&Option<NodeId>, &Option<[WallLook; 3]>),
    ) -> Result<Self, ChartReason> {
        let doc = reader.doc;
        let series: Vec<NodeId> = doc
            .child_elements(node)
            .filter(|&n| doc.is(n, C, "ser"))
            .collect();
        let group_labels = doc.child(node, C, "dLbls");
        if let Some(non_bar) =
            Self::read_non_bar(reader, node, (series.clone(), group_labels), (view, walls))
        {
            return Ok(non_bar);
        }
        let solid = doc
            .is(node, C, "bar3DChart")
            .then(|| columns_3d::Solid::read(reader, node, (view, walls.clone())));
        if !doc.is(node, C, "barChart") && solid.is_none() {
            return Err(ChartReason::OtherGroup);
        }
        let direction =
            val_case(reader, node, "barDir", BAR_DIRECTION).ok_or(ChartReason::NoBarDirection)?;
        let grouping =
            val_case(reader, node, "grouping", BAR_GROUPING).unwrap_or(BarGrouping::Clustered);
        let mut percent = |name: &str, default: i64| {
            read_value(reader, node, name, f_office_drawingml::chart_percent).unwrap_or(default)
        };
        let (gap, overlap) = (
            percent("gapWidth", CHART_GAP_WIDTH),
            percent("overlap", CHART_OVERLAP),
        );
        let uniform_colors =
            !Flag::of(doc, node, "varyColors").reads_on(reader.missing_chart_flags(), true);
        let series = series
            .into_iter()
            .map(|ser| {
                let mut s =
                    ChartSeries::read(reader, (ser, group_labels), |_, props| Some(props), "val");
                s.point_fills = pie::point_fills_of(reader, ser);
                s.inversions = Inversions::read(reader, ser);
                s
            })
            .collect();
        Ok(Self::Bars(Bars {
            direction,
            grouping,
            gap,
            overlap,
            uniform_colors,
            series,
            ax_ids: axis_ids_of(doc, node),
            solid,
        }))
    }

    fn read_non_bar(
        reader: &mut PartReader,
        node: NodeId,
        parts: (Vec<NodeId>, Option<NodeId>),
        (view, walls): (Option<NodeId>, &Option<[WallLook; 3]>),
    ) -> Option<Self> {
        let doc = reader.doc;
        if doc.is(node, C, "lineChart") {
            Some(Self::Lines(Lines::read(reader, node, parts)))
        } else if doc.is(node, C, "stockChart") {
            Some(Self::Lines(Lines::read_stock(reader, node, parts)))
        } else if doc.is(node, C, "areaChart") {
            Some(Self::Areas(Areas::read(reader, node, parts)))
        } else if doc.is(node, C, "scatterChart") {
            Some(Self::Scatter(Scatter::read(reader, node, parts)))
        } else if doc.is(node, C, "bubbleChart") {
            Some(Self::Bubble(bubble::Bubble::read(reader, node, parts)))
        } else {
            Self::read_scene_3d(reader, node, parts, (view, walls))
        }
    }

    fn read_scene_3d(
        reader: &mut PartReader,
        node: NodeId,
        parts: (Vec<NodeId>, Option<NodeId>),
        (view, walls): (Option<NodeId>, &Option<[WallLook; 3]>),
    ) -> Option<Self> {
        let doc = reader.doc;
        if doc.is(node, C, "line3DChart") {
            Some(Self::Scene3D(columns_3d::Scene3DMarkup::read_line_3d(
                reader,
                node,
                parts,
                (view, walls.clone()),
            )))
        } else if doc.is(node, C, "area3DChart") {
            Some(Self::Scene3D(columns_3d::Scene3DMarkup::read_area_3d(
                reader,
                node,
                parts,
                (view, walls.clone()),
            )))
        } else if doc.is(node, C, "surface3DChart") || doc.is(node, C, "surfaceChart") {
            Some(Self::Scene3D(columns_3d::Scene3DMarkup::read_surface(
                reader,
                node,
                parts,
                (view, walls.clone()),
            )))
        } else {
            Self::read_radial(reader, node, parts, view)
        }
    }

    fn read_radial(
        reader: &mut PartReader,
        node: NodeId,
        parts: (Vec<NodeId>, Option<NodeId>),
        view: Option<NodeId>,
    ) -> Option<Self> {
        let doc = reader.doc;
        if doc.is(node, C, "radarChart") {
            Some(Self::Radar(radar::RadarMarkup::read(reader, node, parts)))
        } else if doc.is(node, C, "ofPieChart") {
            Some(Self::OfPie(of_pie::OfPieMarkup::read(reader, node, parts)))
        } else if doc.is(node, C, "pieChart") || doc.is(node, C, "pie3DChart") {
            Some(Self::Pie(pie::PieGroup::read(reader, node, parts, view)))
        } else if doc.is(node, C, "doughnutChart") {
            Some(Self::Doughnut(pie::DoughnutGroup::read(
                reader, node, parts,
            )))
        } else {
            None
        }
    }
}

impl Lines {
    fn read(
        reader: &mut PartReader,
        node: NodeId,
        (series, group_labels): (Vec<NodeId>, Option<NodeId>),
    ) -> Self {
        let doc = reader.doc;
        let grouping = line_or_area_grouping(doc, node);
        let extras = LineExtrasMarkup::read(doc, node);
        let shows_markers =
            Flag::of(doc, node, "marker").reads_on(reader.missing_chart_flags(), false);
        let uniform_colors =
            !Flag::of(doc, node, "varyColors").reads_on(reader.missing_chart_flags(), true);
        let settings = series
            .iter()
            .map(|&ser| SeriesLine::read(reader, ser))
            .collect();
        let series = series
            .into_iter()
            .map(|ser| ChartSeries::read(reader, (ser, group_labels), line_of, "val"))
            .collect();
        Self {
            grouping,
            extras,
            shows_markers,
            uniform_colors,
            series,
            settings,
            ax_ids: axis_ids_of(doc, node),
        }
    }

    /// Reads `<c:stockChart>` (ECMA-376 Part 1, 21.2.2.201) as a standard unstacked line group
    /// with default markers enabled and `<c:hiLowLines>` / `<c:upDownBars>` / `<c:dropLines>`.
    fn read_stock(
        reader: &mut PartReader,
        node: NodeId,
        (series, group_labels): (Vec<NodeId>, Option<NodeId>),
    ) -> Self {
        let doc = reader.doc;
        let extras = LineExtrasMarkup::read(doc, node);
        let settings = series
            .iter()
            .map(|&ser| SeriesLine::read(reader, ser))
            .collect();
        let series = series
            .into_iter()
            .map(|ser| ChartSeries::read(reader, (ser, group_labels), line_of, "val"))
            .collect();
        Self {
            grouping: Some(BarStacking::Clustered),
            extras,
            shows_markers: true,
            uniform_colors: true,
            series,
            settings,
            ax_ids: axis_ids_of(doc, node),
        }
    }
}

impl Scatter {
    /// Reads the scatter group `node`, whose series are `series` and whose data labels are
    /// `group_labels`.
    fn read(
        reader: &mut PartReader,
        node: NodeId,
        (series, group_labels): (Vec<NodeId>, Option<NodeId>),
    ) -> Self {
        let doc = reader.doc;
        let extras = series
            .iter()
            .any(|&ser| doc.child(ser, C, "errBars").is_some());
        let x_formats = series
            .iter()
            .map(|&ser| cache_format(doc, ser, "xVal"))
            .collect();
        let x_values = series
            .iter()
            .map(|&ser| cached_values(reader, ser, "xVal").points())
            .collect();
        let settings = series
            .iter()
            .map(|&ser| SeriesLine::read(reader, ser))
            .collect();
        let series = series
            .into_iter()
            .map(|ser| ChartSeries::read(reader, (ser, group_labels), line_of, "yVal"))
            .collect();
        let uniform_colors =
            !Flag::of(reader.doc, node, "varyColors").reads_on(reader.missing_chart_flags(), true);
        Self {
            style: val_case(reader, node, "scatterStyle", SCATTER_STYLE),
            uniform_colors,
            extras,
            lines: Lines {
                grouping: Some(BarStacking::Clustered),
                extras: LineExtrasMarkup::default(),
                shows_markers: true,
                uniform_colors,
                series,
                settings,
                ax_ids: Vec::new(),
            },
            x_values,
            x_formats,
        }
    }

    /// The group and the series of a drawn case, with the format of the series' cached x
    /// values, General only when every series' is, or why the group is not a drawn case's: a
    /// style other than straight lines and markers, or than smooth lines and markers on a target
    /// that draws smooth lines (`rules`), colors that vary, a trendline or error
    /// bars, a series without an x value for each of its values or with one below zero, or
    /// lines that are not a drawn case's ([`Lines::drawn`]), where a series whose line has no
    /// fill draws its markers alone.
    fn drawn(
        mut self,
        doc: &Document,
        palette: Option<StylePalette>,
        rules: PlotRules,
    ) -> Result<(ChartGroup, Vec<ChartSeries>, FormatCode, bool, bool), ChartReason> {
        let style_ok = match self.style {
            Some(ScatterStyle::LineMarker | ScatterStyle::Line) => true,
            Some(ScatterStyle::Marker) => rules.draws_style_look(),
            Some(ScatterStyle::SmoothMarker | ScatterStyle::Smooth) => rules.draws_smooth_lines(),
            _ => false,
        };
        if matches!(self.style, Some(ScatterStyle::Line | ScatterStyle::Smooth)) {
            self.lines.shows_markers = false;
        }
        meets([
            (style_ok, ChartReason::ScatterStyle),
            (
                rules.bar_color_mode(self.uniform_colors, self.lines.series.len())
                    != BarColorMode::None,
                ChartReason::VariedColors,
            ),
            (!self.extras, ChartReason::SeriesExtras),
        ])?;
        let mut x_values: Vec<Vec<Option<Decimal>>> = self
            .x_values
            .into_iter()
            .collect::<Option<_>>()
            .ok_or(ChartReason::SeriesValues)?;
        for (xs, series) in x_values.iter_mut().zip(&self.lines.series) {
            if let CachedValues::Points(ys) = &series.values {
                meets([(ys.len() <= xs.len(), ChartReason::SeriesLengths)])?;
                // An x value without a place for a y value shows no point.
                xs.truncate(ys.len());
            }
        }
        let x_format = self
            .x_formats
            .into_iter()
            .find(|format| !format.is_general())
            .unwrap_or_else(FormatCode::general);
        let mut unused = Warnings::new();
        let ResolvedLines {
            looks,
            series,
            vary_by_category,
            vary_line,
            ..
        } = self
            .lines
            .drawn(doc, palette, HiddenLine::MarkersAlone, rules, &mut unused)?;
        Ok((
            ChartGroup::Scatter {
                looks,
                x_values,
                x_scale: SetScale::default(),
            },
            series,
            x_format,
            vary_by_category,
            vary_line,
        ))
    }
}

/// The line (`a:ln`) of a line or scatter series' properties `props`, whose solid fill is the
/// series' color.
fn line_of(doc: &Document, props: NodeId) -> Option<NodeId> {
    doc.child(props, A, "ln")
}

impl ChartSeries {
    /// Reads a series `ser` of a group whose data labels are `group_labels`, whose color is
    /// the solid fill of the element that `colored` finds in its properties (`c:spPr`): the
    /// properties themselves for bars, their line for lines, and whose values are in its child
    /// `values`: `c:val`, or `c:yVal` in a scatter group.
    fn read(
        reader: &mut PartReader,
        (ser, group_labels): (NodeId, Option<NodeId>),
        colored: fn(&Document, NodeId) -> Option<NodeId>,
        values: &str,
    ) -> Self {
        let doc = reader.doc;
        let mut warnings = Warnings::new();
        let colored_element = doc
            .child(ser, C, "spPr")
            .and_then(|props| colored(doc, props));
        let fill_written = colored_element.is_some_and(|element| {
            FILLS
                .iter()
                .any(|name| doc.child(element, A, name).is_some())
        });
        let no_fill =
            colored_element.is_some_and(|element| doc.child(element, A, "noFill").is_some());
        let fill = colored_element
            .and_then(|element| doc.child(element, A, "solidFill"))
            .and_then(|solid| DrawColor::read(doc, solid, &mut warnings));
        let gradient = colored_element
            .filter(|_| fill.is_none())
            .and_then(|element| doc.child(element, A, "gradFill"))
            .and_then(|gradient| LinearGradient::read(doc, gradient, &mut warnings));
        let pattern = colored_element
            .filter(|_| fill.is_none() && gradient.is_none())
            .and_then(|element| doc.child(element, A, "pattFill"))
            .and_then(|patt| PatternFill::read(doc, patt, &mut warnings));
        let index = read_value(reader, ser, "idx", point_number);
        let format = cache_format(doc, ser, values);
        let point_formats = cache_point_formats(doc, ser, values, &format);
        let labels = label_markup(
            reader,
            doc.child(ser, C, "dLbls").or(group_labels),
            &format,
            &point_formats,
        );
        let sppr = doc.child(ser, C, "spPr");
        let outline = sppr
            .filter(|&props| {
                doc.child(props, A, "ln")
                    .is_some_and(|ln| doc.child(ln, A, "noFill").is_none())
            })
            .map(|props| ShapeLook::read_line(doc, Some(props), &mut Warnings::new()));
        let shadow = sppr
            .filter(|&props| doc.child(props, A, "effectLst").is_some())
            .map_or(PointEffect::Theme, |props| {
                PointEffect::Own(f_office_drawingml::effect::effects(
                    doc,
                    props,
                    &mut Warnings::new(),
                ))
            });
        let bevel = sppr
            .filter(|&props| doc.child(props, A, "sp3d").is_some())
            .map_or(PointEffect::Theme, |props| {
                PointEffect::Own(ShapeBevel::read(doc, props, &mut Warnings::new()))
            });
        Self {
            index,
            fill: Warned::new(fill, warnings),
            gradient,
            pattern,
            fill_written,
            no_fill,
            point_fills: Vec::new(),
            sppr,
            outline,
            inversions: None,
            shadow,
            bevel,
            error_bars: error_bars::ErrorBarsMarkup::read_all(reader, ser),
            trendlines: trendlines::TrendlineMarkup::read_all(reader, ser),
            name: series_name(doc, ser),
            values: cached_values(reader, ser, values),
            format,
            point_formats,
            categories: category_texts(reader, ser),
            labels,
        }
    }
}

impl SeriesLine {
    /// Reads what the series `ser` of a line chart sets of its line and its points.
    fn read(reader: &mut PartReader, ser: NodeId) -> Self {
        let marker = SeriesMarker::read(reader, ser);
        let doc = reader.doc;
        let styled = doc.child(ser, C, "spPr").is_none();
        let ln = doc
            .child(ser, C, "spPr")
            .and_then(|props| doc.child(props, A, "ln"));
        let width = ln
            .and_then(|ln| doc.attribute(ln, None, "w"))
            .and_then(|w| w.parse::<i64>().ok())
            .and_then(Length::from_emus);
        let ends = ln.map_or(LineEnds::Unwritten, |ln| LineEnds::read(doc, ln));
        let dash = ln.map_or(SeriesDash::Solid, |ln| SeriesDash::read(doc, ln));
        let smooth = Flag::of(doc, ser, "smooth").reads_on(reader.missing_chart_flags(), false);
        Self {
            styled,
            width,
            ends,
            dash,
            hidden: ln.is_some_and(|ln| doc.child(ln, A, "noFill").is_some()),
            marker,
            smooth,
        }
    }
}

impl SeriesLine {
    /// The width and the dash with which the target draws this series' line under `rules`, or
    /// why it leaves the group out: under [`PlotRules::fills_line_strokes`], a width, a cap or a
    /// join that the line leaves out is the chart style's, and a preset dash is drawn; else the
    /// line needs its width, round caps, round joins and no dash.
    fn stroke(&self, rules: PlotRules) -> Result<(StyleWidth, Option<LineDash>), ChartReason> {
        let fills = rules.fills_line_strokes();
        let width = match (self.width, fills) {
            (Some(width), _) => StyleWidth::Set(width),
            (None, true) => StyleWidth::Automatic,
            (None, false) => return Err(ChartReason::LineLook),
        };
        let ends = match self.ends {
            LineEnds::Round => true,
            LineEnds::Unwritten => fills,
            LineEnds::Other => false,
        };
        let dash = match self.dash {
            SeriesDash::Solid => None,
            SeriesDash::Preset(dash) if fills => Some(dash),
            SeriesDash::Preset(_) | SeriesDash::Other => return Err(ChartReason::LineLook),
        };
        if ends {
            Ok((width, dash))
        } else {
            Err(ChartReason::LineLook)
        }
    }
}

impl LineEnds {
    /// Reads the cap and the join of the series line `ln`.
    fn read(doc: &Document, ln: NodeId) -> Self {
        let cap = doc.attribute(ln, None, "cap");
        let joins = ["round", "miter", "bevel"].map(|join| doc.child(ln, A, join).is_some());
        match (cap, joins) {
            (Some("rnd"), [true, false, false]) => Self::Round,
            (None | Some("rnd"), [_, false, false]) => Self::Unwritten,
            _ => Self::Other,
        }
    }
}

impl SeriesDash {
    /// Reads the dash of the series line `ln`.
    fn read(doc: &Document, ln: NodeId) -> Self {
        if doc.child(ln, A, "custDash").is_some() {
            return Self::Other;
        }
        doc.child(ln, A, "prstDash")
            .and_then(|dash| doc.attribute(dash, None, "val"))
            .map_or(Self::Solid, |val| {
                PRESET_DASHES
                    .find(val)
                    .map_or(Self::Other, |(dash, _, _)| *dash)
            })
    }
}

impl SeriesMarker {
    /// The marker that the series at `index` in its group draws, whose line is the chart
    /// style's and whose group shows markers as `(styled, shown)` say, with the chart style's
    /// parts for the parts that it leaves out when `fills` holds
    /// ([`PlotRules::fills_marker_looks`]), or why its group is left out: markers that F-Office
    /// does not draw, or the style's symbols of more series than [`AUTOMATIC_SYMBOLS`] holds.
    fn marker(
        &self,
        index: usize,
        (styled, shown): (bool, bool),
        fills: bool,
    ) -> Result<Option<Marker>, ChartReason> {
        let style_symbol = || {
            AUTOMATIC_SYMBOLS
                .get(index)
                .copied()
                .ok_or(ChartReason::StyleColors)
        };
        match self {
            Self::None => Ok(None),
            Self::Styled if (styled && shown) || fills => Ok(Some(Marker {
                symbol: style_symbol()?,
                size: None,
                fill: None,
                gradient: None,
                outline: Some(MarkerOutline::STYLE),
                style_color: None,
            })),
            Self::Drawn { symbol, size, look } => {
                let symbol = match symbol {
                    Some(symbol) => *symbol,
                    None if fills => style_symbol()?,
                    None => return Err(ChartReason::LineMarkers),
                };
                let (fill, gradient, outline) = match look {
                    Some(look) => look.parts(fills).ok_or(ChartReason::LineMarkers)?,
                    None if styled || fills => (None, None, Some(MarkerOutline::STYLE)),
                    None => return Err(ChartReason::LineMarkers),
                };
                Ok(Some(Marker {
                    symbol,
                    size: *size,
                    fill,
                    gradient,
                    outline,
                    style_color: None,
                }))
            }
            Self::Styled | Self::Other => Err(ChartReason::LineMarkers),
        }
    }

    /// Reads the `c:marker` of the series `ser`.
    fn read(reader: &mut PartReader, ser: NodeId) -> Self {
        let Some(marker) = reader.doc.child(ser, C, "marker") else {
            return Self::Styled;
        };
        let symbol = match val_case(reader, marker, "symbol", MARKER_SYMBOLS) {
            Some(SymbolCase::Drawn(symbol)) => Some(symbol),
            Some(SymbolCase::Hidden) => return Self::None,
            Some(SymbolCase::Other) => return Self::Other,
            None => None,
        };
        let size = read_value(reader, marker, "size", |v| v.parse::<i64>().ok())
            .and_then(Length::from_points);
        let doc = reader.doc;
        let Some(props) = doc.child(marker, C, "spPr") else {
            return Self::Drawn {
                symbol,
                size,
                look: None,
            };
        };
        let mut warnings = Warnings::new();
        let solid = |doc: &Document, node: NodeId, warnings: &mut Warnings<_>| {
            doc.child(node, A, "solidFill")
                .and_then(|solid| DrawColor::read(doc, solid, warnings))
        };
        let fill = solid(doc, props, &mut warnings);
        let grad_node = doc.child(props, A, "gradFill");
        let gradient = fill
            .is_none()
            .then(|| grad_node.and_then(|g| LinearGradient::read(doc, g, &mut warnings)))
            .flatten();
        if grad_node.is_some() && gradient.is_none() {
            return Self::Other;
        }
        let outline = match doc.child(props, A, "ln") {
            None => WrittenOutline::Unwritten,
            Some(ln) if doc.child(ln, A, "noFill").is_some() => WrittenOutline::Hidden,
            Some(ln) => {
                let has_fill = FILLS.iter().any(|name| doc.child(ln, A, name).is_some());
                let color = solid(doc, ln, &mut warnings);
                if has_fill && color.is_none() {
                    return Self::Other;
                }
                let width = doc
                    .attribute(ln, None, "w")
                    .and_then(|w| w.parse::<i64>().ok())
                    .and_then(Length::from_emus);
                WrittenOutline::Solid(color, width)
            }
        };
        let has_3d = doc
            .child_elements(props)
            .any(|child| doc.is(child, A, "scene3d") || doc.is(child, A, "sp3d"));
        // Only a solid or linear gradient fill, an outline, an empty effectLst, or 3-D tags.
        let plain = doc.child_elements(props).all(|child| {
            doc.is(child, A, "solidFill")
                || (doc.is(child, A, "gradFill") && gradient.is_some())
                || doc.is(child, A, "ln")
                || doc.is(child, A, "scene3d")
                || doc.is(child, A, "sp3d")
                || doc.is(child, A, "effectLst") && doc.child_elements(child).next().is_none()
        });
        if !plain || !warnings.is_empty() {
            return Self::Other;
        }
        Self::Drawn {
            symbol,
            size,
            look: Some(MarkerLook {
                fill,
                gradient,
                outline,
                has_3d,
            }),
        }
    }
}

/// Resolved line group output returned by [`Lines::drawn`] and [`Lines::drawn_with`].
struct ResolvedLines {
    looks: Vec<LineLook>,
    stacking: BarStacking,
    extras: Option<Box<LineExtras>>,
    series: Vec<ChartSeries>,
    vary_by_category: bool,
    vary_line: bool,
}

impl Lines {
    /// The look of each series of a drawn case, with the chart style's colors given to the
    /// series that set none, or why the group is not a drawn case's: no series, stacked lines,
    /// up-down bars (or drop / high-low lines on a target without style look or with unsupported
    /// stroke features), a smoothed line on a target that does not draw smooth lines (`rules`,
    /// [`PlotRules::draws_smooth_lines`]), a line whose stroke the target does not draw
    /// ([`SeriesLine::stroke`]), markers that F-Office does not draw or that leave out a part
    /// that the target does not fill ([`PlotRules::fills_marker_looks`]), the style's colors in a
    /// group of more than the six [`ACCENTS`], or a series without properties in a chart that
    /// names a chart style other than style 2 (`default_style` false). A series whose line has
    /// no fill draws what `hidden` says; drawing its markers alone, it takes their fill as its
    /// color.
    fn drawn(
        self,
        doc: &Document,
        palette: Option<StylePalette>,
        hidden: HiddenLine,
        rules: PlotRules,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Result<ResolvedLines, ChartReason> {
        self.drawn_with(doc, palette, hidden, rules, None, warnings)
    }

    /// Resolves a line group, optionally using `(offset, total)` from a combination chart so
    /// bare styled series index into `style_color_for` by `c:idx` across the combined series
    /// count.
    fn drawn_with(
        mut self,
        doc: &Document,
        palette: Option<StylePalette>,
        hidden: HiddenLine,
        rules: PlotRules,
        combo_colors: Option<(usize, usize)>,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Result<ResolvedLines, ChartReason> {
        if self.series.is_empty() {
            return Err(ChartReason::NoSeries);
        }
        let stacking = rules
            .bar_stacking(self.grouping)
            .map_err(|_| ChartReason::StackedLines)?;
        let extras = self
            .extras
            .resolve(doc, rules.draws_style_look(), warnings)?;
        if !rules.draws_smooth_lines() && self.settings.iter().any(|line| line.smooth) {
            return Err(ChartReason::SmoothLines);
        }
        let count = self.series.len();
        let vary_by_category = combo_colors.is_none()
            && palette.is_some()
            && rules.bar_color_mode(self.uniform_colors, count) == BarColorMode::ByCategory;
        let mut vary_line = false;
        let (offset, style_count) = match combo_colors {
            Some((offset, total)) => (offset, total),
            None => (0, style_slot_count(&self.series, 0)),
        };
        let mut looks = Vec::with_capacity(count);
        for (index, (line, series)) in self.settings.iter().zip(&mut self.series).enumerate() {
            let style_index = series.index.unwrap_or(offset + index);
            let (width, dash) = resolve_line_stroke(
                line,
                series,
                (palette, style_index, style_count),
                (hidden, rules),
            )?;
            if vary_by_category && index == 0 {
                vary_line =
                    line.styled || (!series.fill_written && !series.no_fill && width.is_some());
            }
            let bare_hidden = line.hidden && hidden == HiddenLine::MarkersAlone;
            let mut marker = line.marker.marker(
                style_index,
                (
                    line.styled || (bare_hidden && rules.fills_marker_looks()),
                    self.shows_markers,
                ),
                rules.fills_marker_looks(),
            )?;
            assign_marker_style_color(&mut marker, palette, (style_index, style_count), rules);
            if width.is_none() {
                let mut fill = marker.as_ref().and_then(|marker| {
                    marker
                        .fill
                        .clone()
                        .or_else(|| marker.outline.as_ref().and_then(|o| o.color.clone()))
                });
                if fill.is_none() && marker.is_some() && rules.fills_marker_looks() {
                    let palette = palette.ok_or(ChartReason::ChartStyle)?;
                    fill = Some(
                        style_color_for(palette, style_index, style_count)
                            .ok_or(ChartReason::StyleColors)?,
                    );
                }
                series.fill = Warned::new(fill, Warnings::new());
                series.no_fill = series.fill.value.is_none() && marker.is_none();
            }
            let form = if line.smooth {
                LineForm::Smooth
            } else {
                LineForm::Straight
            };
            let compound = rules.compound_line(
                series
                    .outline
                    .as_ref()
                    .map_or(CompoundLine::Single, |outline| outline.compound),
            );
            looks.push(LineLook {
                width,
                marker,
                form,
                dash,
                compound,
            });
        }
        Ok(ResolvedLines {
            looks,
            stacking,
            extras,
            series: self.series,
            vary_by_category,
            vary_line,
        })
    }
}

/// Resolves one line/scatter series' stroke width, dash, and automatic style color when bare or
/// writing partial `<c:spPr><a:ln>` overrides without a fill child.
fn resolve_line_stroke(
    line: &SeriesLine,
    series: &mut ChartSeries,
    (palette, style_index, style_count): (Option<StylePalette>, usize, usize),
    (hidden, rules): (HiddenLine, PlotRules),
) -> Result<(Option<StyleWidth>, Option<LineDash>), ChartReason> {
    if line.styled {
        let palette = palette.ok_or(ChartReason::ChartStyle)?;
        let color =
            style_color_for(palette, style_index, style_count).ok_or(ChartReason::StyleColors)?;
        series.fill = Warned::new(Some(color), Warnings::new());
        return Ok((Some(StyleWidth::Automatic), None));
    }
    if line.hidden && hidden == HiddenLine::MarkersAlone {
        return Ok((None, None));
    }
    let (width, dash) = line.stroke(rules)?;
    if !series.fill_written && rules.fills_line_strokes() {
        let palette = palette.ok_or(ChartReason::ChartStyle)?;
        let color =
            style_color_for(palette, style_index, style_count).ok_or(ChartReason::StyleColors)?;
        series.fill = Warned::new(Some(color), Warnings::new());
    }
    Ok((Some(width), dash))
}

/// Records the chart style's automatic color on `marker` when it leaves its fill or outline color
/// unwritten under `StyleParts`.
fn assign_marker_style_color(
    marker: &mut Option<Marker>,
    palette: Option<StylePalette>,
    (style_index, style_count): (usize, usize),
    rules: PlotRules,
) {
    let Some(m) = marker.as_mut().filter(|_| rules.fills_marker_looks()) else {
        return;
    };
    let needs_auto = (m.fill.is_none() && m.gradient.is_none())
        || m.outline.as_ref().is_some_and(|o| o.color.is_none());
    if needs_auto {
        m.style_color = palette.and_then(|p| style_color_for(p, style_index, style_count));
    }
}

/// The series/slice color palette of a supported Office chart style (`1..=48` and their Office
/// 2010 `c14:style` counterparts `101..=148`, plus omitted style = style 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StylePalette {
    /// Column 0 of light-background rows (`1, 9, 17, 25, 33`): monochrome `dk1` cycling
    /// [`CHART_STYLE_DARK_TINTS`] across cycles of six with the lightness ramp.
    DarkMono,
    /// Column 0 of dark-background row 5 (`41`): monochrome `dk1` cycling
    /// [`CHART_STYLE_ROW5_DARK_TINTS`] across cycles of six with the lightness ramp.
    DarkMonoLight,
    /// Column 1 (`2, 10, 18, 26, 34, 42`, or omitted): colorful six-accent cycle (`ACCENTS`)
    /// across cycles of six with the lightness ramp.
    Colorful,
    /// Columns 2–7 (`3..=8, 11..=16, 19..=24, 27..=32, 35..=40, 43..=48`): single theme accent
    /// stepped linearly across all items with the lightness ramp.
    AccentMono(SchemeSlot),
}

impl StylePalette {
    /// Resolves a normalized Office chart style number (`1..=48`) into its color palette when the
    /// target supports that style. Without `draws_style_look`, only style 2 resolves (`Colorful`).
    /// Under `draws_style_look`, all six style rows (`1..=48`) resolve by column `(n - 1) % 8`,
    /// with dark-background row 5 column 0 (`41`) taking [`Self::DarkMonoLight`].
    pub(super) fn of(style_number: Option<u32>, draws_style_look: bool) -> Option<Self> {
        let number = style_number?;
        if !draws_style_look {
            return (number == 2).then_some(Self::Colorful);
        }
        let zero_based = number.checked_sub(1)?;
        if number > CHART_STYLE_MAX {
            return None;
        }
        let rows = CHART_STYLE_MAX / CHART_STYLE_COLUMNS;
        let row = zero_based / CHART_STYLE_COLUMNS;
        match zero_based % CHART_STYLE_COLUMNS {
            0 if row + 1 == rows => Some(Self::DarkMonoLight),
            0 => Some(Self::DarkMono),
            1 => Some(Self::Colorful),
            col => ACCENTS
                .get(usize::try_from(col - 2).ok()?)
                .copied()
                .map(Self::AccentMono),
        }
    }
}

/// Applies the linear-light shade/tint step `step` (whole percent around 100%) to `color`.
fn apply_style_step(color: DrawColor, step: i64) -> DrawColor {
    match step.cmp(&PERCENT) {
        std::cmp::Ordering::Less => color.shaded(step * THOUSANDTHS),
        std::cmp::Ordering::Equal => color,
        std::cmp::Ordering::Greater => color.tinted((2 * PERCENT - step) * THOUSANDTHS),
    }
}

/// Whole-percent step `floor + 2 * (100 - floor) * (index + 1) / (count + 1)` across `count`
/// ramp slots (`floor = CHART_STYLE_SHADE_FLOOR = 30`).
fn style_ramp_step(index: usize, count: usize) -> Option<i64> {
    let idx = i64::try_from(index).ok()?;
    let total = i64::try_from(count).ok()?;
    let span = 2 * (PERCENT - CHART_STYLE_SHADE_FLOOR);
    Some(CHART_STYLE_SHADE_FLOOR + span.checked_mul(idx + 1)? / (total + 1))
}

/// Effective series color/marker slot count for `series`: the maximum `slot + 1` across all
/// series (using XML position + `offset` when `<c:idx>` is omitted). Word uses this slot ceiling
/// to determine the lightness cycle count of automatic style colors.
fn style_slot_count(series: &[ChartSeries], offset: usize) -> usize {
    series
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.index.unwrap_or(offset + i).checked_add(1))
        .max()
        .unwrap_or(offset + series.len())
}

/// The color that `palette` gives item `index` of a group of `count` items (series or slices).
pub(crate) fn style_color_for(
    palette: StylePalette,
    index: usize,
    count: usize,
) -> Option<DrawColor> {
    if count == 0 {
        return None;
    }
    let accents = ACCENTS.len();
    match palette {
        StylePalette::Colorful => {
            let slot = *ACCENTS.get(index % accents)?;
            let step = style_ramp_step(index / accents, count / accents + 1)?;
            Some(apply_style_step(DrawColor::scheme(slot), step))
        }
        StylePalette::DarkMono => {
            let tint = *CHART_STYLE_DARK_TINTS.get(index % accents)?;
            let base = DrawColor::scheme(SchemeSlot::Dark1).tinted(tint * THOUSANDTHS);
            let step = style_ramp_step(index / accents, count / accents + 1)?;
            Some(apply_style_step(base, step))
        }
        StylePalette::DarkMonoLight => {
            let tint = *CHART_STYLE_ROW5_DARK_TINTS.get(index % accents)?;
            let base = DrawColor::scheme(SchemeSlot::Dark1).tinted(tint * THOUSANDTHS);
            let step = style_ramp_step(index / accents, count / accents + 1)?;
            Some(apply_style_step(base, step))
        }
        StylePalette::AccentMono(slot) => {
            let step = style_ramp_step(index, count)?;
            Some(apply_style_step(DrawColor::scheme(slot), step))
        }
    }
}

/// The chart style's automatic outline color (drawn via theme `lnStyleLst[0]`) for filled chart
/// geometry (bars, areas, pie/doughnut slices, and their legend swatches) at item `index` of
/// `count` under `row` and `palette`, or `None` for flat rows without series outlines.
pub(super) fn style_outline_color(
    row: StyleRow,
    palette: StylePalette,
    index: usize,
    count: usize,
) -> Option<DrawColor> {
    match row {
        StyleRow::LightOutline => Some(DrawColor::scheme(SchemeSlot::Light1)),
        StyleRow::DarkOutline => match palette {
            StylePalette::DarkMono | StylePalette::DarkMonoLight => Some(
                DrawColor::scheme(SchemeSlot::Dark1)
                    .tinted(CHART_STYLE_DARK_TINTS[3] * THOUSANDTHS),
            ),
            StylePalette::Colorful => style_color_for(palette, index, count)
                .map(|color| color.shaded(CHART_STYLE_ROW4_OUTLINE_SHADE)),
            StylePalette::AccentMono(slot) => {
                Some(DrawColor::scheme(slot).shaded(CHART_STYLE_ROW4_OUTLINE_SHADE))
            }
        },
        StyleRow::Flat | StyleRow::GradientShadow | StyleRow::Bevel | StyleRow::DarkBackground => {
            None
        }
    }
}

/// The chart style's automatic Cartesian plot-area fill color under `row` and `palette`, or `None`
/// for rows whose bare plot area is transparent.
fn style_plot_fill(row: StyleRow, palette: Option<StylePalette>) -> Option<DrawColor> {
    match row {
        StyleRow::DarkOutline => match palette? {
            StylePalette::DarkMono | StylePalette::DarkMonoLight | StylePalette::Colorful => {
                Some(DrawColor::scheme(SchemeSlot::Dark1).tinted(CHART_STYLE_ROW4_PLOT_TINT))
            }
            StylePalette::AccentMono(slot) => {
                Some(DrawColor::scheme(slot).tinted(CHART_STYLE_ROW4_PLOT_TINT))
            }
        },
        StyleRow::DarkBackground => {
            Some(DrawColor::scheme(SchemeSlot::Dark1).tinted(CHART_STYLE_ROW5_PLOT_TINT))
        }
        StyleRow::Flat | StyleRow::LightOutline | StyleRow::GradientShadow | StyleRow::Bevel => {
            None
        }
    }
}

/// The color that chart style 2 gives item `index` of a group of `count` items.
#[cfg(test)]
fn style_color(index: usize, count: usize) -> Option<DrawColor> {
    style_color_for(StylePalette::Colorful, index, count)
}

/// Reads the normalized Office chart style (`1..=48`) and legacy-line flag from `space`:
/// `c:style` takes `1..=48`, Office 2010 `c14:style` takes `101..=148` (mapped to `1..=48`), and
/// an omitted style defaults to `2`. Returns `None` if any style node is out of range or two
/// nodes disagree.
fn read_style_info(doc: &Document, space: NodeId) -> Option<ChartStyleInfo> {
    let mut found: Option<u32> = None;
    let mut has_c14 = false;
    let mut has_plain = false;
    for node in style_nodes(doc, space) {
        let raw = doc.attribute(node, None, "val")?.parse::<u32>().ok()?;
        let normalized = if doc.is(node, C, "style") {
            has_plain = true;
            (1..=CHART_STYLE_MAX).contains(&raw).then_some(raw)?
        } else {
            has_c14 = true;
            raw.checked_sub(CHART_STYLE_C14_OFFSET)
                .filter(|n| (1..=CHART_STYLE_MAX).contains(n))?
        };
        if let Some(prev) = found
            && prev != normalized
        {
            return None;
        }
        found = Some(normalized);
    }
    let number = found.unwrap_or(2);
    Some(ChartStyleInfo {
        number,
        legacy_lines: has_plain && !has_c14 && number != 2,
    })
}

/// The elements that name the chart style of the chart space `space`: its `style` children and
/// those of the branches of its `mc:AlternateContent`, in any namespace.
fn style_nodes(doc: &Document, space: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    let alternates = doc
        .child_elements(space)
        .filter(|&node| {
            doc.element(node)
                .is_some_and(|e| e.name.local == "AlternateContent")
        })
        .flat_map(|alternate| doc.child_elements(alternate))
        .flat_map(|branch| doc.child_elements(branch));
    doc.child_elements(space)
        .chain(alternates)
        .filter(|&node| doc.element(node).is_some_and(|e| e.name.local == "style"))
}

/// The theme's accents, which the chart's style gives its series in turn.
const ACCENTS: [SchemeSlot; 6] = [
    SchemeSlot::Accent1,
    SchemeSlot::Accent2,
    SchemeSlot::Accent3,
    SchemeSlot::Accent4,
    SchemeSlot::Accent5,
    SchemeSlot::Accent6,
];

impl Axis {
    /// Reads an axis of the kind `kind`.
    fn read(reader: &mut PartReader, node: NodeId, kind: AxisKind) -> Self {
        let doc = reader.doc;
        let scaling = doc.child(node, C, "scaling");
        let mut bound =
            |name: &str| scaling.and_then(|s| read_value(reader, s, name, Decimal::parse));
        let (min, max, log_base) = (bound("min"), bound("max"), bound("logBase"));
        let orientation = scaling
            .and_then(|s| val_case(reader, s, "orientation", ORIENTATION))
            .unwrap_or(Orientation::MinMax);
        let (default_major, default_minor) = match reader.missing_chart_flags() {
            MissingFlags::Off => (TickMark::Outside, TickMark::None),
            MissingFlags::On => (TickMark::Cross, TickMark::Cross),
            MissingFlags::Unknown => (TickMark::None, TickMark::None),
        };
        let (display_units, unit_label) = DisplayUnits::read(reader, node).unzip();
        Self {
            kind,
            id: value(doc, node, "axId").map(str::to_owned),
            place: val_case(reader, node, "axPos", AXIS_PLACE),
            minor_gridlines: doc
                .child(node, C, "minorGridlines")
                .map(|lines| line_look(doc, lines)),
            deleted: Flag::of(doc, node, "delete").reads_on(reader.missing_chart_flags(), false),
            scaling: Scaling {
                min,
                max,
                log_base,
                orientation,
            },
            major_unit: read_value(reader, node, "majorUnit", Decimal::parse),
            minor_unit: read_value(reader, node, "minorUnit", Decimal::parse),
            labels: val_case(reader, node, "tickLblPos", LABEL_POSITION)
                .unwrap_or(LabelPosition::NextTo),
            label_skip: read_value(reader, node, "tickLblSkip", f_office_drawingml::integer)
                .and_then(|v| u32::try_from(v).ok())
                .filter(|&n| n >= 1),
            label_turn: text_rotation(doc, node),
            label_offset: read_value(reader, node, "lblOffset", f_office_drawingml::integer)
                .filter(|offset| (0..=CHART_LABEL_OFFSET_MOST).contains(offset)),
            label_size: text_size(reader, node),
            label_font: text_font(doc, node),
            label_complex_font: text_complex_font(doc, node),
            label_emphasis: Emphasis::read(doc, node),
            label_fill: text_fill(doc, node),
            gridlines: doc
                .child(node, C, "majorGridlines")
                .map(|lines| line_look(doc, lines)),
            line: line_look(doc, node),
            tick_marks: AxisTicks {
                major: val_case(reader, node, "majorTickMark", TICK_MARK).unwrap_or(default_major),
                minor: val_case(reader, node, "minorTickMark", TICK_MARK).unwrap_or(default_minor),
            },
            crosses: if doc.child(node, C, "crossesAt").is_some() {
                Crossing::At(read_value(reader, node, "crossesAt", Decimal::parse))
            } else {
                val_case(reader, node, "crosses", CROSSES).unwrap_or(Crossing::AutoZero)
            },
            title: doc
                .child(node, C, "title")
                .map(|title| shown_title(reader, title, OwnText::Undrawn)),
            own_format: own_format(doc, node),
            raw_format: date_axis::axis_num_fmt(doc, node),
            base_time_unit: date_axis::read_time_unit(reader, node, "baseTimeUnit"),
            major_time_unit: date_axis::read_time_unit(reader, node, "majorTimeUnit"),
            display_units,
            unit_label: unit_label.flatten(),
            no_multi_lvl_lbl: Flag::of(doc, node, "noMultiLvlLbl")
                .reads_on(reader.missing_chart_flags(), false),
            cross_between: doc
                .child(node, C, "crossBetween")
                .and_then(|child| doc.attribute(child, None, "val"))
                .and_then(|v| match v {
                    "midCat" => Some(true),
                    "between" => Some(false),
                    _ => None,
                }),
        }
    }
}

impl ManualLayout {
    /// Reads a manual layout.
    fn read(reader: &mut PartReader, node: NodeId) -> Self {
        let target = val_case(reader, node, "layoutTarget", LAYOUT_TARGET);
        let mut mode =
            |name: &str| val_case(reader, node, name, LAYOUT_MODE).unwrap_or(LayoutMode::Factor);
        let (modes, size_modes) = (
            [mode("xMode"), mode("yMode")],
            [mode("wMode"), mode("hMode")],
        );
        let edges = ["x", "y", "w", "h"].map(|name| read_value(reader, node, name, Decimal::parse));
        Self {
            target,
            modes,
            size_modes,
            edges,
        }
    }

    /// The box `x`, `y`, `w` and `h` under any combination of `edge` and `factor` modes whose
    /// `w` and `h` are above zero, or `None` when any coordinate is missing or non-positive.
    fn layout_box(&self) -> Option<LayoutBox> {
        let [x, y, w, h] = self.edges;
        Some(LayoutBox {
            x: x?,
            y: y?,
            w: w.filter(|w| w.is_positive())?,
            h: h.filter(|h| h.is_positive())?,
            modes: self.modes,
            size_modes: self.size_modes,
        })
    }

    /// The box of a plot area ([`Self::layout_box`]), or `None` when coordinates are incomplete.
    fn plot_layout(&self) -> Option<PlotLayout> {
        Some(PlotLayout {
            inner: self.target == Some(LayoutTarget::Inner),
            edges: self.layout_box()?,
        })
    }

    /// The corner or offset of a chart title (`c:chart/c:title`). Word refuses an explicit
    /// `c:layoutTarget` on a title, ignores `c:w`/`c:h`, and places the title by `x`/`y` in
    /// either `edge` or `factor` mode.
    fn title_corner(&self) -> Option<LayoutCorner> {
        if self.target.is_some() {
            return None;
        }
        let [x, y, _, h] = self.edges;
        Some(LayoutCorner {
            x: x?,
            y: y?,
            h: (self.modes[1] == LayoutMode::Factor)
                .then_some(h.filter(|v| v.is_positive()))
                .flatten(),
            modes: self.modes,
        })
    }

    /// The top left corner `x` and `y` in the edge mode of an axis title or display unit label
    /// that sets no target, width, or height, or `None` for any other layout.
    fn corner(&self) -> Option<LayoutCorner> {
        let [x, y, w, h] = self.edges;
        if self.target.is_some()
            || self.modes != [LayoutMode::Edge; 2]
            || w.is_some()
            || h.is_some()
        {
            return None;
        }
        Some(LayoutCorner {
            x: x?,
            y: y?,
            h: None,
            modes: self.modes,
        })
    }

    /// The box of a legend: [`LegendBox::Manual`] with its explicit-target flag when all four
    /// coordinates are valid ([`Self::layout_box`]), else [`LegendBox::Other`].
    fn legend_box(&self) -> LegendBox {
        self.layout_box().map_or(LegendBox::Other, |edges| {
            LegendBox::Manual(LegendLayout {
                edges,
                has_target: self.target.is_some(),
            })
        })
    }
}

/// Where a plot area of the manual layout `layout` stands: automatic without one, the layout's
/// box in the edge mode ([`ManualLayout::plot_layout`]), and another place for any other layout.
fn plot_place(layout: Option<&ManualLayout>) -> PlotPlace {
    layout.map_or(PlotPlace::Automatic, |manual| {
        manual
            .plot_layout()
            .map_or(PlotPlace::Other, PlotPlace::Manual)
    })
}

impl Part {
    /// The part that F-Office can draw of a chart, with the warnings of its looks: one
    /// clustered column chart (a bar group with `c:barDir val="col"` and `c:grouping
    /// val="clustered"`) with one category axis and one value axis that are both shown with
    /// their labels next to them, the value axis running from its lowest value without a
    /// logarithm, with a major unit above zero and a set minimum below a set maximum, series
    /// with a solid fill and cached values for every category, not all zero, and labels of one
    /// size on both axes and in the legend. The legend stands at the bottom, the top, the left
    /// or the right, or the chart has none; and the chart's own title is shown, or the
    /// automatic one is deleted. Any other chart gives the reason of the first of these
    /// conditions that it does not meet. Which of these charts a target draws, and which rule
    /// places its plot area, its quirk `ChartPlotArea` says ([`PlotRules::rule`]). On a target
    /// that draws the style look (`rules`, [`PlotRules::draws_style_look`]), a chart that names
    /// no chart style or style 2 draws its elements without properties in that look, and
    /// every chart draws its value axis' line and its tick marks outside the axes. A chart that
    /// shows a data table, which F-Office does not draw, gives [`ChartReason::DataTable`] when
    /// it meets every other condition.
    fn of(doc: &Document, chart: ChartModel, rules: PlotRules) -> Result<Look<Self>, ChartReason> {
        let (axis_lines, line_palette, style_palette, style_row, style) =
            chart_style_modes(chart.style, rules);
        let mut warnings = Warnings::new();
        let mut resolved = drawn_group(
            doc,
            chart.groups,
            &chart.axes,
            (line_palette, style_palette, style_row),
            rules,
            &mut warnings,
        )?;
        settle_blank_series(&mut resolved, chart.blanks, rules)?;
        let (category_axis, value_axis, sec_pair, axis_text) = drawn_axes(
            doc,
            chart.axes,
            (&mut resolved.group, &resolved.line_ax_ids, &resolved.series),
            (&chart.text, rules, axis_lines, style),
            &mut warnings,
        )?;
        let legend = drawn_legend(chart.legend, &chart.text);
        let x_format = scatter_x_format(resolved.x_format.as_ref(), &category_axis, rules)?;
        let secondary_axis = build_secondary_axis(
            doc,
            sec_pair,
            (&resolved.group, &resolved.series),
            (&chart.text, rules, axis_lines, style),
            &mut warnings,
        )?;
        let title = drawn_title(chart.title, rules, &chart.text, &mut warnings)?;
        let plot_place = plot_place(chart.plot_layout.as_ref());
        let (category_crossing, value_crossing) = axis_crossings(
            &resolved.group,
            (category_axis.crosses, value_axis.crosses),
            rules,
        )
        .map_or((None, ValueCrossing::Start), |(cat, val)| (Some(cat), val));
        let value_format = primary_format(&resolved, &value_axis, secondary_axis.is_some(), rules);
        let group = resolved.group;
        let date_ctx = (
            &group,
            &category_axis,
            chart.blanks,
            chart.data_table,
            chart.date_1904,
        );
        let resolved = resolve_series_table(
            doc,
            (
                resolved.series,
                resolved.vary_by_category,
                resolved.vary_line,
            ),
            date_ctx,
            (
                rules,
                plot_place,
                &chart.text,
                style_palette,
                style_row,
                style,
            ),
            &mut warnings,
        )?;
        let (scale, display_units) = (value_axis.set_scale(), value_axis.display_units);
        let scatter_cross_between = xy_cross_between(&group, &category_axis, &value_axis, rules);
        let span_blanks = BlankSpan::from_blanks(chart.blanks);
        let lines = drawn_lines(
            doc,
            chart.area,
            (category_axis, value_axis),
            (axis_lines, style, &group),
            &mut warnings,
        );
        let plot_area_look = resolve_plot_area_look(
            doc,
            chart.plot_area_props,
            (axis_lines, style_row, style_palette),
        );
        let extras = (
            secondary_axis,
            display_units,
            plot_area_look,
            axis_lines,
            style.is_dark(),
            span_blanks,
            scatter_cross_between,
        );
        Ok(Self::assemble(
            lines,
            (group, resolved, legend, axis_text),
            (
                title,
                plot_place,
                scale,
                (category_crossing, value_crossing),
                (value_format, x_format),
            ),
            extras,
            warnings,
        ))
    }

    #[allow(clippy::type_complexity)]
    fn assemble(
        (lines, category_label_fill, value_label_fill): (
            DrawnLines,
            Option<DrawColor>,
            Option<DrawColor>,
        ),
        (group, resolved, legend, axis_text): (ChartGroup, ResolvedSeries, DrawnLegend, AxisText),
        (title, plot_place, scale, (category_crossing, value_crossing), (value_format, x_format)): (
            Option<Title>,
            PlotPlace,
            SetScale,
            (Option<CategoryCrossing>, ValueCrossing),
            (Option<LabelFormat>, Option<LabelFormat>),
        ),
        (
            secondary_axis,
            display_units,
            plot_area_look,
            axis_lines,
            dark_style,
            span_blanks,
            scatter_cross_between,
        ): (
            Option<Box<SecondaryValueAxis>>,
            Option<DisplayUnits>,
            Option<ShapeLook>,
            bool,
            bool,
            BlankSpan,
            ScatterCrossBetween,
        ),
        mut warnings: Warnings<DrawingMlWarning>,
    ) -> Look<Self> {
        let mut axis_forms = axis_text.forms;
        if let Some(skip) = resolved.date_label_skip {
            axis_forms.category_label_skip = Some(skip);
        }
        extend_warnings(
            &mut warnings,
            [legend.fill.warnings, axis_text.titles.warnings],
        );
        let mut part = Self {
            area: lines.area,
            corners: Corners::Square,
            columns: Columns {
                other_labels: resolved.other_labels,
                series: resolved.series,
                categories: resolved.categories,
                group,
                title,
                legend: legend.place,
                legend_box: legend.layout,
                legend_overlay: legend.overlay,
                label_size: axis_text.size,
                legend_size: legend.size,
                value_label_size: axis_text.value_size,
                text_size: axis_text.text_size,
                text_font: axis_text.text_font,
                font: axis_text.font,
                category_font: axis_text.category_font,
                category_complex_font: axis_text.category_complex_font,
                axis_styles: axis_text.styles,
                gridlines: lines.gridlines,
                minor_gridlines: lines.minor_gridlines,
                x_gridlines: lines.x_gridlines,
                x_minor_gridlines: lines.x_minor_gridlines,
                axis: lines.axis,
                value_axis: lines.value_axis,
                ticks: lines.ticks,
                plot_place,
                scale,
                category_crossing,
                value_crossing,
                axis_titles: axis_text.titles.value,
                value_format,
                x_format,
                category_names: resolved.category_names,
                category_levels: resolved.category_levels,
                value_label_fill,
                category_label_fill,
                legend_font: legend.font,
                legend_complex_font: legend.complex_font,
                legend_fill: legend.fill.value,
                legend_text: legend.text,
                axis_forms,
                secondary_axis,
                data_table: resolved.data_table,
                display_units,
                unit_label: axis_text.unit_label,
                draw_unit_labels: false,
                plot_area_look: box_look_when(axis_lines, plot_area_look),
                plot_area_picture: None,
                area_picture: None,
                legend_box_look: box_look_when(axis_lines, legend.box_look),
                series_outlines: resolved.series_outlines,
                series_inversions: resolved.series_inversions,
                series_shadows: resolved.series_shadows,
                series_bevels: resolved.series_bevels,
                series_auto_fills: resolved.series_auto_fills,
                style_fill_index: resolved.style_fill_index,
                style_effect_index: resolved.style_effect_index,
                series_error_bars: resolved.series_error_bars,
                series_trendlines: resolved.series_trendlines,
                backward_categories: resolved.backward_categories,
                empty_date_slots: resolved.empty_date_slots,
                date_major_ticks: resolved.date_major_ticks,
                vary_points: resolved.vary_points,
                span_blanks,
                scatter_cross_between,
                series_axis: axis_text.series_axis,
            },
        };
        if dark_style {
            apply_dark_text_defaults(&mut part.columns);
        }
        Warned::new(part, warnings)
    }
}

fn xy_cross_between(
    group: &ChartGroup,
    category_axis: &Axis,
    value_axis: &Axis,
    rules: PlotRules,
) -> ScatterCrossBetween {
    if !group.is_xy_values() {
        return ScatterCrossBetween::default();
    }
    ScatterCrossBetween {
        x_between: category_axis.cross_between == Some(false),
        y_between: value_axis.cross_between == Some(false),
        y_crossing: xy_crossing(value_axis.crosses, rules).unwrap_or_default(),
    }
}

fn drawn_scatter_group(
    doc: &Document,
    scatter: Scatter,
    line_palette: Option<StylePalette>,
    rules: PlotRules,
) -> Result<DrawnGroup, ChartReason> {
    if !rules.draws_scatter() {
        return Err(ChartReason::Scatter);
    }
    let (group, series, x_format, vary_by_category, vary_line) =
        scatter.drawn(doc, line_palette, rules)?;
    Ok(DrawnGroup {
        group,
        series,
        vary_by_category,
        vary_line,
        x_format: Some(x_format),
        line_ax_ids: Vec::new(),
    })
}

fn drawn_bubble_group(
    doc: &Document,
    bubble: bubble::Bubble,
    style_palette: Option<StylePalette>,
    rules: PlotRules,
) -> Result<DrawnGroup, ChartReason> {
    if !rules.draws_scatter() {
        return Err(ChartReason::OtherGroup);
    }
    let (group, series, x_format, vary_by_category) = bubble.drawn(doc, style_palette, rules)?;
    Ok(DrawnGroup {
        group,
        series,
        vary_by_category,
        vary_line: false,
        x_format: Some(x_format),
        line_ax_ids: Vec::new(),
    })
}

/// Drawn series, outlines, category names/levels, and optional data table for [`Part::of`].
struct ResolvedSeries {
    series: Vec<Series>,
    other_labels: bool,
    series_outlines: Vec<Option<ShapeLook>>,
    series_inversions: Vec<Option<Inversions>>,
    series_shadows: Vec<SeriesShadows>,
    series_bevels: Vec<SeriesBevels>,
    series_auto_fills: Vec<SeriesAutoFills>,
    style_fill_index: Option<usize>,
    style_effect_index: Option<usize>,
    series_error_bars: Vec<Option<ErrorBars>>,
    series_trendlines: Vec<Vec<Trendline>>,
    backward_categories: usize,
    categories: usize,
    data_table: Option<Box<DataTable>>,
    category_names: Option<Vec<String>>,
    category_levels: Option<CategoryLevels>,
    date_label_skip: Option<u32>,
    empty_date_slots: Vec<Vec<bool>>,
    date_major_ticks: Vec<usize>,
    vary_points: Option<VaryPoints>,
}

/// Extracts per-series shadow, bevel, and automatic style-fill metadata from `drawn_series`.
fn series_effects_of(
    drawn_series: &[ChartSeries],
) -> (Vec<SeriesShadows>, Vec<SeriesBevels>, Vec<SeriesAutoFills>) {
    let shadows = series_effects(
        drawn_series
            .iter()
            .map(|s| {
                SeriesEffects::from_points(
                    s.shadow.clone(),
                    &s.point_fills,
                    |p| p.index,
                    |p| &p.shadow,
                )
            })
            .collect(),
    );
    let bevels = series_effects(
        drawn_series
            .iter()
            .map(|s| {
                SeriesEffects::from_points(
                    s.bevel.clone(),
                    &s.point_fills,
                    |p| p.index,
                    |p| &p.bevel,
                )
            })
            .collect(),
    );
    let auto_fills = drawn_series
        .iter()
        .map(|s| SeriesAutoFills::of(s.fill_written, s.no_fill, &s.point_fills))
        .collect();
    (shadows, bevels, auto_fills)
}

/// Resolves drawn series, bar outlines, category labels, and optional data table for a chart part.
fn resolve_series_table(
    doc: &Document,
    (mut drawn_series, vary_by_category, vary_line): (Vec<ChartSeries>, bool, bool),
    (group, category_axis, blanks, data_table_markup, date_1904): (
        &ChartGroup,
        &Axis,
        BlankPoints,
        Option<DataTableMarkup>,
        bool,
    ),
    (rules, plot_place, text, style_palette, style_row, style): (
        PlotRules,
        PlotPlace,
        &ChartText,
        Option<StylePalette>,
        StyleRow,
        StyleLineMode,
    ),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<ResolvedSeries, ChartReason> {
    let numeric_date = date_axis::is_numeric_date_axis(
        category_axis,
        date_axis::has_numeric_categories(&drawn_series),
        rules,
    );
    let raw_categories: Vec<CategoryCache> = if numeric_date {
        drawn_series.iter().map(|s| s.categories.clone()).collect()
    } else {
        Vec::new()
    };
    let first_categories = first_categories(group, &drawn_series);
    let series_outlines = bar_series_outlines(
        doc,
        group,
        &mut drawn_series,
        (style_row, style_palette, rules),
    );
    let series_inversions = inversions::of_series(&mut drawn_series, rules);
    let (series_shadows, series_bevels, series_auto_fills) = series_effects_of(&drawn_series);
    let mut series_error_bars =
        error_bars::resolve_series_error_bars(doc, group, &mut drawn_series, rules, warnings);
    let dark_text = style
        .is_dark()
        .then_some(DrawColor::scheme(SchemeSlot::Light1));
    let series_trendlines = trendlines::resolve_series_trendlines(
        doc,
        group,
        &mut drawn_series,
        (rules, text, dark_text),
        warnings,
    );
    let mut series = drawn_series_of(
        drawn_series,
        vary_by_category,
        ((group, blanks), rules, text, style_palette),
        warnings,
    )?;
    let date_expanded = if numeric_date {
        Some(date_axis::expand_date_axis(
            category_axis,
            &raw_categories,
            &mut series,
            &mut series_error_bars,
            (date_1904, rules),
        )?)
    } else {
        None
    };
    let (categories, data_table) = resolve_categories_and_data_table(
        doc,
        &series,
        data_table_markup,
        (rules, plot_place, group, text, style),
        warnings,
    )?;
    let (leading_slots, trailing_slots) =
        trendlines::extra_forecast_categories(group, &series_trendlines);
    let forward_categories = categories.saturating_add(trailing_slots);
    let raw_date_labels = date_expanded
        .as_ref()
        .map_or_else(Vec::new, |d| d.raw_point_labels.clone());
    let cat_labels = resolve_category_labels(
        date_expanded,
        (first_categories, category_axis, forward_categories, rules),
    );
    let other_labels = series.iter().any(|s| s.labels == SeriesLabels::Other);
    let varied = vary_by_category && series.len() == 1;
    let total_categories = forward_categories.saturating_add(leading_slots);
    let vary_points = resolve_vary_points(
        group,
        (varied, vary_line),
        (total_categories, style_palette),
        raw_date_labels,
    );
    let mut resolved = ResolvedSeries {
        series,
        other_labels,
        series_outlines,
        series_inversions,
        series_shadows,
        series_bevels,
        series_auto_fills,
        style_fill_index: style_row.fill_style_index(),
        style_effect_index: style_row.effect_style_index(),
        series_error_bars,
        series_trendlines,
        backward_categories: leading_slots,
        categories: total_categories,
        data_table,
        category_names: cat_labels.names,
        category_levels: cat_labels.levels,
        date_label_skip: cat_labels.date_label_skip,
        empty_date_slots: cat_labels.empty_date_slots,
        date_major_ticks: cat_labels.date_major_ticks,
        vary_points,
    };
    resolved.apply_forecast_slots(leading_slots, trailing_slots);
    Ok(resolved)
}

/// Resolved category label fields returned by [`resolve_category_labels`].
struct ResolvedCategoryLabels {
    names: Option<Vec<String>>,
    levels: Option<CategoryLevels>,
    date_label_skip: Option<u32>,
    empty_date_slots: Vec<Vec<bool>>,
    date_major_ticks: Vec<usize>,
}

impl ResolvedSeries {
    /// Prepends `leading` empty backward-forecast slots and pads series values for `trailing`
    /// forward-forecast slots.
    fn apply_forecast_slots(&mut self, leading: usize, trailing: usize) {
        if leading > 0 {
            shift_series_values(&mut self.series, leading);
            shift_series_metadata(
                leading,
                &mut self.series_shadows,
                &mut self.series_bevels,
                &mut self.series_auto_fills,
                &mut self.series_error_bars,
            );
            for inversions in self.series_inversions.iter_mut().flatten() {
                inversions.shift(leading);
            }
            self.shift_category_metadata(leading);
        }
        if leading > 0 || trailing > 0 {
            for ser in &mut self.series {
                ser.values.resize(self.categories, None);
            }
        }
    }

    fn shift_category_metadata(&mut self, leading: usize) {
        if let Some(names) = &mut self.category_names {
            names.splice(0..0, std::iter::repeat_n(String::new(), leading));
        }
        if let Some(levels) = &mut self.category_levels {
            for level in &mut levels.levels {
                level.splice(0..0, std::iter::repeat_n(None, leading));
            }
        }
        for mask in &mut self.empty_date_slots {
            mask.splice(0..0, std::iter::repeat_n(false, leading));
        }
        for tick in &mut self.date_major_ticks {
            *tick = tick.saturating_add(leading);
        }
    }
}

fn shift_series_values(series: &mut [Series], leading: usize) {
    for ser in series {
        ser.values.splice(0..0, std::iter::repeat_n(None, leading));
        match &mut ser.fill {
            SeriesFill::Points(pts) => {
                if let Some(first) = pts.first().cloned() {
                    pts.splice(0..0, std::iter::repeat_n(first, leading));
                }
            }
            SeriesFill::BarPoints { points, .. } => {
                points.splice(0..0, std::iter::repeat_n(BarPointFill::None, leading));
            }
            SeriesFill::Color(_)
            | SeriesFill::Gradient(_)
            | SeriesFill::Pattern(_)
            | SeriesFill::None => {}
        }
    }
}

fn shift_effect_indices<T>(effects: &mut [SeriesEffects<T>], leading: usize) {
    for effect in effects {
        for (idx, _) in &mut effect.points {
            *idx = idx.saturating_add(leading);
        }
    }
}

fn shift_series_metadata(
    leading: usize,
    shadows: &mut [SeriesShadows],
    bevels: &mut [SeriesBevels],
    auto_fills: &mut [SeriesAutoFills],
    error_bars: &mut [Option<ErrorBars>],
) {
    shift_effect_indices(shadows, leading);
    shift_effect_indices(bevels, leading);
    for fill in auto_fills {
        for idx in &mut fill.overridden {
            *idx = idx.saturating_add(leading);
        }
    }
    for err in error_bars.iter_mut().flatten() {
        if let error_bars::ErrorBarValue::Custom { plus, minus } = &mut err.value {
            plus.splice(0..0, std::iter::repeat_n(None, leading));
            minus.splice(0..0, std::iter::repeat_n(None, leading));
        }
    }
}

/// Resolves category labels, multi-level hierarchy, date skip step, and empty date-slot masks.
fn resolve_category_labels(
    date_expanded: Option<date_axis::ExpandedDateAxis>,
    (first_categories, category_axis, categories, rules): (
        Option<CategoryCache>,
        &Axis,
        usize,
        PlotRules,
    ),
) -> ResolvedCategoryLabels {
    if let Some(expanded) = date_expanded {
        ResolvedCategoryLabels {
            names: Some(expanded.category_names),
            levels: None,
            date_label_skip: expanded.label_skip,
            empty_date_slots: expanded.empty_date_slots,
            date_major_ticks: expanded.major_ticks,
        }
    } else {
        let (names, levels) =
            category_names_and_levels(first_categories, category_axis, categories, rules);
        ResolvedCategoryLabels {
            names,
            levels,
            date_label_skip: None,
            empty_date_slots: Vec::new(),
            date_major_ticks: Vec::new(),
        }
    }
}

/// Resolves per-point color variation for a single-series bar, 3-D column, line, or scatter chart.
fn resolve_vary_points(
    group: &ChartGroup,
    (active, vary_line): (bool, bool),
    (categories, style_palette): (usize, Option<StylePalette>),
    legend_names: Vec<String>,
) -> Option<VaryPoints> {
    if !active {
        return None;
    }
    match group {
        ChartGroup::Lines { .. } | ChartGroup::Scatter { .. } | ChartGroup::Radar(_) => {
            let point_count = if legend_names.is_empty() {
                match group {
                    ChartGroup::Scatter { x_values, .. } => x_values.first().map_or(0, Vec::len),
                    _ => categories,
                }
            } else {
                legend_names.len()
            };
            let colors = style_palette
                .and_then(|palette| {
                    (0..point_count)
                        .map(|k| style_color_for(palette, k, point_count))
                        .collect::<Option<Vec<_>>>()
                })
                .unwrap_or_default();
            Some(VaryPoints {
                colors,
                vary_line,
                legend_names,
            })
        }
        ChartGroup::Columns { .. }
        | ChartGroup::Bars { .. }
        | ChartGroup::Columns3D { .. }
        | ChartGroup::Bubble(_) => Some(VaryPoints {
            colors: Vec::new(),
            vary_line: false,
            legend_names,
        }),
        ChartGroup::Areas { .. }
        | ChartGroup::Scene3D(_)
        | ChartGroup::Combo { .. }
        | ChartGroup::Pie { .. }
        | ChartGroup::Doughnut { .. }
        | ChartGroup::OfPie(_) => None,
    }
}

/// Boxes an optional chart element `<c:spPr>` look when style looks are enabled.
fn box_look_when(enabled: bool, look: Option<ShapeLook>) -> Option<Box<ShapeLook>> {
    enabled.then_some(look).flatten().map(Box::new)
}

/// Resolves the Cartesian plot-area `<c:spPr>` look, merging style rows 4 and 5's automatic plot
/// fill underneath explicit plot-area properties (so explicit fills or `<a:noFill/>` win).
fn resolve_plot_area_look(
    doc: &Document,
    props: Option<NodeId>,
    (axis_lines, style_row, style_palette): (bool, StyleRow, Option<StylePalette>),
) -> Option<ShapeLook> {
    if !axis_lines {
        return None;
    }
    if let Some(fill) = style_plot_fill(style_row, style_palette) {
        let look = ShapeLook::read_over_line_style(
            doc,
            props,
            (Geometry::Rect, Some(fill)),
            (DrawColor::scheme(SchemeSlot::Dark1), 0),
            &mut Warnings::new(),
        );
        return Some(columns_area(look));
    }
    props.map(|p| columns_area(ShapeLook::read(doc, (Some(p), None), &mut Warnings::new())))
}

/// Applies `fallback` to `text` and any styled run inside it whose own fill was omitted.
fn fill_title_text_default(text: &mut TitleText, fallback: &DrawColor) {
    if text.fill.is_none() {
        text.fill = Some(fallback.clone());
    }
    if let Some(lines) = &mut text.styled_lines {
        for para in lines {
            for run in &mut para.runs {
                if run.fill.is_none() {
                    run.fill = Some(fallback.clone());
                }
            }
        }
    }
}

/// Applies `fallback` to `label` and any custom point override whose own fill was omitted.
fn fill_data_label_default(label: &mut DataLabelText, fallback: &DrawColor) {
    if label.fill.is_none() {
        label.fill = Some(fallback.clone());
    }
    for (_, item) in &mut label.point_overrides {
        if let PointLabelOverride::Custom(spec) = item {
            fill_data_label_default(&mut spec.label, fallback);
        }
    }
}

/// Fills `slot` with `fallback` when it is `None`.
fn fill_default_color(slot: &mut Option<DrawColor>, fallback: &DrawColor) {
    if slot.is_none() {
        *slot = Some(fallback.clone());
    }
}

/// Applies `fallback` to omitted text colors on a secondary right value axis.
fn apply_dark_secondary_defaults(secondary: &mut SecondaryValueAxis, fallback: &DrawColor) {
    fill_default_color(&mut secondary.label_fill, fallback);
    if let Some(title) = &mut secondary.title {
        fill_title_text_default(&mut title.text, fallback);
    }
    if let Some(label) = &mut secondary.unit_label {
        fill_title_text_default(&mut label.text, fallback);
    }
}

/// Applies dark-background row 5's automatic `lt1` text fill to every chart text element in
/// `columns` whose own fill was omitted.
pub(super) fn apply_dark_text_defaults(columns: &mut Columns) {
    let fallback = DrawColor::scheme(SchemeSlot::Light1);
    apply_dark_title_defaults(columns, &fallback);
    fill_default_color(&mut columns.value_label_fill, &fallback);
    fill_default_color(&mut columns.category_label_fill, &fallback);
    fill_default_color(&mut columns.legend_fill, &fallback);
    if let Some(secondary) = &mut columns.secondary_axis {
        apply_dark_secondary_defaults(secondary, &fallback);
    }
    if let Some(series_axis) = &mut columns.series_axis {
        fill_default_color(&mut series_axis.label_fill, &fallback);
    }
    for ser in &mut columns.series {
        if let SeriesLabels::Values(label) = &mut ser.labels {
            fill_data_label_default(label, &fallback);
        }
    }
}

/// Applies light-text defaults to chart, axis, and display-unit titles on dark chart styles.
fn apply_dark_title_defaults(columns: &mut Columns, fallback: &DrawColor) {
    if let Some(text) = columns.title.as_mut().and_then(|t| t.text.as_mut()) {
        fill_title_text_default(text, fallback);
    }
    if let AxisTitles::Drawn { value, category } = &mut columns.axis_titles {
        for title in [value, category].into_iter().flatten() {
            fill_title_text_default(&mut title.text, fallback);
        }
    }
    if let Some(label) = &mut columns.unit_label {
        fill_title_text_default(&mut label.text, fallback);
    }
}

/// Extracts per-series bar/column `<c:ser><c:spPr><a:ln>` outlines under `ChartStyleLook::StyleTwo`,
/// merging style rows 1 and 4's automatic outlines underneath omitted `<a:ln>` elements.
fn bar_series_outlines(
    doc: &Document,
    group: &ChartGroup,
    series: &mut [ChartSeries],
    (style_row, style_palette, rules): (StyleRow, Option<StylePalette>, PlotRules),
) -> Vec<Option<ShapeLook>> {
    if !rules.draws_style_look() {
        return Vec::new();
    }
    let count = match group {
        ChartGroup::Columns { .. } | ChartGroup::Bars { .. } => series.len(),
        ChartGroup::Combo { bar_count, .. } => (*bar_count).min(series.len()),
        // The columns of a 3-D chart have the outlines that the file writes; what a chart style
        // gives them is not measured.
        ChartGroup::Columns3D { .. } => {
            return series.iter_mut().map(|one| one.outline.take()).collect();
        }
        _ => return Vec::new(),
    };
    let total = style_slot_count(series, 0);
    series
        .iter_mut()
        .take(count)
        .enumerate()
        .map(|(index, one)| {
            let explicit = one.outline.take();
            let style_color = style_palette.and_then(|palette| {
                let slot = one.index.unwrap_or(index);
                style_outline_color(style_row, palette, slot, total)
            });
            if let Some(color) = style_color {
                let hidden = one
                    .sppr
                    .and_then(|props| doc.child(props, A, "ln"))
                    .is_some_and(|ln| doc.child(ln, A, "noFill").is_some());
                (!hidden).then(|| {
                    ShapeLook::read_over_line_style(
                        doc,
                        one.sppr,
                        (Geometry::Line, None),
                        (color, 1),
                        &mut Warnings::new(),
                    )
                })
            } else {
                explicit
            }
        })
        .collect()
}

/// Resolves style-look flags, palettes, style row, and line mode for `style` under `rules`.
pub(super) fn chart_style_modes(
    style: Option<ChartStyleInfo>,
    rules: PlotRules,
) -> (
    bool,
    Option<StylePalette>,
    Option<StylePalette>,
    StyleRow,
    StyleLineMode,
) {
    let axis_lines = rules.draws_style_look();
    let line_palette = StylePalette::of(style.map(|s| s.number), axis_lines);
    let style_palette = axis_lines.then_some(line_palette).flatten();
    let row = StyleRow::of(style, axis_lines && style_palette.is_some());
    let mode = match (style_palette, style, row) {
        (Some(_), Some(info), StyleRow::DarkBackground) if info.legacy_lines => {
            StyleLineMode::DarkLegacyAxes
        }
        (Some(_), _, StyleRow::DarkBackground) => StyleLineMode::DarkTinted,
        (Some(_), Some(info), _) if info.legacy_lines => StyleLineMode::LegacyDarkAxes,
        (Some(_), _, _) => StyleLineMode::Tinted,
        (None, _, _) => StyleLineMode::None,
    };
    (axis_lines, line_palette, style_palette, row, mode)
}

/// Validates category count and resolves `data_table` when supported on the target and chart group.
fn resolve_categories_and_data_table(
    doc: &Document,
    series: &[Series],
    data_table: Option<DataTableMarkup>,
    (rules, plot_place, group, text, style): (
        PlotRules,
        PlotPlace,
        &ChartGroup,
        &ChartText,
        StyleLineMode,
    ),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<(usize, Option<Box<DataTable>>), ChartReason> {
    let supported = rules.draws_style_look()
        && matches!(plot_place, PlotPlace::Automatic | PlotPlace::Manual(_))
        && matches!(
            group,
            ChartGroup::Columns { .. }
                | ChartGroup::Columns3D {
                    horizontal: false,
                    ..
                }
                | ChartGroup::Lines { .. }
                | ChartGroup::Areas { .. }
                | ChartGroup::Combo { .. }
        );
    let unequal = rules.draws_blank_points()
        && !matches!(group, ChartGroup::Pie { .. } | ChartGroup::Doughnut { .. });
    let categories = categories_of(series, unequal, data_table.is_some() && !supported)?;
    let resolved = data_table.map(|table| Box::new(table.resolve(doc, text, style, warnings)));
    Ok((categories, resolved))
}

/// Appends each warning list in `extras` onto `warnings`.
fn extend_warnings<const N: usize>(
    warnings: &mut Warnings<DrawingMlWarning>,
    extras: [Warnings<DrawingMlWarning>; N],
) {
    for extra in extras {
        warnings.extend(extra, std::convert::identity);
    }
}

/// Resolves the chart area, axis, gridline, tick strokes, and axis label fills for the primary axes.
fn drawn_lines(
    doc: &Document,
    area: ElementLook,
    (category_axis, value_axis): (Axis, Axis),
    (axis_lines, style, group): (bool, StyleLineMode, &ChartGroup),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> (DrawnLines, Option<DrawColor>, Option<DrawColor>) {
    extend_warnings(
        warnings,
        [
            value_axis.label_fill.warnings,
            category_axis.label_fill.warnings,
        ],
    );
    let (value_line, value_ticks) =
        shown_axis_line(value_axis.deleted, value_axis.line, value_axis.tick_marks);
    let (cat_line, cat_ticks) = shown_axis_line(
        category_axis.deleted,
        category_axis.line,
        category_axis.tick_marks,
    );
    let is_2d = !group.is_3d();
    let x_gridlines = (group.is_xy_values() || (axis_lines && is_2d))
        .then_some(category_axis.gridlines)
        .flatten();
    let x_minor_gridlines = (group.is_xy_values() && axis_lines)
        .then_some(category_axis.minor_gridlines)
        .flatten();
    let minor_gridlines = (axis_lines && is_2d)
        .then_some(value_axis.minor_gridlines)
        .flatten();
    let lines = DrawnLines::of(
        doc,
        area,
        (x_gridlines, x_minor_gridlines, cat_line, cat_ticks),
        (
            value_axis.gridlines,
            minor_gridlines,
            value_line,
            value_ticks,
        ),
        (axis_lines, style),
        warnings,
    );
    let dark_text = style
        .is_dark()
        .then_some(DrawColor::scheme(SchemeSlot::Light1));
    (
        lines,
        category_axis.label_fill.value.or(dark_text.clone()),
        value_axis.label_fill.value.or(dark_text),
    )
}

/// Copies the scatter or bubble x-axis explicit bounds and major unit from `axis` into `group`.
fn set_scatter_x_scale(group: &mut ChartGroup, axis: &Axis) {
    match group {
        ChartGroup::Scatter { x_scale, .. } => *x_scale = axis.set_scale(),
        ChartGroup::Bubble(b) => b.x_scale = axis.set_scale(),
        _ => {}
    }
}

/// Resolves `(category_crossing, value_crossing)` for `group` from the written `(category, value)`
/// axis crossings. Scatter and bubble charts use two numeric value axes, and the crossing of
/// their y axis is in [`ScatterCrossBetween::y_crossing`]; 3-D columns keep only the start value crossing and non-`max` category crossings.
fn axis_crossings(
    group: &ChartGroup,
    (category, value): (Crossing, Crossing),
    rules: PlotRules,
) -> Option<(CategoryCrossing, ValueCrossing)> {
    if group.is_xy_values() {
        return xy_crossing(category, rules)
            .filter(|_| xy_crossing(value, rules).is_some())
            .map(|x_crossing| (x_crossing, ValueCrossing::Start));
    }
    let allow_extended = !group.is_3d();
    rules.axis_crossings(category, value, allow_extended)
}

/// Where an axis of a scatter or bubble chart that writes `crossing` crosses the other axis, a
/// value axis too, or `None` when the target does not draw it.
fn xy_crossing(crossing: Crossing, rules: PlotRules) -> Option<CategoryCrossing> {
    rules
        .axis_crossings(crossing, Crossing::AutoZero, true)
        .map(|(crossing, _)| crossing)
}

/// The chart's own title as a drawn case holds it, with its fill warnings added to `warnings`,
/// or [`ChartReason::UnknownTitle`] when the part holds a title that F-Office does not draw.
fn drawn_title(
    title: TitleState,
    rules: PlotRules,
    text: &ChartText,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<Option<Title>, ChartReason> {
    let decided = title
        .known()
        .ok_or(ChartReason::UnknownTitle)?
        .shown()
        .map(|own| own.decided(rules, text))
        .transpose()?;
    Ok(decided.map(|title| {
        warnings.extend(title.warnings, std::convert::identity);
        title.value
    }))
}

/// The titles of a drawn case's axes from the titles `category` and `value` that they show,
/// in a chart whose text is `text`, with the warnings of the drawn titles' fills added to
/// `warnings`. Where the chart takes axis titles (`titled_group`: a chart of columns or lines
/// on a target that draws them, [`PlotRules::draws_axis_titles`]), each title in a form that
/// F-Office draws ([`OwnTitle::axis_title`]) is drawn, in each turn that it writes. Any other title gives [`AxisTitles::Other`].
fn axis_titles(
    (category, value): (Option<OwnTitle>, Option<OwnTitle>),
    titled_group: bool,
    text: &ChartText,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> AxisTitles {
    if category.is_none() && value.is_none() {
        return AxisTitles::NONE;
    }
    if !titled_group {
        return AxisTitles::Other;
    }
    let turns = [
        AxisTitleTurn::Level,
        AxisTitleTurn::Upward,
        AxisTitleTurn::Downward,
        AxisTitleTurn::FlowUpward,
        AxisTitleTurn::FlowDownward,
        AxisTitleTurn::Stacked,
    ];
    let mut drawn = |title: Option<OwnTitle>| match title {
        None => Some(None),
        Some(title) => title
            .axis_title(&turns, text, warnings)
            .map(|title| Some(Box::new(title))),
    };
    match (drawn(value), drawn(category)) {
        (Some(value), Some(category)) => AxisTitles::Drawn { value, category },
        _ => AxisTitles::Other,
    }
}

/// The number of categories of the drawn chart's `series`, or why it is not drawn: no series,
/// series of other lengths (when `allow_unequal` is `false`), values that are all zero, or a data
/// table (`data_table`), which F-Office does not draw. When `allow_unequal` is `true`, the
/// category count is the longest series' length and shorter series keep their own lengths (leaving
/// trailing categories absent).
fn categories_of(
    series: &[Series],
    allow_unequal: bool,
    data_table: bool,
) -> Result<usize, ChartReason> {
    let first = series.first().ok_or(ChartReason::NoSeries)?.values.len();
    let (categories, lengths_ok) = if allow_unequal {
        (
            series.iter().map(|s| s.values.len()).max().unwrap_or(0),
            true,
        )
    } else {
        (first, series.iter().all(|s| s.values.len() == first))
    };
    meets([
        (lengths_ok, ChartReason::SeriesLengths),
        (
            series
                .iter()
                .flat_map(|s| s.values.iter().flatten())
                .any(|v| v.digits != 0),
            ChartReason::AllZero,
        ),
        // The last reason, so that a chart's other reasons show first.
        (!data_table, ChartReason::DataTable),
    ])?;
    Ok(categories)
}

/// Resolves the x-axis label format of a scatter or bubble chart from its own `c:numFmt` or
/// else its series' cached x-value format under `rules`, returning `Err(OtherNumberFormat)` when
/// the target does not write that format.
fn scatter_x_format(
    x_format: Option<&FormatCode>,
    x_axis: &Axis,
    rules: PlotRules,
) -> Result<Option<LabelFormat>, ChartReason> {
    let Some(cache_format) = x_format else {
        return Ok(None);
    };
    let code = x_axis.own_format.as_ref().unwrap_or(cache_format);
    code.decided(rules, LabelPlace::ValueAxis)
        .map(Some)
        .ok_or(ChartReason::OtherNumberFormat)
}

/// The legend of a drawn case as [`Columns`] holds it.
struct DrawnLegend {
    /// Where it stands, or `None` without a legend.
    place: Option<LegendPlace>,
    /// The size of its names.
    size: Length,
    /// The font of its names.
    font: FontRef,
    /// The face of the complex script text of its names.
    complex_font: Option<FontRef>,
    /// The fill of its names.
    fill: Look<Option<DrawColor>>,
    /// What else its text sets.
    text: LegendText,
    /// The box that its entries stand in.
    layout: LegendBox,
    /// Whether the legend overlays the plot area without reserving room.
    overlay: bool,
    /// Optional legend box fill and border (`c:spPr` of `c:legend`).
    box_look: Option<ShapeLook>,
}

/// The group of a drawn case with its series ([`drawn_group`]).
struct DrawnGroup {
    /// What the plot area draws of the series.
    group: ChartGroup,
    /// The series, in their order.
    series: Vec<ChartSeries>,
    /// Whether a single-series bar, 3-D column, line, or scatter chart varies by category/point
    /// (`BarColorMode::ByCategory`).
    vary_by_category: bool,
    /// Whether a bare single-series line or scatter chart also varies its line stroke per segment.
    vary_line: bool,
    /// The format code of the series' cached x values of a scatter group, General only when
    /// every series' is; `None` for another group.
    x_format: Option<FormatCode>,
    /// Axis IDs referenced by the line group of a combination chart.
    line_ax_ids: Vec<String>,
}

/// Returns the `<c:axId>` of the secondary right value axis in `axes`, if present.
fn secondary_val_axis_id(axes: &[Axis]) -> Option<String> {
    axes.iter()
        .find(|a| a.kind == AxisKind::Value && a.place == Some(AxisPlace::Right))
        .and_then(|a| a.id.clone())
}

/// Resolves a single `<c:lineChart>` group into [`DrawnGroup`].
fn drawn_single_lines(
    doc: &Document,
    lines: Lines,
    line_palette: Option<StylePalette>,
    hidden_line: HiddenLine,
    rules: PlotRules,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<DrawnGroup, ChartReason> {
    let ResolvedLines {
        looks,
        stacking,
        extras,
        series,
        vary_by_category,
        vary_line,
    } = lines.drawn(doc, line_palette, hidden_line, rules, warnings)?;
    Ok(DrawnGroup {
        group: ChartGroup::Lines {
            looks,
            stacking,
            extras,
            secondary: None,
        },
        series,
        vary_by_category,
        vary_line,
        x_format: None,
        line_ax_ids: Vec::new(),
    })
}

/// The group of a drawn case with its series, or why `groups` are not a drawn case's: not one
/// group, horizontal bars, bars that are not clustered, lines that are not a drawn case's
/// ([`Lines::drawn`]), scatter points on a target that does not draw them (`rules`,
/// [`PlotRules::draws_scatter`]) or that are not a drawn case's ([`Scatter::drawn`]).
fn drawn_group(
    doc: &Document,
    groups: Vec<Group>,
    axes: &[Axis],
    (line_palette, style_palette, style_row): (
        Option<StylePalette>,
        Option<StylePalette>,
        StyleRow,
    ),
    rules: PlotRules,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<DrawnGroup, ChartReason> {
    let hidden_line = if rules.draws_style_look() {
        HiddenLine::MarkersAlone
    } else {
        HiddenLine::NoColor
    };
    let bars = match <[Group; 1]>::try_from(groups) {
        Ok([Group::Bars(bars)]) => bars,
        Ok([Group::Lines(lines)]) => {
            return drawn_single_lines(doc, lines, line_palette, hidden_line, rules, warnings);
        }
        Ok([Group::Areas(areas)]) => {
            return drawn_areas(doc, areas, (style_palette, style_row), rules, warnings);
        }
        Ok([Group::Scatter(scatter)]) => {
            return drawn_scatter_group(doc, scatter, line_palette, rules);
        }
        Ok([Group::Bubble(bubble)]) => {
            return drawn_bubble_group(doc, bubble, style_palette, rules);
        }
        Ok([Group::Radar(radar)]) => {
            return radar.drawn(
                doc,
                (line_palette, style_palette, style_row),
                rules,
                warnings,
            );
        }
        Ok([Group::Scene3D(scene)]) => {
            return scene.drawn(style_palette, rules);
        }
        // Pies, doughnuts, and of-pies have their own drawn cases (`pie::part`, `pie::doughnut_part`, `of_pie::part`).
        Ok([Group::Pie(_) | Group::Doughnut(_) | Group::OfPie(_)]) => {
            return Err(ChartReason::OtherGroup);
        }
        Err(groups) => {
            let sec_val_id = secondary_val_axis_id(axes);
            return drawn_combo(
                doc,
                groups,
                (line_palette, style_palette, style_row),
                sec_val_id.as_deref(),
                rules,
                warnings,
            );
        }
    };
    let (gap, overlap) = (bars.gap, bars.overlap);
    let group = if let Some(solid) = &bars.solid {
        solid.drawn((bars.direction, bars.grouping), (gap, overlap), rules)?
    } else {
        if bars.direction != BarDirection::Vertical && !rules.draws_horizontal_bars() {
            return Err(ChartReason::HorizontalBars);
        }
        let stacking = rules.bar_stacking(match bars.grouping {
            BarGrouping::Clustered => Some(BarStacking::Clustered),
            BarGrouping::Stacked => Some(BarStacking::Stacked),
            BarGrouping::PercentStacked => Some(BarStacking::PercentStacked),
            BarGrouping::Standard => None,
        })?;
        match bars.direction {
            BarDirection::Vertical => ChartGroup::Columns {
                gap,
                overlap,
                stacking,
            },
            // quirk: ChartHorizontalBars::Turned (src/quirks.rs)
            BarDirection::Horizontal => ChartGroup::Bars {
                gap,
                overlap,
                stacking,
            },
        }
    };
    let mut series = bars.series;
    // In the style look, a series without a fill of its own takes the chart style's color of
    // its place (or per-category colors for a single-series bar chart whose colors vary).
    let vary_by_category = if let Some(palette) = style_palette {
        match rules.bar_color_mode(bars.uniform_colors, series.len()) {
            BarColorMode::BySeries => {
                let total = style_slot_count(&series, 0);
                for (index, one) in series.iter_mut().enumerate() {
                    if !one.fill_written {
                        let slot = one.index.unwrap_or(index);
                        let color = style_color_for(palette, slot, total)
                            .ok_or(ChartReason::StyleColors)?;
                        one.fill = Warned::new(Some(color), Warnings::new());
                    }
                }
                false
            }
            BarColorMode::ByCategory => true,
            BarColorMode::None => false,
        }
    } else {
        false
    };
    Ok(DrawnGroup {
        group,
        series,
        vary_by_category,
        vary_line: false,
        x_format: None,
        line_ax_ids: Vec::new(),
    })
}

/// Reads `<c:grouping val="..."/>` of a line or area chart group (`standard` default).
fn line_or_area_grouping(doc: &Document, node: NodeId) -> Option<BarStacking> {
    match doc
        .child(node, C, "grouping")
        .and_then(|grouping| doc.attribute(grouping, None, "val"))
    {
        None | Some("standard") => Some(BarStacking::Clustered),
        Some("stacked") => Some(BarStacking::Stacked),
        Some("percentStacked") => Some(BarStacking::PercentStacked),
        Some(_) => None,
    }
}

impl Areas {
    /// Reads a 2-D `<c:areaChart>` group from `node`.
    fn read(
        reader: &mut PartReader,
        node: NodeId,
        (series, group_labels): (Vec<NodeId>, Option<NodeId>),
    ) -> Self {
        let doc = reader.doc;
        let grouping = line_or_area_grouping(doc, node);
        let drop_lines = doc
            .child(node, C, "dropLines")
            .map(|drop| line_look(doc, drop));
        let outlines = series.iter().map(|&ser| line_look(doc, ser)).collect();
        let series = series
            .into_iter()
            .map(|ser| {
                ChartSeries::read(reader, (ser, group_labels), |_, props| Some(props), "val")
            })
            .collect();
        let ax_ids = axis_ids_of(doc, node);
        Self {
            grouping,
            drop_lines,
            series,
            outlines,
            ax_ids,
        }
    }
}

/// Applies resolved axis properties onto `group` (`Scatter` x-scale and `Areas` `crossBetween`).
fn apply_group_axis_settings(group: &mut ChartGroup, category_axis: &Axis, value_axis: &Axis) {
    set_scatter_x_scale(group, category_axis);
    if let ChartGroup::Areas { mid_cat, .. } = group {
        *mid_cat = value_axis.cross_between.unwrap_or(true);
    }
}

/// Resolves an `<c:areaChart>` group's stacking, style fills, outlines, and drop lines.
#[allow(clippy::type_complexity)]
fn resolve_areas_parts(
    doc: &Document,
    areas: Areas,
    (style_palette, style_row): (Option<StylePalette>, StyleRow),
    (slot_offset, total_override): (usize, Option<usize>),
    rules: PlotRules,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<
    (
        BarStacking,
        Vec<ChartSeries>,
        Vec<Option<ShapeLook>>,
        Option<Box<ShapeLook>>,
        Vec<String>,
    ),
    ChartReason,
> {
    let stacking = rules.bar_stacking(areas.grouping)?;
    let mut series = areas.series;
    let total = total_override.unwrap_or_else(|| style_slot_count(&series, slot_offset));
    if let Some(palette) = style_palette {
        for (index, one) in series.iter_mut().enumerate() {
            if !one.fill_written {
                let slot = one.index.unwrap_or(slot_offset + index);
                let color =
                    style_color_for(palette, slot, total).ok_or(ChartReason::StyleColors)?;
                one.fill = Warned::new(Some(color), Warnings::new());
            }
        }
    }
    let mut outlines = Vec::with_capacity(areas.outlines.len());
    for (index, outline) in areas.outlines.into_iter().enumerate() {
        let written = outline.is_written();
        let style_color = style_palette.and_then(|palette| {
            let slot = series
                .get(index)
                .and_then(|s| s.index)
                .unwrap_or(slot_offset + index);
            style_outline_color(style_row, palette, slot, total)
        });
        if let Some(color) = style_color {
            let hidden = matches!(
                outline.source,
                ElementSource::Props(Some(props))
                    if doc
                        .child(props, A, "ln")
                        .is_some_and(|ln| doc.child(ln, A, "noFill").is_some())
            );
            let resolved = outline.drawn_in_color(doc, color);
            extend_warnings(warnings, [resolved.warnings]);
            outlines.push((!hidden).then_some(resolved.value));
        } else {
            let resolved = outline.drawn(doc, StyleLineMode::None, (Geometry::Line, None));
            extend_warnings(warnings, [resolved.warnings]);
            outlines.push(written.then_some(resolved.value));
        }
    }
    let drop_lines = areas.drop_lines.map(|drop| {
        let resolved = drop.drawn(doc, StyleLineMode::Tinted, (Geometry::Line, None));
        extend_warnings(warnings, [resolved.warnings]);
        Box::new(resolved.value)
    });
    Ok((stacking, series, outlines, drop_lines, areas.ax_ids))
}

/// Resolves a 2-D `<c:areaChart>` group under `rules`, `style_palette`, and `style_row`, failing
/// closed on targets without the style look or with unknown grouping.
fn drawn_areas(
    doc: &Document,
    areas: Areas,
    style: (Option<StylePalette>, StyleRow),
    rules: PlotRules,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<DrawnGroup, ChartReason> {
    if !rules.draws_style_look() {
        return Err(ChartReason::OtherGroup);
    }
    let (stacking, series, outlines, drop_lines, _) =
        resolve_areas_parts(doc, areas, style, (0, None), rules, warnings)?;
    Ok(DrawnGroup {
        group: ChartGroup::Areas {
            stacking,
            mid_cat: true,
            outlines,
            drop_lines,
        },
        series,
        vary_by_category: false,
        vary_line: false,
        x_format: None,
        line_ax_ids: Vec::new(),
    })
}

enum ComboSecondInput {
    Lines(Box<Lines>),
    Areas { areas: Box<Areas>, area_first: bool },
}

fn resolve_combo_second(
    doc: &Document,
    second: ComboSecondInput,
    (line_palette, style_palette, style_row): (
        Option<StylePalette>,
        Option<StylePalette>,
        StyleRow,
    ),
    (bar_count, total, secondary_val_id): (usize, usize, Option<&str>),
    rules: PlotRules,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<(ComboSecond, Vec<ChartSeries>, Vec<String>), ChartReason> {
    match second {
        ComboSecondInput::Lines(lines) => {
            let ax_ids = lines.ax_ids.clone();
            let hidden_line = if rules.draws_style_look() {
                HiddenLine::MarkersAlone
            } else {
                HiddenLine::NoColor
            };
            let ResolvedLines {
                looks,
                stacking: line_stacking,
                extras,
                series: line_series,
                ..
            } = lines.drawn_with(
                doc,
                line_palette,
                hidden_line,
                rules,
                Some((bar_count, total)),
                warnings,
            )?;
            if line_stacking == BarStacking::PercentStacked {
                return Err(ChartReason::StackedLines);
            }
            Ok((
                ComboSecond::Lines {
                    looks,
                    stacking: line_stacking,
                    extras,
                },
                line_series,
                ax_ids,
            ))
        }
        ComboSecondInput::Areas { areas, area_first } => {
            if !rules.draws_style_look() {
                return Err(ChartReason::NotOneGroup);
            }
            let (area_stacking, area_series, outlines, drop_lines, ax_ids) = resolve_areas_parts(
                doc,
                *areas,
                (style_palette, style_row),
                (bar_count, Some(total)),
                rules,
                warnings,
            )?;
            let on_secondary =
                secondary_val_id.is_some_and(|id| ax_ids.iter().any(|ref_id| ref_id == id));
            Ok((
                ComboSecond::Areas {
                    stacking: area_stacking,
                    outlines,
                    drop_lines,
                    areas_first_in_legend: area_first || on_secondary,
                },
                area_series,
                ax_ids,
            ))
        }
    }
}

/// Resolves a two-group combination chart (`c:barChart` vertical columns + `c:lineChart` or
/// `c:areaChart`, or dual `c:lineChart`) under `rules`, returning `ChartReason::NotOneGroup` for
/// any other multi-group plot area or when the target does not draw combination charts.
fn drawn_combo(
    doc: &Document,
    groups: Vec<Group>,
    palettes: (Option<StylePalette>, Option<StylePalette>, StyleRow),
    secondary_val_id: Option<&str>,
    rules: PlotRules,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<DrawnGroup, ChartReason> {
    let on_secondary =
        |ids: &[String]| secondary_val_id.is_some_and(|own| ids.iter().any(|id| id == own));
    let (bars, second) = match <[Group; 2]>::try_from(groups) {
        Ok([Group::Bars(bars), Group::Lines(lines)] | [Group::Lines(lines), Group::Bars(bars)]) => {
            (bars, ComboSecondInput::Lines(Box::new(lines)))
        }
        Ok([Group::Bars(bars), Group::Areas(areas)]) => {
            let area_first = on_secondary(&bars.ax_ids);
            let areas = Box::new(areas);
            (bars, ComboSecondInput::Areas { areas, area_first })
        }
        Ok([Group::Areas(areas), Group::Bars(bars)]) => (
            bars,
            ComboSecondInput::Areas {
                areas: Box::new(areas),
                area_first: true,
            },
        ),
        Ok([Group::Lines(first), Group::Lines(second)]) => {
            return drawn_dual_lines(
                doc,
                (first, second),
                palettes.0,
                secondary_val_id,
                rules,
                warnings,
            );
        }
        _ => return Err(ChartReason::NotOneGroup),
    };
    if bars.direction != BarDirection::Vertical {
        return Err(ChartReason::NotOneGroup);
    }
    let stacking = rules.bar_stacking(match bars.grouping {
        BarGrouping::Clustered => Some(BarStacking::Clustered),
        BarGrouping::Stacked => Some(BarStacking::Stacked),
        BarGrouping::PercentStacked => Some(BarStacking::PercentStacked),
        BarGrouping::Standard => return Err(ChartReason::NotOneGroup),
    })?;
    let bar_count = bars.series.len();
    if bar_count == 0 {
        return Err(ChartReason::NoSeries);
    }
    let second_series_ref = match &second {
        ComboSecondInput::Lines(l) => &l.series,
        ComboSecondInput::Areas { areas, .. } => &areas.series,
    };
    let total =
        style_slot_count(&bars.series, 0).max(style_slot_count(second_series_ref, bar_count));
    let mut series = bars.series;
    if let Some(palette) = palettes.1 {
        for (index, one) in series.iter_mut().enumerate() {
            if !one.fill_written {
                let slot = one.index.unwrap_or(index);
                let color =
                    style_color_for(palette, slot, total).ok_or(ChartReason::StyleColors)?;
                one.fill = Warned::new(Some(color), Warnings::new());
            }
        }
    }
    let (combo_second, trailing_series, line_ax_ids) = resolve_combo_second(
        doc,
        second,
        palettes,
        (bar_count, total, secondary_val_id),
        rules,
        warnings,
    )?;
    let bars_on_secondary = on_secondary(&bars.ax_ids) && !on_secondary(&line_ax_ids);
    let group = rules.combo_group(
        (bars.gap, bars.overlap, stacking),
        (bar_count, bars_on_secondary),
        combo_second,
    )?;
    series.extend(trailing_series);
    Ok(DrawnGroup {
        group,
        series,
        vary_by_category: false,
        vary_line: false,
        x_format: None,
        line_ax_ids,
    })
}

/// Resolves a two-group `<c:lineChart>` + `<c:lineChart>` chart (typically primary left `valAx` +
/// secondary right `valAx`) under `ChartStyleLook::StyleTwo`, ordering primary lines before
/// secondary lines regardless of XML element order.
fn drawn_dual_lines(
    doc: &Document,
    (first, second): (Lines, Lines),
    line_palette: Option<StylePalette>,
    secondary_val_id: Option<&str>,
    rules: PlotRules,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<DrawnGroup, ChartReason> {
    if !rules.draws_style_look() {
        return Err(ChartReason::NotOneGroup);
    }
    let uses_sec =
        |g: &Lines| secondary_val_id.is_some_and(|id| g.ax_ids.iter().any(|ref_id| ref_id == id));
    let (primary, secondary) = if uses_sec(&first) && !uses_sec(&second) {
        (second, first)
    } else {
        (first, second)
    };
    let pri_count = primary.series.len();
    let total = pri_count + secondary.series.len();
    let line_ax_ids = secondary.ax_ids.clone();
    let pri = primary.drawn_with(
        doc,
        line_palette,
        HiddenLine::MarkersAlone,
        rules,
        Some((0, total)),
        warnings,
    )?;
    let sec = secondary.drawn_with(
        doc,
        line_palette,
        HiddenLine::MarkersAlone,
        rules,
        Some((pri_count, total)),
        warnings,
    )?;
    let mut looks = pri.looks;
    looks.extend(sec.looks);
    let mut series = pri.series;
    series.extend(sec.series);
    Ok(DrawnGroup {
        group: ChartGroup::Lines {
            looks,
            stacking: pri.stacking,
            extras: None,
            secondary: Some((pri_count, sec.stacking)),
        },
        series,
        vary_by_category: false,
        vary_line: false,
        x_format: None,
        line_ax_ids,
    })
}

/// Settles what the series of the resolved group `drawn` leave out: a series without a cache
/// ([`omit_uncached_series`]) and the x values of a scatter chart ([`settle_empty_x_values`]).
fn settle_blank_series(
    drawn: &mut DrawnGroup,
    blanks: BlankPoints,
    rules: PlotRules,
) -> Result<(), ChartReason> {
    omit_uncached_series(&mut drawn.group, &mut drawn.series, rules)?;
    settle_empty_x_values(&mut drawn.group, blanks, rules)
}

/// Omits series whose `<c:val>` is a `<c:numRef>` without `<c:numCache>` (`CachedValues::Uncached`)
/// on targets that draw blank points (`rules.draws_blank_points()`) for groups that support blank
/// points (`group.has_blank_points()`). Runs after [`drawn_group`] so style-palette colors stay
/// indexed by original series order. Fails closed if every series (or either side of a combo
/// chart) becomes empty.
fn omit_uncached_series(
    group: &mut ChartGroup,
    series: &mut Vec<ChartSeries>,
    rules: PlotRules,
) -> Result<(), ChartReason> {
    if !rules.draws_blank_points()
        || !group.has_blank_points()
        || !series
            .iter()
            .any(|s| matches!(s.values, CachedValues::Uncached))
    {
        return Ok(());
    }
    let keep: Vec<bool> = series
        .iter()
        .map(|s| !matches!(s.values, CachedValues::Uncached))
        .collect();
    if !keep.iter().any(|&k| k) {
        return Err(ChartReason::SeriesValues);
    }
    retain_group_looks(group, &keep)?;
    let mut it = keep.into_iter();
    series.retain(|_| it.next().unwrap_or(false));
    Ok(())
}

/// Settles the points of a scatter `group` whose series leave out their x value, as the chart
/// shows its blank points (`blanks`): at the x value 0, or without one, so that the point shows
/// nothing and its y value counts for the value axis alone. Gives [`ChartReason::SeriesValues`]
/// on a target that does not draw blank points (`rules`).
fn settle_empty_x_values(
    group: &mut ChartGroup,
    blanks: BlankPoints,
    rules: PlotRules,
) -> Result<(), ChartReason> {
    let ChartGroup::Scatter { x_values, .. } = group else {
        return Ok(());
    };
    if x_values.iter().flatten().all(Option::is_some) {
        return Ok(());
    }
    meets([(rules.draws_blank_points(), ChartReason::SeriesValues)])?;
    if blanks == BlankPoints::Zero {
        for x in x_values.iter_mut().flatten() {
            x.get_or_insert(Decimal::ZERO);
        }
    }
    Ok(())
}

/// Drops line looks and updates `bar_count` for `group` matching the surviving series mask `keep`.
fn retain_group_looks(group: &mut ChartGroup, keep: &[bool]) -> Result<(), ChartReason> {
    match group {
        ChartGroup::Lines {
            looks, secondary, ..
        } => {
            let mut it = keep.iter().copied();
            looks.retain(|_| it.next().unwrap_or(false));
            if let Some((start, _)) = secondary {
                let kept_pri = keep.iter().take(*start).filter(|&&k| k).count();
                let kept_sec = keep.iter().skip(*start).filter(|&&k| k).count();
                if kept_pri == 0 || kept_sec == 0 {
                    return Err(ChartReason::SeriesValues);
                }
                *start = kept_pri;
            }
        }
        ChartGroup::Areas { outlines, .. } => {
            let mut it = keep.iter().copied();
            outlines.retain(|_| it.next().unwrap_or(false));
        }
        ChartGroup::Combo {
            bar_count, second, ..
        } => {
            let old_bars = *bar_count;
            let kept_bars = keep.iter().take(old_bars).filter(|&&k| k).count();
            let mut second_it = keep.iter().skip(old_bars).copied();
            let kept_second = match second {
                ComboSecond::Lines { looks, .. } => {
                    looks.retain(|_| second_it.next().unwrap_or(false));
                    looks.len()
                }
                ComboSecond::Areas { outlines, .. } => {
                    outlines.retain(|_| second_it.next().unwrap_or(false));
                    outlines.len()
                }
            };
            if kept_bars == 0 || kept_second == 0 {
                return Err(ChartReason::SeriesValues);
            }
            *bar_count = kept_bars;
        }
        ChartGroup::Scatter {
            looks, x_values, ..
        } => {
            let mut it = keep.iter().copied();
            looks.retain(|_| it.next().unwrap_or(false));
            let mut x_it = keep.iter().copied();
            x_values.retain(|_| x_it.next().unwrap_or(false));
        }
        ChartGroup::Bubble(b) => {
            let mut it = keep.iter().copied();
            b.outlines.retain(|_| it.next().unwrap_or(false));
            let mut x_it = keep.iter().copied();
            b.x_values.retain(|_| x_it.next().unwrap_or(false));
            let mut s_it = keep.iter().copied();
            b.sizes.retain(|_| s_it.next().unwrap_or(false));
        }
        ChartGroup::Radar(r) => {
            if !r.looks.is_empty() {
                let mut it = keep.iter().copied();
                r.looks.retain(|_| it.next().unwrap_or(false));
            }
            if !r.outlines.is_empty() {
                let mut it = keep.iter().copied();
                r.outlines.retain(|_| it.next().unwrap_or(false));
            }
        }
        ChartGroup::Columns { .. }
        | ChartGroup::Bars { .. }
        | ChartGroup::Columns3D { .. }
        | ChartGroup::Scene3D(_)
        | ChartGroup::Pie { .. }
        | ChartGroup::Doughnut { .. }
        | ChartGroup::OfPie(_) => {}
    }
    Ok(())
}

/// Parsed raw fill inputs of a single `ChartSeries` passed into [`resolve_series_fill`].
struct RawSeriesFill {
    fill: Look<Option<DrawColor>>,
    gradient: Option<LinearGradient>,
    pattern: Option<PatternFill>,
    fill_written: bool,
    no_fill: bool,
    point_fills: Vec<pie::PointFill>,
}

/// Resolves the painted fill of one series (`ChartSeries`) in `group`.
fn resolve_series_fill(
    raw: RawSeriesFill,
    (is_bar, is_line, vary_by_category, single_series, count): (bool, bool, bool, bool, usize),
    (rules, palette): (PlotRules, Option<StylePalette>),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<SeriesFill, ChartReason> {
    let RawSeriesFill {
        fill,
        gradient,
        pattern,
        fill_written,
        no_fill,
        point_fills,
    } = raw;
    if is_bar
        && vary_by_category
        && !fill_written
        && let Some(palette) = palette
    {
        return Ok(SeriesFill::Points(pie::slice_fills(
            fill,
            point_fills,
            (count, pie::SliceStyle::ByPoint(palette)),
            warnings,
        )?));
    }
    let styled = rules.draws_style_look();
    let allow_patterns = rules.draws_blank_points();
    let pattern = allow_patterns.then_some(pattern).flatten();
    if styled
        && is_bar
        && pie::has_bar_point_override(&point_fills, count, gradient.is_some(), allow_patterns)
    {
        return pie::resolve_bar_point_fills(
            fill,
            pattern,
            no_fill,
            point_fills,
            (count, single_series, allow_patterns),
            warnings,
        );
    }
    warnings.extend(fill.warnings, std::convert::identity);
    match (fill.value, gradient, pattern) {
        (Some(color), _, _) => Ok(SeriesFill::Color(color)),
        (None, Some(gradient), _) if is_bar || is_line => Ok(SeriesFill::Gradient(gradient)),
        (None, None, Some(pattern)) if is_bar => Ok(SeriesFill::Pattern(pattern)),
        (None, None, None) if styled && no_fill => Ok(SeriesFill::None),
        _ => Err(ChartReason::SeriesFill),
    }
}

/// The drawn series of a chart's `series` in the chart group `group`, which shows its blank
/// points as `blanks`: each with its fill, its values ([`CachedValues::drawn`]), its name and its
/// value labels as a column group or a line group draws them in the chart's `text`, or the
/// reason of the first series without a fill or without its values. Series whose `<c:val>` is a
/// `<c:numRef>` without `<c:numCache>` (`CachedValues::Uncached`) have already been omitted by
/// [`omit_uncached_series`] on targets that draw blank points. A series of a column group without
/// a solid fill takes its gradient; a line takes no gradient. The warnings of their fills and
/// labels go to `warnings`.
fn drawn_series_of(
    series: Vec<ChartSeries>,
    vary_by_category: bool,
    ((group, blanks), rules, text, palette): (
        (&ChartGroup, BlankPoints),
        PlotRules,
        &ChartText,
        Option<StylePalette>,
    ),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<Vec<Series>, ChartReason> {
    let single_series = series.len() == 1;
    let mut drawn = Vec::with_capacity(series.len());
    for (
        series_index,
        ChartSeries {
            fill,
            gradient,
            pattern,
            fill_written,
            no_fill,
            point_fills,
            name,
            values,
            labels,
            ..
        },
    ) in series.into_iter().enumerate()
    {
        let is_bar = match group {
            ChartGroup::Columns { .. }
            | ChartGroup::Bars { .. }
            | ChartGroup::Columns3D { .. }
            | ChartGroup::Scene3D(_)
            | ChartGroup::Areas { .. }
            | ChartGroup::Bubble(_)
            | ChartGroup::Combo {
                second: ComboSecond::Areas { .. },
                ..
            } => true,
            ChartGroup::Combo { bar_count, .. } => series_index < *bar_count,
            ChartGroup::Lines { .. }
            | ChartGroup::Scatter { .. }
            | ChartGroup::Pie { .. }
            | ChartGroup::Doughnut { .. }
            | ChartGroup::OfPie(_) => false,
            ChartGroup::Radar(r) => r.style == RadarStyle::Filled,
        };
        let is_line = match group {
            ChartGroup::Lines { .. } | ChartGroup::Scatter { .. } => true,
            ChartGroup::Radar(r) => r.style != RadarStyle::Filled,
            ChartGroup::Combo {
                bar_count,
                second: ComboSecond::Lines { .. },
                ..
            } => series_index >= *bar_count,
            _ => false,
        };
        let is_combo_area = matches!(
            group,
            ChartGroup::Combo {
                bar_count,
                second: ComboSecond::Areas { .. },
                ..
            } if series_index >= *bar_count
        );
        let is_bubble = matches!(group, ChartGroup::Bubble(_));
        let allow_span = matches!(group, ChartGroup::Lines { .. } | ChartGroup::Scatter { .. });
        let drawn_at =
            drawn_label_positions(group, is_bar && !is_combo_area && !is_bubble, is_combo_area);
        let labels = labels.drawn((drawn_at, false, is_bubble, is_bar, rules), text, warnings);
        let values = values.drawn((group.has_blank_points(), allow_span, blanks), rules)?;
        let fill = resolve_series_fill(
            RawSeriesFill {
                fill,
                gradient,
                pattern,
                fill_written,
                no_fill,
                point_fills,
            },
            (
                is_bar,
                is_line,
                vary_by_category && series_index == 0,
                single_series,
                values.len(),
            ),
            (rules, palette),
            warnings,
        )?;
        drawn.push(Series {
            fill,
            values,
            name,
            labels,
        });
    }
    Ok(drawn)
}

/// Data label positions supported for a series in `group` (`is_bar` distinguishes bar series
/// from line/area series in a combo chart).
const fn drawn_label_positions(
    group: &ChartGroup,
    is_bar: bool,
    is_combo_area: bool,
) -> &'static [DataLabelPosition] {
    if is_combo_area
        || matches!(
            group,
            ChartGroup::Columns3D { .. } | ChartGroup::Scene3D(_) | ChartGroup::Areas { .. }
        )
    {
        &[DataLabelPosition::Default]
    } else if is_bar {
        match group.stacking() {
            Some(BarStacking::Clustered) => &COLUMN_LABEL_POSITIONS,
            Some(BarStacking::Stacked | BarStacking::PercentStacked) => &STACKED_LABEL_POSITIONS,
            None => &[],
        }
    } else if matches!(
        group,
        ChartGroup::Lines { .. }
            | ChartGroup::Scatter { .. }
            | ChartGroup::Bubble(_)
            | ChartGroup::Radar(_)
            | ChartGroup::Combo { .. }
    ) {
        &LINE_LABEL_POSITIONS
    } else {
        &[]
    }
}

/// The legend of a drawn case whose chart text is `text`, or why it is not a drawn case's
/// ([`Legend::drawn_place`]): no place without a legend, and the chart text's size and font when
/// the legend names none.
fn drawn_legend(legend: Option<Legend>, text: &ChartText) -> DrawnLegend {
    let Some(legend) = legend else {
        return DrawnLegend {
            place: None,
            size: text.size(None),
            font: text.font(None),
            complex_font: text.complex_font(None),
            fill: Warned::new(None, Warnings::new()),
            text: LegendText::default(),
            layout: LegendBox::Automatic,
            overlay: false,
            box_look: None,
        };
    };
    DrawnLegend {
        place: Some(legend.drawn_place()),
        size: text.size(legend.label_size),
        font: text.font(legend.font),
        complex_font: text.complex_font(legend.complex_font),
        fill: legend.fill,
        text: LegendText {
            caps: TextCaps::drawn(legend.caps, text.caps),
            ..legend.text
        },
        layout: legend
            .layout
            .as_ref()
            .map_or(LegendBox::Automatic, ManualLayout::legend_box),
        overlay: legend.overlay,
        box_look: legend.box_look,
    }
}

/// The text of a drawn case's axis labels and the forms of its axes, as [`drawn_axes`] gives
/// them.
struct AxisText {
    /// The size of the category axis' labels.
    size: Length,
    /// The size of the value axis' labels.
    value_size: Length,
    /// The font of the value axis' labels (or category axis' when the value axis is deleted).
    font: FontRef,
    /// The font of the category axis' labels when it differs from [`Self::font`].
    category_font: Option<FontRef>,
    /// The face of the complex script text of the category axis' labels.
    category_complex_font: Option<FontRef>,
    /// The size of the chart text ([`ChartText::size`]).
    text_size: Length,
    /// The font of the chart text ([`ChartText::font`]).
    text_font: FontRef,
    /// Bold and italic emphasis of the category and value axes' labels.
    styles: AxisStyles,
    /// The forms of the axes.
    forms: AxisForms,
    /// The titles of the axes ([`axis_titles`]).
    titles: Look<AxisTitles>,
    /// The unit label of the value axis in a form that F-Office draws ([`drawn_unit_label`]).
    unit_label: Option<Box<AxisTitle>>,
    /// Resolved depth-axis (`<c:serAx>`) label settings, when present on a 3-D chart.
    series_axis: Option<Box<SeriesAxis>>,
}

/// The axis across and the value axis of a drawn case whose group is `group`, with the size
/// of each axis' labels and their font, their own or else the chart text's `text`
/// ([`ChartText::size`], [`ChartText::font`]): the font is the value axis', and when the value
/// axis is deleted both size and font are the category axis'. With the forms of the axes that
/// the target draws under the plot rules `rules` ([`axis_forms`]). Or why `axes` are not those
/// of a drawn case: not one category axis and one value axis, or for a scatter group not its x
/// axis and its value axis ([`x_and_y`]), an axis that the target does not draw in its form, or
/// a scale of the value axis that F-Office does not draw.
/// Whether the first drawn series carries string or multi-level string categories (for text-mode
/// `<c:dateAx>` resolution).
fn has_text_categories(series: &[ChartSeries]) -> bool {
    series.first().is_some_and(|s| {
        matches!(
            s.categories,
            CategoryCache::Strings(_) | CategoryCache::MultiLevel(_)
        )
    })
}

#[allow(clippy::type_complexity)]
fn drawn_axes(
    doc: &Document,
    axes: Vec<Axis>,
    (group, line_ax_ids, series): (&mut ChartGroup, &[String], &[ChartSeries]),
    (text, rules, axis_lines, style): (&ChartText, PlotRules, bool, StyleLineMode),
    floor_warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<(Axis, Axis, Option<(Axis, Axis)>, AxisText), ChartReason> {
    resolve_3d_floor_default_line(doc, group, (axis_lines, style), floor_warnings);
    let text_categories = has_text_categories(series);
    let numeric_categories = date_axis::has_numeric_categories(series);
    let cat_ctx = (text_categories, numeric_categories, rules);
    let (mut category_axis, mut value_axis, secondary_axes, raw_series_axis) = match group {
        ChartGroup::Scatter { .. } | ChartGroup::Bubble(_) => {
            let (x, y) = x_and_y(axes, rules)?;
            (x, y, None, None)
        }
        ChartGroup::Combo { .. }
        | ChartGroup::Lines {
            secondary: Some(_), ..
        } if axes.len() > 2 => {
            let (cat, val, sec) =
                combo_secondary_axes(axes, (line_ax_ids, group.bars_on_secondary()), cat_ctx)?;
            (cat, val, sec, None)
        }
        ChartGroup::Columns { .. }
        | ChartGroup::Bars { .. }
        | ChartGroup::Columns3D { .. }
        | ChartGroup::Scene3D(_)
        | ChartGroup::Lines { .. }
        | ChartGroup::Areas { .. }
        | ChartGroup::Radar(_)
        | ChartGroup::Combo { .. } => {
            let (cat, val, ser) =
                category_value_and_series(axes, cat_ctx).ok_or(ChartReason::Axes)?;
            (cat, val, None, ser)
        }
        // Pies, doughnuts, and of-pies have no axes and their own drawn cases.
        ChartGroup::Pie { .. } | ChartGroup::Doughnut { .. } | ChartGroup::OfPie(_) => {
            return Err(ChartReason::Axes);
        }
    };
    let sec_val_ref = secondary_axes.as_ref().map(|(_, v)| v);
    let forms = AxisForms {
        category_kind: if date_axis::writes_unspaced_dates(&category_axis, series, rules) {
            CategoryKind::UnspacedDates
        } else {
            CategoryKind::Other
        },
        ..axis_forms((&category_axis, &value_axis, sec_val_ref), group, rules)?
    };
    let allow_extended_scale = rules.draws_style_look() && !group.is_3d();
    check_value_scale(&value_axis, allow_extended_scale)?;
    if let Some(sec) = sec_val_ref {
        check_value_scale(sec, allow_extended_scale)?;
    }
    let size = text.size(category_axis.label_size);
    let cat_font = text.font(category_axis.label_font.clone());
    let category_style = axis_text_style(category_axis.label_emphasis, text);
    // A deleted value axis draws no labels, so that its text sets nothing. Labels set to none
    // keep their text, whose line counts the axis' units.
    let (value_size, font, value_style) = if forms.value_labels == ValueLabels::Deleted {
        (size, cat_font.clone(), category_style)
    } else {
        (
            text.size(value_axis.label_size),
            text.font(value_axis.label_font.clone()),
            axis_text_style(value_axis.label_emphasis, text),
        )
    };
    let category_font = (cat_font != font).then_some(cat_font);
    let category_complex_font = text.complex_font(category_axis.label_complex_font.clone());
    let titled_group = rules.draws_axis_titles() && supports_axis_titles(group);
    let mut warnings = Warnings::new();
    let titles = axis_titles(
        (category_axis.title.take(), value_axis.title.take()),
        titled_group,
        text,
        &mut warnings,
    );
    let unit_label = drawn_unit_label(
        &mut value_axis,
        titled_group && !forms.value_labels.absent(),
        text,
        &mut warnings,
    );
    let series_axis = resolve_series_axis(
        doc,
        raw_series_axis,
        (text, axis_lines, style),
        &mut warnings,
    );
    let axis_text = AxisText {
        size,
        value_size,
        font,
        category_font,
        category_complex_font,
        text_size: text.size(None),
        text_font: text.font(None),
        styles: AxisStyles {
            category: category_style,
            value: value_style,
        },
        forms,
        titles: Warned::new(titles, warnings),
        unit_label,
        series_axis,
    };
    apply_group_axis_settings(group, &category_axis, &value_axis);
    Ok((category_axis, value_axis, secondary_axes, axis_text))
}

fn axis_text_style(emphasis: Emphasis, text: &ChartText) -> AxisTextStyle {
    let (bold, italic) = emphasis.drawn(text.bold);
    AxisTextStyle {
        bold,
        italic,
        caps: emphasis.capitals(text.caps),
    }
}

/// Adopts the chart style's default line on `<c:floor>` when a 3-D chart omits `<c:floor/c:spPr>`
/// or `<a:ln>` under an active style look.
fn resolve_3d_floor_default_line(
    doc: &Document,
    group: &mut ChartGroup,
    (axis_lines, style): (bool, StyleLineMode),
    warnings: &mut Warnings<DrawingMlWarning>,
) {
    let [floor, _, _] = match group {
        ChartGroup::Columns3D { walls, .. } => walls.as_mut(),
        ChartGroup::Scene3D(scene) => scene.walls.as_mut(),
        _ => return,
    };
    let adopt = std::mem::take(&mut floor.default_line);
    if adopt && floor.line.is_none() && axis_lines && style != StyleLineMode::None {
        let look = ElementLook::bare().drawn_tinted(
            doc,
            style,
            (Geometry::Line, None),
            CHART_STYLE_LINE_TINT,
        );
        warnings.extend(look.warnings, std::convert::identity);
        floor.line = Some(look.value);
    }
}

/// Resolves a parsed `<c:serAx>` axis into a drawn [`SeriesAxis`].
fn resolve_series_axis(
    doc: &Document,
    ser: Option<Axis>,
    (text, axis_lines, style): (&ChartText, bool, StyleLineMode),
    warnings: &mut Warnings<f_office_drawingml::Warning>,
) -> Option<Box<SeriesAxis>> {
    let ser = ser?;
    let (bold, italic) = ser.label_emphasis.drawn(text.bold);
    warnings.extend(ser.label_fill.warnings, std::convert::identity);
    let (ser_line, ser_ticks) = shown_axis_line(ser.deleted, ser.line, ser.tick_marks);
    let line = if axis_lines {
        let look = ser_line.drawn_tinted(doc, style, (Geometry::Line, None), CHART_STYLE_LINE_TINT);
        warnings.extend(look.warnings, std::convert::identity);
        look.value
    } else {
        ShapeLook::plain(Geometry::Line, None, None)
    };
    Some(Box::new(SeriesAxis {
        hidden: ser.deleted || ser.labels == LabelPosition::None,
        label_size: text.size(ser.label_size),
        font: text.font(ser.label_font),
        style: AxisTextStyle {
            bold,
            italic,
            caps: ser.label_emphasis.capitals(text.caps),
        },
        label_fill: ser.label_fill.value,
        line,
        ticks: if axis_lines {
            ser_ticks
        } else {
            AxisTicks::NONE
        },
    }))
}

fn supports_axis_titles(group: &ChartGroup) -> bool {
    matches!(
        group,
        ChartGroup::Columns { .. }
            | ChartGroup::Bars { .. }
            | ChartGroup::Lines { .. }
            | ChartGroup::Areas { .. }
            | ChartGroup::Scatter { .. }
            | ChartGroup::Bubble(_)
            | ChartGroup::Radar(_)
            | ChartGroup::Combo { .. }
    )
}

/// The unit label of the value axis `axis` in a form that F-Office draws, in a chart whose text
/// is `text`, with the warnings of its fills added to `warnings`: a label that reads upward
/// with an automatic layout ([`OwnTitle::unit_label`]) of a value axis that stands at the plot
/// area's left and shows its labels in a group whose axis titles the target draws (`titled`);
/// `None` without a label or for one in another form.
fn drawn_unit_label(
    axis: &mut Axis,
    titled: bool,
    text: &ChartText,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Option<Box<AxisTitle>> {
    let label = axis.unit_label.take()?;
    if !titled || axis.place != Some(AxisPlace::Left) {
        return None;
    }
    label.unit_label(text, warnings).map(Box::new)
}

/// Validates a value axis' scale bounds, orientation, and major unit.
fn check_value_scale(axis: &Axis, allow_extended: bool) -> Result<(), ChartReason> {
    let scaling = &axis.scaling;
    let min_log_base = Decimal {
        digits: 2,
        exponent: 0,
    };
    let max_log_base = Decimal {
        digits: f_office_units::scale::THOUSANDTHS,
        exponent: 0,
    };
    let valid_log = match scaling.log_base {
        None => true,
        Some(base) => {
            allow_extended
                && base >= min_log_base
                && base <= max_log_base
                && scaling.min.is_none_or(Decimal::is_positive)
                && scaling.max.is_none_or(Decimal::is_positive)
        }
    };
    let valid_orientation = scaling.orientation == Orientation::MinMax
        || (allow_extended && scaling.orientation == Orientation::MaxMin);
    meets([(
        valid_log
            && valid_orientation
            && axis.major_unit.is_none_or(Decimal::is_positive)
            && axis.minor_unit.is_none_or(Decimal::is_positive)
            && scaling
                .min
                .zip(scaling.max)
                .is_none_or(|(min, max)| min < max),
        ChartReason::ValueScale,
    )])
}

/// Resolves the 4 axes of a combination chart with a secondary right value axis: primary
/// `(catAx/dateAx b, valAx l)` and secondary `(deleted catAx/dateAx b/t, valAx r)`. One group
/// stands on each pair: the second group, whose axes are `line_ax_ids`, on the secondary pair, or
/// the columns when `bars_on_secondary` is set.
#[allow(clippy::type_complexity)]
fn combo_secondary_axes(
    axes: Vec<Axis>,
    (line_ax_ids, bars_on_secondary): (&[String], bool),
    cat_ctx: (bool, bool, PlotRules),
) -> Result<(Axis, Axis, Option<(Axis, Axis)>), ChartReason> {
    let (mut pri_cat, mut pri_val, mut sec_cat, mut sec_val) = (None, None, None, None);
    for axis in axes {
        if is_category_axis(&axis, cat_ctx) {
            match (axis.place, axis.deleted) {
                (Some(AxisPlace::Bottom), false) if pri_cat.is_none() => pri_cat = Some(axis),
                (Some(AxisPlace::Bottom | AxisPlace::Top), true) if sec_cat.is_none() => {
                    sec_cat = Some(axis);
                }
                _ => return Err(ChartReason::Axes),
            }
            continue;
        }
        match (axis.kind, axis.place) {
            (AxisKind::Value, Some(AxisPlace::Left)) if pri_val.is_none() => pri_val = Some(axis),
            (AxisKind::Value, Some(AxisPlace::Right)) if sec_val.is_none() => sec_val = Some(axis),
            _ => return Err(ChartReason::Axes),
        }
    }
    let (Some(pri_cat), Some(pri_val), Some(sec_cat), Some(sec_val)) =
        (pri_cat, pri_val, sec_cat, sec_val)
    else {
        return Err(ChartReason::Axes);
    };
    let line_uses_sec = sec_val
        .id
        .as_ref()
        .is_some_and(|id| line_ax_ids.iter().any(|ref_id| ref_id == id));
    if line_uses_sec == bars_on_secondary || sec_val.minor_gridlines.is_some() {
        return Err(ChartReason::Axes);
    }
    Ok((pri_cat, pri_val, Some((sec_cat, sec_val))))
}

/// Reads all `<c:axId val="..."/>` identifiers referenced by a chart group node.
fn axis_ids_of(doc: &Document, node: NodeId) -> Vec<String> {
    doc.child_elements(node)
        .filter(|&n| doc.is(n, C, "axId"))
        .filter_map(|n| doc.attribute(n, None, "val").map(str::to_owned))
        .collect()
}

/// Builds a [`SecondaryValueAxis`] from the optional parsed secondary `(catAx, valAx)` pair.
fn build_secondary_axis(
    doc: &Document,
    sec: Option<(Axis, Axis)>,
    (group, series): (&ChartGroup, &[ChartSeries]),
    (text, rules, axis_lines, style): (&ChartText, PlotRules, bool, StyleLineMode),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Result<Option<Box<SecondaryValueAxis>>, ChartReason> {
    let Some((sec_cat, sec)) = sec else {
        return Ok(None);
    };
    let labels_hidden = sec.deleted || sec.labels == LabelPosition::None;
    if !labels_hidden && sec.labels != LabelPosition::NextTo {
        return Err(ChartReason::AxisNotShown);
    }
    let format = value_format(group, (&sec, Some(true)), series, rules)
        .ok_or(ChartReason::OtherNumberFormat)?;
    let scale = sec.set_scale();
    let (sec_line, sec_ticks) = shown_axis_line(sec.deleted, sec.line, sec.tick_marks);
    let line = if axis_lines {
        let drawn = sec_line.drawn(doc, style, (Geometry::Line, None));
        warnings.extend(drawn.warnings, std::convert::identity);
        drawn.value
    } else {
        ShapeLook::plain(Geometry::Line, None, None)
    };
    let gridlines = sec.gridlines.map(|grid| {
        let drawn = grid.drawn(doc, style, (Geometry::Line, None));
        warnings.extend(drawn.warnings, std::convert::identity);
        drawn.value
    });
    let category_crossing = match sec_cat.crosses {
        Crossing::Min => CategoryCrossing::Min,
        Crossing::Max => CategoryCrossing::Max,
        Crossing::At(Some(at)) => CategoryCrossing::At(at),
        Crossing::AutoZero | Crossing::At(None) => CategoryCrossing::AutoZero,
    };
    let title = match sec.title {
        None => None,
        Some(_) if !rules.draws_axis_titles() || sec.deleted => {
            return Err(ChartReason::AxisTitle);
        }
        Some(own) => Some(
            own.secondary_axis_title(text, warnings)
                .ok_or(ChartReason::AxisTitle)?,
        ),
    };
    let unit_label = if rules.draws_axis_titles() && !sec.deleted {
        sec.unit_label
            .and_then(|label| label.unit_label(text, warnings))
            .map(Box::new)
    } else {
        None
    };
    let (bold, italic) = sec.label_emphasis.drawn(text.bold);
    warnings.extend(sec.label_fill.warnings, std::convert::identity);
    Ok(Some(Box::new(SecondaryValueAxis {
        scale,
        format,
        label_size: text.size(sec.label_size),
        font: text.font(sec.label_font),
        style: AxisTextStyle {
            bold,
            italic,
            caps: sec.label_emphasis.capitals(text.caps),
        },
        label_fill: sec.label_fill.value,
        line,
        ticks: if axis_lines {
            sec_ticks
        } else {
            AxisTicks::NONE
        },
        labels_hidden,
        display_units: sec.display_units,
        title,
        unit_label,
        gridlines,
        category_crossing,
    })))
}

/// The line and tick marks of an axis, omitted when the axis is deleted (`c:delete val="1"`).
fn shown_axis_line(deleted: bool, line: ElementLook, ticks: AxisTicks) -> (ElementLook, AxisTicks) {
    if deleted {
        (ElementLook::none(), AxisTicks::NONE)
    } else {
        (line, ticks)
    }
}

/// Resolves how a chart's value axis (and optional secondary value axis) sets
/// `<c:crossBetween>` at the category axis' start and end edges.
fn category_cross(
    group: &ChartGroup,
    value: &Axis,
    secondary: Option<&Axis>,
    rules: PlotRules,
) -> CategoryCross {
    if !rules.draws_style_look() {
        return CategoryCross::default();
    }
    let default_mid = match group {
        ChartGroup::Areas { .. } => true,
        ChartGroup::Lines { .. } | ChartGroup::Columns { .. } | ChartGroup::Combo { .. } => false,
        ChartGroup::Bars { .. }
        | ChartGroup::Columns3D { .. }
        | ChartGroup::Scene3D(_)
        | ChartGroup::Scatter { .. }
        | ChartGroup::Bubble(_)
        | ChartGroup::Pie { .. }
        | ChartGroup::Doughnut { .. }
        | ChartGroup::OfPie(_)
        | ChartGroup::Radar(_) => return CategoryCross::default(),
    };
    let start_mid = value.cross_between.unwrap_or(default_mid);
    let end_mid = secondary.map_or(start_mid, |sec| sec.cross_between.unwrap_or(default_mid));
    CategoryCross { start_mid, end_mid }
}

/// The forms of a drawn case's axes `category` and `value` in its group `group` under the plot
/// rules `rules`, or [`ChartReason::AxisNotShown`] for an axis that is deleted or whose labels
/// stand elsewhere than next to it, besides deleted or `none`-labeled axes under
/// [`PlotRules::draws_deleted_axis`] and `low` category labels under
/// [`PlotRules::draws_low_labels`].
fn resolved_value_labels(
    value: &Axis,
    place: LabelPosition,
    (allow_hidden, allow_edges): (bool, bool),
) -> ValueLabels {
    if !allow_hidden {
        return ValueLabels::Shown;
    }
    match (value.deleted, place) {
        (true, _) => ValueLabels::Deleted,
        (false, LabelPosition::None) => ValueLabels::Hidden,
        (false, LabelPosition::Low) if allow_edges => ValueLabels::Low,
        (false, LabelPosition::High) if allow_edges => ValueLabels::High,
        (false, _) => ValueLabels::Shown,
    }
}

fn axis_forms(
    (category, value, secondary): (&Axis, &Axis, Option<&Axis>),
    group: &ChartGroup,
    rules: PlotRules,
) -> Result<AxisForms, ChartReason> {
    let allow_hidden = rules.draws_deleted_axis();
    let is_2d_category = matches!(
        group,
        ChartGroup::Columns { .. }
            | ChartGroup::Bars { .. }
            | ChartGroup::Lines { .. }
            | ChartGroup::Areas { .. }
            | ChartGroup::Scatter { .. }
            | ChartGroup::Bubble(_)
            | ChartGroup::Combo { .. }
    );
    let allow_edges = is_2d_category && rules.draws_low_labels();
    let reversed = category.is_reversed()
        && rules.draws_style_look()
        && !matches!(group, ChartGroup::Scatter { .. } | ChartGroup::Bubble(_))
        && !group.is_3d();
    // In a flat chart of vertical values with two axes, a reversed axis exchanges the ends that
    // the other axis' labels name.
    let upright = allow_edges && secondary.is_none() && !matches!(group, ChartGroup::Bars { .. });
    let value_place = (value.labels).beside(upright && category.is_reversed());
    let category_place = (category.labels).beside(upright && value.is_reversed());
    let forms = AxisForms {
        value_labels: resolved_value_labels(value, value_place, (allow_hidden, allow_edges)),
        category_hidden: (category.deleted || category.labels == LabelPosition::None)
            && allow_hidden,
        low_labels: !category.deleted
            && category_place == LabelPosition::Low
            && (is_2d_category || group.is_3d())
            && rules.draws_low_labels(),
        high_labels: !category.deleted && category_place == LabelPosition::High && allow_edges,
        category_label_skip: category.label_skip,
        category_kind: CategoryKind::Other,
        category_rotation: category.label_turn.rotation,
        category_turned_by: category.label_turn.by,
        category_label_offset: category.label_offset,
        category_order: if reversed {
            CategoryOrder::Reversed
        } else {
            CategoryOrder::Normal
        },
        category_cross: category_cross(group, value, secondary, rules),
    };
    let category_shown = forms.category_hidden
        || (!category.deleted
            && (category.labels == LabelPosition::NextTo || forms.low_labels || forms.high_labels));
    let value_shown = forms.value_labels.absent()
        || (!value.deleted
            && (value.labels == LabelPosition::NextTo
                || matches!(group, ChartGroup::Radar(_))
                || matches!(forms.value_labels, ValueLabels::Low | ValueLabels::High)));
    meets([(category_shown && value_shown, ChartReason::AxisNotShown)])?;
    Ok(forms)
}

/// The x axis and the value axis of a scatter group's `axes`: its two value axes, the one below
/// the plot area (`c:axPos val="b"`) and the one at its left (`l`), or why not: another set of
/// axes, an x axis that draws minor gridlines, or one with an unsupported scale (negative
/// minimum, logarithm, inverted orientation, or non-positive unit).
fn x_and_y(axes: Vec<Axis>, rules: PlotRules) -> Result<(Axis, Axis), ChartReason> {
    let [first, second] = <[Axis; 2]>::try_from(axes).map_err(|_| ChartReason::ScatterAxes)?;
    let (x, y) = match (first.place, second.place) {
        (Some(AxisPlace::Bottom), Some(AxisPlace::Left)) => (first, second),
        (Some(AxisPlace::Left), Some(AxisPlace::Bottom)) => (second, first),
        _ => return Err(ChartReason::ScatterAxes),
    };
    meets([
        (
            x.kind == AxisKind::Value && y.kind == AxisKind::Value,
            ChartReason::ScatterAxes,
        ),
        (
            x.minor_gridlines.is_none() || rules.draws_style_look(),
            ChartReason::XGridlines,
        ),
    ])?;
    check_value_scale(&x, rules.draws_style_look())?;
    Ok((x, y))
}

/// Whether `axis` acts as a category axis: `<c:catAx>` always, an unscaled `minMax` `<c:dateAx>`
/// when the series carry string/multi-level categories (`text_categories`), or a serial numeric
/// `<c:dateAx>` when `numeric_categories` holds under `rules`.
fn is_category_axis(
    axis: &Axis,
    (text_categories, numeric_categories, rules): (bool, bool, PlotRules),
) -> bool {
    match axis.kind {
        AxisKind::Category => true,
        AxisKind::Date => {
            (text_categories
                && axis.scaling.min.is_none()
                && axis.scaling.max.is_none()
                && axis.scaling.log_base.is_none()
                && axis.scaling.orientation == Orientation::MinMax)
                || date_axis::is_numeric_date_axis(axis, numeric_categories, rules)
        }
        AxisKind::Value | AxisKind::Series => false,
    }
}

/// The one category axis (`catAx` or supported `dateAx`), the one value axis, and an optional
/// series depth axis (`serAx`) of `axes`, or `None` when it has another number of any kind.
fn category_value_and_series(
    axes: Vec<Axis>,
    cat_ctx: (bool, bool, PlotRules),
) -> Option<(Axis, Axis, Option<Axis>)> {
    let (mut category, mut value, mut series) = (None, None, None);
    for axis in axes {
        let slot = if is_category_axis(&axis, cat_ctx) {
            &mut category
        } else if axis.kind == AxisKind::Value {
            &mut value
        } else if axis.kind == AxisKind::Series {
            &mut series
        } else {
            continue;
        };
        if slot.replace(axis).is_some() {
            return None;
        }
    }
    Some((category?, value?, series))
}

/// The line of a chart element (`a:ln` of its `c:spPr`), as a shape whose geometry is a line,
/// with the warnings of its reading, and whether the element has properties.
fn line_look(doc: &Document, node: NodeId) -> ElementLook {
    let mut warnings = Warnings::new();
    let props = doc.child(node, C, "spPr");
    let look = ShapeLook::read_line(doc, props, &mut warnings);
    ElementLook {
        look: Warned::new(look, warnings),
        source: ElementSource::Props(props),
        extra_warnings: Warnings::new(),
    }
}

/// The `val` attribute of a child of `node`, such as `c:barDir`.
fn value<'a>(doc: &'a Document, node: NodeId, name: &str) -> Option<&'a str> {
    doc.child(node, C, name)
        .and_then(|child| doc.attribute(child, None, "val"))
}

/// The case of the `val` attribute of the child `name` of `node`, such as `c:legendPos`, as
/// the simple type's table `table` reads it: `None` when the child or its value is missing,
/// and when the value is no name of the type, with a warning that it counts as missing.
fn val_case<T: Clone>(
    reader: &mut PartReader,
    node: NodeId,
    name: &str,
    table: &'static Values<T>,
) -> Option<T> {
    let child = reader.doc.child(node, C, name)?;
    reader.enumeration_in(child, (None, "val"), table)
}

/// The `val` attribute of the child `name` of `node`, such as `c:gapWidth`, read by `parse`: a
/// value that does not read counts as missing, with a warning.
fn read_value<T>(
    reader: &mut PartReader,
    node: NodeId,
    name: &str,
    parse: impl FnOnce(&str) -> Option<T>,
) -> Option<T> {
    let child = reader.doc.child(node, C, name)?;
    reader.or_missing_in(child, (None, "val"), parse)
}

/// The name of a series (`c:tx`): the first cached point of its cell reference
/// (`c:strRef/c:strCache`), or its own text (`c:v`).
fn series_name(doc: &Document, ser: NodeId) -> Option<String> {
    let tx = doc.child(ser, C, "tx")?;
    let value = match doc.child(tx, C, "strRef") {
        Some(reference) => {
            let cache = doc.child(reference, C, "strCache")?;
            let point = doc
                .child_elements(cache)
                .find(|&n| doc.is(n, C, "pt") && doc.attribute(n, None, "idx") == Some("0"))?;
            doc.child(point, C, "v")?
        }
        None => doc.child(tx, C, "v")?,
    };
    Some(doc.text_content(value))
}

/// A count or an index of a chart's points (`xsd:unsignedInt`), as [`f_office_drawingml::integer`]
/// reads it.
fn point_number(value: &str) -> Option<usize> {
    usize::try_from(f_office_drawingml::integer(value)?).ok()
}
/// Whether the group of `group` that stands on the secondary value axis when `secondary` is
/// `Some(true)`, on the primary one when it is `Some(false)`, or any group when it is `None`,
/// draws shares of 100%.
fn draws_shares(group: &ChartGroup, secondary: Option<bool>) -> bool {
    let first = group.stacking().or_else(|| group.line_stacking());
    let drawn = match secondary {
        None => [first, group.line_stacking()],
        Some(own) if own == group.bars_on_secondary() => [first, None],
        Some(_) => [None, group.secondary_line_stacking()],
    };
    drawn.contains(&Some(BarStacking::PercentStacked))
}

/// The label format of the primary value axis `axis` of the drawn chart `drawn`, which has a
/// secondary one when `paired` is set ([`value_format`]).
fn primary_format(
    drawn: &DrawnGroup,
    axis: &Axis,
    paired: bool,
    rules: PlotRules,
) -> Option<LabelFormat> {
    let side = paired.then_some(false);
    value_format(&drawn.group, (axis, side), &drawn.series, rules)
}

/// The label format of the value axis `axis` of a chart whose series are `series` under `rules`:
/// the axis' own, else the cache format of the first series that stands on it (or General
/// without series), or `None` when the target does not write the format. `secondary` says which
/// value axis of a chart with two it is, and is `None` in a chart with one.
fn value_format(
    group: &ChartGroup,
    (axis, secondary): (&Axis, Option<bool>),
    series: &[ChartSeries],
    rules: PlotRules,
) -> Option<LabelFormat> {
    let place = LabelPlace::ValueAxis;
    if let Some(own) = &axis.own_format {
        return own.decided(rules, place);
    }
    let percent_format = draws_shares(group, secondary)
        .then(|| FormatCode("0%".to_owned()).decided(rules, place))
        .flatten();
    let own_series = secondary.map_or(series, |own| group.axis_series(series, own));
    match own_series.first().map(ChartSeries::axis_format) {
        None => percent_format.or_else(|| FormatCode::general().decided(rules, place)),
        Some(first) if first.is_general() => percent_format.or_else(|| first.decided(rules, place)),
        Some(first) => first.decided(rules, place),
    }
}

/// The number format code that an axis sets for its labels (`c:numFmt`), or `None` when it sets
/// none or takes the source's (`sourceLinked` on). A format without its format code gives an
/// empty code, which no target writes.
fn own_format(doc: &Document, axis: NodeId) -> Option<FormatCode> {
    let format = doc.child(axis, C, "numFmt")?;
    let linked = doc
        .attribute(format, None, "sourceLinked")
        .and_then(crate::on_off::read)
        .unwrap_or(false);
    if linked {
        return None;
    }
    Some(FormatCode(
        doc.attribute(format, None, "formatCode")
            .unwrap_or_default()
            .to_owned(),
    ))
}

/// The numeric data container (`c:numRef/c:numCache` or `c:numLit`) of child `values` of `ser`.
fn numeric_data_node(doc: &Document, ser: NodeId, values: &str) -> Option<NodeId> {
    let val = doc.child(ser, C, values)?;
    doc.child(val, C, "numRef")
        .and_then(|num| doc.child(num, C, "numCache"))
        .or_else(|| doc.child(val, C, "numLit"))
}

/// The format code of a series' numeric values (`c:formatCode` of the `c:numCache` or `c:numLit`
/// of its child `values`, such as `c:val`): General without one. Only line breaks are trimmed so
/// trailing literal spaces (such as `0.0\ \ `) stay intact.
fn cache_format(doc: &Document, ser: NodeId, values: &str) -> FormatCode {
    numeric_data_node(doc, ser, values)
        .and_then(|cache| doc.child(cache, C, "formatCode"))
        .map_or_else(FormatCode::general, |code| {
            FormatCode(doc.text_content(code).trim_matches(['\r', '\n']).to_owned())
        })
}

/// Sparse per-point `<c:pt idx="..." formatCode="...">` overrides inside a series' `<c:numCache>`
/// or `<c:numLit>` whose format code is non-empty and differs from the header `base`.
fn cache_point_formats(
    doc: &Document,
    ser: NodeId,
    values: &str,
    base: &FormatCode,
) -> Vec<(usize, FormatCode)> {
    let Some(cache) = numeric_data_node(doc, ser, values) else {
        return Vec::new();
    };
    doc.child_elements(cache)
        .filter(|&n| doc.is(n, C, "pt"))
        .filter_map(|pt| {
            let idx = doc.attribute(pt, None, "idx").and_then(point_number)?;
            let code = doc
                .attribute(pt, None, "formatCode")?
                .trim_matches(['\r', '\n']);
            (!code.is_empty() && code != base.0).then(|| (idx, FormatCode(code.to_owned())))
        })
        .collect()
}

/// The numeric values of a series (`c:numRef/c:numCache` or `c:numLit` of its child `values`, such
/// as `c:val`, `c:xVal`, or `c:yVal`), as [`CachedValues`] tells them apart.
fn cached_values(reader: &mut PartReader, ser: NodeId, values: &str) -> CachedValues {
    let doc = reader.doc;
    let Some(val) = doc.child(ser, C, values) else {
        return CachedValues::Unread;
    };
    let cache = if let Some(reference) = doc.child(val, C, "numRef") {
        let Some(cache) = doc.child(reference, C, "numCache") else {
            return CachedValues::Uncached;
        };
        cache
    } else if let Some(literal) = doc.child(val, C, "numLit") {
        literal
    } else {
        return CachedValues::Unread;
    };
    cached_points(reader, cache, Decimal::parse).map_or(CachedValues::Unread, CachedValues::Points)
}

/// The categories of a series (`c:cat`): string points (`c:strRef/c:strCache` or `c:strLit`),
/// numeric points (`c:numRef/c:numCache` or `c:numLit` with their `c:formatCode`),
/// [`CategoryCache::Omitted`] without `c:cat`, or [`CategoryCache::Other`] for multi-level,
/// uncached, or unreadable categories.
fn category_texts(reader: &mut PartReader, ser: NodeId) -> CategoryCache {
    let doc = reader.doc;
    let Some(categories) = doc.child(ser, C, "cat") else {
        return CategoryCache::Omitted;
    };
    if let Some(cache) = doc
        .child(categories, C, "strRef")
        .and_then(|reference| doc.child(reference, C, "strCache"))
        .or_else(|| doc.child(categories, C, "strLit"))
    {
        return cached_points(reader, cache, |text| Some(text.to_owned()))
            .map_or(CategoryCache::Other, CategoryCache::Strings);
    }
    if let Some(cache) = doc
        .child(categories, C, "numRef")
        .and_then(|reference| doc.child(reference, C, "numCache"))
        .or_else(|| doc.child(categories, C, "numLit"))
    {
        let format = doc
            .child(cache, C, "formatCode")
            .map_or_else(FormatCode::general, |code| {
                FormatCode(doc.text_content(code).trim_matches(['\r', '\n']).to_owned())
            });
        return cached_points(reader, cache, Decimal::parse).map_or(
            CategoryCache::Other,
            |points| CategoryCache::Numbers { format, points },
        );
    }
    if let Some(cache) = doc
        .child(categories, C, "multiLvlStrRef")
        .and_then(|reference| doc.child(reference, C, "multiLvlStrCache"))
    {
        return read_multi_lvl_cache(reader, cache).map_or(CategoryCache::Other, |mut levels| {
            if levels.len() == 1 {
                CategoryCache::Strings(levels.pop().unwrap_or_default())
            } else {
                CategoryCache::MultiLevel(levels)
            }
        });
    }
    CategoryCache::Other
}

/// Reads `<c:pt idx="..."><c:v>...</c:v></c:pt>` children of `parent` into a vector of `count`
/// points parsed by `parse`.
fn read_pt_elements<T: Clone>(
    reader: &mut PartReader,
    parent: NodeId,
    count: usize,
    parse: &impl Fn(&str) -> Option<T>,
) -> Option<Vec<Option<T>>> {
    let doc = reader.doc;
    let mut values = vec![None; count];
    for point in doc.child_elements(parent).filter(|&n| doc.is(n, C, "pt")) {
        let index = reader.or_missing_in(point, (None, "idx"), point_number)?;
        let text = doc.child(point, C, "v").map(|v| doc.text_content(v))?;
        *values.get_mut(index)? = Some(parse(&text)?);
    }
    Some(values)
}

/// Reads `<c:multiLvlStrCache>` into a list of levels ordered innermost (`lvl[0]`) to outermost.
fn read_multi_lvl_cache(
    reader: &mut PartReader,
    cache: NodeId,
) -> Option<Vec<Vec<Option<String>>>> {
    let doc = reader.doc;
    let points = read_value(reader, cache, "ptCount", point_number)?;
    if points > MAX_CHART_POINTS {
        return None;
    }
    let parse_str = |text: &str| Some(text.to_owned());
    let mut levels = Vec::new();
    for lvl in doc.child_elements(cache).filter(|&n| doc.is(n, C, "lvl")) {
        levels.push(read_pt_elements(reader, lvl, points, &parse_str)?);
    }
    (!levels.is_empty()).then_some(levels)
}

/// The points of a cache of a chart's data (`c:numCache`, `c:strCache` or their literal forms),
/// each read with `parse`, one for each index below the cache's count, `None` at an index
/// without a point (a blank point); `None` for a cache without a count, a count above
/// [`MAX_CHART_POINTS`], or a point whose index or value does not read.
fn cached_points<T: Clone>(
    reader: &mut PartReader,
    cache: NodeId,
    parse: impl Fn(&str) -> Option<T>,
) -> Option<Vec<Option<T>>> {
    let points = read_value(reader, cache, "ptCount", point_number)?;
    // The count sets the size of the vector, so a count above the limit gives no points.
    if points > MAX_CHART_POINTS {
        return None;
    }
    read_pt_elements(reader, cache, points, &parse)
}

/// The values of a series as its part caches them (`c:numCache` of its `c:val`, or of another
/// values element such as `c:yVal`).
#[derive(Clone, Debug, PartialEq, Eq)]
enum CachedValues {
    /// A value for each index below the cache's count, `None` at an index whose point the cache
    /// leaves out (a blank point), as [`cached_points`] reads them.
    Points(Vec<Option<Decimal>>),
    /// A reference without a cache (`c:numRef` without `c:numCache`).
    Uncached,
    /// Values that F-Office does not read: no reference (such as values of the series' own,
    /// `c:numLit`), or a cache that [`cached_points`] does not read.
    Unread,
}

impl CachedValues {
    /// A value for each index below the cache's count, `None` at a blank point.
    fn points(self) -> Option<Vec<Option<Decimal>>> {
        match self {
            Self::Points(points) => Some(points),
            Self::Uncached | Self::Unread => None,
        }
    }

    /// The values when the cache holds one for each index below its count.
    fn full(&self) -> Option<Vec<Decimal>> {
        match self {
            Self::Points(points) => points.iter().copied().collect(),
            Self::Uncached | Self::Unread => None,
        }
    }

    /// The values of a drawn series in a chart that shows its blank points as `blanks`, one
    /// for each category, `None` at a blank point that draws nothing. On a target that draws
    /// blank points (`rules`, [`PlotRules::draws_blank_points`]), a blank point of a chart
    /// group that has them (`blank_group`, [`ChartGroup::has_blank_points`]) is a gap or the
    /// value zero; any other blank point, a series without a cache, a blank point that a line
    /// spans, and values that F-Office does not read give [`ChartReason::SeriesValues`].
    fn drawn(
        self,
        (blank_group, allow_span, blanks): (bool, bool, BlankPoints),
        rules: PlotRules,
    ) -> Result<Vec<Option<Decimal>>, ChartReason> {
        let points = match self {
            Self::Points(points) if points.iter().all(Option::is_some) => return Ok(points),
            Self::Points(points) => points,
            Self::Uncached | Self::Unread => return Err(ChartReason::SeriesValues),
        };
        if !rules.draws_blank_points() || !blank_group {
            return Err(ChartReason::SeriesValues);
        }
        match blanks {
            BlankPoints::Gap => Ok(points),
            BlankPoints::Zero => Ok(points
                .into_iter()
                .map(|point| Some(point.unwrap_or(Decimal::ZERO)))
                .collect()),
            BlankPoints::Span if allow_span => Ok(points),
            BlankPoints::Span => Err(ChartReason::SeriesValues),
        }
    }
}

/// How a chart shows the blank points of its series (`c:dispBlanksAs` of `c:chart`, ECMA-376
/// Part 1, 21.2.2.42).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlankPoints {
    /// `gap`: a blank point draws nothing.
    Gap,
    /// `zero`: a blank point draws as the value zero.
    Zero,
    /// `span`: a line joins the points beside a blank point.
    Span,
}

impl BlankPoints {
    /// How the chart `chart` (`c:chart`) shows its blank points: as its `c:dispBlanksAs` says,
    /// and as zero, the attribute's default, without the element or its value, or for a value
    /// that the schema does not name.
    fn read(doc: &Document, chart: NodeId) -> Self {
        match doc
            .child(chart, C, "dispBlanksAs")
            .and_then(|node| doc.attribute(node, None, "val"))
        {
            Some("gap") => Self::Gap,
            Some("span") => Self::Span,
            _ => Self::Zero,
        }
    }
}

/// The names of a drawn chart's categories from the texts of its first series' categories
/// `texts`, each `None` for a category whose text the cache leaves out: on a target that draws
/// blank points (`rules`, [`PlotRules::draws_blank_points`]), such a category takes an empty
/// name; elsewhere a chart with one has no names.
/// The first series' category cache for non-scatter chart groups (`None` for scatter charts).
fn first_categories(group: &ChartGroup, series: &[ChartSeries]) -> Option<CategoryCache> {
    if matches!(group, ChartGroup::Scatter { .. }) {
        return None;
    }
    series.first().map(|first| first.categories.clone())
}

/// Resolves `(category_names, category_levels)` for `cache` over `count` categories under `rules`.
fn category_names_and_levels(
    cache: Option<CategoryCache>,
    category_axis: &Axis,
    count: usize,
    rules: PlotRules,
) -> (Option<Vec<String>>, Option<CategoryLevels>) {
    if let Some(CategoryCache::MultiLevel(mut levels)) = cache {
        if !rules.draws_blank_points() || levels.len() < 2 {
            return (None, None);
        }
        for level in &mut levels {
            level.resize(count, None);
        }
        let Some(first) = levels.first() else {
            return (None, None);
        };
        let inner = first
            .iter()
            .map(|entry| entry.clone().unwrap_or_default())
            .collect();
        return (
            Some(inner),
            Some(CategoryLevels {
                levels,
                flattened: category_axis.no_multi_lvl_lbl,
            }),
        );
    }
    (
        category_names(cache, category_axis.own_format.as_ref(), count, rules),
        None,
    )
}

/// The category names drawn for `cache` over `count` categories under `rules`, using
/// `axis_own` (`c:catAx/c:numFmt` with `sourceLinked="0"`) over a numeric cache's own
/// `c:formatCode` when present. On a target that draws blank points, the chart has as many
/// categories as its values, whatever the names' count: a cache that counts fewer names gives
/// the categories beyond its count empty names, and the names beyond the categories are not
/// drawn.
fn category_names(
    cache: Option<CategoryCache>,
    axis_own: Option<&FormatCode>,
    count: usize,
    rules: PlotRules,
) -> Option<Vec<String>> {
    let mut names = match cache? {
        CategoryCache::Strings(texts) => string_category_names(texts, rules)?,
        CategoryCache::Numbers { format, points } => {
            let code = axis_own.unwrap_or(&format);
            let label_format = code.decided(rules, LabelPlace::CategoryAxis)?;
            numeric_category_names(points, &label_format, rules)?
        }
        CategoryCache::Omitted => {
            FormatCode::general().decided(rules, LabelPlace::CategoryAxis)?;
            (1..=count).map(|index| index.to_string()).collect()
        }
        CategoryCache::MultiLevel(_) | CategoryCache::Other => return None,
    };
    if rules.draws_blank_points() {
        names.resize(count, String::new());
    }
    (names.len() == count).then_some(names)
}

/// Resolves string category points into strings, turning blank points into empty strings when
/// `rules` draws blank points.
fn string_category_names(texts: Vec<Option<String>>, rules: PlotRules) -> Option<Vec<String>> {
    if rules.draws_blank_points() {
        Some(texts.into_iter().map(Option::unwrap_or_default).collect())
    } else {
        texts.into_iter().collect()
    }
}

/// Formats numeric category points with `format`, turning blank points into empty strings when
/// `rules` draws blank points and leaving out labels whose format sets a section color.
fn numeric_category_names(
    points: Vec<Option<Decimal>>,
    format: &LabelFormat,
    rules: PlotRules,
) -> Option<Vec<String>> {
    let blanks = rules.draws_blank_points();
    points
        .into_iter()
        .map(|point| match point {
            Some(value) => plain_written(&format.write(value)?),
            None if blanks => Some(String::new()),
            None => None,
        })
        .collect()
}

/// Flattens a `WrittenLabel` without a section color into plain text (mapping space-wide blanks
/// to ASCII spaces).
fn plain_written(written: &WrittenLabel) -> Option<String> {
    if written.color.is_some() {
        return None;
    }
    let mut out = String::new();
    for piece in &written.pieces {
        match piece {
            LabelPiece::Text(text) => out.push_str(text),
            LabelPiece::Blank(_) => out.push(' '),
        }
    }
    Some(out)
}

/// Explicit category label orientation from `<c:txPr><a:bodyPr rot="..." vert="..."/>`. The flow
/// `vert` counts beside a written `rot="0"`: Word turns labels of an automatic turn by another
/// rule.
fn text_rotation(doc: &Document, node: NodeId) -> LabelTurn {
    const DIAGONAL: i64 = -QUARTER_TURN / 2;
    const VERTICAL: i64 = -QUARTER_TURN;
    let body = doc
        .child(node, C, "txPr")
        .and_then(|tx| doc.child(tx, A, "bodyPr"));
    let rot = body_attribute(doc, body, "rot").and_then(f_office_drawingml::integer);
    let (rotation, by) = match (rot, body_attribute(doc, body, "vert")) {
        (Some(0), Some("eaVert")) => (CategoryRotation::Stacked, LabelTurnedBy::Flow),
        (Some(0), Some("vert")) => (CategoryRotation::Downward, LabelTurnedBy::Flow),
        (Some(0), Some("vert270")) => (CategoryRotation::Vertical, LabelTurnedBy::Flow),
        (Some(0), _) => (CategoryRotation::Upright, LabelTurnedBy::Rotation),
        (Some(DIAGONAL), _) => (CategoryRotation::Diagonal, LabelTurnedBy::Rotation),
        (Some(VERTICAL), _) => (CategoryRotation::Vertical, LabelTurnedBy::Rotation),
        (Some(QUARTER_TURN), _) => (CategoryRotation::Downward, LabelTurnedBy::Rotation),
        _ => (CategoryRotation::Auto, LabelTurnedBy::Rotation),
    };
    LabelTurn { rotation, by }
}

/// The attribute `name` of the text body `body` (`a:bodyPr`), or `None` without either.
fn body_attribute<'a>(doc: &'a Document, body: Option<NodeId>, name: &str) -> Option<&'a str> {
    doc.attribute(body?, None, name)
}

/// How an axis turns its labels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LabelTurn {
    /// The labels' orientation (`c:txPr/a:bodyPr/@rot` and `@vert`).
    rotation: CategoryRotation,
    /// What gives it.
    by: LabelTurnedBy,
}

/// The size of the text of a chart element (`a:defRPr sz` of its `c:txPr`), as written.
fn text_size(reader: &mut PartReader, node: NodeId) -> Option<Length> {
    default_run(reader.doc, node)
        .and_then(|run| reader.or_missing_in(run, (None, "sz"), f_office_drawingml::integer))
        .map(size_of_hundredths)
}

/// The size of DrawingML text that writes `hundredths` of a point (`sz`).
fn size_of_hundredths(hundredths: i64) -> Length {
    Length::from_units(hundredths.saturating_mul(Length::UNITS_PER_POINT / PERCENT))
}

/// The fill of the text of a chart element (`a:solidFill` of its `a:defRPr`), or `None` when it
/// sets none.
fn text_fill(doc: &Document, node: NodeId) -> Look<Option<DrawColor>> {
    let mut warnings = Warnings::new();
    let fill = default_run(doc, node)
        .and_then(|run| doc.child(run, A, "solidFill"))
        .and_then(|solid| DrawColor::read(doc, solid, &mut warnings));
    Warned::new(fill, warnings)
}

/// The font of the text of a chart element (`a:latin` of its `a:defRPr`).
fn text_font(doc: &Document, node: NodeId) -> Option<FontRef> {
    let latin = default_run(doc, node).and_then(|run| doc.child(run, A, "latin"))?;
    doc.attribute(latin, None, "typeface")
        .map(FontRef::of_typeface)
}

/// The face of the complex script text of a chart element (`a:cs` of its `a:defRPr`).
fn text_complex_font(doc: &Document, node: NodeId) -> Option<FontRef> {
    let complex = default_run(doc, node).and_then(|run| doc.child(run, A, "cs"))?;
    doc.attribute(complex, None, "typeface")
        .map(FontRef::of_typeface)
}

/// Reads an optional boolean attribute `name` on a default run properties element `run`.
fn run_flag(doc: &Document, run: Option<NodeId>, name: &str) -> Option<bool> {
    run.and_then(|r| doc.attribute(r, None, name))
        .map(f_office_drawingml::boolean)
}

/// The default run properties of a chart element's text (`c:txPr/a:p/a:pPr/a:defRPr`).
fn default_run(doc: &Document, node: NodeId) -> Option<NodeId> {
    let text = doc.child(node, C, "txPr")?;
    let paragraph = doc.child(text, A, "p")?;
    let props = doc.child(paragraph, A, "pPr")?;
    doc.child(props, A, "defRPr")
}

/// The chart's title: shown when the chart has a `c:title` and does not delete its automatic
/// title (`c:autoTitleDeleted`, read as [`Flag::is_on`] reads it), deleted when it deletes its
/// automatic title and has no `c:title`, the automatic title of a chart whose series are as
/// `automatic` says when it has neither, and else unknown. A shown title's lines are the
/// paragraphs of its own text (`c:rich`), or one line for an automatic title. `series` gives
/// the automatic title and the cached name of the chart's first series.
fn title(
    reader: &mut PartReader,
    chart: NodeId,
    series: (AutomaticTitle, Option<String>),
) -> TitleState {
    let doc = reader.doc;
    let deleted =
        Flag::of(doc, chart, "autoTitleDeleted").reads_on(reader.missing_chart_flags(), false);
    let (automatic, first_name) = series;
    let series = TitleSeries {
        automatic,
        first_name,
    };
    match doc.child(chart, C, "title") {
        None if deleted => TitleState::Deleted,
        None => TitleState::Automatic(automatic),
        Some(node) => TitleState::Shown(Box::new(shown_title(
            reader,
            node,
            OwnText::Placeholder(series),
        ))),
    }
}

/// A title (`c:title`) of a chart or an axis, or an axis' display unit label
/// (`c:dispUnitsLbl`): its lines, what its places write, its text, the
/// corner of its manual layout and its turn. F-Office does not draw the text of a title that
/// overlaps the plot area or whose manual layout gives no corner ([`ManualLayout::corner`]); a
/// title without text of its own (`c:tx`) has the text `placeholder`: the target's placeholder
/// for a chart's series, or none.
fn shown_title(reader: &mut PartReader, node: NodeId, placeholder: OwnText) -> OwnTitle {
    let doc = reader.doc;
    let rich = doc
        .child(node, C, "tx")
        .and_then(|tx| doc.child(tx, C, "rich"));
    let paragraphs: Vec<NodeId> = rich.map_or_default(|rich| {
        doc.child_elements(rich)
            .filter(|&n| doc.is(n, A, "p"))
            .collect()
    });
    let mut warnings = Warnings::new();
    let mut place = |props: Option<NodeId>| {
        props.map_or_default(|props| TitleProps::read(reader, props, &mut warnings))
    };
    let first_run = paragraphs
        .iter()
        .flat_map(|&p| doc.child_elements(p).filter(|&n| doc.is(n, A, "r")))
        .find_map(|r| doc.child(r, A, "rPr"));
    let paragraph_default = paragraphs
        .first()
        .and_then(|&p| doc.child(p, A, "pPr"))
        .and_then(|props| doc.child(props, A, "defRPr"));
    let mut para_place = place(paragraph_default);
    if rich.is_some() {
        para_place.kern = Some(rich_paragraph_kern(
            paragraph_default.is_some(),
            para_place.kern,
            KernedSize::Never,
        ));
    }
    let places = [place(first_run), para_place, place(default_run(doc, node))];
    let layout = doc
        .child(node, C, "layout")
        .and_then(|layout| doc.child(layout, C, "manualLayout"))
        .map(|manual| ManualLayout::read(reader, manual));
    let corner = layout.as_ref().and_then(|manual| {
        if matches!(placeholder, OwnText::Placeholder(_)) {
            manual.title_corner()
        } else {
            manual.corner()
        }
    });
    // A display unit label (`c:dispUnitsLbl`) has no overlay in its schema, so it has no
    // missing overlay to read either.
    let overlay = doc.is(node, C, "title")
        && Flag::of(doc, node, "overlay").reads_on(reader.missing_chart_flags(), false);
    let text = if layout.is_some() && corner.is_none() {
        OwnText::Undrawn
    } else if doc.child(node, C, "tx").is_none() {
        placeholder
    } else {
        title_lines(reader, node, &paragraphs, &places[2], places[1].kern)
            .unwrap_or(OwnText::Undrawn)
    };
    let line_count = match &text {
        OwnText::Lines(lines) => lines.len().max(1),
        OwnText::Styled(lines) => lines.len().max(1),
        OwnText::Placeholder(_) | OwnText::Undrawn => paragraphs.len().max(1),
    };
    OwnTitle {
        lines: line_count,
        places,
        text,
        corner,
        turn: TitleTurn::of(doc, node),
        overlay,
        warnings,
    }
}

/// The text of each line of the chart's own title `node` whose rich text has `paragraphs` and
/// whose own text properties write `own_default`: each paragraph's runs (splitting embedded
/// newlines and `<a:br/>` line-break elements into separate lines), or the cached text of its
/// reference (`c:strRef`). Returns [`OwnText::Lines`] when all runs share uniform resolved
/// properties, [`OwnText::Styled`] when runs differ in size, bold, italic, font, or fill, and
/// `None` for a title that F-Office does not draw (one without text of its own, or one whose
/// rich text holds an unsupported element such as a field).
fn title_lines(
    reader: &mut PartReader,
    node: NodeId,
    paragraphs: &[NodeId],
    own_default: &TitleProps,
    first_para_kern: Option<KernedSize>,
) -> Option<OwnText> {
    let doc = reader.doc;
    let tx = doc.child(node, C, "tx")?;
    if let Some(reference) = doc.child(tx, C, "strRef") {
        let cache = doc.child(reference, C, "strCache")?;
        let point = doc
            .child_elements(cache)
            .find(|&n| doc.is(n, C, "pt") && doc.attribute(n, None, "idx") == Some("0"))?;
        return Some(OwnText::Lines(vec![
            doc.text_content(doc.child(point, C, "v")?),
        ]));
    }
    doc.child(tx, C, "rich")?;
    let mut raw_lines = Vec::with_capacity(paragraphs.len());
    for &paragraph in paragraphs {
        read_paragraph_runs(
            reader,
            paragraph,
            own_default,
            first_para_kern,
            &mut raw_lines,
        )?;
    }
    if lines_are_uniform(&raw_lines) {
        let plain = raw_lines
            .into_iter()
            .map(|line| {
                line.runs
                    .into_iter()
                    .map(|run| run.text)
                    .collect::<String>()
            })
            .collect();
        Some(OwnText::Lines(plain))
    } else {
        Some(OwnText::Styled(raw_lines))
    }
}

/// Returns `true` when every run in `lines` shares the first run's resolved [`TitleProps`] with
/// no baseline shift, and every empty line's `default_size` agrees with that size (or is
/// omitted).
fn lines_are_uniform(lines: &[RawTitleLine]) -> bool {
    let Some(first) = lines
        .iter()
        .find_map(|line| line.runs.first().map(|r| &r.props))
    else {
        return true;
    };
    if first.baseline.unwrap_or(0) != 0 {
        return false;
    }
    lines.iter().all(|line| {
        line.runs.iter().all(|run| run.props == *first)
            && (!line.runs.is_empty()
                || line.default_size.is_none()
                || line.default_size == first.size)
    })
}

/// Default kerning threshold of a rich-text title paragraph: explicit `kern` on its `<a:defRPr>`
/// when present, else [`CHART_TITLE_KERN`] when `<a:defRPr>` is present, else `fallback` (the
/// first paragraph's default when a later paragraph omits `<a:defRPr>`, or [`KernedSize::Never`]
/// when the title has no paragraph `<a:defRPr>` — Word does not fall through to `<c:txPr>`).
fn rich_paragraph_kern(
    has_def_rpr: bool,
    def_rpr_kern: Option<KernedSize>,
    fallback: KernedSize,
) -> KernedSize {
    if has_def_rpr {
        def_rpr_kern.unwrap_or(KernedSize::From(CHART_TITLE_KERN))
    } else {
        fallback
    }
}

/// Reads the runs of title paragraph `paragraph` (inheriting `paragraph`'s `defRPr` and
/// `own_default`), splitting embedded `\n` and `<a:br/>` elements into separate
/// [`RawTitleLine`]s, or returns `None` when `paragraph` holds something other than runs, line
/// breaks, and paragraph properties.
fn read_paragraph_runs(
    reader: &mut PartReader,
    paragraph: NodeId,
    own_default: &TitleProps,
    first_para_kern: Option<KernedSize>,
    out: &mut Vec<RawTitleLine>,
) -> Option<()> {
    let doc = reader.doc;
    let mut warnings = Warnings::new();
    let raw_def_rpr = doc
        .child(paragraph, A, "pPr")
        .and_then(|props| doc.child(props, A, "defRPr"))
        .map(|props| TitleProps::read(reader, props, &mut warnings));
    let para_kern = rich_paragraph_kern(
        raw_def_rpr.is_some(),
        raw_def_rpr.as_ref().and_then(|props| props.kern),
        first_para_kern.unwrap_or(KernedSize::Never),
    );
    let mut para_default = raw_def_rpr.unwrap_or_default().or(own_default);
    para_default.kern = Some(para_kern);
    let default_size = para_default.size;
    let mut current = RawTitleLine {
        runs: Vec::new(),
        default_size,
    };
    for child in doc.child_elements(paragraph) {
        if doc.is(child, A, "r") {
            let props = doc
                .child(child, A, "rPr")
                .map_or_default(|props| TitleProps::read(reader, props, &mut warnings))
                .or(&para_default);
            let text = doc
                .child(child, A, "t")
                .map_or_default(|t| doc.text_content(t));
            push_split_run(&text, &props, default_size, &mut current, out);
        } else if doc.is(child, A, "br") {
            let br_size = doc
                .child(child, A, "rPr")
                .and_then(|props| TitleProps::read(reader, props, &mut warnings).size)
                .or(default_size);
            if current.runs.is_empty() && current.default_size.is_none() {
                current.default_size = br_size;
            }
            out.push(std::mem::replace(
                &mut current,
                RawTitleLine {
                    runs: Vec::new(),
                    default_size: br_size,
                },
            ));
        } else if !(doc.is(child, A, "pPr") || doc.is(child, A, "endParaRPr")) {
            return None;
        }
    }
    out.push(current);
    Some(())
}

/// Splits `text` on `\n` (stripping trailing `\r`), pushing completed lines into `out` and
/// leaving the trailing segment on `current`.
fn push_split_run(
    text: &str,
    props: &TitleProps,
    default_size: Option<Length>,
    current: &mut RawTitleLine,
    out: &mut Vec<RawTitleLine>,
) {
    let mut parts = text.split('\n');
    if let Some(first) = parts.next() {
        let piece = first.trim_end_matches('\r');
        if !piece.is_empty() {
            current.runs.push(RawTitleRun {
                text: piece.to_owned(),
                props: props.clone(),
            });
        }
    }
    for part in parts {
        out.push(std::mem::replace(
            current,
            RawTitleLine {
                runs: Vec::new(),
                default_size,
            },
        ));
        let piece = part.trim_end_matches('\r');
        if !piece.is_empty() {
            current.runs.push(RawTitleRun {
                text: piece.to_owned(),
                props: props.clone(),
            });
        }
    }
}

#[cfg(test)]
impl Columns {
    /// A chart of `series` over `categories` in the plain look, for the tests of layout: no
    /// gridlines, axis lines without a line, no tick marks, the minor font at 9 pt, a legend at
    /// the bottom and the automatic plot area, scale and crossings.
    pub(crate) fn plain(
        series: Vec<Series>,
        categories: usize,
        group: ChartGroup,
        title: Option<Title>,
    ) -> Self {
        Self {
            series,
            categories,
            group,
            title,
            legend: Some(LegendPlace::Bottom),
            legend_box: LegendBox::Automatic,
            legend_overlay: false,
            label_size: Length::from_units(9 * Length::UNITS_PER_POINT),
            legend_size: Length::from_units(9 * Length::UNITS_PER_POINT),
            value_label_size: Length::from_units(9 * Length::UNITS_PER_POINT),
            text_size: CHART_TEXT_SIZE,
            text_font: FontRef::MinorLatin,
            font: FontRef::MinorLatin,
            category_font: None,
            category_complex_font: None,
            axis_styles: AxisStyles::default(),
            gridlines: None,
            minor_gridlines: None,
            x_gridlines: None,
            x_minor_gridlines: None,
            axis: ShapeLook::plain(Geometry::Line, None, None),
            value_axis: ShapeLook::plain(Geometry::Line, None, None),
            ticks: ChartTicks::default(),
            plot_place: PlotPlace::Automatic,
            scale: SetScale::default(),
            category_crossing: Some(CategoryCrossing::AutoZero),
            value_crossing: ValueCrossing::Start,
            axis_titles: AxisTitles::NONE,
            value_format: Some(LabelFormat::all_digits()),
            x_format: None,
            category_names: None,
            category_levels: None,
            value_label_fill: None,
            category_label_fill: None,
            legend_font: FontRef::MinorLatin,
            legend_complex_font: None,
            legend_fill: None,
            legend_text: LegendText::default(),
            other_labels: false,
            axis_forms: AxisForms::default(),
            secondary_axis: None,
            data_table: None,
            display_units: None,
            unit_label: None,
            draw_unit_labels: false,
            plot_area_look: None,
            plot_area_picture: None,
            area_picture: None,
            legend_box_look: None,
            series_outlines: Vec::new(),
            series_inversions: Vec::new(),
            series_shadows: Vec::new(),
            series_bevels: Vec::new(),
            series_auto_fills: Vec::new(),
            style_fill_index: None,
            style_effect_index: None,
            series_error_bars: Vec::new(),
            series_trendlines: Vec::new(),
            backward_categories: 0,
            empty_date_slots: Vec::new(),
            date_major_ticks: Vec::new(),
            vary_points: None,
            span_blanks: BlankSpan::Gap,
            scatter_cross_between: ScatterCrossBetween::default(),
            series_axis: None,
        }
    }
}

mod bubble;
mod columns_3d;
mod date_axis;
mod error_bars;
pub(crate) mod inversions;
mod label_format;
mod of_pie;
pub(crate) mod picture_fill;
mod pie;
mod radar;
mod trendlines;
pub(crate) mod user_shapes;

pub use bubble::{BubbleGroup, BubbleSizeRepresents};
pub use of_pie::{OfPieGroup, OfPieSplit, OfPieType};
pub use picture_fill::PictureFill;
pub use radar::{RadarGroup, RadarStyle};

pub(crate) use columns_3d::{
    BarShape, ColumnView, Scene3DGroup, Scene3DKind, SeriesAxis, WallLook,
};
pub use error_bars::{ErrorBarType, ErrorBarValue, ErrorBars};
pub(crate) use pie::PieView;
#[cfg(test)]
pub(crate) use trendlines::TrendlineLabelLayout;
pub(crate) use trendlines::{Trendline, TrendlineLabel, TrendlineRichRun, TrendlineType};

pub use label_format::{LabelFormat, LabelPiece, LabelPlace, WrittenLabel};
pub(crate) use label_format::{all_digits, without_languages};

#[cfg(test)]
mod tests;
