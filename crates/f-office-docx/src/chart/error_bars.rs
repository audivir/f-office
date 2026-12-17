//! Chart error bars (`<c:errBars>`, ECMA-376 Part 1, 21.2.2.55): parsing and style resolution for
//! vertical (`Columns`, `Lines`, `Combo`) and horizontal (`Bars`) 2-D series.

use f_office_drawingml::shape::{Geometry, ShapeLook};
use f_office_warnings::Warnings;
use f_office_xml::enumeration::{Values, own};
use f_office_xml::{Document, NodeId};

use super::{
    BarStacking, CachedValues, ChartGroup, ChartSeries, Decimal, ElementLook, Flag, StyleLineMode,
    cached_values, line_look, val_case, value,
};
use crate::ns::C;
use crate::reader::PartReader;
use crate::reader::settings::PlotRules;
use crate::warnings::DrawingMlWarning;

/// Which direction(s) from the anchor value an error bar extends (`ST_ErrBarType`, 21.2.3.14).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorBarType {
    /// Positive and negative directions (`both`, default).
    Both,
    /// Positive direction only (`plus`).
    Plus,
    /// Negative direction only (`minus`).
    Minus,
}

/// How an error bar determines its error magnitude (`ST_ErrValType`, 21.2.3.16).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ErrorBarValue {
    /// Constant offset in value-axis units (`fixedVal`, `<c:val>`).
    Fixed(Decimal),
    /// Percentage of each point's value (`percentage`, `<c:val>` in percent).
    Percentage(Decimal),
    /// Sample standard error `s / sqrt(n)` of the series' numeric points (`stdErr`).
    StdErr,
    /// Multiple `val * s` of the series' sample standard deviation, centered at the series mean
    /// (`stdDev`, `<c:val>`).
    StdDev(Decimal),
    /// Per-point positive and negative extents (`cust`, `<c:plus>` and `<c:minus>`).
    Custom {
        /// Positive error magnitude per category point (`<c:plus>`).
        plus: Vec<Option<Decimal>>,
        /// Negative error magnitude per category point (`<c:minus>`).
        minus: Vec<Option<Decimal>>,
    },
}

/// Resolved error-bar specification attached to a 2-D Cartesian chart series.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorBars {
    /// Positive, negative, or both sides (`<c:errBarType>`).
    pub bar_type: ErrorBarType,
    /// Value computation rule (`<c:errValType>`).
    pub value: ErrorBarValue,
    /// Whether perpendicular end caps are drawn (`!<c:noEndCap>`).
    pub end_cap: bool,
    /// Resolved line look for the stems and end caps.
    pub look: ShapeLook,
}

impl ErrorBars {
    /// Divides fixed or custom error magnitudes by the axis display unit `unit`.
    pub(super) fn divide_by(&mut self, unit: Option<Decimal>) -> Option<()> {
        let Some(unit) = unit else {
            return Some(());
        };
        match &mut self.value {
            ErrorBarValue::Fixed(val) => *val = val.divided_by(unit)?,
            ErrorBarValue::Custom { plus, minus } => {
                for entry in plus.iter_mut().chain(minus.iter_mut()).flatten() {
                    *entry = entry.divided_by(unit)?;
                }
            }
            ErrorBarValue::Percentage(_) | ErrorBarValue::StdErr | ErrorBarValue::StdDev(_) => {}
        }
        Some(())
    }
}

/// Axis direction of `<c:errBars>` (`ST_ErrDir`, 21.2.3.15).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ErrorDir {
    X,
    Y,
}

/// Value-type discriminator of `<c:errBars>` (`ST_ErrValType`, 21.2.3.16).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RawValType {
    Cust,
    FixedVal,
    Percentage,
    StdDev,
    StdErr,
}

const ERR_DIR: &Values<ErrorDir> = &Values::new(&[own("x", ErrorDir::X), own("y", ErrorDir::Y)]);

const ERR_BAR_TYPE: &Values<ErrorBarType> = &Values::new(&[
    own("both", ErrorBarType::Both),
    own("plus", ErrorBarType::Plus),
    own("minus", ErrorBarType::Minus),
]);

const ERR_VAL_TYPE: &Values<RawValType> = &Values::new(&[
    own("cust", RawValType::Cust),
    own("fixedVal", RawValType::FixedVal),
    own("percentage", RawValType::Percentage),
    own("stdDev", RawValType::StdDev),
    own("stdErr", RawValType::StdErr),
]);

/// Unresolved `<c:errBars>` markup read from `<c:ser>` before target style resolution.
pub(super) struct ErrorBarsMarkup {
    dir: Option<ErrorDir>,
    bar_type: ErrorBarType,
    value: ErrorBarValue,
    end_cap: bool,
    look: ElementLook,
}

