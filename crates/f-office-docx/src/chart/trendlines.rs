//! Chart trendlines (`<c:trendline>`, ECMA-376 Part 1, 21.2.2.211) and trendline equation / R²
//! labels (`<c:trendlineLbl>`, 21.2.2.212): parsing and style resolution for 2-D Cartesian charts.

use f_office_drawingml::color::{DrawColor, SchemeSlot};
use f_office_drawingml::shape::{Geometry, ShapeLook};
use f_office_units::Length;
use f_office_units::scale::TENTHS;
use f_office_warnings::Warnings;
use f_office_xml::enumeration::{Values, own};
use f_office_xml::{Document, NodeId};

use super::{
    ChartGroup, ChartText, DataLabelBox, Decimal, ElementLook, Flag, LayoutMode, LineDash,
    ManualLayout, PRESET_DASHES, SeriesDash, StyleLineMode, line_look, read_label_box, read_value,
    size_of_hundredths, text_font, text_size, val_case,
};
use crate::ns::{A, C};
use crate::params::CHART_TRENDLINE_MAX_ORDER;
use crate::props::FontRef;
use crate::reader::PartReader;
use crate::reader::settings::PlotRules;
use crate::warnings::DrawingMlWarning;

/// Regression model of a chart trendline (`ST_TrendlineType`, ECMA-376 Part 1, 21.2.3.50).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrendlineType {
    /// Linear ordinary least squares `y = a*x + b` (`linear`, default).
    Linear,
    /// Polynomial ordinary least squares of degree `order` (`2..=6`, `poly`).
    Poly { order: u8 },
    /// Exponential fit `y = c * exp(b * x)` (`exp`).
    Exp,
    /// Logarithmic fit `y = c * ln(x) + b` (`log`).
    Log,
    /// Power fit `y = c * x^b` (`power`).
    Power,
    /// Trailing simple moving average of `period` points (`movingAvg`).
    MovingAvg { period: u32 },
}

/// Manual placement of `<c:trendlineLbl>` (`<c:layout><c:manualLayout>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TrendlineLabelLayout {
    /// Horizontal offset (`x`) as a fraction of the chart area width.
    pub(crate) x: Decimal,
    /// Vertical offset (`y`) as a fraction of the chart area height.
    pub(crate) y: Decimal,
    /// Whether `x` is measured from the chart area left edge (`edge`) rather than as a factor
    /// offset from the automatic label anchor (`factor`, default).
    pub(crate) x_edge: bool,
    /// Whether `y` is measured from the chart area top edge (`edge`) rather than as a factor
    /// offset from the automatic label anchor (`factor`, default).
    pub(crate) y_edge: bool,
}

/// One styled run inside an explicit `<c:trendlineLbl><c:tx><c:rich>` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrendlineRichRun {
    /// Text of the run (contains no line breaks).
    pub(crate) text: String,
    /// Optional explicit font face (`<a:latin>`).
    pub(crate) font: Option<FontRef>,
    /// Optional explicit font size (`sz`).
    pub(crate) size: Option<Length>,
    /// Optional bold override (`b`).
    pub(crate) bold: Option<bool>,
    /// Optional italic override (`i`).
    pub(crate) italic: Option<bool>,
    /// Baseline shift in thousandths of a percent (`baseline`, e.g. `-25000` for subscript).
    pub(crate) baseline: i64,
    /// Optional explicit fill color.
    pub(crate) fill: Option<DrawColor>,
}

/// Resolved `<c:trendlineLbl>` display settings attached to a [`Trendline`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrendlineLabel {
    /// Explicit rich-text lines from `<c:tx><c:rich>`, or `None` to generate from the fit.
    pub(crate) rich_lines: Option<Vec<Vec<TrendlineRichRun>>>,
    /// Default font size.
    pub(crate) size: Length,
    /// Default font face.
    pub(crate) font: FontRef,
    /// Default bold flag.
    pub(crate) bold: bool,
    /// Default italic flag.
    pub(crate) italic: bool,
    /// Default text fill color (`None` = automatic dark/light chart text).
    pub(crate) fill: Option<DrawColor>,
    /// Optional background fill / border box (`<c:spPr>`).
    pub(crate) box_look: Option<Box<DataLabelBox>>,
    /// Optional manual placement (`<c:layout><c:manualLayout>`).
    pub(crate) manual_layout: Option<TrendlineLabelLayout>,
}