impl ErrorBarsMarkup {
    /// Reads all valid `<c:errBars>` children of `ser`.
    pub(super) fn read_all(reader: &mut PartReader, ser: NodeId) -> Vec<Self> {
        let nodes: Vec<NodeId> = reader
            .doc
            .child_elements(ser)
            .filter(|&n| reader.doc.is(n, C, "errBars"))
            .collect();
        nodes
            .into_iter()
            .filter_map(|node| Self::read_one(reader, node))
            .collect()
    }

    fn read_one(reader: &mut PartReader, node: NodeId) -> Option<Self> {
        let dir = val_case(reader, node, "errDir", ERR_DIR);
        let bar_type =
            val_case(reader, node, "errBarType", ERR_BAR_TYPE).unwrap_or(ErrorBarType::Both);
        let val_type = val_case(reader, node, "errValType", ERR_VAL_TYPE)?;
        let missing = reader.missing_chart_flags();
        let no_end_cap = Flag::of(reader.doc, node, "noEndCap").reads_on(missing, false);
        let value = read_error_value(reader, node, val_type)?;
        let look = line_look(reader.doc, node);
        Some(Self {
            dir,
            bar_type,
            value,
            end_cap: !no_end_cap,
            look,
        })
    }

    /// Resolves `self` under `StyleLineMode::LegacyDarkAxes` (bare `<c:errBars>` paints in
    /// untinted `Dark1` using the theme's first line style).
    fn resolve(self, doc: &Document, warnings: &mut Warnings<DrawingMlWarning>) -> ErrorBars {
        let look = self
            .look
            .drawn(doc, StyleLineMode::LegacyDarkAxes, (Geometry::Line, None));
        warnings.extend(look.warnings, |w| w);
        ErrorBars {
            bar_type: self.bar_type,
            value: self.value,
            end_cap: self.end_cap,
            look: look.value,
        }
    }
}

/// Resolves per-series `<c:errBars>` for unstacked 2-D Cartesian groups under
/// `ChartStyleLook::StyleTwo`, selecting `y`/omitted error bars on vertical groups and
/// `x`/omitted error bars on horizontal bars.
pub(super) fn resolve_series_error_bars(
    doc: &Document,
    group: &ChartGroup,
    series: &mut [ChartSeries],
    rules: PlotRules,
    warnings: &mut Warnings<DrawingMlWarning>,
) -> Vec<Option<ErrorBars>> {
    if !rules.draws_style_look() {
        return Vec::new();
    }
    let expected = match group {
        ChartGroup::Columns {
            stacking: BarStacking::Clustered,
            ..
        }
        | ChartGroup::Lines {
            stacking: BarStacking::Clustered,
            secondary: None | Some((_, BarStacking::Clustered)),
            ..
        }
        | ChartGroup::Combo {
            stacking: BarStacking::Clustered,
            second:
                super::ComboSecond::Lines {
                    stacking: BarStacking::Clustered,
                    ..
                },
            ..
        } => ErrorDir::Y,
        ChartGroup::Bars {
            stacking: BarStacking::Clustered,
            ..
        } => ErrorDir::X,
        _ => return Vec::new(),
    };
    let mut resolved: Vec<Option<ErrorBars>> = series
        .iter_mut()
        .map(|one| {
            let list = std::mem::take(&mut one.error_bars);
            list.into_iter()
                .find(|eb| eb.dir.is_none() || eb.dir == Some(expected))
                .map(|eb| eb.resolve(doc, warnings))
        })
        .collect();
    if resolved.iter().all(Option::is_none) {
        resolved.clear();
    }
    resolved
}

fn read_error_value(
    reader: &mut PartReader,
    node: NodeId,
    val_type: RawValType,
) -> Option<ErrorBarValue> {
    let parse_val = |default_digits: i64| {
        value(reader.doc, node, "val")
            .and_then(Decimal::parse)
            .unwrap_or(Decimal {
                digits: default_digits,
                exponent: 0,
            })
    };
    Some(match val_type {
        RawValType::FixedVal => ErrorBarValue::Fixed(parse_val(0)),
        RawValType::Percentage => ErrorBarValue::Percentage(parse_val(0)),
        RawValType::StdErr => ErrorBarValue::StdErr,
        RawValType::StdDev => ErrorBarValue::StdDev(parse_val(1)),
        RawValType::Cust => {
            let plus = read_custom_side(reader, node, "plus");
            let minus = read_custom_side(reader, node, "minus");
            if plus.is_empty() && minus.is_empty() {
                return None;
            }
            ErrorBarValue::Custom { plus, minus }
        }
    })
}

fn read_custom_side(reader: &mut PartReader, node: NodeId, name: &str) -> Vec<Option<Decimal>> {
    match cached_values(reader, node, name) {
        CachedValues::Points(points) => points,
        CachedValues::Uncached | CachedValues::Unread => Vec::new(),
    }
}