/// Resolved trendline attached to a 2-D Cartesian chart series.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Trendline {
    /// Regression kind (`linear`, `poly`, `exp`, `log`, `power`, `movingAvg`).
    pub(crate) kind: TrendlineType,
    /// Display name for the legend (`<c:name>`, or automatic `"Linear (S1)"` / `"Poly. (S1)"`).
    pub(crate) display_name: String,
    /// Resolved line look, or `None` when `<c:spPr><a:ln><a:noFill/></a:ln></c:spPr>` hides it.
    pub(crate) look: Option<ShapeLook>,
    /// Preset line dash (`<a:prstDash>`), or `None` for solid or hidden strokes.
    pub(crate) dash: Option<LineDash>,
    /// Forward extrapolation in x-axis units (`<c:forward>`).
    pub(crate) forward: Decimal,
    /// Backward extrapolation in x-axis units (`<c:backward>`).
    pub(crate) backward: Decimal,
    /// Optional fixed y-intercept (`<c:intercept>`).
    pub(crate) intercept: Option<Decimal>,
    /// Whether the equation is displayed (`<c:dispEq>`, default `true`).
    pub(crate) disp_eq: bool,
    /// Whether R² is displayed (`<c:dispRSqr>`, default `true`).
    pub(crate) disp_rsqr: bool,
    /// Resolved label settings when `<c:trendlineLbl>` is written or equation/R² is shown.
    pub(crate) label: Option<TrendlineLabel>,
}

impl Trendline {
    /// Divides any fixed y-intercept by the value axis display unit `unit`.
    pub(super) fn divide_by(&mut self, unit: Option<Decimal>) -> Option<()> {
        if let (Some(unit), Some(intercept)) = (unit, self.intercept.as_mut()) {
            *intercept = intercept.divided_by(unit)?;
        }
        Some(())
    }

    /// Automatic legend label when `<c:name>` is omitted (e.g. `"Linear (S1)"`, `"Poly. (S1)"`).
    fn default_name(kind: TrendlineType, series_name: Option<&str>) -> String {
        let s = series_name.unwrap_or("");
        match kind {
            TrendlineType::Linear => format!("Linear ({s})"),
            TrendlineType::Poly { .. } => format!("Poly. ({s})"),
            TrendlineType::Exp => format!("Expon. ({s})"),
            TrendlineType::Log => format!("Log. ({s})"),
            TrendlineType::Power => format!("Power ({s})"),
            TrendlineType::MovingAvg { period } => format!("{period} per. Mov. Avg. ({s})"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RawTrendlineType {
    Linear,
    Poly,
    Exp,
    Log,
    Power,
    MovingAvg,
}

const TRENDLINE_TYPES: &Values<RawTrendlineType> = &Values::new(&[
    own("linear", RawTrendlineType::Linear),
    own("poly", RawTrendlineType::Poly),
    own("exp", RawTrendlineType::Exp),
    own("log", RawTrendlineType::Log),
    own("power", RawTrendlineType::Power),
    own("movingAvg", RawTrendlineType::MovingAvg),
]);

enum StrokeMarkup {
    Default,
    Hidden,
    Explicit(Box<ElementLook>, Option<LineDash>),
}

struct TrendlineLabelMarkup {
    rich_lines: Option<Vec<Vec<TrendlineRichRun>>>,
    size: Option<Length>,
    font: Option<FontRef>,
    bold: Option<bool>,
    italic: Option<bool>,
    fill: Option<DrawColor>,
    box_look: Option<DataLabelBox>,
    manual_layout: Option<TrendlineLabelLayout>,
}

/// Unresolved `<c:trendline>` markup read from `<c:ser>` before target style resolution.
pub(super) struct TrendlineMarkup {
    kind: TrendlineType,
    name: Option<String>,
    stroke: StrokeMarkup,
    forward: Decimal,
    backward: Decimal,
    intercept: Option<Decimal>,
    disp_eq: bool,
    disp_rsqr: bool,
    label: Option<TrendlineLabelMarkup>,
}

const ZERO_DEC: Decimal = Decimal {
    digits: 0,
    exponent: 0,
};
const MIN_POLY_ORDER: u8 = 2;
const MIN_MA_PERIOD: u32 = 2;

impl TrendlineMarkup {
    /// Reads all valid `<c:trendline>` children of `ser`.
    pub(super) fn read_all(reader: &mut PartReader, ser: NodeId) -> Vec<Self> {
        let nodes: Vec<NodeId> = reader
            .doc
            .child_elements(ser)
            .filter(|&n| reader.doc.is(n, C, "trendline"))
            .collect();
        nodes
            .into_iter()
            .map(|node| Self::read_one(reader, node))
            .collect()
    }

    fn read_one(reader: &mut PartReader, node: NodeId) -> Self {
        let raw_kind = val_case(reader, node, "trendlineType", TRENDLINE_TYPES)
            .unwrap_or(RawTrendlineType::Linear);
        let kind = match raw_kind {
            RawTrendlineType::Linear => TrendlineType::Linear,
            RawTrendlineType::Poly => {
                let order = read_value(reader, node, "order", |s| s.parse::<u8>().ok())
                    .unwrap_or(MIN_POLY_ORDER)
                    .clamp(MIN_POLY_ORDER, CHART_TRENDLINE_MAX_ORDER);
                TrendlineType::Poly { order }
            }
            RawTrendlineType::Exp => TrendlineType::Exp,
            RawTrendlineType::Log => TrendlineType::Log,
            RawTrendlineType::Power => TrendlineType::Power,
            RawTrendlineType::MovingAvg => {
                let period = read_value(reader, node, "period", |s| s.parse::<u32>().ok())
                    .unwrap_or(MIN_MA_PERIOD)
                    .max(MIN_MA_PERIOD);
                TrendlineType::MovingAvg { period }
            }
        };
        let doc = reader.doc;
        let name = doc
            .child(node, C, "name")
            .map(|n| doc.text_content(n))
            .filter(|s| !s.is_empty());
        let stroke = read_trendline_stroke(doc, node);
        let forward = read_value(reader, node, "forward", Decimal::parse)
            .filter(|d| d.digits >= 0)
            .unwrap_or(ZERO_DEC);
        let backward = read_value(reader, node, "backward", Decimal::parse)
            .filter(|d| d.digits >= 0)
            .unwrap_or(ZERO_DEC);
        let intercept = read_value(reader, node, "intercept", Decimal::parse);
        // ECMA-376 CT_Trendline: omitted dispEq / dispRSqr default to true (`1`).
        let disp_eq = !matches!(Flag::of(doc, node, "dispEq"), Flag::Off);
        let disp_rsqr = !matches!(Flag::of(doc, node, "dispRSqr"), Flag::Off);
        let label = doc
            .child(node, C, "trendlineLbl")
            .map(|lbl| read_label_markup(reader, lbl));
        Self {
            kind,
            name,
            stroke,
            forward,
            backward,
            intercept,
            disp_eq,
            disp_rsqr,
            label,
        }
    }

    fn resolve(
        self,
        doc: &Document,
        series_name: Option<&str>,
        text: &ChartText,
        default_fill: Option<DrawColor>,
        warnings: &mut Warnings<DrawingMlWarning>,
    ) -> Trendline {
        let display_name = self
            .name
            .unwrap_or_else(|| Trendline::default_name(self.kind, series_name));
        let (look, dash) = match self.stroke {
            StrokeMarkup::Hidden => (None, None),
            StrokeMarkup::Default => (
                Some(ShapeLook::in_line_style(
                    Geometry::Line,
                    None,
                    (DrawColor::scheme(SchemeSlot::Dark1), 1),
                )),
                None,
            ),
            StrokeMarkup::Explicit(el, dash) => {
                let resolved = el.drawn(doc, StyleLineMode::LegacyDarkAxes, (Geometry::Line, None));
                warnings.extend(resolved.warnings, std::convert::identity);
                (Some(resolved.value), dash)
            }
        };
        let label = if let Some(lbl) = self.label {
            Some(TrendlineLabel {
                rich_lines: lbl.rich_lines,
                size: text.size(lbl.size),
                font: text.font(lbl.font),
                bold: lbl.bold.or(text.bold).unwrap_or(false),
                italic: lbl.italic.unwrap_or(false),
                fill: lbl.fill.or(default_fill),
                box_look: lbl.box_look.map(Box::new),
                manual_layout: lbl.manual_layout,
            })
        } else if self.disp_eq || self.disp_rsqr {
            Some(TrendlineLabel {
                rich_lines: None,
                size: text.size(None),
                font: text.font(None),
                bold: text.bold.unwrap_or(false),
                italic: false,
                fill: default_fill,
                box_look: None,
                manual_layout: None,
            })
        } else {
            None
        };
        Trendline {
            kind: self.kind,
            display_name,
            look,
            dash,
            forward: self.forward,
            backward: self.backward,
            intercept: self.intercept,
            disp_eq: self.disp_eq,
            disp_rsqr: self.disp_rsqr,
            label,
        }
    }
}

fn read_trendline_stroke(doc: &Document, node: NodeId) -> StrokeMarkup {
    let Some(sp) = doc.child(node, C, "spPr") else {
        return StrokeMarkup::Default;
    };
    let Some(ln) = doc.child(sp, A, "ln") else {
        return StrokeMarkup::Default;
    };
    if doc.child(ln, A, "noFill").is_some() {
        return StrokeMarkup::Hidden;
    }
    let dash = doc
        .child(ln, A, "prstDash")
        .and_then(|d| doc.attribute(d, None, "val"))
        .and_then(|val| PRESET_DASHES.find(val))
        .and_then(|(d, _, _)| match *d {
            SeriesDash::Preset(preset) => Some(preset),
            SeriesDash::Solid | SeriesDash::Other => None,
        });
    let look = line_look(doc, node);
    StrokeMarkup::Explicit(Box::new(look), dash)
}

fn read_label_markup(reader: &mut PartReader, lbl: NodeId) -> TrendlineLabelMarkup {
    let doc = reader.doc;
    let manual_layout = doc
        .child(lbl, C, "layout")
        .and_then(|l| doc.child(l, C, "manualLayout"))
        .map(|m| {
            let parsed = ManualLayout::read(reader, m);
            TrendlineLabelLayout {
                x: parsed.edges[0].unwrap_or(ZERO_DEC),
                y: parsed.edges[1].unwrap_or(ZERO_DEC),
                x_edge: parsed.modes[0] == LayoutMode::Edge,
                y_edge: parsed.modes[1] == LayoutMode::Edge,
            }
        });
    let box_look = doc
        .child(lbl, C, "spPr")
        .and_then(|sp| read_label_box(doc, sp));
    let tx_pr = doc.child(lbl, C, "txPr");
    let def_rpr = tx_pr
        .and_then(|t| doc.child(t, A, "p"))
        .and_then(|p| doc.child(p, A, "pPr"))
        .and_then(|pp| doc.child(pp, A, "defRPr"));
    let font = text_font(doc, lbl);
    let bold = def_rpr
        .and_then(|r| doc.attribute(r, None, "b"))
        .map(f_office_drawingml::boolean);
    let italic = def_rpr
        .and_then(|r| doc.attribute(r, None, "i"))
        .map(f_office_drawingml::boolean);
    let fill = def_rpr.and_then(|r| read_solid_fill(doc, r));
    let rich_lines = doc
        .child(lbl, C, "tx")
        .and_then(|tx| doc.child(tx, C, "rich"))
        .and_then(|rich| read_rich_lines(doc, rich));
    let size = text_size(reader, lbl);
    TrendlineLabelMarkup {
        rich_lines,
        size,
        font,
        bold,
        italic,
        fill,
        box_look,
        manual_layout,
    }
}

fn read_solid_fill(doc: &Document, rpr: NodeId) -> Option<DrawColor> {
    let solid = doc.child(rpr, A, "solidFill")?;
    DrawColor::read(doc, solid, &mut Warnings::new())
}

fn read_rich_lines(doc: &Document, rich: NodeId) -> Option<Vec<Vec<TrendlineRichRun>>> {
    let mut lines: Vec<Vec<TrendlineRichRun>> = Vec::new();
    for para in doc.child_elements(rich).filter(|&n| doc.is(n, A, "p")) {
        let def_rpr = doc
            .child(para, A, "pPr")
            .and_then(|pp| doc.child(pp, A, "defRPr"));
        let mut cur: Vec<TrendlineRichRun> = Vec::new();
        for child in doc.child_elements(para) {
            if doc.is(child, A, "br") {
                lines.push(std::mem::take(&mut cur));
            } else if doc.is(child, A, "r")
                && let Some(t) = doc.child(child, A, "t")
            {
                let rpr = doc.child(child, A, "rPr");
                let text = doc.text_content(t);
                push_split_rich_run(doc, rpr.or(def_rpr), &text, &mut lines, &mut cur);
            }
        }
        lines.push(cur);
    }
    if lines.iter().all(Vec::is_empty) {
        None
    } else {
        Some(lines)
    }
}

fn push_split_rich_run(
    doc: &Document,
    rpr: Option<NodeId>,
    text: &str,
    lines: &mut Vec<Vec<TrendlineRichRun>>,
    cur: &mut Vec<TrendlineRichRun>,
) {
    let font = rpr.and_then(|r| {
        doc.child(r, A, "latin")
            .and_then(|l| doc.attribute(l, None, "typeface"))
            .map(FontRef::of_typeface)
    });
    let size = rpr
        .and_then(|r| doc.attribute(r, None, "sz"))
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|&s| s > 0)
        .map(size_of_hundredths);
    let bold = rpr
        .and_then(|r| doc.attribute(r, None, "b"))
        .map(f_office_drawingml::boolean);
    let italic = rpr
        .and_then(|r| doc.attribute(r, None, "i"))
        .map(f_office_drawingml::boolean);
    let baseline = rpr
        .and_then(|r| doc.attribute(r, None, "baseline"))
        .and_then(f_office_drawingml::color::percentage)
        .unwrap_or(0);
    let fill = rpr.and_then(|r| read_solid_fill(doc, r));
    let mut parts = text.split('\n').peekable();
    while let Some(part) = parts.next() {
        let clean = part.strip_suffix('\r').unwrap_or(part);
        if !clean.is_empty() {
            cur.push(TrendlineRichRun {
                text: clean.to_owned(),
                font: font.clone(),
                size,
                bold,
                italic,
                baseline,
                fill: fill.clone(),
            });
        }
        if parts.peek().is_some() {
            lines.push(std::mem::take(cur));
        }
    }
}

/// Resolves per-series `<c:trendline>` markup on supported 2-D Cartesian charts under
/// `ChartStyleLook::StyleTwo`.
pub(super) fn resolve_series_trendlines(
    doc: &Document,
    group: &ChartGroup,
    drawn_series: &mut [super::ChartSeries],
    (rules, text, default_fill): (PlotRules, &ChartText, Option<DrawColor>),
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Vec<Vec<Trendline>> {
    let supported = rules.draws_style_look()
        && matches!(
            group,
            ChartGroup::Columns { .. }
                | ChartGroup::Bars { .. }
                | ChartGroup::Lines { .. }
                | ChartGroup::Scatter { .. }
                | ChartGroup::Combo { .. }
                | ChartGroup::Areas { .. }
        );
    if !supported {
        return Vec::new();
    }
    let resolved: Vec<Vec<Trendline>> = drawn_series
        .iter_mut()
        .map(|ser| {
            let ser_name = ser.name.clone();
            std::mem::take(&mut ser.trendlines)
                .into_iter()
                .map(|tl| {
                    tl.resolve(
                        doc,
                        ser_name.as_deref(),
                        text,
                        default_fill.clone(),
                        warnings,
                    )
                })
                .collect()
        })
        .collect();
    if resolved.iter().all(Vec::is_empty) {
        Vec::new()
    } else {
        resolved
    }
}

/// Extra empty category slots `(backward, forward)` required on the left and right of a
/// category chart by `<c:backward>` (`floor(backward)`) and `<c:forward>`
/// (`ceil(max(0, forward - 0.5))`, i.e. round half down).
pub(super) fn extra_forecast_categories(
    group: &ChartGroup,
    trendlines: &[Vec<Trendline>],
) -> (usize, usize) {
    if group.is_xy_values() {
        return (0, 0);
    }
    let bwd = trendlines
        .iter()
        .flatten()
        .map(|tl| decimal_forecast_slots(tl.backward, false))
        .max()
        .unwrap_or(0);
    let fwd = trendlines
        .iter()
        .flatten()
        .map(|tl| decimal_forecast_slots(tl.forward, true))
        .max()
        .unwrap_or(0);
    (bwd, fwd)
}

/// Converts a non-negative forecast decimal to extra category slots: `floor(d)` when
/// `round_half_down` is `false` (`<c:backward>`), or `ceil(max(0, d - 0.5))` when `true`
/// (`<c:forward>`).
fn decimal_forecast_slots(d: Decimal, round_half_down: bool) -> usize {
    if d.digits <= 0 {
        return 0;
    }
    let digits = i128::from(d.digits);
    let ten = i128::from(TENTHS);
    let whole = if d.exponent >= 0 {
        let Some(pow) = u32::try_from(d.exponent)
            .ok()
            .and_then(|e| ten.checked_pow(e))
        else {
            return 0;
        };
        digits.saturating_mul(pow)
    } else {
        let Some(pow) = u32::try_from(-d.exponent)
            .ok()
            .and_then(|e| ten.checked_pow(e))
        else {
            return 0;
        };
        if round_half_down {
            let half = pow / 2;
            if digits <= half {
                0
            } else {
                (digits - half + pow - 1) / pow
            }
        } else {
            digits / pow
        }
    };
    usize::try_from(whole).unwrap_or(0)
}
