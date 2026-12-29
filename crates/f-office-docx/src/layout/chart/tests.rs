use f_office_drawingml::color::DrawColor;
use f_office_drawingml::gradient::LinearGradient;
use f_office_drawingml::shape::{CompoundLine, Geometry, ShapeLook};
use f_office_paint::{GradientItem, Item, PathCommand, Point, Rgb};
use f_office_units::{Edges, Length};
use f_office_warnings::Warnings;
use f_office_xml::{Document, Limits};

use super::{
    BelowLines, Clusters, LabelLines, MarkerPart, Scale, SideLines, ValueAxis, layout_edges,
    legend_props, marker_span, room_units, spare_room_units,
};
use crate::chart::{
    AxisForms, ChartGroup, Columns, DataLabelText, Decimal, LabelFormat, LayoutBox, LegendBox,
    LegendLayout, LegendPlace, LegendText, LineForm, LineLook, PlotLayout, PlotPlace, Series,
    SeriesFill, SeriesLabels, SetScale, StyleWidth, Title, ValueLabels, all_digits,
};
use crate::chart::{BarStacking, DisplayUnits, SecondaryValueAxis};
use crate::layout::testing::with_layout_on;
use crate::params::{
    CHART_LEGEND_BOX_GRID_MARGIN, CHART_LEGEND_BOX_GRID_ROOM, CHART_LINES_OUTER_GAP,
    CHART_LINES_UNTITLED_TOP, CHART_PLOT_RIGHT,
};
use crate::props::FontRef;
use crate::quirks::ChartDisplayUnits;
use crate::quirks::{ChartAxisOrder, ChartAxisRoom, ChartDataLabels, ChartPlotArea};

/// A length of `count` half-points.
fn half_points(count: i64) -> Length {
    Length::from_half_points(count).unwrap()
}

/// A chart of two series in two categories, with the file's `gap` and `overlap`.
fn columns(gap: i64, overlap: i64) -> Columns {
    let one = Series {
        fill: SeriesFill::Color(DrawColor::rgb(Rgb::default())),
        values: vec![
            Some(Decimal {
                digits: 1,
                exponent: 0,
            });
            2
        ],
        name: None,
        labels: crate::chart::SeriesLabels::Hidden,
    };
    Columns::plain(
        vec![one.clone(), one],
        2,
        ChartGroup::Columns {
            gap,
            overlap,
            stacking: crate::chart::BarStacking::Clustered,
        },
        Some(Title {
            lines: 1,
            size: half_points(28),
            font: crate::props::FontRef::MinorLatin,
            text: None,
            corner: None,
            overlay: false,
        }),
    )
}

/// Asserts that `found` lies within one dot of `expected`, the exact place of a text whose start
/// and top the target puts on whole dots.
fn assert_within_a_dot(found: Length, expected: Length) {
    let apart = (found - expected).units().abs();
    assert!(apart <= crate::grid::DOT, "{found:?} against {expected:?}");
}

#[test]
fn places_the_bars_of_a_cluster_or_none_beyond_a_length() {
    // Two series of a hundred parts each and the gap of 150 in each of the two bands.
    let chart = columns(150, 0);
    let span = Length::from_units(7_000);
    let clusters = Clusters::of(&chart, (150, 0), span).unwrap();
    assert_eq!(clusters.parts, 700);
    assert_eq!(clusters.thickness, Length::from_units(1_000));
    // The second series' bar in the second band: half the span, the half gap of 7,000 × 150
    // / 1,400 and one bar of 7,000 × 100 / 700.
    assert_eq!(
        clusters.start((1, 1)),
        Some(Length::from_units(3_500 + 750 + 1_000))
    );
    // A file's overlap or gap at the end of the range gives no parts, and no bar's place.
    assert!(Clusters::of(&chart, (150, i64::MAX), span).is_none());
    assert!(Clusters::of(&chart, (i64::MAX, 0), span).is_none());
    let too_wide = Clusters {
        gap: i64::MAX,
        ..clusters
    };
    assert_eq!(too_wide.start((1, 1)), None);
}

fn scale(max: &str) -> (String, i64) {
    let scale = Scale::of(Decimal::parse(max).unwrap()).unwrap();
    (all_digits(scale.unit), scale.steps)
}

#[test]
fn scales_the_value_axis_by_ones_twos_and_fives() {
    assert_eq!(scale("4.5"), ("0.5".to_owned(), 10));
    assert_eq!(scale("5"), ("1".to_owned(), 6));
    assert_eq!(scale("40000"), ("5000".to_owned(), 9));
    assert_eq!(scale("0.45"), ("0.05".to_owned(), 10));
    assert_eq!(scale("8"), ("1".to_owned(), 9));
    assert_eq!(scale("9.6"), ("2".to_owned(), 6));
    assert!(Scale::of(Decimal::parse("0").unwrap()).is_none());
}

#[test]
fn keeps_the_powers_of_the_scale_in_range() {
    // The powers of ten that the scale tries stay in range at the exponent limit, and give
    // no scale beyond the 32 bits of an exponent.
    assert_eq!(scale("1E350").1, 6);
    let largest = Decimal {
        digits: 1,
        exponent: i32::MAX,
    };
    assert!(Scale::of(largest).is_none());
}

#[test]
fn writes_axis_values_in_the_general_format() {
    let text = |s: &str| all_digits(Decimal::parse(s).unwrap());
    assert_eq!(text("0"), "0");
    assert_eq!(text("0.5"), "0.5");
    assert_eq!(text("2.5"), "2.5");
    assert_eq!(text("45000"), "45000");
    assert_eq!(text("0.05"), "0.05");
}

fn decimal(text: &str) -> Decimal {
    Decimal::parse(text).unwrap()
}

/// The box of the manual layouts of the plot area in these tests.
fn plot_box() -> LayoutBox {
    LayoutBox::edge(
        decimal("0.1"),
        decimal("0.15"),
        decimal("0.8"),
        decimal("0.6"),
    )
}

/// The lowest and highest values, the major unit and the crossing of the value axis of
/// `ChartPlotArea::FontLines` for one series of `values` and the set minimum, maximum and
/// major unit `set`.
fn axis_of(values: &[&str], set: [Option<&str>; 3]) -> [String; 4] {
    let mut chart = columns(150, 0);
    chart.series.truncate(1);
    chart.series[0].values = values.iter().map(|v| Some(decimal(v))).collect();
    chart.categories = values.len();
    let [min, max, major_unit] = set.map(|v| v.map(decimal));
    chart.scale = SetScale {
        min,
        max,
        major_unit,
        ..SetScale::default()
    };
    let axis = ValueAxis::of(&chart).unwrap();
    [axis.low, axis.high, axis.unit, axis.crossing].map(all_digits)
}

/// The cases of the value axis: the values, the set minimum, maximum and major unit, and the
/// lowest and highest values, the major unit and the crossing that the axis takes.
type AxisCase = (
    &'static [&'static str],
    [Option<&'static str>; 3],
    [&'static str; 4],
);

#[test]
fn scales_the_value_axis_below_zero_and_as_the_axis_sets_it() {
    let auto = [None; 3];
    let cases: [AxisCase; 11] = [
        (&["4.3", "2.5", "5"], auto, ["0", "6", "1", "0"]),
        // A cache that writes a value with 17 digits counts the ends below the digits of a
        // decimal.
        (
            &["4.4000000000000004", "2", "5"],
            auto,
            ["0", "6", "1", "0"],
        ),
        (
            &["-4.4000000000000004", "2", "5"],
            auto,
            ["-6", "6", "2", "0"],
        ),
        // Values below zero take the headroom at both ends, and the axis crosses at zero.
        (&["4.3", "-2.5", "5"], auto, ["-3", "6", "1", "0"]),
        // Values all below zero end at zero, where the axis crosses.
        (&["-4.3", "-2.5", "-5"], auto, ["-6", "0", "1", "0"]),
        (&["4.76", "2"], auto, ["0", "5", "0.5", "0"]),
        (&["4.3", "5"], [None, Some("8"), None], ["0", "8", "1", "0"]),
        // A set minimum starts the units, and the axis crosses there when zero is not on it.
        (
            &["4.3", "5", "1.8"],
            [Some("1"), None, None],
            ["1", "5.5", "0.5", "1"],
        ),
        (&["2.5", "5"], [None, None, Some("2")], ["0", "6", "2", "0"]),
        (&["4.3", "5"], [None, None, Some("2")], ["2", "6", "2", "2"]),
        (
            &["4.3", "-2.5", "5"],
            [Some("-4"), None, Some("1")],
            ["-4", "6", "1", "0"],
        ),
    ];
    for (values, set, expected) in cases {
        assert_eq!(
            axis_of(values, set),
            expected.map(str::to_owned),
            "{values:?} {set:?}"
        );
    }
    // A set maximum at or below the lowest value gives no axis.
    let mut chart = columns(150, 0);
    chart.scale.min = Some(decimal("8"));
    chart.scale.max = Some(decimal("8"));
    assert!(ValueAxis::of(&chart).is_none());
}

#[test]
fn scales_values_at_and_above_zero_as_the_default_chart() {
    // On values that are not below zero and an axis that sets nothing, the axis of
    // `FontLines` is that of `DefaultChart`.
    for max in ["5", "4.76", "0.43", "120", "9.99", "1E-5", "3E7"] {
        let mut chart = columns(150, 0);
        chart.series[0].values = vec![Some(decimal(max)), Some(decimal("0"))];
        assert_eq!(ValueAxis::of(&chart), ValueAxis::from_zero(&chart), "{max}");
    }
}

fn points(points: i64) -> Length {
    Length::from_points(points).unwrap()
}

#[test]
fn places_the_plot_area_of_a_manual_layout_in_the_frame() {
    let frame = Edges {
        left: points(100),
        top: points(200),
        right: points(500),
        bottom: points(400),
    };
    let layout = |inner| PlotLayout {
        inner,
        edges: plot_box(),
    };
    let edges = |[left, top, right, bottom]: [i64; 4]| Edges {
        left: points(left),
        top: points(top),
        right: points(right),
        bottom: points(bottom),
    };
    // Labels of a 12 pt line and a 9 pt top: a part of the top of 3 pt and a band of 15 pt.
    let lines = LabelLines {
        size: points(10),
        line: points(12),
        top: points(9),
        dot_top: points(9),
        single_top: points(9),
        single_line: points(12),
        taller_line: points(12),
    };
    let sides = SideLines {
        left: Some(lines),
        below: lines,
        left_values: true,
    };
    let chart = named_columns();
    let mut got = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |l| {
            got = Some((
                l.manual_plot(&chart, layout(true), frame, (points(20), true), sides),
                l.manual_plot(&chart, layout(false), frame, (points(20), true), sides),
            ));
        },
    );
    let (inner_got, outer_got) = got.unwrap();
    assert_eq!(inner_got, Some(edges([140, 230, 460, 350])));
    // The outer box holds the gap and the value labels' region at its left, half a line at
    // its top, and the gap, a band and a part of the top below.
    let outer = edges([160, 236, 460, 332]);
    assert_eq!(
        outer_got,
        Some(Edges {
            left: outer.left + CHART_LINES_OUTER_GAP,
            bottom: outer.bottom - CHART_LINES_OUTER_GAP,
            ..outer
        })
    );
}

/// The plot areas of `chart` on `ChartPlotArea::FontLines` in a frame of 432 by 252 pt, for
/// each legend and title of `cases`, or `None` where it draws none.
fn font_line_plots(
    chart: &Columns,
    cases: &[(Option<LegendPlace>, Option<Title>)],
) -> Vec<Option<Edges<Length>>> {
    let mut plots = Vec::new();
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(432),
                bottom: points(252),
            };
            for (legend, title) in cases {
                let chart = Columns {
                    title: title.clone(),
                    legend: *legend,
                    ..chart.clone()
                };
                let axis = ValueAxis::of(&chart);
                plots.push(axis.and_then(|axis| layout.font_line_plot(&chart, &axis, frame)));
            }
        },
    );
    plots
}

/// A chart whose two series are named "A" and "Longer".
fn named_columns() -> Columns {
    let mut chart = columns(219, -27);
    for (series, name) in chart.series.iter_mut().zip(["A", "Longer"]) {
        series.name = Some(name.to_owned());
    }
    chart
}

#[test]
fn moves_the_plot_area_with_a_legend_at_the_top_and_the_title_on_font_lines() {
    let title = Some(Title {
        lines: 1,
        size: half_points(28),
        font: crate::props::FontRef::MinorLatin,
        text: None,
        corner: None,
        overlay: false,
    });
    let cases = [
        (Some(LegendPlace::Bottom), title.clone()),
        (Some(LegendPlace::Top), title.clone()),
        (None, title),
        (Some(LegendPlace::Bottom), None),
    ];
    let plots = font_line_plots(&named_columns(), &cases);
    let [Some(bottom), Some(top), Some(none), Some(untitled)] = plots[..] else {
        panic!("{plots:?}");
    };
    // A legend at the top moves the plot area down by the room that it takes below.
    let room = none.bottom - bottom.bottom;
    assert!(room > Length::ZERO);
    assert_eq!(
        (top.top - bottom.top, top.bottom, none.top),
        (room, none.bottom, bottom.top)
    );
    // Without a title, the plot area starts higher.
    assert!(untitled.top < bottom.top);
}

#[test]
fn keeps_no_band_below_the_plot_area_when_the_category_labels_stand_inside_on_font_lines() {
    let mut below = named_columns();
    below.series[0].values[0] = Some(decimal("-1"));
    let cases = [(Some(LegendPlace::Bottom), None), (None, None)];
    let [Some(above_zero), _] = font_line_plots(&named_columns(), &cases)[..] else {
        panic!("no plot area above zero");
    };
    let plots = font_line_plots(&below, &cases);
    let [Some(legend), Some(none)] = plots[..] else {
        panic!("{plots:?}");
    };
    // The category axis crosses at zero, above the lowest value: the plot area reaches down
    // to the legend's room and the untitled edge, which lie closer to the frame's bottom than
    // the bands of the category labels and the legend.
    let mut lines = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| lines = layout.label_lines(&below),
    );
    let lines = lines.unwrap();
    let edge = points(252) - lines.untitled_edge();
    assert_eq!(
        (legend.bottom, none.bottom),
        (edge - lines.legend_room().unwrap(), edge)
    );
    assert!(legend.bottom > above_zero.bottom);
    assert_eq!(legend.top, above_zero.top);
}

#[test]
fn takes_the_room_of_a_legend_at_a_side_on_font_lines() {
    let title = Some(Title {
        lines: 1,
        size: half_points(28),
        font: crate::props::FontRef::MinorLatin,
        text: None,
        corner: None,
        overlay: false,
    });
    let cases = [
        (Some(LegendPlace::Bottom), title.clone()),
        (None, title.clone()),
        (Some(LegendPlace::Right), title.clone()),
        (Some(LegendPlace::Left), title.clone()),
    ];
    let plots = font_line_plots(&named_columns(), &cases);
    let [Some(bottom), Some(none), Some(right), Some(left)] = plots[..] else {
        panic!("{plots:?}");
    };
    // A legend at a side takes the same width from either side.
    let side = bottom.right - right.right;
    assert!(side > Length::ZERO);
    assert_eq!(
        (left.left - bottom.left, left.bottom, right.bottom),
        (side, none.bottom, none.bottom)
    );
    // A legend at a side needs the names of its series.
    let mut unnamed = named_columns();
    unnamed.series[1].name = None;
    let plots = font_line_plots(&unnamed, &[(Some(LegendPlace::Right), title)]);
    assert_eq!(plots, [None]);
}

#[test]
fn places_the_axis_labels_from_the_label_lines() {
    // Labels of 10 pt with a 12 pt win line and a 9 pt win top: a win descent of 3 pt.
    let lines = LabelLines {
        size: points(10),
        line: points(12),
        top: points(9),
        dot_top: points(9),
        single_top: points(9),
        single_line: points(12),
        taller_line: points(12),
    };
    // The gap before the plot area is half the line and a third of the top; a value
    // label's baseline lies (10 + 9 - 3 × 3) / 4 pt below its value; a category
    // label's baseline lies the top and two thirds of it below the plot area.
    assert_eq!(lines.label_gap(), Some(points(9)));
    assert_eq!(lines.value_baseline(), Some(points(10).div_toward_zero(4)));
    assert_eq!(lines.category_baseline(), Some(points(15)));
}

/// The glyph runs of `chart`'s items in a frame of 432 by 252 pt on `area`: each run's text,
/// first glyph's place and baseline.
fn label_runs(chart: &Columns, area: ChartPlotArea) -> Vec<(String, Length, Length)> {
    let mut runs = Vec::new();
    with_layout_on(
        |p| p.with_variant(area),
        |layout| {
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(432),
                bottom: points(252),
            };
            let items = layout.columns(chart, frame).map(|(items, _)| items);
            for item in items.unwrap_or_default() {
                if let f_office_paint::Item::Glyphs(run) = item {
                    let first = run.glyphs.first().map(|g| (g.x, g.y)).unwrap();
                    runs.push((run.text, first.0, first.1));
                }
            }
        },
    );
    runs
}

/// Whether the items of `chart` in a frame of 432 by 252 pt on `area` hold all of its text, or
/// `None` when F-Office does not draw it.
fn all_text(chart: &Columns, area: ChartPlotArea) -> Option<bool> {
    let mut all = None;
    with_layout_on(
        |p| p.with_variant(area),
        |layout| {
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(432),
                bottom: points(252),
            };
            all = layout
                .columns(chart, frame)
                .map(|(_, drawn)| drawn.axes_and_legend);
        },
    );
    all
}

/// `named_columns` with category names and no title, whose text these rules draw in full.
fn drawn_text_columns() -> Columns {
    Columns {
        category_names: Some(vec!["One".to_owned(), "Two".to_owned()]),
        title: None,
        ..named_columns()
    }
}

#[test]
fn says_whether_a_drawn_chart_holds_all_of_its_text() {
    let mut chart = drawn_text_columns();
    assert_eq!(all_text(&chart, ChartPlotArea::FontLines), Some(true));
    // A title is not drawn.
    let titled = Columns {
        title: Some(Title {
            lines: 1,
            size: half_points(28),
            font: crate::props::FontRef::MinorLatin,
            text: None,
            corner: None,
            overlay: false,
        }),
        ..chart.clone()
    };
    assert_eq!(all_text(&titled, ChartPlotArea::FontLines), Some(false));
    chart.legend = None;
    assert_eq!(all_text(&chart, ChartPlotArea::FontLines), Some(true));
    // Without cached names, the category axis shows numbers, which are not drawn.
    let unnamed = Columns {
        category_names: None,
        ..chart.clone()
    };
    assert_eq!(all_text(&unnamed, ChartPlotArea::FontLines), Some(false));
    // Word's default chart, with its title and its legend, has no axis labels on
    // `DefaultChart`.
    assert_eq!(
        all_text(&named_columns(), ChartPlotArea::DefaultChart),
        Some(false)
    );
}

#[test]
fn draws_a_legend_at_the_bottom_the_top_the_right_and_the_left_in_its_own_font() {
    let place = |legend| Columns {
        legend: Some(legend),
        ..drawn_text_columns()
    };
    for legend in [
        LegendPlace::Bottom,
        LegendPlace::Top,
        LegendPlace::Right,
        LegendPlace::Left,
    ] {
        assert_eq!(
            all_text(&place(legend), ChartPlotArea::FontLines),
            Some(true),
            "{legend:?}"
        );
    }
    let other_font = Columns {
        legend_font: FontRef::Name("Georgia".to_owned()),
        ..place(LegendPlace::Right)
    };
    assert_eq!(all_text(&other_font, ChartPlotArea::FontLines), Some(true));
}

#[test]
fn draws_the_axis_labels_on_font_lines_only() {
    let mut chart = named_columns();
    chart.category_names = Some(vec!["One".to_owned(), "Two".to_owned()]);
    chart.legend = None;
    let runs = label_runs(&chart, ChartPlotArea::FontLines);
    let texts: Vec<&str> = runs.iter().map(|(text, _, _)| text.as_str()).collect();
    // The values 1 and 1 give an axis from 0 to 1.2 in steps of 0.2, and one label for each
    // step, from the lowest; then the categories.
    assert_eq!(
        texts,
        ["0", "0.2", "0.4", "0.6", "0.8", "1", "1.2", "One", "Two"]
    );
    // The value labels' baselines go up the plot area; the category labels share one
    // baseline below the lowest value label's, and the second stands right of the first.
    let baselines: Vec<Length> = runs.iter().map(|&(_, _, y)| y).collect();
    assert!(baselines[..7].windows(2).all(|pair| pair[0] > pair[1]));
    assert_eq!(baselines[7], baselines[8]);
    assert!(baselines[7] > baselines[0]);
    assert!(runs[8].1 > runs[7].1);
    // Without the names of the categories, only the value labels are drawn, and the other
    // rule draws none.
    chart.category_names = None;
    assert_eq!(label_runs(&chart, ChartPlotArea::FontLines).len(), 7);
    assert_eq!(label_runs(&chart, ChartPlotArea::DefaultChart), Vec::new());
}

/// The items of `chart` on `FontLines` in a frame of 432 by 252 pt, with the chart's label
/// lines.
fn font_line_items(chart: &Columns) -> (Vec<Item>, LabelLines) {
    let mut out = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(432),
                bottom: points(252),
            };
            let items = layout.columns(chart, frame).map(|(items, _)| items);
            out = Some((items.unwrap(), layout.label_lines(chart).unwrap()));
        },
    );
    out.unwrap()
}

/// The text, the first glyph's place and the baseline of each glyph run of `items`.
fn runs_of(items: &[Item]) -> Vec<(&str, Length, Length)> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) => {
                let first = run.glyphs.first()?;
                Some((run.text.as_str(), first.x, first.y))
            }
            _ => None,
        })
        .collect()
}

/// The left edges and middles of the squares of `side` in `items`, the legend's keys.
fn keys_of(items: &[Item], side: Length) -> Vec<(Length, Length)> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Rect(rect) if rect.width == side && rect.height == side => {
                Some((rect.x, rect.y + side.div_toward_zero(2)))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn draws_the_keys_and_names_of_a_legend_at_the_right_on_font_lines() {
    let chart = Columns {
        legend: Some(LegendPlace::Right),
        ..named_columns()
    };
    let (items, lines) = font_line_items(&chart);
    let runs = runs_of(&items);
    let texts: Vec<&str> = runs.iter().map(|&(text, _, _)| text).collect();
    assert_eq!(texts[texts.len() - 2..], ["A", "Longer"]);
    // Each key is 0.450 of the labels' line; its name starts 0.375 pt less than half a key
    // after it, with its baseline a value label's below the key's middle.
    let side = lines.of_line(450).unwrap();
    let keys = keys_of(&items, side);
    let gap = side.div_toward_zero(2) - thousandths(375);
    let down = lines.value_baseline().unwrap();
    let starts: Vec<(Length, Length)> = keys
        .iter()
        .map(|k| (k.0 + side + gap, k.1 + down))
        .collect();
    let drawn: Vec<(Length, Length)> = runs[runs.len() - 2..]
        .iter()
        .map(|&(_, x, y)| (x, y))
        .collect();
    assert_eq!(drawn, starts);
    // A legend at the left draws its keys at `frame.left + 8.25 pt + side / 2` with the same
    // vertical row step and centering as a legend at the right.
    let left = Columns {
        legend: Some(LegendPlace::Left),
        ..named_columns()
    };
    let (left_items, _) = font_line_items(&left);
    let left_keys = keys_of(&left_items, side);
    assert_eq!(left_keys.len(), 2);
    assert_eq!(left_keys[0].0, hundredths(825) + side.div_toward_zero(2));
    assert_eq!(left_keys[0].0, left_keys[1].0);
    assert_eq!(left_keys[0].1, keys[0].1);
    assert_eq!(left_keys[1].1, keys[1].1);
}

/// The widths of the names "A" and "Longer" in the legend's face, and the keys, of a chart
/// without a title whose legend stands at `place` with the text properties `legend_text`.
fn styled_keys(
    place: LegendPlace,
    legend_text: LegendText,
) -> (Vec<Length>, Vec<(Length, Length)>) {
    let chart = Columns {
        title: None,
        legend: Some(place),
        legend_text,
        ..named_columns()
    };
    let (items, lines) = font_line_items(&chart);
    let keys = keys_of(&items, lines.of_line(450).unwrap());
    (name_widths(&chart, &["A", "Longer"]), keys)
}

/// The boxes of the points of the paths of `items` that stand alone, outside a group: the
/// series lines of a line chart without a clip and the line keys of its legend.
fn path_boxes(items: &[Item]) -> Vec<Edges<Length>> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Path(path) => {
                let points: Vec<_> = path.commands.iter().flat_map(PathCommand::points).collect();
                Some(Edges {
                    left: points.iter().map(|p| p.x).min()?,
                    top: points.iter().map(|p| p.y).min()?,
                    right: points.iter().map(|p| p.x).max()?,
                    bottom: points.iter().map(|p| p.y).max()?,
                })
            }
            _ => None,
        })
        .collect()
}

/// The line keys' boxes of `items`, a line chart of two series with lines of 1 pt and a
/// legend, and the places of the legend's two names. Each key is a stroke of 19.2 pt with round
/// caps of half the line's 1 pt, in the middle of its area; the name starts 0.375 pt before the
/// area's end, its baseline a value label's (`down`) below the key's middle.
fn line_keys_and_names(
    items: &[Item],
    down: Length,
    place: LegendPlace,
) -> (Vec<Edges<Length>>, Vec<(Length, Length)>) {
    use crate::params::{CHART_LINE_KEY_AREA, CHART_LINE_KEY_STROKE};
    let keys: Vec<Edges<Length>> = path_boxes(items)
        .into_iter()
        .filter(|b| b.right - b.left == CHART_LINE_KEY_STROKE + points(1))
        .collect();
    assert_eq!(keys.len(), 2, "{place:?}");
    let runs = runs_of(items);
    let names: Vec<(Length, Length)> = runs[runs.len() - 2..]
        .iter()
        .map(|&(_, x, y)| (x, y))
        .collect();
    for (key, &(x, y)) in keys.iter().zip(&names) {
        assert_eq!(key.bottom - key.top, points(1));
        let middle = key.top + hundredths(50);
        let start = key.left + hundredths(50) + CHART_LINE_KEY_STROKE.div_toward_zero(2)
            - CHART_LINE_KEY_AREA.div_toward_zero(2);
        assert_eq!(
            x,
            start + CHART_LINE_KEY_AREA - thousandths(375),
            "{place:?}"
        );
        assert_eq!(y, middle + down, "{place:?}");
    }
    (keys, names)
}

#[test]
fn draws_a_line_charts_legend_with_line_keys_in_areas_of_24_points() {
    for place in [LegendPlace::Right, LegendPlace::Bottom, LegendPlace::Top] {
        let twin = Columns {
            title: None,
            legend: Some(place),
            ..named_columns()
        };
        let chart = Columns {
            group: ChartGroup::Lines {
                looks: vec![plain_look(); 2],
                stacking: crate::chart::BarStacking::Clustered,
                extras: None,
                secondary: None,
            },
            ..twin.clone()
        };
        let (items, lines) = font_line_items(&chart);
        let side = lines.of_line(450).unwrap();
        let (keys, names) = line_keys_and_names(&items, lines.value_baseline().unwrap(), place);
        // The squares of the column twin stand at the same height; a row's entries are wider by
        // the areas' difference, and at the right the names stand where the twin's stand.
        let (twin_items, _) = font_line_items(&twin);
        let squares = keys_of(&twin_items, side);
        assert_eq!(squares.len(), 2);
        let twin_runs = runs_of(&twin_items);
        let twin_names: Vec<Length> = twin_runs[twin_runs.len() - 2..]
            .iter()
            .map(|r| r.1)
            .collect();
        let step = names[1].0 - names[0].0;
        let twin_step = twin_names[1] - twin_names[0];
        if place == LegendPlace::Right {
            let off: Vec<i64> = names
                .iter()
                .zip(&twin_names)
                .map(|(name, twin)| (name.0 - *twin).units().abs())
                .collect();
            assert!(off.iter().all(|&o| o <= 2), "{off:?}");
            assert_eq!(step, twin_step);
        } else {
            assert!(step > twin_step, "{place:?}");
        }
        let heights: Vec<Length> = keys.iter().map(|k| k.top + hundredths(50)).collect();
        let square_heights: Vec<Length> = squares.iter().map(|s| s.1).collect();
        assert_eq!(heights, square_heights, "{place:?}");
    }
}

#[test]
fn gives_dashed_line_keys_a_wider_area_and_caps_a_keys_marker_below_the_legends_size() {
    use super::legend::Keys;
    use crate::chart::{LineDash, Marker, MarkerSymbol};
    use crate::params::{CHART_LINE_KEY_AREA, CHART_LINE_KEY_DASHED_AREA};
    let lines_of = |looks: Vec<LineLook>| Columns {
        title: None,
        legend: Some(LegendPlace::Bottom),
        group: ChartGroup::Lines {
            looks,
            stacking: crate::chart::BarStacking::Clustered,
            extras: None,
            secondary: None,
        },
        ..named_columns()
    };
    let dashed = LineLook {
        dash: Some(LineDash::Dash),
        ..plain_look()
    };
    assert_eq!(
        Keys::of(&lines_of(vec![plain_look(); 2])),
        Keys::Lines(CHART_LINE_KEY_AREA)
    );
    // One dashed series widens every key's area of the legend.
    assert_eq!(
        Keys::of(&lines_of(vec![plain_look(), dashed])),
        Keys::Lines(CHART_LINE_KEY_DASHED_AREA)
    );
    // A square marker of 17 pt shows at 0.6 of the legend's whole points, cut to a whole point,
    // at the key, on whole dots of the layout device, and at 17 pt at the points: 8.5 pt
    // counts as 8 pt.
    let marked = LineLook {
        marker: Some(Marker {
            symbol: MarkerSymbol::Square,
            size: Some(points(17)),
            fill: None,
            gradient: None,
            outline: None,
            style_color: None,
        }),
        ..plain_look()
    };
    for (half_points, cap) in [
        (12, 3),
        (15, 4),
        (17, 4),
        (18, 5),
        (22, 6),
        (27, 7),
        (48, 14),
    ] {
        let chart = Columns {
            legend_size: self::half_points(half_points),
            ..lines_of(vec![marked.clone(); 2])
        };
        let (items, _) = font_line_items(&chart);
        let small: Vec<Length> = path_boxes(&items)
            .into_iter()
            .filter(|b| b.right - b.left == b.bottom - b.top && b.right - b.left < points(16))
            .map(|b| b.right - b.left)
            .collect();
        assert_eq!(small.len(), 2, "{half_points}");
        for width in small {
            let off = (width - points(cap)).units().abs();
            assert!(off <= hundredths(12).units(), "{half_points} {width:?}");
        }
    }
}

#[test]
fn draws_an_italic_legend_in_its_face_and_leaves_out_one_with_entries_of_its_own() {
    let italic = LegendText {
        italic: true,
        ..LegendText::default()
    };
    let entries = LegendText {
        unsupported_entries: true,
        ..LegendText::default()
    };
    for place in [LegendPlace::Bottom, LegendPlace::Right] {
        let (_, regular) = styled_keys(place, LegendText::default());
        assert_eq!(regular.len(), 2);
        // The fake italic glyphs are as wide as the regular ones, so the italic keys lie where
        // the regular keys lie.
        assert_eq!(styled_keys(place, italic.clone()).1, regular, "{place:?}");
        assert_eq!(styled_keys(place, entries.clone()).1, [], "{place:?}");
    }
}

#[test]
fn draws_a_bold_legend_with_the_advances_of_its_face() {
    let bold = LegendText {
        bold: true,
        ..LegendText::default()
    };
    // The fake bold glyphs are wider: the row spaces the bold names further apart.
    let (widths, keys) = styled_keys(LegendPlace::Bottom, bold.clone());
    let (regular_widths, regular) = styled_keys(LegendPlace::Bottom, LegendText::default());
    let wider = widths[1] - regular_widths[1];
    assert!(wider > Length::ZERO);
    assert!(keys[1].0 - keys[0].0 > regular[1].0 - regular[0].0);
    // A legend at the right takes the widest bold name from the plot area, so its keys start
    // as much further left.
    let (_, keys) = styled_keys(LegendPlace::Right, bold);
    let (_, regular) = styled_keys(LegendPlace::Right, LegendText::default());
    assert_eq!(keys[0].0, regular[0].0 - wider);
}

#[test]
fn caps_a_nearly_full_legend_row_and_leaves_out_a_row_past_the_cap() {
    let chart = Columns {
        title: None,
        legend: Some(LegendPlace::Bottom),
        ..named_columns()
    };
    let (_, lines) = font_line_items(&chart);
    let side = lines.of_line(450).unwrap();
    let gap = side.div_toward_zero(2) - thousandths(375);
    let cap = points(432).checked_mul(900).unwrap().div_toward_zero(1_000);
    let named = |letters: usize| {
        let mut row = chart.clone();
        for series in &mut row.series {
            series.name = Some("n".repeat(letters));
        }
        row
    };
    // A row of two names of `letters` letters: their widths, the names and two key sides of
    // each, and what its entries count.
    let sums = |letters: usize| {
        let name = "n".repeat(letters);
        let widths = name_widths(&chart, &[&name, &name]);
        let mut sides = Length::ZERO;
        let mut entries = Length::ZERO;
        for &width in &widths {
            let entry = width + side.checked_mul(2).unwrap();
            sides += entry;
            entries += entry.checked_mul(1_200).unwrap().div_toward_zero(1_000);
        }
        (widths, sides, entries)
    };
    let last = (1..400).find(|&n| sums(n + 1).1 > cap).unwrap();
    let (widths, sides, entries) = sums(last);
    // The last row on one line counts more than the cap by its entries, so the cap and a
    // quarter of the line give its three equal spaces.
    assert!(sides <= cap && entries > cap);
    let keys = keys_of(&font_line_items(&named(last)).0, side);
    assert_eq!(keys.len(), 2);
    let drawn = [widths[0] + side + gap, widths[1] + side + gap];
    let space = (cap + lines.of_line(250).unwrap() - drawn[0] - drawn[1]).div_toward_zero(3);
    assert_eq!(keys[1].0 - keys[0].0, drawn[0] + space);
    // One letter more puts the names and sides past the cap: Word wraps the legend into a
    // two-row uniform grid stepping vertically by `row_step`.
    let wrapped = keys_of(&font_line_items(&named(last + 1)).0, side);
    assert_eq!(wrapped.len(), 2);
    assert_eq!(wrapped[0].0, wrapped[1].0);
    let step = points(6) + lines.of_line(990).unwrap();
    assert_eq!(wrapped[1].1 - wrapped[0].1, step);
}

/// The widths of `names` in the legend's face of `chart`, the sums of their advances.
fn name_widths(chart: &Columns, names: &[&str]) -> Vec<Length> {
    let mut out = Vec::new();
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let props = legend_props(chart);
            out = names
                .iter()
                .map(|name| layout.chart_text(&props, name).unwrap().width())
                .collect();
        },
    );
    out
}

#[test]
fn spaces_and_centers_a_legend_row_at_the_bottom_and_the_top_on_font_lines() {
    let chart = Columns {
        title: None,
        legend: Some(LegendPlace::Bottom),
        ..named_columns()
    };
    let (items, lines) = font_line_items(&chart);
    let side = lines.of_line(450).unwrap();
    let keys = keys_of(&items, side);
    assert_eq!(keys.len(), 2);
    // The keys' middle lies 8.94 pt and half the line inside the frame's bottom.
    let inset = hundredths(894) + lines.line.div_toward_zero(2);
    assert_eq!([keys[0].1, keys[1].1], [points(252) - inset; 2]);
    // Each entry counts 1.2 of its name and two key sides, the row a quarter of the line, and
    // what this leaves beyond the drawn entries is shared by three spaces.
    let widths = name_widths(&chart, &["A", "Longer"]);
    let gap = side.div_toward_zero(2) - thousandths(375);
    let drawn: Vec<Length> = widths.iter().map(|&width| side + gap + width).collect();
    let counted = widths
        .iter()
        .fold(lines.of_line(250).unwrap(), |sum, &width| {
            let entry = width + side.checked_mul(2).unwrap();
            sum + entry.checked_mul(1_200).unwrap().div_toward_zero(1_000)
        });
    let space = (counted - drawn[0] - drawn[1]).div_toward_zero(3);
    assert_eq!(keys[1].0 - keys[0].0, drawn[0] + space);
    // The extent from 1.125 pt and half a key before the first key to the last name's end is
    // centered on the frame.
    let twice = keys[0].0 - (side.div_toward_zero(2) + thousandths(1_125)) + keys[1].0 + drawn[1];
    let units = Length::from_units(2);
    assert!((points(432) - units..=points(432) + units).contains(&twice));
    // At the top, without a title, the keys lie as far inside the frame's top.
    let top = Columns {
        legend: Some(LegendPlace::Top),
        ..chart.clone()
    };
    let (items, _) = font_line_items(&top);
    let top_keys = keys_of(&items, side);
    assert_eq!(top_keys, [(keys[0].0, inset), (keys[1].0, inset)]);
}

#[test]
fn centers_the_rows_of_a_legend_at_the_right_in_its_area_below_the_title() {
    let chart = Columns {
        title: Some(Title {
            lines: 1,
            size: half_points(28),
            font: crate::props::FontRef::MinorLatin,
            text: None,
            corner: None,
            overlay: false,
        }),
        legend: Some(LegendPlace::Right),
        ..named_columns()
    };
    let (items, lines) = font_line_items(&chart);
    let side = lines.of_line(450).unwrap();
    let keys = keys_of(&items, side);
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0].0, keys[1].0);
    // The rows step by 6 pt and 0.990 of the line.
    assert_eq!(
        keys[1].1 - keys[0].1,
        points(6) + lines.of_line(990).unwrap()
    );
    // Their middle is the middle of the area below the title's line and 9 pt.
    let mut title_line = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| title_line = layout.chart_line(&chart, half_points(28)),
    );
    let area_top = title_line.unwrap() + points(9);
    let twice = keys[0].1 + keys[1].1 - (area_top + points(252));
    let unit = Length::from_units(1);
    assert!((-unit..=unit).contains(&twice));
}

/// A length of `hundredths` hundredths of a point.
fn hundredths(hundredths: i64) -> Length {
    Length::from_units(hundredths * Length::UNITS_PER_POINT / 100)
}

/// A length of `thousandths` thousandths of a point.
fn thousandths(thousandths: i64) -> Length {
    Length::from_units(thousandths * Length::UNITS_PER_POINT / 1_000)
}

#[test]
fn the_labels_lines_limit_the_units_of_an_automatic_axis() {
    let room = |height, line| room_units(hundredths(height), hundredths(line));
    // Calibri labels of 9 pt in a plot area of 168.87 pt: 14 lines fit, the limit is 10.
    assert_eq!(room(16_887, 1_099), 10);
    // Labels of 20 pt in 128.95 pt: 4 lines fit beside the room of 10 pt.
    assert_eq!(room(12_895, 2_441), 4);
    // Labels of 14 pt in 42.98 pt: one line fits, and so does a second only past the room.
    assert_eq!(room(4_298, 1_709), 1);
    // A plot area lower than the room still takes one unit, and no line takes the limit.
    assert_eq!(room(500, 1_709), 1);
    assert_eq!(room_units(hundredths(4_298), Length::ZERO), 10);
    // Lines that just fit: 5 lines of 16.80 pt and 10 pt in 94.00 pt.
    assert_eq!(room(9_400, 1_680), 5);
    assert_eq!(room(9_399, 1_680), 4);
}

#[test]
fn the_chart_texts_lines_limit_the_units_of_a_deleted_axis() {
    let room = |height, line| spare_room_units(hundredths(height), hundredths(line));
    // Calibri at 10 pt in a plot area of 87.03 pt without category labels: 7 lines fit, so
    // 5 units; in 85.03 pt 6 lines fit, so 4 units.
    assert_eq!(room(8_703, 1_221), 5);
    assert_eq!(room(8_503, 1_221), 4);
    // Twelve lines just fit for ten units.
    assert_eq!(room(14_652, 1_221), 10);
    assert_eq!(room(14_651, 1_221), 9);
    // A plot area of fewer than three lines still takes one unit, and the limit is ten.
    assert_eq!(room(2_000, 1_221), 1);
    assert_eq!(room(50_000, 1_221), 10);
    assert_eq!(spare_room_units(hundredths(8_703), Length::ZERO), 10);
}

#[test]
fn a_deleted_value_axis_takes_its_units_from_the_chart_text() {
    let shown = drawn_text_columns();
    let deleted = Columns {
        axis_forms: AxisForms {
            value_labels: ValueLabels::Deleted,
            ..AxisForms::default()
        },
        ..shown.clone()
    };
    let large_text = Columns {
        text_size: half_points(28),
        ..deleted.clone()
    };
    let low_box = Columns {
        plot_place: PlotPlace::Manual(PlotLayout {
            inner: true,
            edges: LayoutBox::edge(
                decimal("0.08"),
                decimal("0.3"),
                decimal("0.86"),
                decimal("0.35"),
            ),
        }),
        ..deleted.clone()
    };
    let unlabeled = Columns {
        axis_forms: AxisForms {
            value_labels: ValueLabels::Hidden,
            ..AxisForms::default()
        },
        ..shown.clone()
    };
    let unlabeled_large = Columns {
        value_label_size: half_points(40),
        ..unlabeled.clone()
    };
    let charts = [
        &deleted,
        &large_text,
        &low_box,
        &unlabeled,
        &unlabeled_large,
    ];
    let mut steps = vec![Vec::new(); charts.len()];
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartAxisRoom::LabelLines)
        },
        |layout| {
            for height in (60..=300).step_by(2) {
                let frame = Edges {
                    left: points(72),
                    top: points(85),
                    right: points(288),
                    bottom: points(85 + height),
                };
                for (chart, out) in charts.iter().zip(steps.iter_mut()) {
                    let (axis, _, _) = layout.font_line_axes_and_plot(chart, frame).unwrap();
                    out.push(axis.steps);
                }
            }
        },
    );
    let [deleted, large_text, low_box, unlabeled, unlabeled_large] = &steps[..] else {
        panic!("{steps:?}");
    };
    // The chart text's size counts: a larger chart text takes fewer units.
    assert!(
        deleted.iter().zip(large_text).all(|(d, t)| t <= d),
        "{deleted:?} {large_text:?}"
    );
    assert_ne!(deleted, large_text);
    // A manual inner box takes the units of the automatic plot area.
    assert_eq!(deleted, low_box);
    // An axis whose labels are none keeps the rule of its own labels' lines.
    assert_ne!(unlabeled, unlabeled_large);
    assert_ne!(deleted, unlabeled);
}

#[test]
fn absent_value_labels_take_no_half_line_at_the_top() {
    // The parser gives absent value labels the category labels' size, as here.
    let deleted = |size: i64, title: Option<Title>| Columns {
        axis_forms: AxisForms {
            value_labels: ValueLabels::Deleted,
            ..AxisForms::default()
        },
        label_size: half_points(size),
        value_label_size: half_points(size),
        title,
        ..drawn_text_columns()
    };
    let title = Title {
        lines: 1,
        size: half_points(28),
        font: FontRef::MinorLatin,
        text: None,
        corner: None,
        overlay: false,
    };
    let small = deleted(18, None);
    let large = deleted(40, None);
    let none_large = Columns {
        axis_forms: AxisForms {
            value_labels: ValueLabels::Hidden,
            ..AxisForms::default()
        },
        ..large.clone()
    };
    let shown_large = Columns {
        axis_forms: AxisForms::default(),
        value_label_size: half_points(18),
        ..large.clone()
    };
    let shown_large_values = Columns {
        value_label_size: half_points(40),
        ..shown_large.clone()
    };
    let titled_small = deleted(18, Some(title.clone()));
    let titled_large = deleted(40, Some(title));
    let charts = [
        &small,
        &large,
        &none_large,
        &shown_large,
        &shown_large_values,
        &titled_small,
        &titled_large,
    ];
    let frame = Edges {
        left: points(72),
        top: points(85),
        right: points(504),
        bottom: points(285),
    };
    let mut tops = Vec::new();
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartAxisRoom::LabelLines)
        },
        |layout| {
            for chart in charts {
                let (_, _, plot) = layout.font_line_axes_and_plot(chart, frame).unwrap();
                tops.push(plot.top - frame.top);
            }
        },
    );
    let [
        small,
        large,
        none_large,
        shown_large,
        shown_large_values,
        titled_small,
        titled_large,
    ] = tops[..]
    else {
        panic!("{tops:?}");
    };
    // Without labels at the left the top lies 11 pt below the frame at every size of the
    // category labels, as with value labels at 9 pt.
    for top in [small, large, none_large, shown_large] {
        assert_eq!(top, CHART_LINES_UNTITLED_TOP, "{tops:?}");
    }
    // Value labels of 20 pt take half their line.
    assert!(shown_large_values > CHART_LINES_UNTITLED_TOP, "{tops:?}");
    // Under a title the category labels' size moves the top neither.
    assert_eq!(titled_small, titled_large, "{tops:?}");
}

/// The plot areas of the unit ([`BelowLines::One`]) and the drawn plot areas of `charts` in a
/// frame 432 pt wide and 240 pt tall, with the rules of the label lines.
fn unit_and_drawn_plots(charts: &[Columns]) -> (Vec<Edges<Length>>, Vec<Edges<Length>>) {
    let frame = Edges {
        left: points(72),
        top: points(85),
        right: points(504),
        bottom: points(325),
    };
    let mut units = Vec::new();
    let mut drawn = Vec::new();
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartAxisRoom::LabelLines)
        },
        |layout| {
            for chart in charts {
                let (axis, _, plot) = layout.font_line_axes_and_plot(chart, frame).unwrap();
                let unit = layout
                    .font_line_plot_in(chart, (&axis, None), frame, BelowLines::One)
                    .unwrap();
                units.push(unit);
                drawn.push(plot);
            }
        },
    );
    (units, drawn)
}

#[test]
fn counts_the_units_in_a_plot_area_of_the_value_labels_lines() {
    let columns = |category: i64, value: i64, value_labels: ValueLabels| Columns {
        axis_forms: AxisForms {
            value_labels,
            ..AxisForms::default()
        },
        label_size: half_points(category),
        value_label_size: half_points(value),
        ..drawn_text_columns()
    };
    let charts: Vec<Columns> = [
        (18, 18, ValueLabels::Shown),
        (56, 18, ValueLabels::Shown),
        (18, 56, ValueLabels::Shown),
        (18, 56, ValueLabels::Hidden),
    ]
    .into_iter()
    .map(|(category, value, labels)| columns(category, value, labels))
    .collect();
    let (units, drawn) = unit_and_drawn_plots(&charts);
    let [small, large_categories, large_values, hidden_values] = units[..] else {
        panic!("{units:?}");
    };
    // The category labels' size does not move the plot area of the unit's top, and it moves
    // its bottom only by the part of their line that the legend's room leaves (under half a
    // point from 9 to 28 pt), where the drawn plot area takes their band.
    assert_eq!(small.top, large_categories.top, "{units:?}");
    let moved =
        small.bottom.max(large_categories.bottom) - small.bottom.min(large_categories.bottom);
    assert!(moved < points(1).div_toward_zero(2), "{units:?}");
    assert!(drawn[0].bottom - drawn[1].bottom > points(10), "{drawn:?}");
    // Value labels of 28 pt take their band below and half their line at the top, also where
    // they are set to none, which the drawn plot area's top does not take.
    assert!(large_values.bottom < small.bottom, "{units:?}");
    assert!(large_values.top > small.top, "{units:?}");
    assert_eq!(
        (hidden_values.top, hidden_values.bottom),
        (large_values.top, large_values.bottom),
        "{units:?}"
    );
    assert_eq!(drawn[3].top, drawn[0].top, "{drawn:?}");
}

#[test]
fn picks_the_unit_for_one_line_of_category_labels_before_they_turn() {
    let short = drawn_text_columns();
    let long = Columns {
        category_names: Some(vec!["Abcdefghij".repeat(6), "Two".to_owned()]),
        ..short.clone()
    };
    let frame = Edges {
        left: points(72),
        top: points(85),
        right: points(288),
        bottom: points(205),
    };
    let mut laid = Vec::new();
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartAxisRoom::LabelLines)
        },
        |layout| {
            let line = layout.chart_line(&long, long.value_label_size).unwrap();
            for chart in [&short, &long] {
                let (axis, _, plot) = layout.font_line_axes_and_plot(chart, frame).unwrap();
                laid.push((axis.steps, plot, room_units(plot.bottom - plot.top, line)));
            }
        },
    );
    let [
        (short_steps, short_plot, _),
        (long_steps, long_plot, long_room),
    ] = laid[..]
    else {
        panic!("{laid:?}");
    };
    // The long name turns and lowers the plot area's bottom, so that its own height holds
    // fewer units; the unit stays that of the plot area of one upright line.
    assert!(
        long_plot.bottom < short_plot.bottom,
        "{long_plot:?} {short_plot:?}"
    );
    assert!(long_room < long_steps, "{long_room} {long_steps}");
    assert_eq!(long_steps, short_steps);
}

#[test]
fn an_axis_of_fewer_units_takes_the_next_unit_of_the_series() {
    let values = ["37", "89", "137", "64"];
    let mut chart = columns(150, 0);
    chart.series.truncate(1);
    chart.series[0].values = values.iter().map(|v| Some(decimal(v))).collect();
    chart.categories = values.len();
    let shown = |most| {
        let axis = ValueAxis::with_most(&chart, most).unwrap();
        [axis.high, axis.unit].map(all_digits)
    };
    assert_eq!(shown(10), ["160", "20"]);
    assert_eq!(shown(4), ["150", "50"]);
    assert_eq!(shown(2), ["200", "100"]);
    assert_eq!(shown(1), ["200", "200"]);
}

/// A theme whose first line style is `emus` wide.
fn theme_with_first_line(emus: u32) -> f_office_drawingml::theme::ShapeTheme {
    let xml = format!(
        r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:fmtScheme><a:lnStyleLst><a:ln w="{emus}"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="12700"/><a:ln w="19050"/></a:lnStyleLst></a:fmtScheme></a:themeElements></a:theme>"#
    );
    let doc =
        f_office_xml::Document::parse(xml.as_bytes(), &f_office_xml::Limits::default()).unwrap();
    f_office_drawingml::theme::ShapeTheme::read(
        &doc,
        doc.root().unwrap(),
        &mut f_office_warnings::Warnings::new(),
    )
}

#[test]
fn gives_the_style_lines_and_markers_their_widths_and_sizes_from_the_theme() {
    use super::{line_width, marker_size};
    use crate::chart::{Marker, MarkerOutline, MarkerSymbol, StyleWidth};
    let marker = Marker {
        symbol: MarkerSymbol::Diamond,
        size: None,
        fill: None,
        gradient: None,
        outline: Some(MarkerOutline::STYLE),
        style_color: None,
    };
    // Word's lines and markers under themes whose first line style is 0.25 to 2 pt.
    for (emus, line_emus, points) in [
        (3_175, 9_525, 4),
        (6_350, 19_050, 6),
        (7_620, 22_860, 6),
        (9_525, 28_575, 7),
        (12_700, 38_100, 9),
        (15_875, 47_625, 10),
        (19_050, 57_150, 12),
        (25_400, 76_200, 15),
    ] {
        let theme = theme_with_first_line(emus);
        assert_eq!(
            line_width(StyleWidth::Automatic, &theme, 3),
            Length::from_emus(line_emus),
            "{emus}"
        );
        assert_eq!(
            marker_size(&marker, &theme),
            Length::from_points(points),
            "{emus}"
        );
    }
    let set = Marker {
        size: Length::from_points(5),
        ..marker
    };
    assert_eq!(
        marker_size(&set, &theme_with_first_line(6_350)),
        Length::from_points(5)
    );
}

#[test]
fn places_each_marker_part_on_whole_or_half_dots() {
    // A device of 600 dots per inch, whose dot is 0.12 pt: a marker of 5 pt is 41.67 dots, one
    // of 3 pt 25 dots, and an outline of 0.6 pt is 5 dots, an odd number.
    let device = crate::grid::Device::per_inch(600).expect("a dot is whole units");
    let dots = |tenths: i64| device.dots(tenths).div_toward_zero(10);
    let point = device.dots(100);
    let span = |part, points, odd, (place, after)| {
        marker_span(
            &device,
            part,
            Length::from_points(points).unwrap(),
            odd,
            (place, after),
        )
    };
    // Without an odd outline, a part stands around the dot nearest to the point: a diamond of
    // 5 pt is 42 dots, the size made even, and a square of 3 pt 25 dots from 13 before it.
    assert_eq!(
        span(MarkerPart::Even, 5, false, (point, true)),
        (device.dots(79), device.dots(42))
    );
    assert_eq!(
        span(MarkerPart::Whole, 3, false, (point, true)),
        (device.dots(87), device.dots(25))
    );
    // Under an odd outline, around the middle of the dot that holds the point: the square loses
    // a dot and starts on a half dot, and the lines of an x keep whole dots and gain one.
    let past = point + dots(3);
    assert_eq!(
        span(MarkerPart::Whole, 3, true, (past, true)),
        (dots(875), device.dots(24))
    );
    assert_eq!(
        span(MarkerPart::Lines, 3, true, (past, true)),
        (device.dots(88), device.dots(25))
    );
    // A point on a dot takes the dot after it across and the dot before it down.
    assert_eq!(span(MarkerPart::Even, 3, true, (point, true)).0, dots(885));
    assert_eq!(span(MarkerPart::Even, 3, true, (point, false)).0, dots(875));
}

/// The first glyph's place of each run of `text` among the items of `chart` in a frame of 432 by
/// 252 pt on the plot rule `FontLines` and the variant `labels`, and whether the items hold all
/// of its data labels, or `None` when F-Office does not draw it.
fn data_label_runs(
    chart: &Columns,
    labels: ChartDataLabels,
    text: &str,
) -> (Vec<(Length, Length)>, Option<bool>) {
    let (mut runs, mut all) = (Vec::new(), None);
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(labels)
        },
        |layout| {
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(432),
                bottom: points(252),
            };
            if let Some((items, drawn)) = layout.columns(chart, frame) {
                all = Some(drawn.data_labels);
                for item in items {
                    if let Item::Glyphs(run) = item
                        && run.text == text
                    {
                        let first = run.glyphs.first().map(|g| (g.x, g.y)).unwrap();
                        runs.push(first);
                    }
                }
            }
        },
    );
    (runs, all)
}

/// A chart of two series that show their values, the first of them `first`, in a text box of
/// the insets `top` and `bottom` and none at the sides.
fn labelled_columns(first: Decimal, (top, bottom): (Length, Length)) -> Columns {
    let mut chart = drawn_text_columns();
    for series in &mut chart.series {
        series.values[0] = Some(first);
        series.labels = SeriesLabels::Values(Box::new(DataLabelText {
            position: crate::chart::DataLabelPosition::Default,
            turn: crate::chart::DataLabelTurn::None,
            size: half_points(18),
            font: FontRef::MinorLatin,
            bold: false,
            italic: false,
            caps: crate::chart::TextCaps::None,
            fill: None,
            insets: Edges {
                left: Length::ZERO,
                top,
                right: Length::ZERO,
                bottom,
            },
            format: LabelFormat::all_digits(),
            parts: crate::chart::DataLabelParts::default(),
            show_default: true,
            point_formats: Vec::new(),
            point_overrides: Vec::new(),
            leader_lines: None,
            box_look: None,
            text_align: crate::chart::DataLabelTextAlign::default(),
            manual_size: None,
        }));
    }
    chart
}

/// The first value of [`labelled_columns`] above the crossing: 2.25.
const ABOVE: Decimal = Decimal {
    digits: 225,
    exponent: -2,
};

#[test]
fn draws_the_value_labels_at_the_outer_end_where_the_target_does() {
    let chart = labelled_columns(ABOVE, (Length::ZERO, Length::ZERO));
    // Where the target leaves them out, the chart is drawn without them and says so.
    assert_eq!(
        data_label_runs(&chart, ChartDataLabels::LeftOut, "2.25"),
        (Vec::new(), Some(false))
    );
    let (runs, all) = data_label_runs(&chart, ChartDataLabels::OuterEnd, "2.25");
    assert_eq!((runs.len(), all), (2, Some(true)));
    // The two bars of the first category stand side by side: so do their labels, on one
    // baseline.
    assert!(runs[0].0 < runs[1].0 && runs[0].1 == runs[1].1);
    // Labels in another form are not drawn, and the chart says so.
    let mut other = chart;
    other.series[1].labels = SeriesLabels::Other;
    other.other_labels = true;
    let (runs, all) = data_label_runs(&other, ChartDataLabels::OuterEnd, "2.25");
    assert_eq!((runs.len(), all), (1, Some(false)));
}

#[test]
fn puts_the_top_inset_between_a_bar_and_its_label_on_both_sides_of_the_crossing() {
    // The first glyph of the first label of the value `first`, shown as `text`, in a text box
    // of the insets `insets`.
    let place = |first: Decimal, text: &str, insets| {
        let chart = labelled_columns(first, insets);
        data_label_runs(&chart, ChartDataLabels::OuterEnd, text).0[0]
    };
    // Above a bar, the top inset raises the label by as much; the bottom inset does not move it.
    let plain = place(ABOVE, "2.25", (Length::ZERO, Length::ZERO));
    let raised = place(ABOVE, "2.25", (points(1), Length::ZERO));
    assert_eq!(raised, (plain.0, plain.1 - points(1)));
    assert_eq!(place(ABOVE, "2.25", (Length::ZERO, points(1))), plain);
    // Below a bar under the crossing, the top inset lowers it by as much; the bottom inset does
    // not move it.
    let negative = Decimal {
        digits: -225,
        exponent: -2,
    };
    let plain = place(negative, "-2.25", (Length::ZERO, Length::ZERO));
    let lowered = place(negative, "-2.25", (points(1), Length::ZERO));
    assert_eq!(lowered, (plain.0, plain.1 + points(1)));
    assert_eq!(place(negative, "-2.25", (Length::ZERO, points(1))), plain);
}

#[test]
fn sums_a_value_of_seventeen_digits_and_a_value_of_other_powers_of_ten() {
    let value = |text: &str| Decimal::parse(text).unwrap();
    // 1500 - 3.4500000000000002 = 1496.5499999999999998 has 20 digits; it keeps its highest
    // 19, rounded half away from zero.
    let total = super::sum(value("1500"), value("-3.4500000000000002")).unwrap();
    assert_eq!(total, value("1496.55"));
    let total = super::sum(value("1500"), value("-3.4500000000000042")).unwrap();
    assert_eq!(total, value("1496.549999999999996"));
    assert_eq!(super::sum(value("1"), value("2")).unwrap(), value("3"));
}

#[test]
fn writes_data_labels_in_their_format_with_its_blanks_and_its_color() {
    let separators = crate::NumberSeparators::new('.', ',').unwrap();
    let in_format = |first: Decimal, code: &str| {
        let mut chart = labelled_columns(first, (Length::ZERO, Length::ZERO));
        for series in &mut chart.series {
            if let SeriesLabels::Values(labels) = &mut series.labels {
                labels.format = LabelFormat::code(code, separators).unwrap();
            }
        }
        chart
    };
    let first_run = |chart: &Columns, text: &str| {
        let mut found = None;
        with_layout_on(
            |p| {
                p.with_variant(ChartPlotArea::FontLines)
                    .with_variant(ChartDataLabels::OuterEnd)
            },
            |layout| {
                let frame = Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: points(432),
                    bottom: points(252),
                };
                let (items, _) = layout.columns(chart, frame).unwrap();
                found = items.into_iter().find_map(|item| match item {
                    Item::Glyphs(run) if run.text == text => {
                        Some((run.glyphs[0].x, run.glyphs[0].y, run.color))
                    }
                    _ => None,
                });
            },
        );
        found.unwrap()
    };
    let accounting = r"#,##0.0_);[Red]\(#,##0.0\)";
    // A blank before the text is as wide as a parenthesis, and the label centered with it on
    // its bar: the text starts right of the same text without the blank, by less than the
    // blank. The blank at the end takes no room.
    let plain = first_run(&in_format(ABOVE, "0.0"), "2.3");
    let blank = first_run(&in_format(ABOVE, "_(0.0"), "2.3");
    assert!(blank.0 > plain.0 && blank.0 - plain.0 < points(3));
    assert_eq!((blank.1, blank.2), (plain.1, plain.2));
    assert_eq!(first_run(&in_format(ABOVE, accounting), "2.3"), plain);
    // Below zero, the second section writes the value in parentheses, in red.
    let negative = Decimal {
        digits: -225,
        exponent: -2,
    };
    let red = first_run(&in_format(negative, accounting), "(2.3)");
    assert_eq!(red.2, crate::params::CHART_FORMAT_RED);
    // A blank at the end of the value labels takes the room of a space, whatever its
    // character: the labels end as far left of the labels' gap, and the plot area starts as
    // far right, with its bars and their data labels, as with a space written at the end.
    let axis = |code: &str| {
        let mut chart = labelled_columns(ABOVE, (Length::ZERO, Length::ZERO));
        chart.value_format = LabelFormat::code(code, separators);
        chart
    };
    let (plain, blank, spaced) = (axis("0.0"), axis("0.0_)"), axis("0.0\\ "));
    assert_eq!(first_run(&blank, "2.5").0, first_run(&plain, "2.5").0);
    assert_eq!(first_run(&blank, "2.25").0, first_run(&spaced, "2.25").0);
    assert!(first_run(&blank, "2.25").0 > first_run(&plain, "2.25").0);
}

#[test]
fn centers_each_line_of_a_title_and_steps_its_baselines_by_the_single_line() {
    use crate::chart::TitleText;
    use crate::params::CHART_TITLE_LINE_TOP;
    let text = |lines: &[&str]| TitleText {
        kern: 0,
        lines: lines.iter().map(|&line| line.to_owned()).collect(),
        font: FontRef::MinorLatin,
        complex: crate::chart::ComplexText::default(),
        bold: false,
        italic: false,
        caps: crate::chart::TextCaps::None,
        fill: None,
        styled_lines: None,
    };
    let title = |lines: &[&str]| Title {
        lines: lines.len(),
        size: half_points(28),
        font: crate::props::FontRef::MinorLatin,
        text: Some(text(lines)),
        corner: None,
        overlay: false,
    };
    let frame = Edges {
        left: points(10),
        top: points(20),
        right: points(442),
        bottom: points(272),
    };
    let chart = columns(219, -27);
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let face = layout
                .shaper
                .face(&super::chart_props(&chart, half_points(28)), true)
                .and_then(|face| layout.shaper.faces().get(face).copied())
                .unwrap();
            let (line, descent) = (face.line_height(), face.win_line() - face.win_top());
            let items = layout
                .chart_title(&title(&["Ab", "", "Wide"]), frame)
                .unwrap();
            let runs: Vec<_> = items
                .into_iter()
                .filter_map(|item| match item {
                    Item::Glyphs(run) => Some(run),
                    _ => None,
                })
                .collect();
            // The empty line draws nothing and keeps its place.
            assert_eq!(runs.len(), 2);
            let first = frame.top + CHART_TITLE_LINE_TOP + line - descent;
            assert_within_a_dot(runs[0].glyphs[0].y, first);
            assert_within_a_dot(runs[1].glyphs[0].y, first + line * 2);
            for (run, shown) in runs.iter().zip(["Ab", "Wide"]) {
                let width = layout
                    .chart_text(&super::chart_props(&chart, half_points(28)), shown)
                    .unwrap()
                    .width();
                let middle = (frame.left + frame.right).div_toward_zero(2);
                assert_within_a_dot(run.glyphs[0].x, middle - width.div_toward_zero(2));
            }
            // A word alone wider than the title's share of the frame draws no title.
            let narrow = Edges {
                right: frame.left + points(5),
                ..frame
            };
            assert!(layout.chart_title(&title(&["Wide"]), narrow).is_none());
            // A title whose text the reader does not keep draws none.
            let kept = Title {
                text: None,
                ..title(&["Ab"])
            };
            assert!(layout.chart_title(&kept, frame).is_none());
        },
    );
}

#[test]
fn chart_text_draws_right_to_left_words_joined_in_the_chart_text_order() {
    let chart = columns(219, -27);
    crate::layout::testing::with_layout_of(
        &crate::layout::testing::LamAlef,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let props = super::category_props(&chart, half_points(20));
            let drawn = |layout: &mut crate::layout::Layout<'_>, text: &str| {
                let shaped = layout.chart_text(&props, text).unwrap();
                let glyphs: usize = shaped.runs.iter().map(|run| run.glyphs.len()).sum();
                (shaped.plain_text(), glyphs)
            };
            // The lam and the alef after it are one glyph, and the word reads from right to
            // left.
            assert_eq!(
                drawn(layout, "\u{0627}\u{0644}\u{0633}\u{0644}\u{0627}\u{0645}"),
                (
                    "\u{0645}\u{0644}\u{0627}\u{0633}\u{0644}\u{0627}".to_owned(),
                    5
                )
            );
            // A number stands left of the word before it, and a space with that word.
            assert_eq!(
                drawn(layout, "\u{0645}\u{0646} 15").0,
                "15 \u{0646}\u{0645}"
            );
            // Latin text keeps its order.
            assert_eq!(drawn(layout, "Total 15").0, "Total 15");
        },
    );
}

#[test]
fn draws_chart_text_in_its_capitals() {
    use crate::chart::TextCaps;
    let mut chart = columns(219, -27);
    chart.axis_styles.category.caps = TextCaps::All;
    chart.legend_text.caps = TextCaps::All;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            // Each run kerns, and the fake faces kern only "V" before "A", so the capitals of
            // the text below are narrower than its letters.
            let mut drawn = |props: &crate::props::RunProps, text: &str| {
                let props = crate::props::RunProps {
                    kern: Some(1),
                    ..props.clone()
                };
                let shaped = layout.chart_text(&props, text).unwrap();
                (shaped.plain_text(), shaped.width())
            };
            let (capitals, kerned) =
                drawn(&super::category_props(&chart, half_points(20)), "Nova 15");
            assert_eq!(capitals, "NOVA 15");
            // The value axis' labels keep their letters, and capitals take their own room.
            let (letters, unkerned) =
                drawn(&super::chart_props(&chart, half_points(20)), "Nova 15");
            assert_eq!(letters, "Nova 15");
            assert_eq!(
                drawn(&super::chart_props(&chart, half_points(20)), "NOVA 15").1,
                kerned
            );
            assert_ne!(kerned, unkerned);
            assert_eq!(drawn(&legend_props(&chart), "Sales").0, "SALES");
        },
    );
}

#[test]
fn draws_chart_small_capitals_at_four_fifths_of_the_size_with_full_spaces() {
    use crate::chart::TextCaps;
    let mut chart = columns(219, -27);
    chart.axis_styles.category.caps = TextCaps::Small;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            // The fake faces' glyphs are half an em wide. At 9 pt, a chart's capital and space
            // take 4.5 pt each and its small capital 3.6 pt, half of 4/5 of 9 pt, where a
            // document's text draws the space small too and rounds 7.2 pt to 7.
            let mut width = |props: &crate::props::RunProps| {
                layout.chart_text(props, "A b").map(|text| text.width())
            };
            let small = width(&super::category_props(&chart, half_points(18)));
            assert_eq!(
                small,
                Some(Length::from_units(126 * Length::UNITS_PER_POINT / 10))
            );
            let body = crate::props::RunProps {
                small_caps: Some(true),
                ..super::chart_props(&chart, half_points(18))
            };
            assert_eq!(
                width(&body),
                Some(Length::from_units(115 * Length::UNITS_PER_POINT / 10))
            );
        },
    );
}

/// The test fonts of the rule of the heights of chart text: the face "Tall Fake" reaches 1,000
/// of the em's 1,000 units above the baseline and 300 below it, where the other faces reach 800
/// and 200.
const TALL: crate::layout::testing::Heights = crate::layout::testing::Heights {
    family: "Tall Fake",
    ascent: 1000,
    descent: 300,
};

/// A chart of two series in two categories whose labels are 10 pt and whose complex script
/// text takes the face "Tall Fake".
fn tall_complex_columns() -> Columns {
    Columns {
        category_names: Some(vec!["One".to_owned(), "Two".to_owned()]),
        category_complex_font: Some(FontRef::Name(TALL.family.to_owned())),
        legend_complex_font: Some(FontRef::Name(TALL.family.to_owned())),
        label_size: half_points(20),
        legend_size: half_points(20),
        value_label_size: half_points(20),
        ..named_columns()
    }
}

/// The frame of 432 by 252 pt of the chart tests.
fn test_frame() -> Edges<Length> {
    Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    }
}

#[test]
fn takes_the_heights_of_arabic_or_hebrew_chart_text_from_the_faces_that_draw_it() {
    use super::labels::TextHeights;
    let chart = tall_complex_columns();
    crate::layout::testing::with_layout_of(
        &TALL,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let props = super::category_props(&chart, half_points(20));
            let mut heights = |text: &str| layout.chart_text(&props, text).unwrap().heights;
            let tall = Some(TextHeights {
                top: points(10),
                descent: points(3),
            });
            assert_eq!(heights("\u{0627}\u{0628}"), tall);
            // Latin letters beside them take the top and the descent of the Latin face, which
            // are smaller.
            assert_eq!(heights("AB \u{0627}\u{0628}"), tall);
            // A text without such letters stands on the lines of its run's face.
            assert_eq!(heights("AB"), None);
        },
    );
}

#[test]
fn stands_a_row_of_arabic_category_labels_on_the_heights_of_their_faces() {
    let latin = tall_complex_columns();
    let arabic = Columns {
        category_names: Some(vec!["\u{0627}\u{0628}".to_owned(), "One".to_owned()]),
        ..latin.clone()
    };
    let frame = test_frame();
    crate::layout::testing::with_layout_of(
        &TALL,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let lines = layout.label_lines(&latin).unwrap();
            assert_eq!((lines.top, lines.line), (points(8), points(10)));
            let latin_plot = layout
                .font_line_plot(&latin, &ValueAxis::of(&latin).unwrap(), frame)
                .unwrap();
            let plot = layout
                .font_line_plot(&arabic, &ValueAxis::of(&arabic).unwrap(), frame)
                .unwrap();
            // The row is as tall as the Arabic label's top and descent, 13 pt, where a row in
            // the Latin face is 10 pt, so the plot area's bottom rises by 3 pt.
            assert_eq!(latin_plot.bottom - plot.bottom, points(3));
            // Each label stands its own top below the gap above the row: the Latin label where
            // a row in the Latin face puts it, and the Arabic label 2 pt lower.
            let items = layout.columns(&arabic, frame).unwrap().0;
            let runs = runs_of(&items);
            let baseline = |text: &str| runs.iter().find(|run| run.0.contains(text)).unwrap().2;
            assert_eq!(
                baseline("One"),
                plot.bottom + lines.category_baseline().unwrap()
            );
            assert_eq!(baseline("\u{0628}") - baseline("One"), points(2));
        },
    );
}

#[test]
fn stands_an_arabic_legend_name_its_own_top_below_the_top_of_its_row() {
    let latin = tall_complex_columns();
    let mut arabic = latin.clone();
    arabic.series[0].name = Some("\u{0627}\u{0628}".to_owned());
    let frame = test_frame();
    crate::layout::testing::with_layout_of(
        &TALL,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let latin_plot = layout
                .font_line_plot(&latin, &ValueAxis::of(&latin).unwrap(), frame)
                .unwrap();
            let plot = layout
                .font_line_plot(&arabic, &ValueAxis::of(&arabic).unwrap(), frame)
                .unwrap();
            // The legend keeps the room of its face.
            assert_eq!(plot, latin_plot);
            let items = layout.columns(&arabic, frame).unwrap().0;
            let runs = runs_of(&items);
            let baseline = |text: &str| runs.iter().find(|run| run.0.contains(text)).unwrap().2;
            assert_eq!(baseline("\u{0628}") - baseline("Longer"), points(2));
        },
    );
}

#[test]
fn takes_the_line_of_an_arabic_title_from_its_faces_and_the_title_face() {
    use crate::chart::{ComplexText, TitleText};
    let title = |line: &str| Title {
        lines: 1,
        size: half_points(28),
        font: FontRef::MinorLatin,
        text: Some(TitleText {
            kern: 0,
            lines: vec![line.to_owned()],
            font: FontRef::MinorLatin,
            complex: ComplexText {
                font: Some(FontRef::Name(TALL.family.to_owned())),
                lang: None,
                breaks_as: None,
            },
            bold: false,
            italic: false,
            caps: crate::chart::TextCaps::None,
            fill: None,
            styled_lines: None,
        }),
        corner: None,
        overlay: false,
    };
    let (latin, arabic) = (title("Ab"), title("\u{0627}\u{0628}"));
    let frame = test_frame();
    crate::layout::testing::with_layout_of(
        &TALL,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let mut baseline = |title: &Title| {
                let items = layout.chart_title(title, frame).unwrap();
                runs_of(&items)[0].2
            };
            // At 14 pt the title's face reaches 11.2 pt above the baseline and 2.8 pt below
            // it, and the face of the Arabic letters 14 pt and 4.2 pt: the Arabic title stands
            // 2.8 pt lower, and its line is 4.2 pt taller.
            assert_within_a_dot(baseline(&arabic) - baseline(&latin), thousandths(2_800));
            let mut height = |title: &Title| {
                layout
                    .title_block_height(title, &title.font, frame)
                    .unwrap()
            };
            assert_within_a_dot(height(&arabic) - height(&latin), thousandths(4_200));
        },
    );
}

#[test]
fn complex_face_takes_the_theme_face_for_the_script_of_the_language_or_letters() {
    use super::labels::complex_face;
    use super::order::LetterScript::{Arabic, Hebrew};
    let theme = crate::styles::Theme {
        scripts: crate::styles::MinorMajor {
            minor: vec![
                ("Arab".to_owned(), "Tahoma".to_owned()),
                ("Hebr".to_owned(), "Courier New".to_owned()),
            ],
            major: Vec::new(),
        },
        ..crate::styles::Theme::default()
    };
    let named = FontRef::Name("Times New Roman".to_owned());
    assert_eq!(complex_face(&theme, None, None, Arabic), "Tahoma");
    assert_eq!(
        complex_face(&theme, Some(&FontRef::MinorBidi), None, Hebrew),
        "Courier New"
    );
    assert_eq!(
        complex_face(&theme, None, Some("he-IL"), Hebrew),
        "Courier New"
    );
    assert_eq!(
        complex_face(&theme, Some(&FontRef::MinorBidi), Some("en-US"), Arabic),
        "Arial"
    );
    assert_eq!(
        complex_face(&theme, Some(&named), None, Arabic),
        "Times New Roman"
    );
    let plain = crate::styles::Theme::default();
    assert_eq!(complex_face(&plain, None, None, Hebrew), "Arial");
}

#[test]
fn chart_text_steps_a_kerned_run_by_its_pair_kerning() {
    let chart = columns(219, -27);
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let mut width = |kern| {
                let props = crate::props::RunProps {
                    kern: Some(kern),
                    ..super::chart_props(&chart, half_points(28))
                };
                layout
                    .chart_text(&props, "AVATAR To")
                    .map(|text| text.width())
            };
            // A threshold of 0 kerns no size, and one above the size kerns nothing either.
            let plain = width(0).unwrap();
            assert_eq!(width(29), Some(plain));
            // At or below the size, the pairs close up.
            let kerned = width(28).unwrap();
            assert!(kerned < plain, "{kerned:?} {plain:?}");
            assert_eq!(width(1), Some(kerned));
        },
    );
}

#[test]
fn puts_a_title_at_the_corner_of_its_manual_layout_centered_on_its_widest_line() {
    use crate::chart::{Decimal, LayoutCorner, TitleText};
    use crate::params::{CHART_TITLE_CORNER_LEFT, CHART_TITLE_CORNER_TOP};
    let part = |digits| Decimal {
        digits,
        exponent: -2,
    };
    let title = |x| Title {
        lines: 2,
        size: half_points(28),
        font: crate::props::FontRef::MinorLatin,
        text: Some(TitleText {
            kern: 0,
            lines: vec!["Ab".to_owned(), "Wide".to_owned()],
            font: FontRef::MinorLatin,
            complex: crate::chart::ComplexText::default(),
            bold: false,
            italic: false,
            caps: crate::chart::TextCaps::None,
            fill: None,
            styled_lines: None,
        }),
        corner: Some(LayoutCorner::edge(part(x), part(5))),
        overlay: false,
    };
    let frame = Edges {
        left: points(10),
        top: points(20),
        right: points(442),
        bottom: points(280),
    };
    let chart = columns(219, -27);
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let props = super::chart_props(&chart, half_points(28));
            let face = layout
                .shaper
                .face(&props, true)
                .and_then(|face| layout.shaper.faces().get(face).copied())
                .unwrap();
            let (line, descent) = (face.line_height(), face.win_line() - face.win_top());
            let short = layout.chart_text(&props, "Ab").unwrap().width();
            let wide = layout.chart_text(&props, "Wide").unwrap().width();
            let starts = |layout: &mut crate::layout::Layout<'_>, x| {
                let items = layout.chart_title(&title(x), frame).unwrap();
                let runs: Vec<_> = items
                    .into_iter()
                    .filter_map(|item| match item {
                        Item::Glyphs(run) => Some((run.glyphs[0].x, run.glyphs[0].y)),
                        _ => None,
                    })
                    .collect();
                runs
            };
            // At 0.25 and 0.05 of the frame: the box at 118 pt and 33 pt.
            let runs = starts(layout, 25);
            let first = points(33) + CHART_TITLE_CORNER_TOP + line - descent;
            let left = points(118) + CHART_TITLE_CORNER_LEFT;
            let middle = left + wide.div_toward_zero(2);
            assert_within_a_dot(runs[0].0, middle - short.div_toward_zero(2));
            assert_within_a_dot(runs[0].1, first);
            assert_within_a_dot(runs[1].0, left);
            assert_within_a_dot(runs[1].1, first + line);
            // Near the right edge, the box moves left so that the widest line ends inside it.
            let runs = starts(layout, 99);
            assert_within_a_dot(runs[1].0, frame.right - CHART_TITLE_CORNER_LEFT - wide);
        },
    );
}

#[test]
fn breaks_a_title_wider_than_its_share_of_the_frame_at_its_spaces() {
    use crate::chart::TitleText;
    use crate::params::{CHART_TITLE_LINE_INSET, CHART_TITLE_LINE_SHARE};
    let title = |line: &str| Title {
        lines: 1,
        size: half_points(28),
        font: crate::props::FontRef::MinorLatin,
        text: Some(TitleText {
            kern: 0,
            lines: vec![line.to_owned()],
            font: FontRef::MinorLatin,
            complex: crate::chart::ComplexText::default(),
            bold: false,
            italic: false,
            caps: crate::chart::TextCaps::None,
            fill: None,
            styled_lines: None,
        }),
        corner: None,
        overlay: false,
    };
    let chart = columns(219, -27);
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let props = super::chart_props(&chart, half_points(28));
            let two = layout.chart_text(&props, "Ab Cd").unwrap().width();
            let three = layout.chart_text(&props, "Ab Cd Ef").unwrap().width();
            // A frame whose share, less the inset, holds the first two words and not the third.
            let width = (two + CHART_TITLE_LINE_INSET)
                .checked_mul(1000)
                .unwrap()
                .div_toward_zero(CHART_TITLE_LINE_SHARE)
                + points(1);
            let frame = Edges {
                left: points(10),
                top: points(20),
                right: points(10) + width,
                bottom: points(272),
            };
            let limit = width
                .checked_mul(CHART_TITLE_LINE_SHARE)
                .unwrap()
                .div_toward_zero(1000)
                - CHART_TITLE_LINE_INSET;
            assert!(two <= limit && three > limit);
            let items = layout.chart_title(&title("Ab Cd Ef"), frame).unwrap();
            let runs: Vec<_> = items
                .into_iter()
                .filter_map(|item| match item {
                    Item::Glyphs(run) => Some(run),
                    _ => None,
                })
                .collect();
            let shown: Vec<usize> = runs.iter().map(|run| run.glyphs.len()).collect();
            assert_eq!(shown, [5, 2]);
            let face = layout
                .shaper
                .face(&props, true)
                .and_then(|face| layout.shaper.faces().get(face).copied())
                .unwrap();
            assert_eq!(
                runs[1].glyphs[0].y - runs[0].glyphs[0].y,
                face.line_height()
            );
            assert_eq!(layout.title_line_count(&title("Ab Cd Ef"), frame), Some(2));
            // A title that fits stays on one line.
            assert_eq!(layout.title_line_count(&title("Ab Cd"), frame), Some(1));
        },
    );
}

/// A title text of `lines` in the theme's minor Latin font, neither bold nor italic, as written,
/// without kerning, fill or styled lines.
fn plain_title_text(lines: &[&str]) -> crate::chart::TitleText {
    crate::chart::TitleText {
        kern: 0,
        lines: lines.iter().map(|s| (*s).to_owned()).collect(),
        font: FontRef::MinorLatin,
        complex: crate::chart::ComplexText::default(),
        bold: false,
        italic: false,
        caps: crate::chart::TextCaps::None,
        fill: None,
        styled_lines: None,
    }
}

#[test]
fn keeps_leading_and_double_spaces_and_trims_trailing_in_chart_titles() {
    use crate::params::{CHART_TITLE_LINE_INSET, CHART_TITLE_LINE_SHARE};

    fn glyph_runs(items: Vec<Item>) -> Vec<f_office_paint::GlyphRun> {
        items
            .into_iter()
            .filter_map(|item| match item {
                Item::Glyphs(run) => Some(run),
                _ => None,
            })
            .collect()
    }

    let make_title = |lines: &[&str]| Title {
        lines: lines.len(),
        size: half_points(28),
        font: FontRef::MinorLatin,
        text: Some(plain_title_text(lines)),
        corner: None,
        overlay: false,
    };
    let frame_for = |target: Length| {
        let width = (target + CHART_TITLE_LINE_INSET)
            .checked_mul(1000)
            .unwrap()
            .div_toward_zero(CHART_TITLE_LINE_SHARE)
            + points(1);
        Edges {
            left: points(10),
            top: points(20),
            right: points(10) + width,
            bottom: points(272),
        }
    };
    let chart = columns(219, -27);
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let props = super::chart_props(&chart, half_points(28));
            let frame = frame_for(layout.chart_text(&props, "Ab Cd").unwrap().width());
            let wider = frame_for(layout.chart_text(&props, "Ab  Cd").unwrap().width());
            // Double spaces: dropped at the line break when they exceed `limit`, kept when they fit.
            let tight_lens: Vec<usize> = glyph_runs(
                layout
                    .chart_title(&make_title(&["Ab  Cd Ef"]), frame)
                    .unwrap(),
            )
            .iter()
            .map(|r| r.glyphs.len())
            .collect();
            let wide_lens: Vec<usize> = glyph_runs(
                layout
                    .chart_title(&make_title(&["Ab  Cd Ef"]), wider)
                    .unwrap(),
            )
            .iter()
            .map(|r| r.glyphs.len())
            .collect();
            assert_eq!(tight_lens, [2, 5]);
            assert_eq!(wide_lens, [6, 2]);
            // Trailing spaces do not push a fitting line onto a second line or shift its start.
            let plain_x = glyph_runs(layout.chart_title(&make_title(&["Ab Cd"]), frame).unwrap())
                [0]
            .glyphs[0]
                .x;
            let trail_x = glyph_runs(
                layout
                    .chart_title(&make_title(&["Ab Cd   "]), frame)
                    .unwrap(),
            )[0]
            .glyphs[0]
                .x;
            assert_eq!(plain_x, trail_x);
            // Leading spaces stay on line 0 and shift its first visible glyph right.
            let short_x =
                glyph_runs(layout.chart_title(&make_title(&["Ab"]), frame).unwrap())[0].glyphs[0].x;
            let lead_x = glyph_runs(layout.chart_title(&make_title(&[" Ab"]), frame).unwrap())[0]
                .glyphs[1]
                .x;
            assert!(lead_x > short_x);
            // A space-only middle paragraph draws nothing and reserves one single line.
            let spaced = make_title(&["Ab", " ", "Cd"]);
            let runs = glyph_runs(layout.chart_title(&spaced, frame).unwrap());
            let face = layout
                .shaper
                .face(&props, true)
                .and_then(|f| layout.shaper.faces().get(f).copied())
                .unwrap();
            assert_eq!(runs.len(), 2);
            assert_eq!(
                runs[1].glyphs[0].y - runs[0].glyphs[0].y,
                face.line_height() * 2
            );
            assert_eq!(layout.title_line_count(&spaced, frame), Some(3));
        },
    );
}

#[test]
fn lays_out_mixed_format_chart_and_axis_titles() {
    use crate::chart::{AxisTitle, AxisTitles, TitleAlong, TitleParagraph, TitleRun, TitleText};

    let run = |text: &str, size: i64, bold: bool| TitleRun {
        kern: 0,
        text: text.to_owned(),
        size: half_points(size),
        font: FontRef::MinorLatin,
        complex: crate::chart::ComplexText::default(),
        bold,
        italic: false,
        caps: crate::chart::TextCaps::None,
        fill: None,
        baseline: 0,
    };
    let para = |runs: Vec<TitleRun>, size: i64| TitleParagraph {
        runs,
        default_size: half_points(size),
    };
    let text = |lines: &[&str], styled: Vec<TitleParagraph>| TitleText {
        bold: true,
        styled_lines: Some(styled),
        ..plain_title_text(lines)
    };
    let styled_title = Title {
        lines: 2,
        size: half_points(28),
        font: FontRef::MinorLatin,
        text: Some(text(
            &["Before after", "Sub"],
            vec![
                para(
                    vec![
                        run("Before", 28, true),
                        run(" ", 36, true),
                        run("after", 28, false),
                    ],
                    28,
                ),
                para(vec![run("Sub", 20, false)], 20),
            ],
        )),
        corner: None,
        overlay: false,
    };
    let mut chart = columns(219, -27);
    chart.axis_titles = AxisTitles::Drawn {
        value: Some(Box::new(AxisTitle {
            size: half_points(20),
            text: text(
                &["Sales (US$)"],
                vec![para(
                    vec![run("Sales", 20, true), run(" (US$)", 20, false)],
                    20,
                )],
            ),
            corner: None,
            turn: None,
            along: TitleAlong::Middle,
            overlay: false,
        })),
        category: Some(Box::new(AxisTitle {
            size: half_points(24),
            text: text(
                &["Top", "Bot"],
                vec![
                    para(vec![run("Top", 24, true)], 24),
                    para(vec![run("Bot", 18, false)], 18),
                ],
            ),
            corner: None,
            turn: None,
            along: TitleAlong::Middle,
            overlay: false,
        })),
    };
    let frame = Edges {
        left: points(72),
        top: points(85),
        right: points(504),
        bottom: points(337),
    };
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let h18 = layout.chart_line(&chart, half_points(36)).unwrap();
            let h10 = layout.chart_line(&chart, half_points(20)).unwrap();
            let block = layout
                .title_block_height(&styled_title, &chart.font, frame)
                .unwrap();
            assert_eq!(block, h18 + h10);
            assert_eq!(layout.chart_title(&styled_title, frame).unwrap().len(), 4);
            let (left_room, bottom_room) = layout.axis_title_rooms(&chart, frame).unwrap();
            assert!(left_room > h10);
            assert!(bottom_room > layout.chart_line(&chart, half_points(24)).unwrap());
        },
    );
}

/// One series of the values 3, 5, 1, 8 and 4 in a chart of `group` without a legend or a title.
fn five_points(group: ChartGroup) -> Columns {
    let one = Series {
        fill: SeriesFill::Color(DrawColor::rgb(Rgb::default())),
        values: ["3", "5", "1", "8", "4"].map(|v| Some(decimal(v))).to_vec(),
        name: None,
        labels: SeriesLabels::Hidden,
    };
    Columns {
        legend: None,
        ..Columns::plain(vec![one], 5, group, None)
    }
}

/// The x values 0, 2.25, 4.5, 6.75 and 9 of the series of [`five_points`].
fn quarter_x_values() -> Vec<Vec<Option<Decimal>>> {
    vec![
        ["0", "2.25", "4.5", "6.75", "9"]
            .map(|x| Some(decimal(x)))
            .to_vec(),
    ]
}

/// A line of 1 pt without markers.
fn plain_look() -> LineLook {
    LineLook {
        width: Some(StyleWidth::Set(points(1))),
        marker: None,
        form: LineForm::Straight,
        dash: None,
        compound: CompoundLine::Single,
    }
}

#[test]
fn draws_a_compound_series_line_as_its_bands_with_a_half_disc_at_each_end() {
    use f_office_paint::stroke;
    let ends = [
        Point {
            x: Length::ZERO,
            y: Length::ZERO,
        },
        Point {
            x: points(100),
            y: Length::ZERO,
        },
    ];
    let width = hundredths(225);
    assert_eq!(
        super::line_commands(&ends, width, &plain_look()),
        Some(stroke::round_line(&ends, width.div_toward_zero(2)))
    );
    let double = LineLook {
        compound: CompoundLine::Double,
        ..plain_look()
    };
    let commands = super::line_commands(&ends, width, &double).unwrap();
    let starts: Vec<Point> = commands
        .iter()
        .filter_map(|command| match command {
            PathCommand::MoveTo(start) => Some(*start),
            _ => None,
        })
        .collect();
    // Two bands of a third of the width, each outlined from its edge toward the normal (-dy, dx)
    // of the line, at -1/3 and +1 of half the width, and two half discs of the full width.
    assert_eq!(starts.len(), 4);
    assert_eq!(starts[0].y, -width.div_toward_zero(6));
    assert_eq!(starts[1].y, width.div_toward_zero(2));
    assert_eq!(starts[2].x, Length::ZERO);
    assert_eq!(starts[3].x, points(100));
}

#[test]
fn ends_a_scatter_charts_plot_area_half_its_last_x_label_left_of_its_twins() {
    use super::steps::{UnitRoom, x_units};
    let scatter = five_points(ChartGroup::Scatter {
        looks: vec![plain_look()],
        x_values: quarter_x_values(),
        x_scale: SetScale::default(),
    });
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(300),
                bottom: points(216),
            };
            let plot = Edges {
                left: points(21),
                top: points(10),
                right: points(289),
                bottom: points(180),
            };
            let props = super::chart_props(&scatter, scatter.label_size);
            let zero = layout.chart_text(&props, "0").unwrap().width();
            let unit = UnitRoom::of(zero, [decimal("9")]);
            let (axis, _, right) = layout
                .x_axis(
                    &scatter,
                    (&quarter_x_values(), SetScale::default(), None),
                    (frame, plot),
                )
                .unwrap();
            // The axis over the quarter-step x values, from zero to the first multiple of its unit
            // at or above 1.05 times 9, in no more units than the frame holds.
            assert!(axis.steps <= x_units(points(300), unit));
            assert_eq!(axis.low, decimal("0"));
            assert!(axis.high >= decimal("9.45"));
            let last = all_digits(axis.label(axis.steps).unwrap());
            let width = layout.chart_text(&props, &last).unwrap().width();
            assert_eq!(right, plot.right - width.div_toward_zero(2));
            // The points at the axis' ends lie exactly at the plot area's edges.
            let span = (plot.left, right);
            assert_eq!(layout.place(&axis, span, axis.low), Some(plot.left));
            assert_eq!(layout.place(&axis, span, axis.high), Some(right));
        },
    );
}

#[test]
fn draws_a_scatter_chart_with_its_line_chart_twins_value_labels_and_its_x_labels() {
    let twin = five_points(ChartGroup::Lines {
        looks: vec![plain_look()],
        stacking: crate::chart::BarStacking::Clustered,
        extras: None,
        secondary: None,
    });
    let scatter = five_points(ChartGroup::Scatter {
        looks: vec![plain_look()],
        x_values: quarter_x_values(),
        x_scale: SetScale::default(),
    });
    let twin_runs = label_runs(&twin, ChartPlotArea::FontLines);
    let runs = label_runs(&scatter, ChartPlotArea::FontLines);
    // The twin has no category names, so its runs are its value labels, which the scatter
    // chart draws first and alike.
    assert!(twin_runs.len() >= 2);
    assert_eq!(runs.get(..twin_runs.len()), Some(&twin_runs[..]));
    assert_x_labels(runs.get(twin_runs.len()..).unwrap_or_default(), &twin_runs);
    assert_eq!(all_text(&scatter, ChartPlotArea::FontLines), Some(true));
}

/// Asserts that `x_labels` start at 0 and stand from left to right on one baseline below the
/// value labels `value_labels`.
fn assert_x_labels(
    x_labels: &[(String, Length, Length)],
    value_labels: &[(String, Length, Length)],
) {
    assert!(x_labels.len() >= 2);
    assert_eq!(x_labels[0].0, "0");
    let baseline = x_labels[0].2;
    assert!(x_labels.iter().all(|label| label.2 == baseline));
    assert!(value_labels.iter().all(|label| label.2 < baseline));
    assert!(x_labels.windows(2).all(|pair| pair[0].1 < pair[1].1));
}

#[test]
fn clips_a_scatter_charts_lines_on_the_dots_to_its_plot_area_and_three_quarters_of_a_point_more() {
    use crate::params::CHART_SCATTER_CLIP_ROOM;
    use f_office_paint::GroupClip;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let dot = layout.device.dots(1).units();
            let at = Length::from_units;
            let plot = Edges {
                left: at(dot * 100 + dot / 2),
                top: at(dot * 40 + 1),
                right: at(dot * 900 + dot / 3),
                bottom: at(dot * 500),
            };
            // The left edge and the top go down to their dots; the right edge and the bottom
            // reach 0.75 pt further and go down to theirs.
            let down = |units: i64| units.div_euclid(dot) * dot;
            let room = CHART_SCATTER_CLIP_ROOM.units();
            let right = down(dot * 900 + dot / 3 + room);
            let bottom = down(dot * 500 + room);
            assert_eq!(
                layout.lines_clip(plot),
                GroupClip::rect(
                    at(dot * 100),
                    at(dot * 40),
                    at(right - dot * 100),
                    at(bottom - dot * 40)
                )
            );
        },
    );
}

/// The groups of `chart`'s items in a frame of 432 by 252 pt on font lines: whether each has a
/// clip, and its items' count.
fn groups_of(chart: &Columns) -> Vec<(bool, usize)> {
    let (items, _) = font_line_items(chart);
    items
        .iter()
        .filter_map(|item| match item {
            Item::Group(group) => Some((group.clip.is_some(), group.items.len())),
            _ => None,
        })
        .collect()
}

#[test]
fn draws_each_scatter_line_alone_in_a_clip_and_a_line_charts_without_one() {
    let scatter = five_points(ChartGroup::Scatter {
        looks: vec![plain_look()],
        x_values: quarter_x_values(),
        x_scale: SetScale::default(),
    });
    assert_eq!(groups_of(&scatter), vec![(true, 1)]);
    let twin = five_points(ChartGroup::Lines {
        looks: vec![plain_look()],
        stacking: crate::chart::BarStacking::Clustered,
        extras: None,
        secondary: None,
    });
    assert_eq!(groups_of(&twin), Vec::new());
}

/// The places in the items of `chart`, with an axis line across of its own color, on font lines
/// and the axis order `order` in a frame of 432 by 252 pt: of the axis line across, and of the
/// first item that is neither a rectangle nor glyphs (the first series line, alone or in its
/// clip).
fn axis_and_first_line(chart: &Columns, order: ChartAxisOrder) -> (Option<usize>, Option<usize>) {
    let axis_color = Rgb { r: 1, g: 2, b: 3 };
    let chart = Columns {
        axis: ShapeLook::plain(Geometry::Line, None, Some((axis_color, points(1)))),
        ..chart.clone()
    };
    let mut out = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines).with_variant(order),
        |layout| {
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(432),
                bottom: points(252),
            };
            out = layout.columns(&chart, frame).map(|(items, _)| items);
        },
    );
    let items = out.unwrap();
    let axis = items
        .iter()
        .position(|item| matches!(item, Item::Rect(rect) if rect.color == axis_color));
    let line = items
        .iter()
        .position(|item| !matches!(item, Item::Rect(_) | Item::Glyphs(_)));
    (axis, line)
}

#[test]
fn paints_the_axis_line_across_before_the_series_lines_where_the_target_does() {
    let scatter = five_points(ChartGroup::Scatter {
        looks: vec![plain_look()],
        x_values: quarter_x_values(),
        x_scale: SetScale::default(),
    });
    let twin = five_points(ChartGroup::Lines {
        looks: vec![plain_look()],
        stacking: crate::chart::BarStacking::Clustered,
        extras: None,
        secondary: None,
    });
    for chart in [&scatter, &twin] {
        let (axis, line) = axis_and_first_line(chart, ChartAxisOrder::BeforeLines);
        assert!(axis.is_some() && line.is_some() && axis < line);
        let (axis, line) = axis_and_first_line(chart, ChartAxisOrder::Unknown);
        assert!(axis.is_some() && line.is_some() && axis > line);
    }
}

/// A point `x` and `y` tenths of a point from the page's corner.
fn tenths(x: i64, y: i64) -> f_office_paint::Point {
    f_office_paint::Point {
        x: Length::from_units(x * Length::UNITS_PER_POINT / 10),
        y: Length::from_units(y * Length::UNITS_PER_POINT / 10),
    }
}

#[test]
fn puts_a_smooth_lines_control_points_along_its_tangents() {
    use super::smooth::curves;
    // The tangents: at the first point a third of the first chord, (2, 0); at the inner point a
    // sixth of its neighbors' difference, (3.6, 4.8), 6 pt long; at the last point a third of
    // the last chord, (5.2, 9.6). The first chord is 6 pt long, so the longer tangent may reach
    // 3 pt and both tangents of the first curve are halved; the second chord is long enough for
    // both of its tangents.
    let (first, inner, last) = (tenths(0, 0), tenths(60, 0), tenths(216, 288));
    assert_eq!(
        curves(&[first, inner, last]),
        vec![
            [first, tenths(10, 0), tenths(42, -24), inner],
            [inner, tenths(96, 48), tenths(164, 192), last],
        ]
    );
    // Two points give a straight curve, with its control points a third of the way in.
    assert_eq!(
        curves(&[first, inner]),
        vec![[first, tenths(20, 0), tenths(40, 0), inner]]
    );
    assert_eq!(curves(&[first]).len(), 0);
}

#[test]
fn draws_a_smooth_series_in_curves_and_a_straight_one_in_pieces() {
    // The starts of the outlines of the series line, the chart's first path: a piece between
    // each two of its points
    // and a disc at each, so that five straight points give 4 pieces and 5 discs, and five
    // smooth points the 16 pieces of each of their 4 curves and a disc at each piece's ends.
    let starts = |form| {
        let chart = five_points(ChartGroup::Lines {
            looks: vec![LineLook {
                form,
                ..plain_look()
            }],
            stacking: crate::chart::BarStacking::Clustered,
            extras: None,
            secondary: None,
        });
        let mut out = None;
        with_layout_on(
            |p| {
                p.with_variant(ChartPlotArea::FontLines)
                    .with_variant(ChartAxisOrder::BeforeLines)
            },
            |layout| {
                let frame = Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: points(432),
                    bottom: points(252),
                };
                out = layout.columns(&chart, frame).map(|(items, _)| items);
            },
        );
        let items = out.unwrap();
        let line = items.iter().find_map(|item| match item {
            Item::Path(path) => Some(path),
            _ => None,
        });
        line.unwrap()
            .commands
            .iter()
            .filter(|command| matches!(command, f_office_paint::PathCommand::MoveTo(_)))
            .count()
    };
    assert_eq!(starts(LineForm::Straight), 4 + 5);
    assert_eq!(starts(LineForm::Smooth), 4 * 16 + (4 * 16 + 1));
}

#[test]
fn shortens_each_dash_of_a_preset_by_a_width_and_lengthens_each_gap() {
    use super::dash_lengths;
    use crate::chart::LineDash;
    let width = Length::from_emus(28_575).unwrap();
    let quarters = |list: &[i64]| -> Vec<Length> {
        list.iter()
            .map(|&q| Length::from_units(q * Length::UNITS_PER_POINT / 4))
            .collect()
    };
    // At 2.25 pt, the arrays that Word writes for these presets.
    assert_eq!(
        dash_lengths(LineDash::Dash, width),
        Some(quarters(&[27, 36]))
    );
    assert_eq!(
        dash_lengths(LineDash::SystemDot, width),
        Some(quarters(&[0, 18]))
    );
    assert_eq!(
        dash_lengths(LineDash::LongDashDotDot, width),
        Some(quarters(&[63, 36, 0, 36, 0, 36]))
    );
}

#[test]
fn draws_a_dashed_series_line_as_its_dashes_and_leaves_out_a_chart_of_too_many() {
    use crate::chart::LineDash;
    // The outlines of the series line, the chart's first path, of a line `width` wide with the
    // dash `dash`, or `None` when the chart is left out.
    let starts = |width: Length, dash: Option<LineDash>| {
        let chart = five_points(ChartGroup::Lines {
            looks: vec![LineLook {
                width: Some(StyleWidth::Set(width)),
                dash,
                ..plain_look()
            }],
            stacking: crate::chart::BarStacking::Clustered,
            extras: None,
            secondary: None,
        });
        let mut out = None;
        with_layout_on(
            |p| {
                p.with_variant(ChartPlotArea::FontLines)
                    .with_variant(ChartAxisOrder::BeforeLines)
            },
            |layout| {
                let frame = Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: points(432),
                    bottom: points(252),
                };
                out = Some(layout.columns(&chart, frame).map(|(items, _)| items));
            },
        );
        out.unwrap().map(|items| {
            let line = items.iter().find_map(|item| match item {
                Item::Path(path) => Some(path),
                _ => None,
            });
            line.unwrap()
                .commands
                .iter()
                .filter(|command| matches!(command, f_office_paint::PathCommand::MoveTo(_)))
                .count()
        })
    };
    let solid = starts(points(1), None).unwrap();
    assert_eq!(solid, 4 + 5);
    // Dots of 0 and gaps of 2 pt along a line of more than 300 pt: two discs for each dot.
    let dots = starts(points(1), Some(LineDash::SystemDot)).unwrap();
    assert!(dots > 2 * 150 && dots % 2 == 0, "{dots}");
    // A line of one unit of `Length` would take more dashes than the limit.
    assert_eq!(
        starts(Length::from_units(1), Some(LineDash::SystemDot)),
        None
    );
}

#[test]
fn clips_a_line_charts_lines_where_the_target_does() {
    use crate::quirks::ChartLineClip;
    // A line chart in a frame of 432 by 252 pt on font lines under the quirk `clip`: whether
    // each group of its items has a clip, and its items' count.
    let groups = |clip: ChartLineClip| {
        let chart = five_points(ChartGroup::Lines {
            looks: vec![plain_look()],
            stacking: crate::chart::BarStacking::Clustered,
            extras: None,
            secondary: None,
        });
        let mut out = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines).with_variant(clip),
            |layout| {
                let frame = Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: points(432),
                    bottom: points(252),
                };
                out = layout.columns(&chart, frame).map(|(items, _)| items);
            },
        );
        out.unwrap()
            .iter()
            .filter_map(|item| match item {
                Item::Group(group) => Some((group.clip.is_some(), group.items.len())),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(groups(ChartLineClip::PlotArea), vec![(true, 1)]);
    assert_eq!(groups(ChartLineClip::Unknown), Vec::new());
}

/// A chart of `group` without a title in the categories North and South, with three series
/// named A, B and C whose values are 1, 2 and 3 in the first category and 4, 5 and 6 in the
/// second, each in a red of its own (1, 2 and 3), and the legend at the bottom.
fn three_reds(group: ChartGroup) -> Columns {
    let series = (1_u8..=3)
        .map(|red| Series {
            fill: SeriesFill::Color(DrawColor::rgb(Rgb { r: red, g: 0, b: 0 })),
            values: vec![
                Some(decimal(&red.to_string())),
                Some(decimal(&(red + 3).to_string())),
            ],
            name: Some(["A", "B", "C"][usize::from(red - 1)].to_owned()),
            labels: SeriesLabels::Hidden,
        })
        .collect();
    Columns {
        category_names: Some(vec!["North".to_owned(), "South".to_owned()]),
        ..Columns::plain(series, 2, group, None)
    }
}

/// The red of each rectangle in one of the reds of [`three_reds`] among `items`, with the
/// rectangle, in painting order.
fn reds_of(items: &[Item]) -> Vec<(u8, f_office_paint::Rect)> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Rect(rect) if rect.color.g == 0 && rect.color.b == 0 && rect.color.r > 0 => {
                Some((rect.color.r, rect.clone()))
            }
            _ => None,
        })
        .collect()
}

/// A gradient from red through green to blue at 270°, from the bottom to the top, with
/// `scaled` 0, as Word 2007's chart style writes three stops.
fn upward_gradient() -> LinearGradient {
    let xml = format!(
        r#"<a:gradFill xmlns:a="{}" rotWithShape="1"><a:gsLst><a:gs pos="0"><a:srgbClr val="FF0000"/></a:gs><a:gs pos="80000"><a:srgbClr val="00FF00"/></a:gs><a:gs pos="100000"><a:srgbClr val="0000FF"/></a:gs></a:gsLst><a:lin ang="16200000" scaled="0"/></a:gradFill>"#,
        crate::ns::A
    );
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    LinearGradient::read(&doc, doc.root().unwrap(), &mut Warnings::new()).unwrap()
}

/// The box of a gradient item that fills a box, from its top left to its bottom right corner.
fn gradient_box(item: &GradientItem) -> (Point, Point) {
    match item.commands[..] {
        [
            PathCommand::MoveTo(top_left),
            _,
            PathCommand::LineTo(bottom_right),
            ..,
        ] => (top_left, bottom_right),
        _ => panic!("not a box"),
    }
}

/// The gradient items among `items`, in painting order.
fn gradients_of(items: &[Item]) -> Vec<&GradientItem> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Gradient(gradient) => Some(gradient),
            _ => None,
        })
        .collect()
}

/// The box of a rectangle, from its top left to its bottom right corner.
fn rect_box(rect: &f_office_paint::Rect) -> (Point, Point) {
    (
        Point {
            x: rect.x,
            y: rect.y,
        },
        Point {
            x: rect.x + rect.width,
            y: rect.y + rect.height,
        },
    )
}

/// Checks that the gradient bar `gradient` lies within a dot of `twin`, the box of the same
/// bar in a color, on the same bottom, the category axis, with its axis from the middle of its
/// bottom to the middle of its top.
fn assert_bar_beside_twin(gradient: &GradientItem, twin: (Point, Point)) {
    let near = |a: Point, b: Point| {
        (a.x - b.x).units().abs() < Length::UNITS_PER_DOT
            && (a.y - b.y).units().abs() < Length::UNITS_PER_DOT
    };
    let (top_left, bottom_right) = gradient_box(gradient);
    assert!(near(top_left, twin.0) && near(bottom_right, twin.1));
    assert_eq!(bottom_right.y, twin.1.y);
    let middle = (top_left.x + bottom_right.x).div_toward_zero(2);
    assert_eq!(gradient.start.x, gradient.end.x);
    assert!((gradient.start.x - middle).units().abs() <= 1);
    assert_eq!(
        (gradient.start.y, gradient.end.y),
        (bottom_right.y, top_left.y)
    );
}

#[test]
fn paints_a_gradient_series_at_its_exact_places_and_its_key_over_the_key() {
    let solid = three_reds(ChartGroup::Columns {
        gap: 219,
        overlap: -27,
        stacking: crate::chart::BarStacking::Clustered,
    });
    let mut chart = solid.clone();
    chart.series[1].fill = SeriesFill::Gradient(upward_gradient());
    let solid_reds = reds_of(&font_line_items(&solid).0);
    let (items, _) = font_line_items(&chart);
    let gradients = gradients_of(&items);
    // The two bars of the second series and its key, which no longer paint a rectangle.
    assert_eq!(gradients.len(), 3);
    assert_eq!(reds_of(&items).len(), 6);
    let twins: Vec<_> = solid_reds
        .iter()
        .filter(|(red, _)| *red == 2)
        .map(|(_, rect)| rect_box(rect))
        .collect();
    for (gradient, twin) in gradients.iter().zip(&twins) {
        assert_bar_beside_twin(gradient, *twin);
    }
    // At least one edge of a bar lies off the device, where its twin's lies on it.
    assert!(
        gradients
            .iter()
            .take(2)
            .zip(&twins)
            .any(|(gradient, twin)| gradient_box(gradient) != *twin)
    );
    // The key fills the box of its twin's key.
    assert_eq!(gradient_box(gradients[2]), twins[2]);
}

/// The run of `runs` whose text is `text`.
fn run<'a>(runs: &[(&'a str, Length, Length)], text: &str) -> (&'a str, Length, Length) {
    runs.iter()
        .find(|(found, _, _)| *found == text)
        .copied()
        .unwrap()
}

#[test]
fn turns_the_bars_of_a_horizontal_bar_chart_up_from_the_bottom() {
    let chart = three_reds(ChartGroup::Bars {
        gap: 219,
        overlap: -27,
        stacking: crate::chart::BarStacking::Clustered,
    });
    let (items, _) = font_line_items(&chart);
    let reds = reds_of(&items);
    // Six bars, by series and then by category, and the legend's three keys after them.
    assert_eq!(reds.len(), 9);
    let bars = &reds[..6];
    let bar = |red: u8, category: usize| bars[usize::from(red - 1) * 2 + category].1.clone();
    assert!(
        bars.iter()
            .zip([1, 1, 2, 2, 3, 3])
            .all(|(found, red)| found.0 == red)
    );
    // Every bar starts at the category axis, and a larger value gives a longer bar.
    assert!(bars.iter().all(|(_, rect)| rect.x == bars[0].1.x));
    let mut by_value: Vec<_> = (1..=3)
        .flat_map(|red| [(red, bar(red, 0)), (red + 3, bar(red, 1))])
        .collect();
    by_value.sort_by_key(|&(value, _)| value);
    assert!(
        by_value
            .windows(2)
            .all(|two| two[0].1.width < two[1].1.width)
    );
    // The first category's band lies below the second's, and in a band the first series'
    // bar stands lowest.
    assert!((1..=3).all(|red| bar(red, 0).y > bar(3, 1).y + bar(3, 1).height));
    assert!((1..3).all(|red| bar(red, 0).y > bar(red + 1, 0).y));
    assert!((1..3).all(|red| bar(red, 1).y > bar(red + 1, 1).y));
}

#[test]
fn names_the_series_of_a_horizontal_bar_chart_in_the_reverse_order_in_its_legend() {
    let chart = three_reds(ChartGroup::Bars {
        gap: 219,
        overlap: -27,
        stacking: crate::chart::BarStacking::Clustered,
    });
    let (items, _) = font_line_items(&chart);
    let reds = reds_of(&items);
    // The legend's three keys follow the six bars: C, B and A from the left.
    assert_eq!(reds.len(), 9);
    let mut keys = reds[6..].to_vec();
    keys.sort_by_key(|(_, rect)| rect.x);
    assert_eq!(
        keys.iter().map(|(red, _)| *red).collect::<Vec<_>>(),
        [3, 2, 1]
    );
    let names: Vec<_> = runs_of(&items)
        .into_iter()
        .filter(|(text, _, _)| ["A", "B", "C"].contains(text))
        .map(|(text, _, _)| text)
        .collect();
    assert_eq!(names, ["C", "B", "A"]);
}

#[test]
fn draws_the_value_labels_of_horizontal_bars_across_the_bottom_and_the_categories_at_the_left() {
    let chart = three_reds(ChartGroup::Bars {
        gap: 219,
        overlap: -27,
        stacking: crate::chart::BarStacking::Clustered,
    });
    let twin = three_reds(ChartGroup::Columns {
        gap: 219,
        overlap: -27,
        stacking: crate::chart::BarStacking::Clustered,
    });
    let (items, lines) = font_line_items(&chart);
    let runs = runs_of(&items);
    let (twin_items, _) = font_line_items(&twin);
    let twin_runs = runs_of(&twin_items);
    // The value labels stand on one baseline from the left, on the twin's category labels'
    // baseline, as the plot area keeps the twin's bottom.
    let values: Vec<_> = runs
        .iter()
        .filter(|(text, _, _)| text.parse::<i64>().is_ok())
        .collect();
    assert!(values.len() >= 4 && values[0].0 == "0");
    assert!(
        values
            .windows(2)
            .all(|two| two[0].1 < two[1].1 && two[0].2 == two[1].2)
    );
    assert_eq!(values[0].2, run(&twin_runs, "North").2);
    // The category labels stand at the left, the first one lowest, each a band apart.
    let (north, south) = (run(&runs, "North"), run(&runs, "South"));
    assert!(north.1 < values[0].1 && north.2 > south.2);
    let band = north.2 - south.2;
    assert!(band > lines.line);
    assert_eq!(all_text(&chart, ChartPlotArea::FontLines), Some(true));
}

#[test]
fn keeps_wide_value_labels_of_horizontal_bars_on_one_line_inside_the_frame() {
    let mut chart = three_reds(ChartGroup::Bars {
        gap: 219,
        overlap: -27,
        stacking: crate::chart::BarStacking::Clustered,
    });
    let first_of = |chart: &Columns| {
        let (items, _) = font_line_items(chart);
        let runs = runs_of(&items);
        let values: Vec<_> = (runs.iter())
            .filter(|(text, _, _)| text.starts_with(|ch: char| ch.is_ascii_digit()))
            .map(|(text, x, y)| ((*text).to_owned(), *x, *y))
            .collect();
        let north = run(&runs, "North").1;
        (values, north)
    };
    let (plain, plain_north) = first_of(&chart);
    let code = "0\" of a very long unit that no step can hold\"";
    chart.value_format = LabelFormat::code(code, crate::NumberSeparators::default());
    let (wide, wide_north) = first_of(&chart);
    // Every value keeps its label on one baseline, over its neighbors, and the first label pushes
    // the plot area with its category labels to the right.
    assert_eq!(wide.len(), plain.len());
    assert!(wide.iter().all(|label| label.2 == wide[0].2));
    assert!(wide[0].0.ends_with("can hold") && wide_north > plain_north);
}

#[test]
fn spaces_the_steps_of_an_axis_by_the_whole_digits_of_its_labels() {
    let axis = |unit: &str, high: &str| ValueAxis {
        low: decimal("0"),
        high: decimal(high),
        unit: decimal(unit),
        steps: 5,
        crossing: decimal("0"),
        log_base: None,
        reversed: false,
    };
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let chart = three_reds(ChartGroup::Bars {
                gap: 219,
                overlap: -27,
                stacking: crate::chart::BarStacking::Clustered,
            });
            let props = super::chart_props(&chart, chart.value_label_size);
            let zero = layout.chart_text(&props, "0").unwrap().width();
            let mut spaced = |axis: ValueAxis, zeros: i64, set: bool| {
                let span = zero.checked_mul(zeros).unwrap();
                let spaced = layout.spaced_steps(axis, &props, (span, set)).unwrap();
                assert_eq!((spaced.low, spaced.high), (axis.low, axis.high));
                (spaced.label(1).unwrap(), spaced.steps)
            };
            let large = axis("20000000", "100000000");
            // Five labels of nine digits need 45 zeros; a third as many fit at each third unit.
            assert_eq!(spaced(large, 46, false), (decimal("20000000"), 5));
            assert_eq!(spaced(large, 40, false), (decimal("40000000"), 2));
            assert_eq!(spaced(large, 16, false), (decimal("60000000"), 1));
            assert_eq!(spaced(large, 16, true), (decimal("20000000"), 5));
            // The digits after the point do not count.
            let small = axis("0.00002", "0.0001");
            assert_eq!(spaced(small, 6, false), (decimal("0.00002"), 5));
        },
    );
}

#[test]
fn centers_the_data_labels_of_horizontal_bars_on_their_bars_and_keeps_the_gap_beyond_them() {
    // The first glyph of the label 1 of the first series in a text box of `insets`.
    let place = |insets: Edges<Length>| {
        let mut chart = three_reds(ChartGroup::Bars {
            gap: 219,
            overlap: -27,
            stacking: crate::chart::BarStacking::Clustered,
        });
        chart.series[0].labels = SeriesLabels::Values(Box::new(DataLabelText {
            position: crate::chart::DataLabelPosition::Default,
            turn: crate::chart::DataLabelTurn::None,
            size: half_points(18),
            font: FontRef::MinorLatin,
            bold: false,
            italic: false,
            caps: crate::chart::TextCaps::None,
            fill: None,
            insets,
            format: LabelFormat::all_digits(),
            parts: crate::chart::DataLabelParts::default(),
            show_default: true,
            point_formats: Vec::new(),
            point_overrides: Vec::new(),
            leader_lines: None,
            box_look: None,
            text_align: crate::chart::DataLabelTextAlign::default(),
            manual_size: None,
        }));
        let (runs, all) = data_label_runs(&chart, ChartDataLabels::OuterEnd, "1");
        assert_eq!(all, Some(true));
        runs[0]
    };
    let none = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: Length::ZERO,
        bottom: Length::ZERO,
    };
    let plain = place(none);
    // The left inset moves the label right by as much; the right inset does not move it.
    let left = place(Edges {
        left: points(1),
        ..none
    });
    assert_eq!(left, (plain.0 + points(1), plain.1));
    assert_eq!(
        place(Edges {
            right: points(1),
            ..none
        }),
        plain
    );
    // The box is centered up and down: a top inset lowers the text by half of it, a bottom
    // inset raises it by half.
    let half = points(1).div_toward_zero(2);
    assert_eq!(
        place(Edges {
            top: points(1),
            ..none
        }),
        (plain.0, plain.1 + half)
    );
    assert_eq!(
        place(Edges {
            bottom: points(1),
            ..none
        }),
        (plain.0, plain.1 - half)
    );
}

#[test]
fn puts_the_legend_of_horizontal_bars_at_the_right_where_the_twins_stands() {
    let at_right = |group| Columns {
        legend: Some(LegendPlace::Right),
        ..three_reds(group)
    };
    let left_edges = |chart: &Columns| {
        let (items, _) = font_line_items(chart);
        let reds = reds_of(&items);
        let keys = &reds[reds.len() - 3..];
        keys.iter().map(|(_, rect)| rect.x).collect::<Vec<_>>()
    };
    let bars = left_edges(&at_right(ChartGroup::Bars {
        gap: 219,
        overlap: -27,
        stacking: crate::chart::BarStacking::Clustered,
    }));
    let twin = left_edges(&at_right(ChartGroup::Columns {
        gap: 219,
        overlap: -27,
        stacking: crate::chart::BarStacking::Clustered,
    }));
    assert_eq!(bars, twin);
}

#[test]
fn places_manual_inner_horizontal_bars_in_their_box_with_span_ticks_and_automatic_right_legend() {
    use crate::chart::BarStacking;
    let group = ChartGroup::Bars {
        gap: 219,
        overlap: -27,
        stacking: BarStacking::Clustered,
    };
    let manual = |inner, edges| Columns {
        plot_place: PlotPlace::Manual(PlotLayout { inner, edges }),
        ..three_reds(group.clone())
    };
    let box_of = |x, y, w, h| LayoutBox::edge(decimal(x), decimal(y), decimal(w), decimal(h));
    // Manual inner box [0.20..0.92] × [0.16..0.78] on 432 × 252 pt => x = 86.4..397.44 pt.
    let standard = box_of("0.2", "0.16", "0.72", "0.62");
    let shown = manual(true, standard);
    let deleted = with_deleted_value_axis(&shown);
    let max_bar_right = |chart: &Columns| {
        reds_of(&font_line_items(chart).0)
            .into_iter()
            .map(|(_, rect)| rect.x + rect.width)
            .max()
            .unwrap()
    };
    // Shown and deleted value axes use the exact same inner box (no right-edge shrink for last label).
    assert_eq!(max_bar_right(&shown), max_bar_right(&deleted));
    // A narrow inner box reduces value-axis steps via x_units_in_span(box_width, zero).
    let narrow = manual(true, box_of("0.22", "0.16", "0.35", "0.62"));
    let numeric_labels = |chart: &Columns| {
        runs_of(&font_line_items(chart).0)
            .into_iter()
            .filter(|(text, _, _)| text.parse::<f64>().is_ok())
            .count()
    };
    assert!(numeric_labels(&narrow) < numeric_labels(&shown));
    // A right legend stays beside the automatic right edge, not the manual box's right edge.
    let auto_right = Columns {
        legend: Some(LegendPlace::Right),
        ..three_reds(group.clone())
    };
    let manual_right = Columns {
        legend: Some(LegendPlace::Right),
        ..manual(true, box_of("0.18", "0.16", "0.5", "0.66"))
    };
    let legend_keys_x = |chart: &Columns| {
        let reds = reds_of(&font_line_items(chart).0);
        reds[reds.len() - 3..]
            .iter()
            .map(|(_, r)| r.x)
            .collect::<Vec<_>>()
    };
    assert_eq!(legend_keys_x(&manual_right), legend_keys_x(&auto_right));
    // Outer manual layout draws horizontal bars inside the outer box (reserving left category and
    // bottom value label rooms).
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let mut outer_res = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            outer_res = layout.columns(&manual(false, standard), frame).map(|_| ());
        },
    );
    assert_eq!(outer_res, Some(()));
}

#[test]
fn places_a_box_of_horizontal_bars_again_when_the_value_labels_do_not_fit_below_it() {
    let mut chart = three_reds(ChartGroup::Bars {
        gap: 219,
        overlap: -27,
        stacking: crate::chart::BarStacking::Clustered,
    });
    chart.category_names = Some(vec!["Dnipropetrovska".to_owned(), "South".to_owned()]);
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(340),
        bottom: points(190),
    };
    let plot = |bottom, right| Edges {
        left: points(54),
        top: points(10),
        right: points(right),
        bottom: points(bottom),
    };
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let props = super::chart_props(&chart, chart.value_label_size);
            let axis = layout.bar_axis(&chart, &props, (None, frame)).unwrap();
            let lines = ["Dniprope", "trovska"].map(str::to_owned).to_vec();
            let broken = points(40);
            let stack = |lines| super::wrap::WrappedLines {
                lines,
                widest: broken,
                tail: Length::ZERO,
            };
            let rows = [stack(lines), stack(vec!["South".to_owned()])];
            let mut replaced = |plot: Edges<Length>| {
                let placed =
                    layout.replaced_bar_box(&chart, (&axis, &props), (plot, &rows, None), frame);
                placed.map(|(_, placed, names)| (placed, names))
            };
            // With room below and at the right, the box stays.
            assert!(replaced(plot(150, 300)).is_none());
            // Without room below, the box moves up with its height, each name takes one line, and
            // the left edge moves by the width that the breaks had saved.
            let low = plot(180, 300);
            let (placed, (widest, rows)) = replaced(low).unwrap();
            assert!(placed.bottom < low.bottom);
            assert_eq!(placed.bottom - placed.top, low.bottom - low.top);
            assert_eq!(
                (placed.left, placed.right),
                (low.left + widest - broken, low.right)
            );
            assert!(rows.iter().all(|row| row.lines.len() == 1));
            // Without room at the right, the box moves left, and its height stays.
            let wide = plot(150, 339);
            let (placed, _) = replaced(wide).unwrap();
            assert!(placed.right < wide.right);
            assert_eq!((placed.top, placed.bottom), (wide.top, wide.bottom));
        },
    );
}

#[test]
fn moves_the_top_of_a_box_placed_again_up_beside_many_names() {
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(340),
        bottom: points(260),
    };
    let plot = Edges {
        left: points(34),
        top: points(26),
        right: points(337),
        bottom: points(208),
    };
    let top_beside = |count: usize| {
        let mut chart = three_reds(ChartGroup::Bars {
            gap: 219,
            overlap: -27,
            stacking: crate::chart::BarStacking::Clustered,
        });
        chart.category_names = Some(vec!["South".to_owned(); count]);
        let mut top = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| {
                let props = super::chart_props(&chart, chart.value_label_size);
                let axis = layout.bar_axis(&chart, &props, (None, frame)).unwrap();
                let (_, rows) = layout.one_line_names(&chart).unwrap();
                let placed =
                    layout.replaced_bar_box(&chart, (&axis, &props), (plot, &rows, None), frame);
                top = placed.map(|(_, placed, _)| {
                    assert_eq!(placed.bottom, plot.bottom);
                    placed.top
                });
            },
        );
        top.unwrap()
    };
    // Few names have room in their rows. Of many, 24 reach further than 48, whose rows differ less
    // between the box and the box with its labels.
    assert_eq!(top_beside(4), plot.top);
    assert!(top_beside(24) < top_beside(48));
    assert!(top_beside(48) < plot.top);
}

#[test]
fn wraps_long_left_category_labels_of_horizontal_bars_at_spaces_and_hyphens() {
    use crate::chart::BarStacking;
    let group = ChartGroup::Bars {
        gap: 219,
        overlap: -27,
        stacking: BarStacking::Clustered,
    };
    let mut bars = three_reds(group.clone());
    bars.legend = None;
    bars.category_names = Some(vec![
        "Summary of the weekly status report across regions compared to in-office".to_owned(),
        "Short".to_owned(),
    ]);
    let (items, _) = font_line_items(&bars);
    let runs = runs_of(&items);
    let texts: Vec<&str> = runs.iter().map(|(t, _, _)| *t).collect();
    // Long hyphenated category wraps across multiple lines (including breaking after `in-`).
    assert!(texts.iter().any(|t| t.contains("Summary")));
    assert!(
        texts
            .iter()
            .any(|t| *t == "office" || t.ends_with("office"))
    );
    assert!(texts.contains(&"Short"));
    // Wrapped lines stay inside the left half of the 432 pt frame (plot.left <= 216 pt).
    let bar_left = reds_of(&items)
        .into_iter()
        .map(|(_, rect)| rect.x)
        .min()
        .unwrap();
    assert!(bar_left <= points(216), "bar_left={bar_left:?}");
    // The trailing shorter line of the wrapped category centers horizontally inside its own
    // widest line, rather than flush-right with the plot edge.
    let first_line = runs.iter().find(|(t, _, _)| t.contains("Summary")).unwrap();
    let short_cat = runs.iter().find(|(t, _, _)| *t == "Short").unwrap();
    let last_line = runs
        .iter()
        .find(|(t, _, _)| *t == "office" || t.contains("compared to in-office"))
        .unwrap();
    assert!(
        last_line.1 > first_line.1 && last_line.1 < short_cat.1,
        "expected wrapped tail centered inside category width: first={first_line:?}, last={last_line:?}, short={short_cat:?}"
    );
    // Manual `inner` horizontal bars also wrap long left labels without failing closed.
    let mut manual = bars.clone();
    manual.plot_place = PlotPlace::Manual(PlotLayout {
        inner: true,
        edges: LayoutBox::edge(
            decimal("0.35"),
            decimal("0.14"),
            decimal("0.60"),
            decimal("0.70"),
        ),
    });
    let (manual_items, _) = font_line_items(&manual);
    assert!(runs_of(&manual_items).iter().any(|(t, _, _)| *t == "Short"));
}

/// `shown` with its value axis deleted.
fn with_deleted_value_axis(shown: &Columns) -> Columns {
    Columns {
        axis_forms: AxisForms {
            value_labels: ValueLabels::Deleted,
            ..AxisForms::default()
        },
        ..shown.clone()
    }
}

/// The legends of the charts of the tests of a deleted value axis: at the bottom, none, and
/// at the right.
const DELETED_AXIS_LEGENDS: [(Option<LegendPlace>, Option<Title>); 3] = [
    (Some(LegendPlace::Bottom), None),
    (None, None),
    (Some(LegendPlace::Right), None),
];

#[test]
fn gives_the_room_of_a_deleted_value_axis_to_the_plot_area_on_font_lines() {
    let shown = drawn_text_columns();
    let deleted = with_deleted_value_axis(&shown);
    let shown_plots = font_line_plots(&shown, &DELETED_AXIS_LEGENDS);
    let deleted_plots = font_line_plots(&deleted, &DELETED_AXIS_LEGENDS);
    for (shown, deleted) in shown_plots.into_iter().zip(deleted_plots) {
        let (shown, deleted) = (shown.unwrap(), deleted.unwrap());
        // The plot area starts as far inside the frame's left edge as it ends inside its
        // right edge, and keeps its top, its right and its bottom.
        assert_eq!(
            deleted,
            Edges {
                left: CHART_PLOT_RIGHT,
                ..shown
            }
        );
        assert!(shown.left > deleted.left);
    }
}

#[test]
fn draws_no_value_labels_of_a_deleted_value_axis_and_keeps_the_category_labels() {
    let shown = drawn_text_columns();
    let deleted = with_deleted_value_axis(&shown);
    let texts = |chart| {
        label_runs(chart, ChartPlotArea::FontLines)
            .into_iter()
            .map(|run| run.0)
            .collect::<Vec<_>>()
    };
    let numbers = |texts: &[String]| texts.iter().filter(|t| t.parse::<f64>().is_ok()).count();
    assert!(numbers(&texts(&shown)) > 0);
    let deleted_texts = texts(&deleted);
    assert_eq!(numbers(&deleted_texts), 0);
    assert!(deleted_texts.contains(&"One".to_owned()));
    assert_eq!(all_text(&deleted, ChartPlotArea::FontLines), Some(true));
}

#[test]
fn places_the_inner_box_of_a_manual_layout_beside_a_deleted_value_axis() {
    // In a manual layout, the inner box is the plot area; the outer box holds the value
    // labels, and these rules do not place it without them.
    let deleted = with_deleted_value_axis(&drawn_text_columns());
    let manual = |inner| Columns {
        plot_place: PlotPlace::Manual(PlotLayout {
            inner,
            edges: plot_box(),
        }),
        ..deleted.clone()
    };
    let legends = &DELETED_AXIS_LEGENDS[..1];
    let inner = font_line_plots(&manual(true), legends);
    assert_eq!(
        inner[0].map(|plot| plot.left),
        Some(Length::from_emus(548_640).unwrap())
    );
    assert_eq!(font_line_plots(&manual(false), legends), [None]);
}

#[test]
fn ends_the_bars_of_a_deleted_value_axis_at_the_column_charts_right_edge() {
    // An axis up to 6, the longest bar's value, so that the longest bar ends at the plot
    // area's right edge.
    let shown = Columns {
        scale: SetScale {
            max: Some(decimal("6")),
            ..SetScale::default()
        },
        ..three_reds(ChartGroup::Bars {
            gap: 219,
            overlap: -27,
            stacking: crate::chart::BarStacking::Clustered,
        })
    };
    let deleted = Columns {
        axis_forms: AxisForms {
            value_labels: ValueLabels::Deleted,
            ..AxisForms::default()
        },
        ..shown.clone()
    };
    let bars = |chart: &Columns| {
        let (items, _) = font_line_items(chart);
        reds_of(&items)[..6].to_vec()
    };
    let (shown_bars, deleted_bars) = (bars(&shown), bars(&deleted));
    // The bars start at the same category axis, after the category labels, and grow longer
    // with the wider plot area; the bands reach lower without the band of value labels.
    assert!(
        shown_bars
            .iter()
            .zip(&deleted_bars)
            .all(|(a, b)| a.1.x == b.1.x && a.1.width < b.1.width && a.1.y < b.1.y)
    );
    // The longest bar ends within a point of the right edge of a column chart's plot area.
    let longest = deleted_bars
        .iter()
        .map(|(_, rect)| rect.x + rect.width)
        .max()
        .unwrap();
    let right = points(432) - CHART_PLOT_RIGHT;
    assert!(longest.max(right) - longest.min(right) <= points(1));
    // No value labels across the bottom, and all of the chart's text.
    let runs = runs_of(&font_line_items(&deleted).0)
        .into_iter()
        .filter(|(text, _, _)| text.parse::<f64>().is_ok())
        .count();
    assert_eq!(runs, 0);
    assert_eq!(all_text(&deleted, ChartPlotArea::FontLines), Some(true));
}

#[test]
fn draws_low_category_labels_below_the_plot_area_on_font_lines() {
    let mut inside = drawn_text_columns();
    inside.series[0].values[0] = Some(decimal("-1"));
    let low = Columns {
        axis_forms: AxisForms {
            low_labels: true,
            ..AxisForms::default()
        },
        ..inside.clone()
    };
    let cases = [(Some(LegendPlace::Bottom), None)];
    let above_zero = font_line_plots(&drawn_text_columns(), &cases)[0].unwrap();
    let inside_plot = font_line_plots(&inside, &cases)[0].unwrap();
    let low_plot = font_line_plots(&low, &cases)[0].unwrap();
    // Low labels keep their band below the plot area, as above zero.
    assert_eq!(low_plot.bottom, above_zero.bottom);
    assert!(inside_plot.bottom > low_plot.bottom);
    // They stand below the plot area, on the baseline of labels at an axis at its bottom,
    // and the chart holds all of its text.
    let runs = label_runs(&low, ChartPlotArea::FontLines);
    let lines = font_line_items(&low).1;
    let one = run(
        &runs
            .iter()
            .map(|(text, x, y)| (text.as_str(), *x, *y))
            .collect::<Vec<_>>(),
        "One",
    );
    assert_eq!(one.2, low_plot.bottom + lines.category_baseline().unwrap());
    assert_eq!(all_text(&low, ChartPlotArea::FontLines), Some(true));
    assert_eq!(all_text(&inside, ChartPlotArea::FontLines), Some(true));
    let inside_runs = label_runs(&inside, ChartPlotArea::FontLines);
    let inside_one = run(
        &inside_runs
            .iter()
            .map(|(text, x, y)| (text.as_str(), *x, *y))
            .collect::<Vec<_>>(),
        "One",
    );
    assert!(inside_one.2 < one.2);
}

#[test]
fn cuts_a_pie_into_the_shares_of_its_values_from_its_first_angle() {
    let values = |all: &[i64]| -> Vec<Option<Decimal>> {
        all.iter()
            .map(|&digits| {
                Some(Decimal {
                    digits,
                    exponent: 0,
                })
            })
            .collect()
    };
    // From the top, clockwise: a quarter, a half and a quarter of a turn.
    assert_eq!(
        super::pie::slice_angles(&values(&[1, 2, 1]), 0),
        Some(vec![
            (-5_400_000, 5_400_000),
            (0, 10_800_000),
            (10_800_000, 5_400_000)
        ])
    );
    // A first angle of 90 degrees starts at the right; the ends round to the nearest.
    assert_eq!(
        super::pie::slice_angles(&values(&[1, 1, 1]), 90),
        Some(vec![
            (0, 7_200_000),
            (7_200_000, 7_200_000),
            (14_400_000, 7_200_000)
        ])
    );
    assert_eq!(super::pie::slice_angles(&values(&[0, 0]), 0), None);
}

#[test]
fn cuts_a_pie_with_negative_and_tiny_negative_values() {
    let values = |all: &[i64]| -> Vec<Option<Decimal>> {
        all.iter()
            .map(|&digits| {
                Some(Decimal {
                    digits,
                    exponent: 0,
                })
            })
            .collect()
    };
    // Negative values sweep by their absolute magnitudes (|v| / sum(|v|)).
    assert_eq!(
        super::pie::slice_angles(&values(&[20, -10, 10]), 0),
        Some(vec![
            (-5_400_000, 10_800_000),
            (5_400_000, 5_400_000),
            (10_800_000, 5_400_000),
        ])
    );
    assert_eq!(
        super::pie::slice_angles(&values(&[-10, -20, -10]), 0),
        Some(vec![
            (-5_400_000, 5_400_000),
            (0, 10_800_000),
            (10_800_000, 5_400_000),
        ])
    );
    // High-precision positive values alongside a tiny 1e-16 negative float residual do not
    // overflow i128 and give the tiny slice zero angular sweep.
    let tiny_neg = vec![
        Some(decimal("20.302841999999998")),
        Some(decimal("3.736923")),
        Some(decimal("-8.8817841970012523e-16")),
    ];
    let tiny_angles = super::pie::slice_angles(&tiny_neg, 0).unwrap();
    assert_eq!((tiny_angles.len(), tiny_angles[2].1), (3, 0));
    // Percentage labels carry the original sign while dividing by sum(|v|); tiny negative
    // residuals that round to 0% omit the minus sign.
    assert_eq!(
        super::pie::slice_percents(&values(&[20, -10, 10]), None),
        Some(vec![
            Some("50%".to_owned()),
            Some("-25%".to_owned()),
            Some("25%".to_owned()),
        ])
    );
    assert_eq!(
        super::pie::slice_percents(&values(&[-10, -20, -10]), None),
        Some(vec![
            Some("-25%".to_owned()),
            Some("-50%".to_owned()),
            Some("-25%".to_owned()),
        ])
    );
    assert_eq!(
        super::pie::slice_percents(&tiny_neg, None).unwrap()[2].as_deref(),
        Some("0%")
    );
}

#[test]
fn moves_whole_percents_toward_a_sum_of_100_in_double_precision() {
    // Word's percents of ties: the earlier of two equal moves takes the
    // percent; a share of 21.5 that double precision holds as 21.499999999999996 rounds down,
    // takes the missing percent and shows 23%, so the labels sum to 102; a share of 0.5 that
    // the move lowers shows -1%.
    let decimal = |text: &str| Decimal::parse(text).unwrap();
    let percents = |texts: &[&str]| {
        let values: Vec<_> = texts.iter().map(|text| Some(decimal(text))).collect();
        super::pie::slice_percents(&values, None)
            .unwrap()
            .into_iter()
            .map(Option::unwrap)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        percents(&["8.2", "3.2", "1.4", "1.2"]),
        ["58%", "23%", "10%", "9%"]
    );
    assert_eq!(
        percents(&["1250", "830", "410", "260", "140", "75", "35"]),
        ["41%", "28%", "14%", "9%", "5%", "2%", "1%"]
    );
    assert_eq!(
        percents(&["30.1", "26.4", "23", "21.7", "19.1", "13.8", "5.9"]),
        ["23%", "19%", "16%", "16%", "14%", "10%", "4%"]
    );
    assert_eq!(percents(&["0.5", "50.5", "49"]), ["-1%", "51%", "49%"]);
    assert_eq!(
        percents(&["66", "107", "185", "227", "301", "304"]),
        ["5%", "9%", "16%", "19%", "25%", "26%"]
    );
    // A blank slice keeps no percent and counts toward no total.
    let blank = [Some(decimal("3")), None, Some(decimal("1"))];
    assert_eq!(
        super::pie::slice_percents(&blank, None),
        Some(vec![Some("75%".to_owned()), None, Some("25%".to_owned())])
    );
}

#[test]
fn draws_a_3d_pie_as_one_picture_of_its_plot_area() {
    use crate::chart::PieView;
    use f_office_paint::ImageFormat;
    let hundredths = |value: i64| Length::from_units(value * Length::UNITS_PER_POINT / 100);
    let plot = Edges {
        left: hundredths(8_300),
        top: hundredths(9_644),
        right: hundredths(8_300 + 40_998),
        bottom: hundredths(9_644 + 22_998),
    };
    let view = PieView {
        tilt: 30,
        field_of_view: 15,
        height_percent: 100,
    };
    let colors = [
        Rgb {
            r: 68,
            g: 114,
            b: 196,
        },
        Rgb {
            r: 237,
            g: 125,
            b: 49,
        },
    ];
    let angles = [(-5_400_000, 12_600_000), (7_200_000, 9_000_000)];
    let Item::Image(picture) = plain_pie_picture(plot, view, &angles, &colors, &[0, 0]).item()
    else {
        panic!("no picture");
    };
    assert_eq!((picture.x, picture.y), (plot.left, plot.top));
    assert_eq!(picture.width, plot.right - plot.left);
    assert_eq!(picture.height, plot.bottom - plot.top);
    assert_eq!(picture.image.format, ImageFormat::EffectPicture);
    // 409.98 by 229.98 pt at 200 pixels per inch, rounded, and one pixel more, as on Word's page.
    let drawn = f_office_effects::draw(&picture.image.load_bytes().unwrap(), u64::MAX).unwrap();
    assert_eq!((drawn.width, drawn.height), (1140, 640));
}

#[test]
fn shrinks_the_picture_of_a_3d_pie_whose_labels_may_stand_outside() {
    use crate::chart::PieView;
    let hundredths = |value: i64| Length::from_units(value * Length::UNITS_PER_POINT / 100);
    let plot = Edges {
        left: hundredths(8_300),
        top: hundredths(9_644),
        right: hundredths(8_300 + 40_998),
        bottom: hundredths(9_644 + 22_998),
    };
    let view = PieView {
        tilt: 30,
        field_of_view: 15,
        height_percent: 100,
    };
    let angles = [(-5_400_000, 21_600_000)];
    let colors = [Rgb { r: 0, g: 0, b: 0 }];
    assert_eq!(super::pie::picture_plot(plot, false), Some(plot));
    let shrunk = super::pie::picture_plot(plot, true).unwrap();
    let middle = |low: Length, high: Length| (low + high).div_toward_zero(2);
    let close = |a: Length, b: Length| (a - b).units().abs() <= 1;
    assert!(close(
        middle(shrunk.left, shrunk.right),
        middle(plot.left, plot.right)
    ));
    assert!(close(
        middle(shrunk.top, shrunk.bottom),
        middle(plot.top, plot.bottom)
    ));
    // Word draws this pie with labels at the outer end in 990 by 552 pixels.
    let Item::Image(picture) = plain_pie_picture(shrunk, view, &angles, &colors, &[0]).item()
    else {
        panic!("no picture");
    };
    let drawn = f_office_effects::draw(&picture.image.load_bytes().unwrap(), u64::MAX).unwrap();
    assert_eq!((drawn.width, drawn.height), (990, 552));
}

#[test]
fn puts_a_pie_of_a_manual_layout_over_its_box_inner_or_outer() {
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(400),
        bottom: points(200),
    };
    let manual = |inner| Columns {
        plot_place: PlotPlace::Manual(PlotLayout {
            inner,
            edges: plot_box(),
        }),
        ..drawn_text_columns()
    };
    let mut plots = Vec::new();
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            for inner in [true, false] {
                let plot = layout.pie_plot(&manual(inner), frame);
                plots.push(plot.map(|(plot, _)| plot));
            }
        },
    );
    // The box (0.1, 0.15, 0.8, 0.6) of the frame of 400 by 200 pt, inner or outer alike.
    let expected = Edges {
        left: points(40),
        top: points(30),
        right: points(360),
        bottom: points(150),
    };
    assert_eq!(plots, [Some(expected), Some(expected)]);
}

#[test]
fn draws_a_manual_2d_pie_in_its_box_without_shrinking_for_outside_labels() {
    use crate::chart::{PieExplosion, PieLabelPlace};
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(400),
        bottom: points(200),
    };
    let make = |plot_place, labels| {
        let mut chart = drawn_text_columns();
        chart.plot_place = plot_place;
        chart.legend = None;
        chart.title = None;
        chart.group = ChartGroup::Pie {
            first_angle: 0,
            view: None,
            fills: vec![crate::chart::SliceFill::Color(DrawColor::rgb(Rgb::default())); 2],
            outlines: vec![None; 2],
            labels,
            explosion: PieExplosion {
                series: 0,
                slices: vec![0; 2],
            },
            leaders: None,
        };
        chart.series = vec![Series {
            fill: SeriesFill::Color(DrawColor::rgb(Rgb::default())),
            values: vec![Some(decimal("1")), Some(decimal("1"))],
            name: None,
            labels: SeriesLabels::Hidden,
        }];
        chart
    };
    let manual = |inner, labels| {
        make(
            PlotPlace::Manual(PlotLayout {
                inner,
                edges: plot_box(),
            }),
            labels,
        )
    };
    let apex_and_top = |chart: &Columns| -> (Point, Length) {
        let mut out = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| {
                let (items, _) = layout.columns(chart, frame).unwrap();
                let Item::Path(slice) = &items[0] else {
                    panic!("expected pie slice path");
                };
                let PathCommand::MoveTo(apex) = slice.commands[0] else {
                    panic!("expected MoveTo apex");
                };
                let PathCommand::LineTo(top) = slice.commands[1] else {
                    panic!("expected LineTo 12-o'clock start");
                };
                out = Some((apex, apex.y - top.y));
            },
        );
        out.unwrap()
    };
    // Manual box (0.1, 0.15, 0.8, 0.6) on 400 × 200 pt => [40..360] × [30..150],
    // center (200, 90), full inscribed radius 60 pt; inner/outer and Center/OuterEnd all match.
    let expected = (
        Point {
            x: points(200),
            y: points(90),
        },
        points(60),
    );
    assert_eq!(apex_and_top(&manual(true, PieLabelPlace::Center)), expected);
    assert_eq!(
        apex_and_top(&manual(false, PieLabelPlace::Center)),
        expected
    );
    assert_eq!(
        apex_and_top(&manual(true, PieLabelPlace::OuterEnd)),
        expected
    );
    assert_eq!(
        apex_and_top(&manual(false, PieLabelPlace::OuterEnd)),
        expected
    );
    // By contrast, an automatic 2-D pie still shrinks its radius for OuterEnd labels.
    let (_, auto_center_r) = apex_and_top(&make(PlotPlace::Automatic, PieLabelPlace::Center));
    let (_, auto_outer_r) = apex_and_top(&make(PlotPlace::Automatic, PieLabelPlace::OuterEnd));
    assert!(auto_outer_r < auto_center_r);
}

#[test]
fn centers_the_labels_of_a_3d_pie_on_its_top_face() {
    use crate::chart::PieView;
    let plot = Edges {
        left: points(100),
        top: points(100),
        right: points(500),
        bottom: points(300),
    };
    let view = PieView {
        tilt: 30,
        field_of_view: 15,
        height_percent: 100,
    };
    let angles = [(-5_400_000, 21_600_000)];
    let colors = [Rgb { r: 0, g: 0, b: 0 }];
    let picture = plain_pie_picture(plot, view, &angles, &colors, &[0]);
    let at = |degrees: i64| picture.label_center(degrees * 60_000, 0).unwrap();
    let (right, near, left, far) = (at(0), at(90), at(180), at(270));
    let middle = points(300);
    assert_eq!(right.y, left.y);
    assert_eq!((right.x - middle) + (left.x - middle), Length::ZERO);
    assert!((near.x - middle).units().abs() <= 1 && (far.x - middle).units().abs() <= 1);
    // The near half of the top face looks larger than the far half in perspective.
    assert!(near.y - right.y > right.y - far.y);
    assert!(far.y > plot.top && near.y < plot.bottom);
}

#[test]
fn shifts_a_3d_pie_label_center_outward_when_its_slice_is_pulled_out() {
    use crate::chart::PieView;
    let plot = Edges {
        left: points(100),
        top: points(100),
        right: points(500),
        bottom: points(300),
    };
    let view = PieView {
        tilt: 30,
        field_of_view: 15,
        height_percent: 100,
    };
    let angles = [(-5_400_000, 10_800_000), (5_400_000, 10_800_000)];
    let colors = [
        Rgb { r: 0, g: 0, b: 0 },
        Rgb {
            r: 100,
            g: 100,
            b: 100,
        },
    ];
    let plain = plain_pie_picture(plot, view, &angles, &colors, &[0, 0]);
    let pulled = plain_pie_picture(plot, view, &angles, &colors, &[25, 0]);
    assert!(pulled.label_center(0, 25).unwrap().x > plain.label_center(0, 0).unwrap().x);
    assert!(pulled.label_center(0, 0).unwrap().x < plain.label_center(0, 0).unwrap().x);
}

#[test]
fn places_3d_pie_labels_at_inner_end_and_outer_end() {
    use crate::chart::{PieLabelPlace, PieView};
    let plot = Edges {
        left: points(100),
        top: points(100),
        right: points(500),
        bottom: points(300),
    };
    let view = PieView {
        tilt: 30,
        field_of_view: 15,
        height_percent: 100,
    };
    let angles = [(-5_400_000, 21_600_000)];
    let colors = [Rgb { r: 0, g: 0, b: 0 }];
    let picture = plain_pie_picture(plot, view, &angles, &colors, &[0]);
    let size = (points(18), points(10));
    let at = |place, degrees: i64| picture.label_box_center(place, degrees * 60_000, 0, size);
    let center_right = at(PieLabelPlace::Center, 0).unwrap();
    let inner_right = at(PieLabelPlace::InnerEnd, 0).unwrap();
    let outer_right = at(PieLabelPlace::OuterEnd, 0).unwrap();
    assert!(inner_right.x > center_right.x && outer_right.x > inner_right.x);
    let inner_front = at(PieLabelPlace::InnerEnd, 90).unwrap();
    let outer_front = at(PieLabelPlace::OuterEnd, 90).unwrap();
    let inner_back = at(PieLabelPlace::InnerEnd, 270).unwrap();
    let outer_back = at(PieLabelPlace::OuterEnd, 270).unwrap();
    assert!(outer_front.y > inner_front.y && outer_back.y < inner_back.y);
    assert_eq!(at(PieLabelPlace::BestFit, 0), None);
    let small = super::best_fit::FitText {
        size,
        lines: Vec::new(),
    };
    let bf_right = picture.best_fit((0, 90 * 60_000), 0, &small).unwrap();
    assert!(bf_right.x > center_right.x && bf_right.x < outer_right.x);
    let wide = super::best_fit::FitText {
        size: (points(60), points(24)),
        lines: Vec::new(),
    };
    let bf_front_out = picture
        .best_fit((90 * 60_000, 8 * 60_000), 0, &wide)
        .unwrap();
    assert!(bf_front_out.y > inner_front.y);
}

#[test]
fn lists_categories_in_forward_order_for_varied_single_series_bar_legend() {
    use crate::chart::{ChartGroup, SeriesFill};
    use f_office_drawingml::color::{DrawColor, SchemeSlot};
    let fills = vec![
        DrawColor::scheme(SchemeSlot::Accent1),
        DrawColor::scheme(SchemeSlot::Accent2),
    ];
    let mut chart = drawn_text_columns();
    chart.group = ChartGroup::Bars {
        gap: 150,
        overlap: 0,
        stacking: crate::chart::BarStacking::Clustered,
    };
    chart.category_names = Some(vec!["Cat 1".to_owned(), "Cat 2".to_owned()]);
    chart.series.truncate(1);
    chart.series[0].fill = SeriesFill::Points(fills);
    let entries = super::legend::legend_entries(&chart);
    let names: Vec<_> = entries.iter().map(|entry| entry.name.as_deref()).collect();
    assert_eq!(names, vec![Some("Cat 1"), Some("Cat 2")]);
}

#[test]
fn shrinks_a_2d_pie_by_series_explosion_and_shifts_each_slice_apex() {
    use f_office_paint::Point;
    let base = points(100);
    assert_eq!(super::pie::exploded_radius(base, 0), Some(points(100)));
    assert_eq!(super::pie::exploded_radius(base, 25), Some(points(80)));
    let center = Point {
        x: points(200),
        y: points(200),
    };
    let shifted = super::pie::slice_center(center, points(80), 0, 25).unwrap();
    assert_eq!((shifted.x, shifted.y), (points(220), points(200)));
    assert_eq!(
        super::pie::slice_center(center, points(80), 0, 0),
        Some(center)
    );
}

#[test]
fn places_the_labels_of_a_pie_at_the_inner_and_the_outer_end() {
    use crate::chart::PieLabelPlace;
    use f_office_paint::Point;
    let center = Point {
        x: points(200),
        y: points(200),
    };
    let place = |place, bisector| {
        let size = (points(20), points(10));
        let found = super::pie::box_center(place, (center, points(100)), bisector, size).unwrap();
        (found.x - center.x, found.y - center.y)
    };
    // At the inner end on the right, a box 20 pt wide reaches 10 pt along the bisector and
    // stays 3.7 pt inside the circle: 86.3 pt from the center.
    assert_eq!(
        place(PieLabelPlace::InnerEnd, 0),
        (Length::from_units(2_192_020), Length::ZERO)
    );
    // At the outer end on the right, the point lies 5.08 pt out, and 1.02 of the box's half
    // width beyond it: 115.28 pt.
    assert_eq!(
        place(PieLabelPlace::OuterEnd, 0),
        (Length::from_units(2_928_112), Length::ZERO)
    );
    // Straight down, the point lies 4 pt out and the box's top stands at it.
    assert_eq!(
        place(PieLabelPlace::OuterEnd, 5_400_000),
        (Length::ZERO, points(109))
    );
    // Down and 45 degrees to the right, the box's near corner stands at the point.
    let (end, _) =
        f_office_drawingml::custom::circle_arc(center, points(100), [2_700_000, 0]).unwrap();
    let (across, down) = (end.x - center.x, end.y - center.y);
    assert_eq!(
        place(PieLabelPlace::OuterEnd, 2_700_000),
        (
            across
                + across.checked_mul(508).unwrap().div_round(10_000)
                + Length::from_units(259_080),
            down + down.div_round(25) + points(5)
        )
    );
}

#[test]
fn keeps_seven_eighths_of_a_pie_and_its_edge_for_labels_outside() {
    // 117 pt and the 11-pt edge are 128 pt, of which 7/8 are 112 pt: a radius of 101 pt.
    assert_eq!(
        super::pie::inside_labels_radius(points(117)),
        Some(points(101))
    );
}

/// The chart of [`named_columns`] without a title, whose legend at `place` stands in the box
/// `x`, `y`, `w` and `h` of its manual layout, in thousandths of the frame.
fn boxed_chart(place: LegendPlace, edges: [i64; 4]) -> Columns {
    let [x, y, w, h] = edges.map(|digits| Decimal {
        digits,
        exponent: -3,
    });
    Columns {
        title: None,
        legend: Some(place),
        legend_box: LegendBox::Manual(LegendLayout {
            edges: LayoutBox::edge(x, y, w, h),
            has_target: false,
        }),
        ..named_columns()
    }
}

/// The keys of the legend of `chart` drawn in the frame of [`font_line_items`], the box of
/// its manual layout `edges` in that frame, the drawn widths of its entries "A" and "Longer"
/// (key, gap and name) and the keys' side.
fn boxed_keys_of(chart: &Columns, edges: [i64; 4]) -> BoxedKeys {
    let (items, lines) = font_line_items(chart);
    let side = lines.of_line(450).unwrap();
    let gap = side.div_toward_zero(2) - thousandths(375);
    let drawn = name_widths(chart, &["A", "Longer"])
        .into_iter()
        .map(|width| side + gap + width)
        .collect();
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let [x, y, w, h] = edges.map(|digits| Decimal {
        digits,
        exponent: -3,
    });
    BoxedKeys {
        keys: keys_of(&items, side),
        edges: layout_edges(frame, LayoutBox::edge(x, y, w, h)).unwrap(),
        drawn,
        side,
    }
}

/// What [`boxed_keys_of`] gives.
struct BoxedKeys {
    keys: Vec<(Length, Length)>,
    edges: Edges<Length>,
    drawn: Vec<Length>,
    side: Length,
}

#[test]
fn puts_a_legend_whose_entries_fit_in_its_box_in_one_row_with_equal_spaces() {
    let edges = [100, 800, 800, 150];
    let BoxedKeys {
        keys,
        edges: area,
        drawn,
        side,
    } = boxed_keys_of(&boxed_chart(LegendPlace::Bottom, edges), edges);
    let [(first, middle), (second, other)] = keys[..] else {
        panic!("{keys:?}")
    };
    assert_eq!(
        middle,
        area.top + (area.bottom - area.top).div_toward_zero(2)
    );
    assert_eq!(other, middle);
    // Each key stands a quarter of its side and 2.763 pt into its entry, which counts 2.847 pt
    // beyond its drawn width; equal spaces stand before, between and after the entries.
    let into = side.div_toward_zero(2).div_toward_zero(2) + thousandths(2_763);
    let counted: Vec<Length> = drawn.iter().map(|&d| d + thousandths(2_847)).collect();
    let before = first - into - area.left;
    let between = second - first - counted[0];
    let after = area.right - (second - into + counted[1]);
    assert_eq!(before, between);
    let unit = Length::from_units(3);
    assert!(
        (-unit..=unit).contains(&(after - before)),
        "{before:?} {after:?}"
    );
}

#[test]
fn puts_a_legend_in_one_column_at_a_side_and_at_the_bottom_of_its_narrow_box() {
    let edges = [700, 100, 100, 800];
    let right = boxed_keys_of(&boxed_chart(LegendPlace::Right, edges), edges);
    let bottom = boxed_keys_of(&boxed_chart(LegendPlace::Bottom, edges), edges);
    let area = right.edges;
    let (width, row) = (
        area.right - area.left,
        (area.bottom - area.top).div_toward_zero(2),
    );
    let widest = right.drawn[1].max(right.drawn[0]);
    let half_side = right.side.div_toward_zero(2);
    // At the right, the widest drawn entry less half a key's side is centered, and the keys
    // stand 0.170 pt before its left edge; at the bottom, its counted width less half a key's
    // side is centered, and the keys stand 2.763 pt into it.
    let left = area.left + (width - widest + half_side).div_toward_zero(2) - thousandths(170);
    let middles = [
        area.top + row.div_toward_zero(2),
        area.top + row + row.div_toward_zero(2),
    ];
    assert_eq!(right.keys, middles.map(|middle| (left, middle)));
    let column = widest + thousandths(2_847);
    let left = area.left + (width - column + half_side).div_toward_zero(2) + thousandths(2_763);
    assert_eq!(bottom.keys, middles.map(|middle| (left, middle)));
}

#[test]
fn puts_a_legend_that_its_box_holds_in_neither_a_row_nor_a_column_in_a_grid() {
    // Six entries, three of "A" and three of "Longer", in a box at the right that holds three
    // columns of the widest entry, its room and half a key's side, but not the six in one row:
    // two rows of three columns, filled row by row.
    let edges = [600, 100, 330, 200];
    let mut chart = boxed_chart(LegendPlace::Right, edges);
    let one = chart.series[0].clone();
    chart.series = ["A", "Longer", "A", "Longer", "A", "Longer"]
        .map(|name| Series {
            name: Some(name.to_owned()),
            ..one.clone()
        })
        .to_vec();
    let BoxedKeys {
        keys,
        edges: area,
        drawn,
        side,
    } = boxed_keys_of(&chart, edges);
    let width = area.right - area.left;
    let widest = drawn[1];
    let each = widest + CHART_LEGEND_BOX_GRID_ROOM + side.div_toward_zero(2);
    assert!(each.checked_mul(3).unwrap() + CHART_LEGEND_BOX_GRID_MARGIN <= width);
    assert!(each.checked_mul(4).unwrap() + CHART_LEGEND_BOX_GRID_MARGIN > width);
    let counted = (drawn[0] + drawn[1] + thousandths(2_847).checked_mul(2).unwrap())
        .checked_mul(3)
        .unwrap();
    assert!(counted > width);
    // Each column is a third of the box, each row a half; at the right, the widest drawn entry
    // less half a key's side is centered in its column and the keys stand 0.170 pt before it.
    let column = width.div_toward_zero(3);
    let row = (area.bottom - area.top).div_toward_zero(2);
    let left = area.left + (column - widest + side.div_toward_zero(2)).div_toward_zero(2)
        - thousandths(170);
    let middle = area.top + row.div_toward_zero(2);
    let expected: Vec<(Length, Length)> = (0..6_i64)
        .map(|index| {
            (
                left + column.checked_mul(index % 3).unwrap(),
                middle + row.checked_mul(index / 3).unwrap(),
            )
        })
        .collect();
    assert_eq!(keys, expected);
}

#[test]
fn takes_the_most_grid_columns_whose_rooms_and_margin_fit_and_at_least_one() {
    let (widest, side) = (points(40), points(5));
    let each = widest + CHART_LEGEND_BOX_GRID_ROOM + side.div_toward_zero(2);
    let three = each.checked_mul(3).unwrap() + CHART_LEGEND_BOX_GRID_MARGIN;
    let columns = |width| super::legend::grid_columns(width, widest, side);
    assert_eq!(columns(three), Some(3));
    assert_eq!(columns(three - Length::from_units(1)), Some(2));
    assert_eq!(columns(points(10)), Some(1));
}

#[test]
fn shows_the_first_rows_of_a_column_that_its_box_holds() {
    // A column of "A" and "Longer" at the right, in boxes just lower and just higher than two
    // rows of 0.8713 of the win line each; the row step of a legend at the right is higher.
    let (_, lines) = font_line_items(&boxed_chart(LegendPlace::Right, [700, 100, 100, 200]));
    let two = lines
        .line
        .checked_mul(2 * 8_713)
        .unwrap()
        .div_toward_zero(10_000);
    let frame_unit = thousandths(252);
    let below = two.units() / frame_unit.units() - 1;
    let step = super::legend::row_step(lines).unwrap();
    assert!(
        frame_unit
            .checked_mul(below + 3)
            .unwrap()
            .div_toward_zero(2)
            < step
    );
    let column = |h: i64| {
        let edges = [700, 100, 100, h];
        boxed_keys_of(&boxed_chart(LegendPlace::Right, edges), edges)
    };
    let low = column(below);
    let [(_, middle)] = low.keys[..] else {
        panic!("{:?}", low.keys)
    };
    assert_eq!(
        middle,
        low.edges.top + (low.edges.bottom - low.edges.top).div_toward_zero(2)
    );
    let high = column(below + 3);
    let row = (high.edges.bottom - high.edges.top).div_toward_zero(2);
    let middles: Vec<Length> = high.keys.iter().map(|&(_, middle)| middle).collect();
    assert_eq!(
        middles,
        [
            high.edges.top + row.div_toward_zero(2),
            high.edges.top + row + row.div_toward_zero(2)
        ]
    );
}

#[test]
fn puts_a_row_in_a_box_lower_than_its_line_as_in_a_box_of_that_line() {
    // A box 7.56 pt high, lower than one row counts (0.8713 of the win line): the row stands as
    // in a box 0.981 of the win line high from the box's top.
    let edges = [100, 800, 800, 30];
    let chart = boxed_chart(LegendPlace::Bottom, edges);
    let (_, lines) = font_line_items(&chart);
    let low = boxed_keys_of(&chart, edges);
    let line = lines.line.checked_mul(981).unwrap().div_toward_zero(1_000);
    assert!(low.edges.bottom - low.edges.top < line);
    let middle = low.edges.top + line.div_toward_zero(2);
    assert_eq!(
        low.keys.iter().map(|&(_, m)| m).collect::<Vec<_>>(),
        [middle, middle]
    );
    // A box between one row's count (0.8713 of the win line) and that line: the box's middle.
    let count = lines
        .line
        .checked_mul(8_713)
        .unwrap()
        .div_toward_zero(10_000);
    let between = (count + line).div_toward_zero(2).units() / thousandths(252).units();
    let edges = [100, 800, 800, between];
    let fits = boxed_keys_of(&boxed_chart(LegendPlace::Bottom, edges), edges);
    let height = fits.edges.bottom - fits.edges.top;
    assert!(
        count <= height && height < line,
        "{count:?} {height:?} {line:?}"
    );
    let middle = fits.edges.top + height.div_toward_zero(2);
    assert_eq!(
        fits.keys.iter().map(|&(_, m)| m).collect::<Vec<_>>(),
        [middle, middle]
    );
}

#[test]
fn puts_the_one_shown_row_of_a_grid_in_a_row_with_equal_spaces_and_leaves_out_another_mode() {
    // Six entries in three columns at the right, in a box lower than two rows: the first row's
    // three entries stand as one row of the box.
    let edges = [600, 100, 330, 60];
    let mut chart = boxed_chart(LegendPlace::Right, edges);
    let one = chart.series[0].clone();
    chart.series = ["A", "Longer", "A", "Longer", "A", "Longer"]
        .map(|name| Series {
            name: Some(name.to_owned()),
            ..one.clone()
        })
        .to_vec();
    let BoxedKeys {
        keys,
        edges: area,
        drawn,
        side,
    } = boxed_keys_of(&chart, edges);
    let counted = drawn[0] + drawn[1] + drawn[0] + thousandths(2_847).checked_mul(3).unwrap();
    let space = (area.right - area.left - counted).div_toward_zero(4);
    let into = side.div_toward_zero(2).div_toward_zero(2) + thousandths(2_763);
    let middle = area.top + (area.bottom - area.top).div_toward_zero(2);
    let first = area.left + space + into;
    let second = first + drawn[0] + thousandths(2_847) + space;
    let third = second + drawn[1] + thousandths(2_847) + space;
    assert_eq!(keys, [(first, middle), (second, middle), (third, middle)]);
    let other = Columns {
        legend_box: LegendBox::Other,
        ..boxed_chart(LegendPlace::Right, edges)
    };
    assert_eq!(boxed_keys_of(&other, edges).keys, []);
}

#[test]
fn a_part_of_a_ligature_draws_no_glyph_of_a_chart_text() {
    use crate::layout::testing::{LamAlef, with_layout_of};
    // A lam with an alef, one glyph of 1,000 units, and a yeh of 500 units, at 10 pt. The
    // alef, a part of the ligature, draws no glyph and takes no room, and its letter follows
    // the lam in the ligature's text. The Arabic word stands from right to left, so the yeh
    // comes first from the left.
    with_layout_of(&LamAlef, crate::profile::Profile::clone, |layout| {
        let props = crate::props::RunProps {
            size: Some(20),
            ..crate::props::RunProps::default()
        };
        let text = layout
            .chart_text(&props, "\u{0644}\u{0627}\u{064A}")
            .unwrap();
        assert_eq!(text.width(), points(15));
        let items = text
            .into_items(Length::ZERO, Length::ZERO, Rgb::default())
            .unwrap();
        let [Item::Glyphs(run)] = items.as_slice() else {
            panic!("a chart text draws a glyph run");
        };
        let glyphs: Vec<(u32, &str, Length)> = run
            .glyphs
            .iter()
            .map(|g| {
                let range = g.text_start as usize..g.text_end as usize;
                (g.id, run.text.get(range).unwrap_or(""), g.x)
            })
            .collect();
        assert_eq!(
            glyphs,
            [
                (0x064A, "\u{064A}", Length::ZERO),
                (900, "\u{0644}\u{0627}", points(5))
            ]
        );
    });
}

#[test]
fn wraps_a_category_label_at_its_spaces_into_lines_that_fit() {
    // Each character is 1 pt wide.
    let measure = |text: &str| Some(points(i64::try_from(text.len()).unwrap_or(i64::MAX)));
    let rows = |text, width| super::categories::wrapped_lines(text, points(width), measure);
    let owned = |rows: &[&str]| Some(rows.iter().map(|&row| row.to_owned()).collect::<Vec<_>>());
    assert_eq!(rows("Quite often able", 16), owned(&["Quite often able"]));
    assert_eq!(
        rows("Quite often able", 15),
        owned(&["Quite often", "able"])
    );
    assert_eq!(
        rows("Not often never able", 9),
        owned(&["Not often", "never", "able"])
    );
    // A word wider than the width turns the labels in Word.
    assert_eq!(rows("Commissioned services", 10), None);
}

#[test]
fn takes_a_side_of_the_square_whose_diagonal_a_length_is() {
    let side = |length| super::categories::diagonal(length).map(Length::units);
    let ten = points(10).units();
    // Ten points over the square root of two, toward zero, either way.
    assert_eq!(
        side(points(10)),
        Some(
            (i128::from(ten) * i128::from(ten) / 2)
                .isqrt()
                .try_into()
                .unwrap_or(0)
        )
    );
    assert_eq!(side(points(-10)), side(points(10)).map(|units| -units));
    assert_eq!(side(Length::ZERO), Some(0));
}

#[test]
fn gives_turned_labels_the_height_of_their_line_box_less_a_line() {
    use super::categories::{CategoryForm, diagonal};
    let lines = LabelLines {
        size: points(9),
        line: points(12),
        top: points(9),
        dot_top: points(9),
        single_top: points(9),
        single_line: points(12),
        taller_line: points(12),
    };
    let upright = CategoryForm::Upright(vec![vec!["a".to_owned(), "b".to_owned()]]);
    assert_eq!(upright.room(lines), Some(points(12)));
    assert_eq!(
        CategoryForm::Diagonal(vec![points(20), points(48)]).room(lines),
        diagonal(points(60)).map(|height| height - points(12))
    );
    assert_eq!(
        CategoryForm::Vertical(points(48)).room(lines),
        Some(points(36))
    );
    assert_eq!(
        CategoryForm::Vertical(points(10)).room(lines),
        Some(Length::ZERO)
    );
}

#[test]
fn reaches_left_by_the_label_that_most_passes_its_middle() {
    use super::categories::{CategoryForm, diagonal};
    // In a span of 400 pt over four categories the middles lie 50, 150, 250 and 350 pt in.
    let form = CategoryForm::Diagonal(vec![points(100), points(300), Length::ZERO, points(10)]);
    let reach = |width, middle| diagonal(points(width)).map(|side| side - points(middle));
    assert_eq!(form.left_reach(points(400)), reach(300, 150));
    let short = CategoryForm::Diagonal(vec![points(10), points(10)]);
    assert_eq!(short.left_reach(points(400)), reach(10, 100));
    assert_eq!(
        CategoryForm::Vertical(points(300)).left_reach(points(400)),
        None
    );
}

/// A chart without a legend and a title, the same chart with the axis titles "Amount" and
/// "Quarter" at 10 pt, and the same chart with a value axis title too long for its side.
fn axis_title_charts() -> (Columns, Columns, Columns) {
    use crate::chart::{AxisTitle, AxisTitles, TitleAlong, TitleText};
    let title = |line: &str| {
        Some(Box::new(AxisTitle {
            size: half_points(20),
            text: TitleText {
                kern: 0,
                lines: vec![line.to_owned()],
                font: FontRef::MinorLatin,
                complex: crate::chart::ComplexText::default(),
                bold: false,
                italic: false,
                caps: crate::chart::TextCaps::None,
                fill: None,
                styled_lines: None,
            },
            corner: None,
            turn: None,
            along: TitleAlong::Middle,
            overlay: false,
        }))
    };
    let plain = Columns {
        legend: None,
        title: None,
        ..columns(219, -27)
    };
    let with_titles = |value, category| Columns {
        axis_titles: AxisTitles::Drawn { value, category },
        ..plain.clone()
    };
    let titled = with_titles(title("Amount"), title("Quarter"));
    let long = with_titles(title(&"Amount ".repeat(40)), None);
    (plain, titled, long)
}

/// The frame of the axis title tests, 432 by 252 pt.
fn axis_title_frame() -> Edges<Length> {
    Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    }
}

/// The plot areas without and with axis titles, the lines of a title's face, the items of the
/// titles, and the items of a long title, as [`axis_title_layout`] gives them.
type AxisTitleLayout = ([Edges<Length>; 2], LabelLines, Vec<Item>, Option<Vec<Item>>);

/// The layout on `ChartPlotArea::FontLines` with the fonts `fonts` of the charts of
/// [`axis_title_charts`] in [`axis_title_frame`]: the plot areas of the chart without and with
/// titles, the lines of the chart's font at 10 pt, and the items of the titles and of the long
/// title in the plot area with titles.
fn axis_title_layout(fonts: &dyn crate::Fonts) -> AxisTitleLayout {
    let (plain, titled, long) = axis_title_charts();
    let frame = axis_title_frame();
    let mut found = None;
    crate::layout::testing::with_layout_of(
        fonts,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let mut plot = |chart: &Columns| {
                let axis = ValueAxis::of(chart).unwrap();
                layout.font_line_plot(chart, &axis, frame).unwrap()
            };
            let plots = [plot(&plain), plot(&titled)];
            let axis = ValueAxis::of(&titled).unwrap();
            let lines = layout
                .lines_of(&super::chart_props(&plain, half_points(20)))
                .unwrap();
            let items = layout
                .axis_title_items(&titled, (&axis, plots[1]), frame)
                .unwrap();
            let long_items = layout.axis_title_items(&long, (&axis, plots[1]), frame);
            found = Some((plots, lines, items, long_items));
        },
    );
    found.unwrap()
}

#[test]
fn takes_the_room_of_axis_titles_from_the_plot_area() {
    use crate::layout::testing::{Fake, Gapped};
    use crate::params::CHART_AXIS_TITLE_GAP;
    for fonts in [&Fake as &dyn crate::Fonts, &Gapped] {
        let ([before, after], lines, _, long_items) = axis_title_layout(fonts);
        // Each title takes its single line and the gap from its side, and leaves the other
        // sides.
        let room = lines.single_line + CHART_AXIS_TITLE_GAP;
        assert_eq!(
            (after.left - before.left, before.bottom - after.bottom),
            (room, room)
        );
        assert_eq!((after.top, after.right), (before.top, before.right));
        // A title longer than its part of the chart breaks and is drawn.
        assert!(long_items.is_some());
    }
    // The single line of the face with a gap holds an external leading of 100 units at 10 pt
    // beyond its win line, and the room takes it.
    let lines = axis_title_layout(&Gapped).1;
    assert_eq!(lines.single_line - lines.line, points(1));
}

/// Asserts the places of the axis titles of [`axis_title_layout`] with the fonts `fonts`: the
/// value axis' title reads upward from its baseline, its external leading and win ascent right
/// of the start of its line box; the category axis' title stands upright with its line box
/// ending above the frame's bottom, its baseline its win descent higher.
fn assert_axis_title_places(fonts: &dyn crate::Fonts) {
    use crate::params::{CHART_CATEGORY_TITLE_BOTTOM, CHART_VALUE_TITLE_LEFT};
    let ([_, plot], lines, items, _) = axis_title_layout(fonts);
    let [Item::Glyphs(value), Item::Glyphs(category)] = &items[..] else {
        panic!("{items:?}");
    };
    assert_eq!(value.turn, Some(super::categories::UPWARD));
    assert_within_a_dot(value.glyphs[0].x, CHART_VALUE_TITLE_LEFT + lines.single_top);
    assert!(value.glyphs[0].y > (plot.top + plot.bottom).div_toward_zero(2));
    assert_eq!(category.turn, None);
    assert_within_a_dot(
        category.glyphs[0].y,
        axis_title_frame().bottom - CHART_CATEGORY_TITLE_BOTTOM - (lines.line - lines.top),
    );
    assert!(category.glyphs[0].x > plot.left);
}

#[test]
fn ends_the_text_of_a_unit_label_below_the_plot_area_top() {
    use crate::chart::{AxisTitles, TitleAlong};
    use crate::params::CHART_UNIT_LABEL_END;
    let (_, middle, _) = axis_title_charts();
    let mut top = middle.clone();
    let AxisTitles::Drawn {
        value: Some(title), ..
    } = &mut top.axis_titles
    else {
        panic!("a value axis title");
    };
    title.along = TitleAlong::BelowTop;
    let frame = axis_title_frame();
    let mut found = None;
    crate::layout::testing::with_layout_of(
        &crate::layout::testing::Fake,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let axis = ValueAxis::of(&middle).unwrap();
            let plot = layout.font_line_plot(&middle, &axis, frame).unwrap();
            assert_eq!(layout.font_line_plot(&top, &axis, frame), Some(plot));
            let centered = layout.axis_title_items(&middle, (&axis, plot), frame);
            let at_top = layout.axis_title_items(&top, (&axis, plot), frame);
            found = Some((plot, centered.unwrap(), at_top.unwrap()));
        },
    );
    let (plot, centered, at_top) = found.unwrap();
    let start = |items: &[Item]| match &items[0] {
        Item::Glyphs(glyphs) => (glyphs.glyphs[0].x, glyphs.glyphs[0].y),
        other => panic!("{other:?}"),
    };
    // The same place across; along, the centered text starts half its length below the plot
    // area's middle, and the text at the top ends the parameter below the plot area's top.
    assert_eq!(start(&at_top).0, start(&centered).0);
    let length = start(&centered).1 + start(&centered).1 - (plot.top + plot.bottom);
    let end = start(&at_top).1 - length - plot.top;
    assert_within_a_dot(end, CHART_UNIT_LABEL_END);
}

#[test]
fn draws_axis_titles_beside_the_plot_area() {
    use crate::layout::testing::{Fake, Gapped};
    assert_axis_title_places(&Fake);
    assert_axis_title_places(&Gapped);
    // With a gap, the value axis' title stands the leading further right than its win ascent.
    let lines = axis_title_layout(&Gapped).1;
    assert_eq!(lines.single_top - lines.top, points(1));
}

#[test]
fn centers_an_axis_title_without_the_spaces_at_its_end() {
    use crate::chart::AxisTitles;
    let (_, both, _) = axis_title_charts();
    let AxisTitles::Drawn { value, category } = &both.axis_titles else {
        panic!("the chart has titles");
    };
    let mut spaced = both.clone();
    let with_spaces = |title: &Option<Box<crate::chart::AxisTitle>>| {
        title.clone().map(|mut title| {
            for line in &mut title.text.lines {
                line.push_str("   ");
            }
            title
        })
    };
    spaced.axis_titles = AxisTitles::Drawn {
        value: with_spaces(value),
        category: with_spaces(category),
    };
    let frame = axis_title_frame();
    let places = |chart: &Columns| {
        let mut places = Vec::new();
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| {
                let axis = ValueAxis::of(chart).unwrap();
                let plot = layout.font_line_plot(chart, &axis, frame).unwrap();
                let items = layout.axis_title_items(chart, (&axis, plot), frame);
                for item in items.unwrap() {
                    if let Item::Glyphs(run) = item {
                        places.extend(run.glyphs.first().map(|glyph| (glyph.x, glyph.y)));
                    }
                }
            },
        );
        places
    };
    let plain = places(&both);
    assert_eq!(plain.len(), 2);
    assert_eq!(places(&spaced), plain);
}

#[test]
fn draws_multiline_and_trailing_empty_axis_titles() {
    use crate::chart::{AxisTitle, AxisTitles, TitleAlong, TitleText};
    use crate::layout::testing::Gapped;
    use crate::params::{CHART_AXIS_TITLE_GAP, CHART_CATEGORY_TITLE_BOTTOM};
    let (plain, _, _) = axis_title_charts();
    let make = |lines: &[&str]| {
        Some(Box::new(AxisTitle {
            size: half_points(20),
            text: TitleText {
                kern: 0,
                lines: lines.iter().map(|s| (*s).to_owned()).collect(),
                font: FontRef::MinorLatin,
                complex: crate::chart::ComplexText::default(),
                bold: false,
                italic: false,
                caps: crate::chart::TextCaps::None,
                fill: None,
                styled_lines: None,
            },
            corner: None,
            turn: None,
            along: TitleAlong::Middle,
            overlay: false,
        }))
    };
    let mut multi = plain.clone();
    multi.axis_titles = AxisTitles::Drawn {
        value: make(&["Top", "", "Bot"]),
        category: make(&["Quarter", ""]),
    };
    let frame = axis_title_frame();
    let axis = ValueAxis::of(&plain).unwrap();
    let mut result = None;
    crate::layout::testing::with_layout_of(
        &Gapped,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let before = layout.font_line_plot(&plain, &axis, frame).unwrap();
            let after = layout.font_line_plot(&multi, &axis, frame).unwrap();
            let items = layout
                .axis_title_items(&multi, (&axis, after), frame)
                .unwrap();
            let lines = layout
                .lines_of(&super::chart_props(&plain, half_points(20)))
                .unwrap();
            result = Some((before, after, lines, items));
        },
    );
    let (before, after, lines, items) = result.unwrap();
    // 3-line value title (including middle empty) reserves 3 * single_line + GAP;
    // 2-line category title (including trailing empty) reserves 2 * single_line + GAP.
    assert_eq!(
        after.left - before.left,
        lines.single_line * 3 + CHART_AXIS_TITLE_GAP
    );
    assert_eq!(
        before.bottom - after.bottom,
        lines.single_line * 2 + CHART_AXIS_TITLE_GAP
    );
    // 2 drawn upward items ("Top" at line 0, "Bot" at line 2) + 1 drawn bottom item ("Quarter" at line 0).
    assert_eq!(items.len(), 3);
    let glyph_xy = |item: &Item| match item {
        Item::Glyphs(glyphs) => (glyphs.glyphs[0].x, glyphs.glyphs[0].y),
        other => panic!("{other:?}"),
    };
    let (top_x, _) = glyph_xy(&items[0]);
    let (bot_x, _) = glyph_xy(&items[1]);
    let (_, cat_y) = glyph_xy(&items[2]);
    assert_within_a_dot(bot_x - top_x, lines.single_line * 2);
    assert_within_a_dot(
        cat_y,
        frame.bottom - CHART_CATEGORY_TITLE_BOTTOM - (lines.line - lines.top) - lines.single_line,
    );
}

#[test]
fn skips_blank_points_in_bars_and_blank_categories() {
    // Columns: a blank point skips its bar while keeping the remaining bars in their slots.
    let mut full = three_reds(ChartGroup::Columns {
        gap: 219,
        overlap: -27,
        stacking: crate::chart::BarStacking::Clustered,
    });
    full.legend = None;
    let mut gapped = full.clone();
    gapped.series[1].values[0] = None;
    let reds = reds_of(&font_line_items(&gapped).0);
    assert_eq!(reds.len(), 5);
    assert_eq!(reds.iter().filter(|(r, _)| *r == 2).count(), 1);
    let full_reds = reds_of(&font_line_items(&full).0);
    // Series 1 and 3 in category 0 keep the exact horizontal positions they had without the blank.
    assert_eq!(reds[0].1.x, full_reds[0].1.x);
    assert_eq!(reds[3].1.x, full_reds[4].1.x);

    // Horizontal bars: an empty category label draws the remaining labels and keeps the chart.
    let mut blank_bar_cat = three_reds(ChartGroup::Bars {
        gap: 219,
        overlap: -27,
        stacking: crate::chart::BarStacking::Clustered,
    });
    blank_bar_cat.category_names = Some(vec!["North".to_owned(), String::new()]);
    let bar_runs = label_runs(&blank_bar_cat, ChartPlotArea::FontLines);
    assert!(bar_runs.iter().any(|(text, _, _)| text == "North"));
    assert_eq!(
        all_text(&blank_bar_cat, ChartPlotArea::FontLines),
        Some(true)
    );
}

#[test]
fn skips_blank_points_in_lines_and_pies() {
    // Lines: a blank splits a line into contiguous runs of 2+ points; an isolated point draws
    // no line stroke, only its marker when markers are present.
    let mut lines_chart = five_points(ChartGroup::Lines {
        looks: vec![LineLook {
            marker: Some(crate::chart::Marker {
                symbol: crate::chart::MarkerSymbol::Square,
                size: Length::from_points(5),
                fill: None,
                gradient: None,
                outline: None,
                style_color: None,
            }),
            ..plain_look()
        }],
        stacking: crate::chart::BarStacking::Clustered,
        extras: None,
        secondary: None,
    });
    // [3, 5, None, 8, None] -> one 2-point line run + 3 markers.
    lines_chart.series[0].values[2] = None;
    lines_chart.series[0].values[4] = None;
    let line_items = font_line_items(&lines_chart).0;
    let paths: Vec<_> = line_items
        .iter()
        .filter(|item| matches!(item, Item::Path(_)))
        .collect();
    // 1 line path (for [3, 5]) + 3 square markers (at 3, 5, 8); isolated point 8 draws no line.
    assert_eq!(paths.len(), 4);

    // Pies: a blank slice has zero swing and leaves the other slices their shares of the rest.
    let angles = super::pie::slice_angles(
        &[
            Some(decimal("1")),
            None,
            Some(decimal("2")),
            Some(decimal("1")),
        ],
        0,
    );
    assert_eq!(
        angles,
        Some(vec![
            (-5_400_000, 5_400_000),
            (0, 0),
            (0, 10_800_000),
            (10_800_000, 5_400_000),
        ])
    );
}

#[test]
fn stacks_positive_and_negative_segments_for_axis_bounds() {
    let mut stacked = three_reds(ChartGroup::Columns {
        gap: 219,
        overlap: 100,
        stacking: crate::chart::BarStacking::Stacked,
    });
    stacked.series[0].values = vec![Some(decimal("4")), Some(decimal("-2"))];
    stacked.series[1].values = vec![Some(decimal("-3")), Some(decimal("5"))];
    stacked.series[2].values = vec![Some(decimal("2")), None];
    let segs = super::bars::stacked_segments(&stacked).unwrap();
    assert_eq!(segs.get(0, 0), Some((decimal("0"), decimal("4"))));
    assert_eq!(segs.get(1, 0), Some((decimal("0"), decimal("-3"))));
    assert_eq!(segs.get(2, 0), Some((decimal("4"), decimal("6"))));
    assert_eq!(segs.get(0, 1), Some((decimal("0"), decimal("-2"))));
    assert_eq!(segs.get(1, 1), Some((decimal("0"), decimal("5"))));
    assert_eq!(segs.get(2, 1), None);
    let axis = ValueAxis::of(&stacked).unwrap();
    assert_eq!(
        (axis.low, axis.high, axis.unit, axis.steps),
        (decimal("-4"), decimal("7"), decimal("1"), 11)
    );
}

#[test]
fn fits_automatic_unit_by_needed_span_and_anchors_explicit_max_downward() {
    use crate::chart::SetScale;

    // Universal span-fit: need_span <= most * unit allows outward snapping of two non-zero
    // automatic ends to yield `most + 1` intervals across straddling-zero and non-zero axes.
    let auto = SetScale::default();
    let cases = [
        // Straddling zero at most = 10: need_span = 9.90 <= 10 -> unit = 1 (-1..10, 11 steps).
        (&["-0.4", "4", "8.6"][..], auto, 10, ("-1", "10", "1", 11)),
        // Just over most = 10: need_span = 10.12 > 10 -> unit = 2 (-2..10, 6 steps).
        (&["-0.6", "4", "8.6"][..], auto, 10, ("-2", "10", "2", 6)),
        // Non-zero positive at most = 10: need_span = 92.925 <= 100 -> unit = 10 (860..970, 11).
        (
            &["898", "930", "957"][..],
            auto,
            10,
            ("860", "970", "10", 11),
        ),
        // Non-zero positive at most = 7: need_span = 63.7875 <= 70 -> unit = 10 (380..460, 8).
        (
            &["407", "425", "447.5"][..],
            auto,
            7,
            ("380", "460", "10", 8),
        ),
        // Non-zero positive just over most = 7: need_span = 70.0875 > 70 -> unit = 20 (380..460, 4).
        (
            &["403", "425", "447.5"][..],
            auto,
            7,
            ("380", "460", "20", 4),
        ),
        // Non-zero negative mirror at most = 7 -> unit = 10 (-460..-380, 8).
        (
            &["-447.5", "-425", "-407"][..],
            auto,
            7,
            ("-460", "-380", "10", 8),
        ),
        // Straddling zero at most = 5: need_span = 4.95 <= 5 -> unit = 1 (-1..5, 6).
        (&["-0.5", "2", "4"][..], auto, 5, ("-1", "5", "1", 6)),
        // Straddling zero at most = 8: need_span = 15.95 <= 16 -> unit = 2 (-4..14, 9).
        (&["-1.5", "6", "13"][..], auto, 8, ("-4", "14", "2", 9)),
        // Explicit c:max + auto c:min steps downward from c:max by whole major units.
        (
            &["1", "2", "4"][..],
            SetScale {
                max: Some(decimal("4.3")),
                ..auto
            },
            10,
            ("-0.2", "4.3", "0.5", 9),
        ),
        (
            &["1", "5", "9"][..],
            SetScale {
                max: Some(decimal("10.5")),
                ..auto
            },
            10,
            ("-1.5", "10.5", "2", 6),
        ),
        (
            &["-0.3", "2", "4"][..],
            SetScale {
                max: Some(decimal("4.3")),
                ..auto
            },
            7,
            ("-0.7", "4.3", "1", 5),
        ),
        (
            &["407", "425", "447"][..],
            SetScale {
                max: Some(decimal("453")),
                ..auto
            },
            8,
            ("383", "453", "10", 7),
        ),
        // IEEE-754 serialization noise on explicit c:max (0.70000000000000007) stays anchored
        // at 0 with 7 steps of 0.1 instead of stepping down to -0.1 or jumping to 0.2.
        (
            &["0.15", "0.45"][..],
            SetScale {
                max: Some(decimal("0.70000000000000007")),
                ..auto
            },
            7,
            ("0", "0.70000000000000007", "0.1", 7),
        ),
    ];
    for (vals, scale, most, (lo, hi, unit, steps)) in cases {
        let axis = ValueAxis::over(vals.iter().map(|s| decimal(s)), scale, most).unwrap();
        assert_eq!(
            (axis.low, axis.high, axis.unit, axis.steps),
            (decimal(lo), decimal(hi), decimal(unit), steps),
            "vals={vals:?} scale={scale:?} most={most}"
        );
    }
}

#[test]
fn normalizes_percent_stacked_segments_and_caps_axis() {
    let mut percent = three_reds(ChartGroup::Columns {
        gap: 219,
        overlap: 100,
        stacking: crate::chart::BarStacking::PercentStacked,
    });
    percent.series[0].values = vec![Some(decimal("1")), Some(decimal("0"))];
    percent.series[1].values = vec![Some(decimal("3")), Some(decimal("0"))];
    percent.series[2].values = vec![None, Some(decimal("0"))];
    let psegs = super::bars::stacked_segments(&percent).unwrap();
    assert_eq!(psegs.get(0, 0), Some((decimal("0"), decimal("0.25"))));
    assert_eq!(psegs.get(1, 0), Some((decimal("0.25"), decimal("1"))));
    assert_eq!(psegs.get(0, 1), Some((decimal("0"), decimal("0"))));
    let paxis = ValueAxis::of(&percent).unwrap();
    assert_eq!(
        (paxis.low, paxis.high, paxis.unit),
        (decimal("0"), decimal("1"), decimal("0.1"))
    );
}

#[test]
fn stacked_bars_meet_seamlessly_and_keep_forward_horizontal_legend() {
    use crate::chart::BarStacking::Stacked;

    let mut cols = three_reds(ChartGroup::Columns {
        gap: 219,
        overlap: 100,
        stacking: Stacked,
    });
    cols.legend = None;
    cols.series[0].values = vec![Some(decimal("4")), Some(decimal("2"))];
    cols.series[1].values = vec![Some(decimal("3")), Some(decimal("5"))];
    cols.series[2].values = vec![Some(decimal("2")), Some(decimal("1"))];
    let reds = reds_of(&font_line_items(&cols).0);
    assert_eq!(reds.len(), 6);
    let cat0: Vec<_> = reds.iter().step_by(2).map(|(_, r)| r).collect();
    assert_eq!(cat0[0].x, cat0[1].x);
    assert_eq!(cat0[1].x, cat0[2].x);
    assert_eq!(cat0[0].width, cat0[1].width);
    assert_eq!(cat0[1].y + cat0[1].height, cat0[0].y);
    assert_eq!(cat0[2].y + cat0[2].height, cat0[1].y);

    let bars = three_reds(ChartGroup::Bars {
        gap: 219,
        overlap: 100,
        stacking: Stacked,
    });
    let names: Vec<_> = super::bars::legend_order(&bars)
        .into_iter()
        .map(|s| s.name.as_deref())
        .collect();
    assert_eq!(names, vec![Some("A"), Some("B"), Some("C")]);
}

#[test]
fn scales_stacked_combo_across_both_groups_and_draws_wide_bar_legend_keys() {
    use crate::chart::{BarStacking, LineForm, LineLook, StyleWidth};
    let mut combo = three_reds(ChartGroup::Combo {
        gap: 150,
        overlap: 100,
        stacking: BarStacking::Stacked,
        bar_count: 2,
        second: crate::chart::ComboSecond::Lines {
            looks: vec![LineLook {
                width: Some(StyleWidth::Automatic),
                dash: None,
                form: LineForm::Straight,
                marker: None,
                compound: CompoundLine::Single,
            }],
            stacking: BarStacking::Clustered,
            extras: None,
        },
        bars_on_secondary: false,
    });
    // Stacked bar sums are 4+3=7 and 2+1=3; line reaches 8, driving the axis past 7 to 9.
    combo.series[0].values = vec![Some(decimal("4")), Some(decimal("2"))];
    combo.series[1].values = vec![Some(decimal("3")), Some(decimal("1"))];
    combo.series[2].values = vec![Some(decimal("5")), Some(decimal("8"))];
    let axis = super::ValueAxis::of(&combo).unwrap();
    assert_eq!(axis.high, decimal("9"));
    assert!(matches!(
        super::legend::Keys::of(&combo),
        super::legend::Keys::Lines(_)
    ));
    let (items, _) = font_line_items(&combo);
    // Wide bar legend keys have width CHART_LINE_KEY_STROKE (19.2 pt) rather than a square side.
    let wide_keys = reds_of(&items)
        .into_iter()
        .filter(|(_, r)| r.width == crate::params::CHART_LINE_KEY_STROKE)
        .count();
    assert_eq!(wide_keys, 2);
}

#[test]
fn holds_automatic_axis_titles_inside_the_frame_beside_a_manual_plot_area() {
    use crate::chart::{AxisTitle, AxisTitles, PlotLayout, PlotPlace, TitleText};
    use crate::params::CHART_TITLE_CORNER_TOP;
    let title = |text: &str| {
        Some(Box::new(AxisTitle {
            size: half_points(20),
            text: TitleText {
                kern: 0,
                lines: vec![text.to_owned()],
                font: FontRef::MinorLatin,
                complex: crate::chart::ComplexText::default(),
                bold: false,
                italic: false,
                caps: crate::chart::TextCaps::None,
                fill: None,
                styled_lines: None,
            },
            corner: None,
            turn: None,
            along: crate::chart::TitleAlong::Middle,
            overlay: false,
        }))
    };
    let frame = axis_title_frame();
    let chart = |left: &str, height: &str| Columns {
        legend: None,
        title: None,
        plot_place: PlotPlace::Manual(PlotLayout {
            inner: true,
            edges: LayoutBox::edge(
                decimal(left),
                decimal("0.05"),
                decimal("0.60"),
                decimal(height),
            ),
        }),
        axis_titles: AxisTitles::Drawn {
            value: title("Amount"),
            category: title("Quarter"),
        },
        ..columns(219, -27)
    };
    // How far the box of the left title starts inside the frame, and that of the bottom one ends.
    let rooms = |left, height| {
        let mut rooms = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| {
                let chart = chart(left, height);
                let axis = ValueAxis::of(&chart).unwrap();
                let plot = layout.font_line_plot(&chart, &axis, frame).unwrap();
                let items = layout
                    .axis_title_items(&chart, (&axis, plot), frame)
                    .unwrap();
                let lines = layout
                    .lines_of(&super::chart_props(&chart, half_points(20)))
                    .unwrap();
                let [Item::Glyphs(value), Item::Glyphs(category)] = &items[..] else {
                    panic!("expected two axis title glyph runs");
                };
                rooms = Some((
                    value.glyphs[0].x - lines.single_top - frame.left,
                    frame.bottom - (category.glyphs[0].y - lines.single_top + lines.single_line),
                ));
            },
        );
        rooms.unwrap()
    };
    // Two plot areas that leave too little room give one place at the frame's edges.
    let held = CHART_TITLE_CORNER_TOP;
    for (left, bottom) in [rooms("0.03", "0.84"), rooms("0.05", "0.85")] {
        assert_within_a_dot(left, held);
        assert_within_a_dot(bottom, held);
    }
    // One with enough room keeps the titles beside the labels.
    let (left, bottom) = rooms("0.35", "0.50");
    assert!(left > held * 2 && bottom > held * 2, "{left:?} {bottom:?}");
}

#[test]
fn places_manual_axis_titles_and_keeps_scatter_manual_inner_right() {
    use crate::chart::{AxisTitle, AxisTitles, LayoutCorner, PlotLayout, PlotPlace, TitleText};
    use crate::layout::testing::Fake;
    use crate::params::{CHART_TITLE_CORNER_LEFT, CHART_TITLE_CORNER_TOP};
    let corner = |x, y| LayoutCorner::edge(decimal(x), decimal(y));
    let mk = |text: &str, c| {
        Some(Box::new(AxisTitle {
            size: half_points(20),
            text: TitleText {
                kern: 0,
                lines: vec![text.to_owned()],
                font: FontRef::MinorLatin,
                complex: crate::chart::ComplexText::default(),
                bold: false,
                italic: false,
                caps: crate::chart::TextCaps::None,
                fill: None,
                styled_lines: None,
            },
            corner: Some(c),
            turn: None,
            along: crate::chart::TitleAlong::Middle,
            overlay: false,
        }))
    };
    let (vc, cc) = (corner("0.04", "0.35"), corner("0.40", "0.88"));
    let frame = axis_title_frame();
    let chart = Columns {
        legend: None,
        title: None,
        axis_titles: AxisTitles::Drawn {
            value: mk("Amount", vc),
            category: mk("Quarter", cc),
        },
        ..columns(219, -27)
    };
    let mut sc = five_points(ChartGroup::Scatter {
        looks: vec![LineLook {
            width: Some(crate::chart::StyleWidth::Automatic),
            dash: None,
            form: crate::chart::LineForm::Straight,
            marker: None,
            compound: CompoundLine::Single,
        }],
        x_values: vec![vec![
            Some(decimal("1")),
            Some(decimal("2")),
            Some(decimal("3")),
        ]],
        x_scale: SetScale::default(),
    });
    sc.plot_place = PlotPlace::Manual(PlotLayout {
        inner: true,
        edges: plot_box(),
    });
    crate::layout::testing::with_layout_of(
        &Fake,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let axis = ValueAxis::of(&chart).unwrap();
            let plot = layout.font_line_plot(&chart, &axis, frame).unwrap();
            let items = layout
                .axis_title_items(&chart, (&axis, plot), frame)
                .unwrap();
            let lines = layout
                .lines_of(&super::chart_props(&chart, half_points(20)))
                .unwrap();
            let (left_x, _) = super::layout_corner(frame, vc).unwrap();
            let (cat_x, cat_y) = super::layout_corner(frame, cc).unwrap();
            let [Item::Glyphs(v), Item::Glyphs(c)] = &items[..] else {
                panic!("expected two axis title glyph runs");
            };
            for (found, expected) in [
                (
                    v.glyphs[0].x,
                    left_x + CHART_TITLE_CORNER_TOP + lines.single_top,
                ),
                (c.glyphs[0].x, cat_x + CHART_TITLE_CORNER_LEFT),
                (
                    c.glyphs[0].y,
                    cat_y + CHART_TITLE_CORNER_TOP + lines.single_top,
                ),
            ] {
                // The corner and the start of the text each round to a dot.
                assert!((found - expected).units().abs() <= crate::grid::DOT * 3 / 2);
            }
            let sc_axis = ValueAxis::of(&sc).unwrap();
            let sc_plot = layout.font_line_plot(&sc, &sc_axis, frame).unwrap();
            let (_, _, right) = layout
                .x_axis(
                    &sc,
                    (
                        &[["1", "2", "3"].map(|x| Some(decimal(x))).to_vec()],
                        SetScale::default(),
                        None,
                    ),
                    (frame, sc_plot),
                )
                .unwrap();
            assert_eq!(right, sc_plot.right);
        },
    );
}

#[test]
fn places_shifted_category_crossing_and_interior_labels_for_columns_and_bars() {
    let mut shifted = drawn_text_columns();
    shifted.category_crossing = Some(crate::chart::CategoryCrossing::At(decimal("0.5")));
    let axis = ValueAxis::for_chart(&shifted, 10).unwrap();
    assert_eq!(axis.crossing, decimal("0.5"));
    let mut clamped = shifted.clone();
    clamped.category_crossing = Some(crate::chart::CategoryCrossing::At(decimal("99")));
    assert_eq!(
        ValueAxis::for_chart(&clamped, 10).unwrap().crossing,
        axis.high
    );
    let mut at_min = drawn_text_columns();
    at_min.series[0].values[0] = Some(decimal("-2"));
    at_min.category_crossing = Some(crate::chart::CategoryCrossing::Min);
    let min_axis = ValueAxis::for_chart(&at_min, 10).unwrap();
    assert_eq!(min_axis.crossing, min_axis.low);
    // Horizontal bars with an interior category crossing expand plot.left and place category
    // labels just left of the shifted crossing line.
    let mut hbar = drawn_text_columns();
    hbar.group = ChartGroup::Bars {
        gap: 150,
        overlap: 0,
        stacking: crate::chart::BarStacking::Clustered,
    };
    hbar.legend = None;
    hbar.category_crossing = Some(crate::chart::CategoryCrossing::At(decimal("0.5")));
    assert_eq!(all_text(&hbar, ChartPlotArea::FontLines), Some(true));
}

#[test]
fn applies_explicit_scatter_x_scale_and_keeps_unclamped_clipped_slope() {
    let x_scale = SetScale {
        min: Some(decimal("2")),
        max: Some(decimal("8")),
        major_unit: Some(decimal("2")),
        ..SetScale::default()
    };
    let xs = vec![vec![
        Some(decimal("0")),
        Some(decimal("3")),
        Some(decimal("5")),
        Some(decimal("7")),
        Some(decimal("10")),
    ]];
    let scatter = five_points(ChartGroup::Scatter {
        looks: vec![plain_look()],
        x_values: xs.clone(),
        x_scale,
    });
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(300),
                bottom: points(216),
            };
            let y_axis = ValueAxis::of(&scatter).unwrap();
            let plot = layout.font_line_plot(&scatter, &y_axis, frame).unwrap();
            let (axis, _, right) = layout
                .x_axis(&scatter, (&xs, x_scale, None), (frame, plot))
                .unwrap();
            assert_eq!(
                (axis.low, axis.high, axis.unit),
                (decimal("2"), decimal("8"), decimal("2"))
            );
            let span = (plot.left, right);
            // Out-of-range x = 0 lies left of plot.left and x = 10 lies right of plot.right.
            assert!(axis.along_unclamped(span, decimal("0")).unwrap() < plot.left);
            assert!(axis.along_unclamped(span, decimal("10")).unwrap() > right);
            assert_eq!(axis.along(span, decimal("0")), Some(plot.left));
        },
    );
}

fn bar_data_label_values(position: crate::chart::DataLabelPosition, size: i64) -> SeriesLabels {
    SeriesLabels::Values(Box::new(DataLabelText {
        position,
        turn: crate::chart::DataLabelTurn::None,
        size: half_points(size),
        font: FontRef::MinorLatin,
        bold: false,
        italic: false,
        caps: crate::chart::TextCaps::None,
        fill: None,
        insets: Edges {
            left: Length::from_emus(38_100).unwrap(),
            top: Length::from_emus(19_050).unwrap(),
            right: Length::from_emus(38_100).unwrap(),
            bottom: Length::from_emus(19_050).unwrap(),
        },
        format: LabelFormat::all_digits(),
        parts: crate::chart::DataLabelParts::default(),
        show_default: true,
        point_formats: Vec::new(),
        point_overrides: Vec::new(),
        leader_lines: None,
        box_look: None,
        text_align: crate::chart::DataLabelTextAlign::default(),
        manual_size: None,
    }))
}

#[test]
fn places_bar_inside_and_line_data_labels_with_marker_clearance() {
    use crate::chart::{DataLabelPosition, LineForm, LineLook, Marker, MarkerSymbol};
    let make_labels = |position| bar_data_label_values(position, 18);
    // Clustered column inEnd < ctr < inBase vertically (increasing y downward).
    let col_y = |pos| {
        let mut chart = drawn_text_columns();
        chart.series[0].values[0] = Some(decimal("4"));
        chart.series[0].labels = make_labels(pos);
        data_label_runs(&chart, ChartDataLabels::OuterEnd, "4").0[0].1
    };
    let (y_out, y_in_end, y_ctr, y_in_base) = (
        col_y(DataLabelPosition::OutsideEnd),
        col_y(DataLabelPosition::InsideEnd),
        col_y(DataLabelPosition::Center),
        col_y(DataLabelPosition::InsideBase),
    );
    assert!(y_out < y_in_end && y_in_end < y_ctr && y_ctr < y_in_base);
    // Line chart: Default == Right, Left < Center < Right, Top < Center < Bottom, and a 9 pt
    // marker shifts Top upward by 2 pt relative to a 5 pt or absent marker.
    let line_pos = |pos, marker_pt: Option<i64>| {
        let marker = marker_pt.map(|pt| Marker {
            symbol: MarkerSymbol::Circle,
            size: Some(points(pt)),
            fill: None,
            gradient: None,
            outline: None,
            style_color: None,
        });
        let look = LineLook {
            width: None,
            marker,
            form: LineForm::Straight,
            dash: None,
            compound: CompoundLine::Single,
        };
        let mut chart = Columns::plain(
            vec![Series {
                fill: SeriesFill::Color(DrawColor::rgb(Rgb::BLACK)),
                values: vec![Some(decimal("2")), Some(decimal("4"))],
                name: Some("S1".into()),
                labels: make_labels(pos),
            }],
            2,
            ChartGroup::Lines {
                looks: vec![look],
                stacking: crate::chart::BarStacking::Clustered,
                extras: None,
                secondary: None,
            },
            None,
        );
        chart.category_names = Some(vec!["A".into(), "B".into()]);
        data_label_runs(&chart, ChartDataLabels::OuterEnd, "4").0[0]
    };
    let (def, ctr, right, left, top0, bot0, top5, top9) = (
        line_pos(DataLabelPosition::Default, None),
        line_pos(DataLabelPosition::Center, None),
        line_pos(DataLabelPosition::Right, None),
        line_pos(DataLabelPosition::Left, None),
        line_pos(DataLabelPosition::Top, None),
        line_pos(DataLabelPosition::Bottom, None),
        line_pos(DataLabelPosition::Top, Some(5)),
        line_pos(DataLabelPosition::Top, Some(9)),
    );
    assert_eq!(def, right);
    assert!(left.0 < ctr.0 && ctr.0 < right.0);
    assert!(top0.1 < ctr.1 && ctr.1 < bot0.1);
    assert_eq!(top5.1, top0.1);
    assert_eq!(top0.1 - top9.1, points(2));
}

#[test]
fn draws_scatter_legends_with_line_or_square_marker_keys_beside_twin_plot() {
    use super::legend::Keys;
    use crate::chart::{LineDash, Marker, MarkerSymbol};
    use crate::params::{CHART_LINE_KEY_AREA, CHART_LINE_KEY_DASHED_AREA};

    let marker_only = LineLook {
        width: None,
        marker: Some(Marker {
            symbol: MarkerSymbol::Circle,
            size: Some(points(7)),
            fill: Some(DrawColor::rgb(Rgb::BLACK)),
            gradient: None,
            outline: None,
            style_color: None,
        }),
        form: LineForm::Straight,
        dash: None,
        compound: CompoundLine::Single,
    };
    let mut dashed = plain_look();
    dashed.dash = Some(LineDash::Dash);

    let make = |looks: Vec<LineLook>, legend: LegendPlace| {
        let mut chart = five_points(ChartGroup::Scatter {
            looks,
            x_values: quarter_x_values(),
            x_scale: SetScale::default(),
        });
        chart.series[0].name = Some("Alpha".into());
        chart.legend = Some(legend);
        chart
    };

    let lined_right = make(vec![plain_look()], LegendPlace::Right);
    let dashed_bottom = make(vec![dashed], LegendPlace::Bottom);
    let markers_right = make(vec![marker_only], LegendPlace::Right);

    assert_eq!(Keys::of(&lined_right), Keys::Lines(CHART_LINE_KEY_AREA));
    assert_eq!(
        Keys::of(&dashed_bottom),
        Keys::Lines(CHART_LINE_KEY_DASHED_AREA)
    );
    assert_eq!(Keys::of(&markers_right), Keys::Squares);

    // Right legend text stands at the same x for lined and markers-alone scatter charts because
    // both anchor to their twin plot area (before subtracting half the last x-label) and the
    // twin plot's right edge shifts by the difference in key side room.
    let (lined_items, _) = font_line_items(&lined_right);
    let (marker_items, _) = font_line_items(&markers_right);
    let alpha_x = |items: &[Item]| {
        runs_of(items)
            .into_iter()
            .find(|(text, _, _)| *text == "Alpha")
            .map(|(_, x, _)| x)
            .unwrap()
    };
    assert_eq!(alpha_x(&lined_items), alpha_x(&marker_items));
}

#[test]
fn stacks_lines_algebraically_treats_blanks_as_zero_and_reverses_side_legend() {
    use super::bars::{legend_order, stacked_line_values};
    use crate::chart::BarStacking;

    let mut chart = Columns::plain(
        vec![
            Series {
                fill: SeriesFill::Color(DrawColor::rgb(Rgb::BLACK)),
                values: vec![Some(decimal("4")), Some(decimal("3"))],
                name: Some("Alpha".into()),
                labels: SeriesLabels::Hidden,
            },
            Series {
                fill: SeriesFill::Color(DrawColor::rgb(Rgb::BLACK)),
                values: vec![None, Some(decimal("-4.5"))],
                name: Some("Beta".into()),
                labels: SeriesLabels::Hidden,
            },
            Series {
                fill: SeriesFill::Color(DrawColor::rgb(Rgb::BLACK)),
                values: vec![Some(decimal("2")), Some(decimal("2"))],
                name: Some("Gamma".into()),
                labels: SeriesLabels::Hidden,
            },
        ],
        2,
        ChartGroup::Lines {
            looks: vec![plain_look(); 3],
            stacking: BarStacking::Stacked,
            extras: None,
            secondary: None,
        },
        None,
    );
    chart.legend = Some(LegendPlace::Right);
    chart.category_names = Some(vec!["Q1".into(), "Q2".into()]);

    // Algebraic cumulative sums: Q1 blank in Beta plots at Alpha's running total (4); Q2 dips
    // algebraically to -1.5 then returns to 0.5.
    let stacked = stacked_line_values(&chart).unwrap();
    assert_eq!(stacked[0], vec![Some(decimal("4")), Some(decimal("3"))]);
    assert_eq!(stacked[1], vec![Some(decimal("4")), Some(decimal("-1.5"))]);
    assert_eq!(stacked[2], vec![Some(decimal("6")), Some(decimal("0.5"))]);

    let axis = super::ValueAxis::of(&chart).unwrap();
    assert_eq!(axis.low, decimal("-2"));
    assert_eq!(axis.high, decimal("7"));

    // Right legend reverses stacked line series top-to-bottom; bottom legend stays forward.
    let right_names: Vec<_> = legend_order(&chart)
        .into_iter()
        .map(|s| s.name.as_deref().unwrap())
        .collect();
    assert_eq!(right_names, vec!["Gamma", "Beta", "Alpha"]);

    chart.legend = Some(LegendPlace::Bottom);
    let bottom_names: Vec<_> = legend_order(&chart)
        .into_iter()
        .map(|s| s.name.as_deref().unwrap())
        .collect();
    assert_eq!(bottom_names, vec!["Alpha", "Beta", "Gamma"]);
}

#[test]
fn a_side_legend_lists_stacked_columns_and_areas_from_the_top_down() {
    let columns = |stacking| ChartGroup::Columns {
        gap: 150,
        overlap: 100,
        stacking,
    };
    let areas = |stacking| ChartGroup::Areas {
        stacking,
        mid_cat: true,
        outlines: Vec::new(),
        drop_lines: None,
    };
    let order = |group, legend| {
        let mut chart = three_reds(group);
        chart.legend = Some(legend);
        let names = super::bars::legend_order(&chart)
            .into_iter()
            .filter_map(|series| series.name.clone());
        names.collect::<String>()
    };
    for stacking in [BarStacking::Stacked, BarStacking::PercentStacked] {
        for group in [columns(stacking), areas(stacking)] {
            for (side, names) in [
                (LegendPlace::Right, "CBA"),
                (LegendPlace::Left, "CBA"),
                (LegendPlace::TopRight, "CBA"),
                (LegendPlace::Top, "ABC"),
                (LegendPlace::Bottom, "ABC"),
            ] {
                assert_eq!(order(group.clone(), side), names);
            }
        }
    }
    for group in [
        columns(BarStacking::Clustered),
        areas(BarStacking::Clustered),
    ] {
        assert_eq!(order(group, LegendPlace::Right), "ABC");
    }
}

#[test]
fn lays_out_combo_secondary_right_axis_with_independent_scale_and_right_legend() {
    let chart = combo_with_secondary_title(Some(LegendPlace::Right), None);

    // Primary axis scales only over bar series (40..45 -> 37..46 under 5/6 rule), independent of
    // line values (2..9 -> 0..10).
    let primary = super::ValueAxis::of(&chart).unwrap();
    assert_eq!((primary.low, primary.high), (decimal("37"), decimal("46")));

    // Right-axis labels are left-aligned at the same x and sit to the left of the right legend.
    let (items, _) = font_line_items(&chart);
    let runs = runs_of(&items);
    let right_top_x = runs
        .iter()
        .find(|(t, x, _)| *t == "10" && *x > points(300))
        .map(|(_, x, _)| *x)
        .unwrap();
    let right_bottom_x = runs
        .iter()
        .find(|(t, x, _)| *t == "0" && *x > points(300))
        .map(|(_, x, _)| *x)
        .unwrap();
    let legend_x = runs
        .iter()
        .find(|(t, _, _)| *t == "Bars")
        .map(|(_, x, _)| *x)
        .unwrap();
    assert_eq!(right_top_x, right_bottom_x);
    assert!(legend_x > right_top_x);
}

#[test]
fn a_side_legend_lists_each_stacked_group_of_a_combination_from_the_top_down() {
    use crate::chart::ComboSecond;
    let slots = |legend, stacking, second| {
        let mut chart = three_reds(ChartGroup::Combo {
            gap: 150,
            overlap: 100,
            stacking,
            bar_count: 1,
            second,
            bars_on_secondary: true,
        });
        chart.series.extend(chart.series.clone());
        if let ChartGroup::Combo { bar_count, .. } = &mut chart.group {
            *bar_count = 3;
        }
        chart.legend = Some(legend);
        super::bars::combo_legend_slots(&chart)
    };
    let areas = |stacking, areas_first_in_legend| ComboSecond::Areas {
        stacking,
        outlines: vec![None; 3],
        drop_lines: None,
        areas_first_in_legend,
    };
    let lines = |stacking| ComboSecond::Lines {
        looks: vec![plain_look(); 3],
        stacking,
        extras: None,
    };
    let (alone, sums) = (BarStacking::Clustered, BarStacking::Stacked);
    let side = LegendPlace::Right;
    assert_eq!(slots(side, sums, areas(alone, true)), [3, 4, 5, 2, 1, 0]);
    assert_eq!(slots(side, alone, areas(sums, true)), [5, 4, 3, 0, 1, 2]);
    assert_eq!(slots(side, sums, areas(sums, false)), [2, 1, 0, 5, 4, 3]);
    assert_eq!(slots(side, sums, lines(sums)), [2, 1, 0, 5, 4, 3]);
    assert_eq!(slots(side, sums, lines(alone)), [2, 1, 0, 3, 4, 5]);
    let below = LegendPlace::Bottom;
    assert_eq!(slots(below, sums, lines(sums)), [0, 1, 2, 3, 4, 5]);
}

#[test]
fn scales_each_group_of_a_combination_by_its_own_value_axis() {
    let mut chart = combo_with_secondary_title(None, None);
    let ends = |chart: &Columns| {
        let sec = chart.secondary_axis.as_deref().unwrap();
        let primary = super::ValueAxis::of(chart).unwrap();
        let secondary = super::ValueAxis::for_secondary(chart, sec, 10).unwrap();
        [primary.low, primary.high, secondary.low, secondary.high]
    };
    let [low, high, second_low, second_high] = ends(&chart);
    let ChartGroup::Combo {
        bars_on_secondary, ..
    } = &mut chart.group
    else {
        panic!("a combination chart");
    };
    *bars_on_secondary = true;
    assert_eq!(ends(&chart), [second_low, second_high, low, high]);
}

#[test]
fn formats_pie_whole_percents_and_two_line_default_separator() {
    use crate::chart::{
        DataLabelParts, DataLabelPosition, PercentMode, PieExplosion, PieLabelPlace,
    };
    let mut chart = drawn_text_columns();
    chart.group = ChartGroup::Pie {
        first_angle: 0,
        view: None,
        fills: vec![crate::chart::SliceFill::Color(DrawColor::rgb(Rgb::default())); 4],
        outlines: vec![None; 4],
        labels: PieLabelPlace::Center,
        explosion: PieExplosion {
            series: 0,
            slices: vec![0; 4],
        },
        leaders: None,
    };
    chart.legend = None;
    chart.title = None;
    chart.category_names = Some(vec!["A".into(), "B".into(), "C".into(), "D".into()]);
    chart.series = vec![Series {
        fill: SeriesFill::Color(DrawColor::rgb(Rgb::default())),
        values: [5, 1, 2, 3].map(|v| Some(decimal(&v.to_string()))).to_vec(),
        name: Some("Share".into()),
        labels: SeriesLabels::Values(Box::new(DataLabelText {
            position: DataLabelPosition::Center,
            turn: crate::chart::DataLabelTurn::None,
            size: half_points(18),
            font: FontRef::MinorLatin,
            bold: false,
            italic: false,
            caps: crate::chart::TextCaps::None,
            fill: None,
            insets: Edges {
                left: Length::from_emus(38_100).unwrap(),
                top: Length::from_emus(19_050).unwrap(),
                right: Length::from_emus(38_100).unwrap(),
                bottom: Length::from_emus(19_050).unwrap(),
            },
            format: LabelFormat::all_digits(),
            parts: DataLabelParts {
                legend_key: crate::chart::LabelKeyMode::Hidden,
                show_ser_name: false,
                show_cat_name: true,
                show_val: false,
                bubble_size: crate::chart::BubbleSizeMode::Hidden,
                percent: PercentMode::Integer,
                separator: None,
            },
            show_default: true,
            point_formats: Vec::new(),
            point_overrides: Vec::new(),
            leader_lines: None,
            box_look: None,
            text_align: crate::chart::DataLabelTextAlign::default(),
            manual_size: None,
        })),
    }];
    let (items, _) = font_line_items(&chart);
    let runs = runs_of(&items);
    let texts: Vec<&str> = runs.iter().map(|(t, _, _)| *t).collect();
    // The shares of [5, 1, 2, 3] / 11 round to 45%, 9%, 18% and 27%, and the missing percent
    // goes to the share that the rounding lowered most, 46%; an omitted separator with
    // `PercentMode::Integer` splits cat and percent onto two lines.
    for expected in ["A", "46%", "B", "9%", "C", "18%", "D", "27%"] {
        assert!(texts.contains(&expected), "missing {expected} in {texts:?}");
    }
    let y_a = runs.iter().find(|(t, _, _)| *t == "A").unwrap().2;
    let y_46 = runs.iter().find(|(t, _, _)| *t == "46%").unwrap().2;
    assert!(y_46 > y_a);
}

#[test]
fn best_fit_pie_narrows_multi_word_labels_inside_and_reverts_outside() {
    use crate::chart::{DataLabelPosition, PieExplosion, PieLabelPlace};
    use crate::quirks::{ChartLabelWrap, ChartPies};

    let render_texts = |pos: DataLabelPosition, pie_pos: PieLabelPlace| {
        let mut chart = drawn_text_columns();
        chart.group = ChartGroup::Pie {
            first_angle: 0,
            view: None,
            fills: vec![crate::chart::SliceFill::Color(DrawColor::rgb(Rgb::default())); 5],
            outlines: vec![None; 5],
            labels: pie_pos,
            explosion: PieExplosion {
                series: 0,
                slices: vec![0; 5],
            },
            leaders: None,
        };
        chart.legend = None;
        chart.title = None;
        chart.category_names = Some(vec![
            "Alpha Beta Gamma".into(),
            "One Two Three".into(),
            "Red Blue Green".into(),
            "Cat Dog Fox".into(),
            "Sun Sky Sea".into(),
        ]);
        let mut label_text = outside_end_values_text();
        label_text.position = pos;
        label_text.parts.show_cat_name = true;
        label_text.parts.show_val = false;
        chart.series = vec![Series {
            fill: SeriesFill::Color(DrawColor::rgb(Rgb::default())),
            values: [49, 24, 18, 8, 1]
                .map(|v| Some(decimal(&v.to_string())))
                .to_vec(),
            name: Some("S1".into()),
            labels: SeriesLabels::Values(Box::new(label_text)),
        }];
        let frame = Edges {
            left: Length::ZERO,
            top: Length::ZERO,
            right: points(432),
            bottom: points(288),
        };
        let mut texts = Vec::new();
        with_layout_on(
            |p| {
                p.with_variant(ChartPlotArea::FontLines)
                    .with_variant(ChartPies::Inscribed)
                    .with_variant(ChartLabelWrap::FifthOfFrame)
            },
            |layout| {
                let (items, _) = layout.columns(&chart, frame).unwrap();
                texts = runs_of(&items)
                    .into_iter()
                    .map(|(t, _, _)| t.to_owned())
                    .collect();
            },
        );
        texts
    };

    let bf_texts = render_texts(DataLabelPosition::BestFit, PieLabelPlace::BestFit);
    // 8% slice ("Cat Dog Fox") wraps narrower to fit inside ("Cat Dog" / "Fox"), while the tiny
    // 1% slice ("Sun Sky Sea") cannot fit inside even wrapped and falls back to its single line.
    assert!(bf_texts.iter().any(|t| t == "Cat Dog"), "{bf_texts:?}");
    assert!(bf_texts.iter().any(|t| t == "Fox"), "{bf_texts:?}");
    assert!(bf_texts.iter().any(|t| t == "Sun Sky Sea"), "{bf_texts:?}");

    // outEnd never wraps narrower than fifth-of-frame.
    let out_texts = render_texts(DataLabelPosition::OutsideEnd, PieLabelPlace::OuterEnd);
    assert!(
        out_texts.iter().any(|t| t == "Cat Dog Fox"),
        "{out_texts:?}"
    );
}

/// The text of value labels at the outer end, 9 pt in the minor face, without overrides.
fn outside_end_values_text() -> DataLabelText {
    use crate::chart::{DataLabelParts, DataLabelPosition, PercentMode};

    DataLabelText {
        position: DataLabelPosition::OutsideEnd,
        turn: crate::chart::DataLabelTurn::None,
        size: half_points(18),
        font: FontRef::MinorLatin,
        bold: false,
        italic: false,
        caps: crate::chart::TextCaps::None,
        fill: None,
        insets: Edges {
            left: Length::from_emus(38_100).unwrap(),
            top: Length::from_emus(19_050).unwrap(),
            right: Length::from_emus(38_100).unwrap(),
            bottom: Length::from_emus(19_050).unwrap(),
        },
        format: LabelFormat::all_digits(),
        parts: DataLabelParts {
            legend_key: crate::chart::LabelKeyMode::Hidden,
            show_ser_name: false,
            show_cat_name: false,
            show_val: true,
            bubble_size: crate::chart::BubbleSizeMode::Hidden,
            percent: PercentMode::Hidden,
            separator: None,
        },
        show_default: true,
        point_formats: Vec::new(),
        point_overrides: Vec::new(),
        leader_lines: None,
        box_look: None,
        text_align: crate::chart::DataLabelTextAlign::default(),
        manual_size: None,
    }
}

#[test]
fn applies_per_point_delete_rich_text_and_manual_layout_offsets() {
    use crate::chart::{PointLabelLayout, PointLabelOverride, PointLabelSpec};

    let mut chart = drawn_text_columns();
    chart.categories = 4;
    chart.legend = None;
    chart.title = None;
    chart.category_names = Some(vec!["Q1".into(), "Q2".into(), "Q3".into(), "Q4".into()]);
    let base_text = outside_end_values_text();
    let mut shifted_text = base_text.clone();
    shifted_text.point_overrides.clear();
    let mut rich_text = base_text.clone();
    rich_text.point_overrides.clear();
    let mut with_overrides = base_text.clone();
    with_overrides.point_overrides = vec![
        (
            0,
            PointLabelOverride::Custom(Box::new(PointLabelSpec {
                label: shifted_text,
                rich_lines: None,
                layout: PointLabelLayout::Offset {
                    dx: decimal("0.1"),
                    dy: decimal("0"),
                },
            })),
        ),
        (1, PointLabelOverride::Deleted),
        (
            2,
            PointLabelOverride::Custom(Box::new(PointLabelSpec {
                label: rich_text,
                rich_lines: Some(vec![crate::chart::RichLabelParagraph::literal("Peak")]),
                layout: PointLabelLayout::Automatic,
            })),
        ),
    ];
    chart.series = vec![Series {
        fill: SeriesFill::Color(DrawColor::rgb(Rgb::default())),
        values: [11, 22, 33, 44]
            .map(|v| Some(decimal(&v.to_string())))
            .to_vec(),
        name: Some("S".into()),
        labels: SeriesLabels::Values(Box::new(base_text)),
    }];
    let render = |chart: &Columns| {
        let mut out = None;
        with_layout_on(
            |p| {
                p.with_variant(ChartPlotArea::FontLines)
                    .with_variant(ChartDataLabels::OuterEnd)
            },
            |layout| {
                let frame = Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: points(432),
                    bottom: points(252),
                };
                out = layout.columns(chart, frame).map(|(items, _)| items);
            },
        );
        out.unwrap()
    };
    let base_items = render(&chart);
    let base_runs = runs_of(&base_items);
    let base_x0 = base_runs.iter().find(|(t, _, _)| *t == "11").unwrap().1;

    chart.series[0].labels = SeriesLabels::Values(Box::new(with_overrides));
    let items = render(&chart);
    let runs = runs_of(&items);
    let texts: Vec<&str> = runs.iter().map(|(t, _, _)| *t).collect();
    assert!(texts.contains(&"11"));
    assert!(!texts.contains(&"22"), "point 1 should be deleted");
    assert!(texts.contains(&"Peak"));
    assert!(!texts.contains(&"33"), "point 2 should use rich text");
    assert!(texts.contains(&"44"));
    let shifted_x0 = runs.iter().find(|(t, _, _)| *t == "11").unwrap().1;
    // Frame width is 432 pt (`6 in`), so `dx = 0.1` shifts right by 43.2 pt.
    let expected_dx = Length::from_units(points(432).units() / 10);
    assert!((shifted_x0 - base_x0 - expected_dx).units().abs() <= 10);
}

#[test]
fn lays_out_and_paints_chart_data_table_borders_keys_and_cells() {
    use crate::chart::{DataTable, DataTableBorders};
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let make_chart = |outline, horz, vert, keys| {
        let mut chart = named_columns();
        chart.legend = None;
        chart.title = None;
        chart.category_names = Some(vec!["Q1".into(), "Q2".into()]);
        chart.series[0].name = Some("Alpha".into());
        chart.series[1].name = Some("Beta".into());
        chart.data_table = Some(Box::new(DataTable {
            borders: DataTableBorders {
                horz,
                vert,
                outline,
            },
            keys,
            border: ShapeLook::plain(
                Geometry::Line,
                None,
                Some((
                    Rgb {
                        r: 0x86,
                        g: 0x86,
                        b: 0x86,
                    },
                    points(1),
                )),
            ),
            text_size: half_points(18),
            text_font: crate::props::FontRef::MinorLatin,
            text_fill: None,
            bold: false,
            italic: false,
            caps: crate::chart::TextCaps::None,
        }));
        chart
    };
    let render = |chart: &Columns| {
        let mut out = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| {
                let frame = Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: points(432),
                    bottom: points(252),
                };
                out = layout.columns(chart, frame);
            },
        );
        out.unwrap()
    };
    let border_count = |items: &[Item]| {
        items
            .iter()
            .filter(|item| {
                matches!(
                    item,
                    Item::Rect(rect) if rect.color == Rgb { r: 0x86, g: 0x86, b: 0x86 }
                )
            })
            .count()
    };

    let (all_items, drawn) = render(&make_chart(true, true, true, true));
    let texts: Vec<&str> = runs_of(&all_items).into_iter().map(|(t, _, _)| t).collect();
    let (outline_only, _) = render(&make_chart(true, false, false, true));
    let (interior_only, _) = render(&make_chart(false, true, true, false));
    assert_eq!(
        (
            drawn.axes_and_legend,
            border_count(&all_items),
            border_count(&outline_only),
            border_count(&interior_only),
            ["Q1", "Q2", "Alpha", "Beta"]
                .iter()
                .all(|label| texts.contains(label)),
        ),
        (true, 8, 6, 2, true)
    );
}

#[test]
fn places_manual_inner_data_table_and_clamps_narrow_left_margin() {
    use crate::chart::{DataTable, DataTableBorders, PlotLayout, PlotPlace};
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let make = |x: &str| {
        let mut chart = named_columns();
        chart.legend = None;
        chart.title = None;
        chart.category_names = Some(vec!["Q1".into(), "Q2".into()]);
        chart.series[0].name = Some("Alpha".into());
        chart.series[1].name = Some("Beta".into());
        chart.plot_place = PlotPlace::Manual(PlotLayout {
            inner: true,
            edges: LayoutBox::edge(
                decimal(x),
                decimal("0.05"),
                decimal("0.70"),
                decimal("0.65"),
            ),
        });
        chart.data_table = Some(Box::new(DataTable {
            borders: DataTableBorders {
                horz: true,
                vert: true,
                outline: true,
            },
            keys: true,
            border: ShapeLook::plain(
                Geometry::Line,
                None,
                Some((
                    Rgb {
                        r: 0x86,
                        g: 0x86,
                        b: 0x86,
                    },
                    points(1),
                )),
            ),
            text_size: half_points(18),
            text_font: crate::props::FontRef::MinorLatin,
            text_fill: None,
            bold: false,
            italic: false,
            caps: crate::chart::TextCaps::None,
        }));
        chart
    };
    let bounds = |chart: &Columns| {
        let mut out = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| {
                let frame = Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: points(432),
                    bottom: points(252),
                };
                let (items, _) = layout.columns(chart, frame).unwrap();
                let border = Rgb {
                    r: 0x86,
                    g: 0x86,
                    b: 0x86,
                };
                let edges = items.iter().filter_map(|item| match item {
                    Item::Rect(r) if r.color == border => Some((r.x, r.x + r.width)),
                    _ => None,
                });
                let stub_left = edges.clone().map(|(l, _)| l).min().unwrap();
                let plot_right = edges.map(|(_, r)| r).max().unwrap();
                out = Some((stub_left, plot_right));
            },
        );
        out.unwrap()
    };
    let (wide_stub, wide_right) = bounds(&make("0.25"));
    let (clamped_stub, clamped_right) = bounds(&make("0.05"));
    assert!(wide_stub > points(50));
    assert!((clamped_stub - points(12)).units().abs() <= points(1).units());
    assert!(clamped_right > points(324) && wide_right > clamped_right);
}

#[test]
fn counts_the_pixels_of_a_3d_column_picture_from_its_box_rounded_up_and_one_more() {
    let hundredths = |value: i64| Length::from_units(value * Length::UNITS_PER_POINT / 100);
    // A box of 380.34 by 217.74 pt is 1,056.5 by 604.8 pixels at 200 per inch; Word's picture
    // has 1,058 by 606.
    assert_eq!(
        super::columns_3d::picture_pixels(hundredths(38_034)),
        Some(1_058)
    );
    assert_eq!(
        super::columns_3d::picture_pixels(hundredths(21_774)),
        Some(606)
    );
    // A whole count of pixels takes one more alone.
    assert_eq!(
        super::columns_3d::picture_pixels(hundredths(7_200)),
        Some(201)
    );
    assert_eq!(super::columns_3d::picture_pixels(Length::ZERO), None);
}

#[test]
fn tones_a_3d_gridline_by_its_share() {
    use crate::params::CHART_COLUMN_3D_LINE_TONE;
    let line = Rgb {
        r: 0xD9,
        g: 0xD9,
        b: 0xD9,
    };
    assert_eq!(
        super::columns_3d::tone(line, CHART_COLUMN_3D_LINE_TONE),
        [0xD7; 3]
    );
    assert_eq!(
        super::columns_3d::tone(Rgb { r: 255, g: 0, b: 1 }, (3, 2)),
        [255, 0, 2]
    );
}

#[test]
fn places_manual_3d_columns_in_their_layout_box_with_automatic_right_legend() {
    use crate::chart::{ColumnView, WallLook};
    let group = ChartGroup::Columns3D {
        horizontal: false,
        gap: 150,
        gap_depth: 150,
        stacking: BarStacking::Clustered,
        depth_series: false,
        view: ColumnView {
            tilt: 15,
            turn: 20,
            depth: 100,
            height_percent: None,
            perspective: None,
        },
        walls: Box::new([
            WallLook::default(),
            WallLook::default(),
            WallLook::default(),
        ]),
        shapes: Vec::new(),
    };
    let manual = |inner, x, y, w, h| Columns {
        plot_place: PlotPlace::Manual(PlotLayout {
            inner,
            edges: LayoutBox::edge(decimal(x), decimal(y), decimal(w), decimal(h)),
        }),
        ..three_reds(group.clone())
    };
    let picture_bounds = |chart: &Columns| -> (Length, Length, Length, Length) {
        let (items, _) = font_line_items(chart);
        let Item::Image(img) = &items[0] else {
            panic!("expected 3-D column picture item");
        };
        (img.x, img.y, img.x + img.width, img.y + img.height)
    };
    // Manual inner box [0.12..0.92] × [0.18..0.76] on 432 × 252 pt => y = 45.36..191.52 pt;
    // shown and deleted value axes produce the exact same picture bounds.
    let shown = manual(true, "0.12", "0.18", "0.80", "0.58");
    let deleted = with_deleted_value_axis(&shown);
    let shown_bounds = picture_bounds(&shown);
    assert_eq!(shown_bounds, picture_bounds(&deleted));
    // Outer manual box with shown value axis places a valid picture inside the frame.
    let outer = manual(false, "0.04", "0.16", "0.90", "0.68");
    let outer_bounds = picture_bounds(&outer);
    assert!(outer_bounds.2 > outer_bounds.0 && outer_bounds.3 > outer_bounds.1);
    // Right legend stands beside the automatic right edge, not beside the manual box.
    let auto_right = Columns {
        legend: Some(LegendPlace::Right),
        ..three_reds(group.clone())
    };
    let manual_right = Columns {
        legend: Some(LegendPlace::Right),
        ..manual(true, "0.12", "0.18", "0.55", "0.64")
    };
    let legend_keys_x = |chart: &Columns| {
        reds_of(&font_line_items(chart).0)
            .into_iter()
            .map(|(_, rect)| rect.x)
            .collect::<Vec<_>>()
    };
    assert_eq!(legend_keys_x(&manual_right), legend_keys_x(&auto_right));
    // PlotPlace::Other remains failed closed.
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let mut other_res = Some(());
    let other = Columns {
        plot_place: PlotPlace::Other,
        ..shown
    };
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            other_res = layout.columns(&other, frame).map(|_| ());
        },
    );
    assert_eq!(other_res, None);
}

fn manual_category_columns(inner: bool, h: &str, cats: &[&str]) -> Columns {
    Columns {
        legend: None,
        label_size: half_points(18),
        plot_place: PlotPlace::Manual(PlotLayout {
            inner,
            edges: LayoutBox::edge(
                decimal("0.12"),
                decimal("0.14"),
                decimal("0.80"),
                decimal(h),
            ),
        }),
        category_names: Some(cats.iter().map(|s| (*s).to_owned()).collect()),
        ..named_columns()
    }
}

#[test]
fn draws_wrapped_category_labels_below_manual_inner_plot_areas() {
    use super::categories::CategoryForm;
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let wrap_cats = [
        "North region sales",
        "South region sales",
        "East region sales",
        "West region sales",
        "Central hub sales",
        "Export market sales",
    ];
    let wrapped = manual_category_columns(true, "0.54", &wrap_cats);
    let wrapped_low = manual_category_columns(true, "0.78", &wrap_cats);
    let outer_wrapped = manual_category_columns(false, "0.68", &wrap_cats);
    let plot = Edges {
        left: points(52),
        top: points(35),
        right: points(397),
        bottom: points(171),
    };
    let low_plot = Edges {
        bottom: points(232),
        ..plot
    };
    let span = plot.right - plot.left;
    let mut wrapped_with_legend = wrapped.clone();
    wrapped_with_legend.legend = Some(LegendPlace::Bottom);
    let mut results = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let lines = layout.label_lines(&wrapped).unwrap();
            let wrap_form = layout.below_form(&wrapped, span, frame);
            let outer_form = layout.below_form(&outer_wrapped, span, frame);
            let wrap_items =
                layout.category_labels(&wrapped, (plot, plot.bottom, frame, false), lines);
            let legend_plot = Edges {
                bottom: points(200),
                ..plot
            };
            let legend_items = layout.category_labels(
                &wrapped_with_legend,
                (legend_plot, legend_plot.bottom, frame, false),
                lines,
            );
            let low_items = layout.category_labels(
                &wrapped_low,
                (low_plot, low_plot.bottom, frame, false),
                lines,
            );
            results = Some((wrap_form, outer_form, wrap_items, legend_items, low_items));
        },
    );
    let (wrap_form, outer_form, wrap_items, legend_items, low_items) = results.unwrap();
    let wrapped_multi = matches!(
        wrap_form,
        Some(ref layout)
            if matches!(layout.form, CategoryForm::Upright(ref rows) if rows.iter().any(|r| r.len() >= 2))
    );
    let wrap_runs = runs_of(wrap_items.as_deref().unwrap());
    let legend_runs = runs_of(legend_items.as_deref().unwrap());
    let low_runs = runs_of(low_items.as_deref().unwrap());
    assert_eq!(
        (
            wrapped_multi,
            outer_form.is_none(),
            wrap_runs.len() > wrap_cats.len(),
            legend_runs.len() > wrap_cats.len(),
            low_runs.len(),
            low_runs.iter().all(|(_, _, y)| *y == low_runs[0].2),
        ),
        (true, true, true, true, wrap_cats.len(), true)
    );
}

/// Six columns whose sixth category is named by one word of a capital and `letters - 1` letters
/// `fill`, without a legend, with a title or not.
fn long_last_columns(letters: usize, fill: char, titled: bool) -> Columns {
    let mut chart = named_columns();
    for series in &mut chart.series {
        series.values = vec![series.values[0]; 6];
    }
    let mut names: Vec<String> = (0..5).map(|k| format!("Name{k}abcdef")).collect();
    names.push(
        std::iter::once('L')
            .chain(std::iter::repeat_n(fill, letters - 1))
            .collect(),
    );
    Columns {
        categories: 6,
        category_names: Some(names),
        legend: None,
        title: if titled { chart.title.clone() } else { None },
        ..chart
    }
}

#[test]
fn cuts_long_turned_category_labels_shorter_below_a_title() {
    // The glyphs of the last category's label. The labels at 45 degrees show no text, and the
    // last category's label is the last run without text.
    let label = |chart: &Columns| {
        let mut last = Vec::new();
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| {
                let frame = Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: points(432),
                    bottom: points(252),
                };
                let items = layout.columns(chart, frame).map(|(items, _)| items);
                for item in items.unwrap_or_default() {
                    if let Item::Glyphs(run) = item
                        && run.text.is_empty()
                    {
                        last = run.glyphs.iter().map(|glyph| glyph.id).collect();
                    }
                }
            },
        );
        last
    };
    let whole = label(&long_last_columns(20, 'm', false));
    let bare = label(&long_last_columns(140, 'm', false));
    let titled = label(&long_last_columns(140, 'm', true));
    // A label whose turned line box fits keeps all its letters; a longer one keeps a start and
    // an ellipsis, one glyph that is no letter of the name, and a title, which moves the plot
    // area's top down, leaves it fewer.
    assert_eq!(whole.len(), 20, "{whole:?}");
    let ellipsis = bare.last().copied();
    assert!(
        ellipsis.is_some() && ellipsis != whole.last().copied(),
        "{bare:?}"
    );
    assert_eq!(titled.last().copied(), ellipsis, "{titled:?}");
    assert!(
        titled.len() < bare.len() && bare.len() < 140,
        "{bare:?} {titled:?}"
    );
}

#[test]
fn cuts_turned_category_labels_below_manual_inner_plot_areas() {
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let manual_box = |y: &str, h: &str| {
        PlotPlace::Manual(PlotLayout {
            inner: true,
            edges: LayoutBox::edge(decimal("0.12"), decimal(y), decimal("0.80"), decimal(h)),
        })
    };
    let high = manual_box("0.04", "0.26");
    let low = manual_box("0.14", "0.66");
    let tiny = manual_box("0.14", "0.82");
    let mut results = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let short = long_last_columns(20, 'm', false);
            let long = long_last_columns(140, 'm', false);
            let mut cut_text = |chart: &Columns| {
                layout
                    .below_form(chart, points(345), frame)
                    .map(|form| form.turned_cuts.last().cloned().flatten())
            };
            let high_short = Columns {
                plot_place: high,
                ..short
            };
            let high_long = Columns {
                plot_place: high,
                ..long.clone()
            };
            let low_long = Columns {
                plot_place: low,
                ..long.clone()
            };
            let low_legend = Columns {
                legend: Some(LegendPlace::Bottom),
                ..low_long.clone()
            };
            let tiny_long = Columns {
                plot_place: tiny,
                ..long
            };
            results = Some((
                cut_text(&high_short),
                cut_text(&high_long),
                cut_text(&low_long),
                cut_text(&low_legend),
                cut_text(&tiny_long),
            ));
        },
    );
    let (high_short, high_long, low_long, low_legend, tiny_long) = results.unwrap();
    // High manual inner box keeps 20-char labels whole and cuts 140-char labels at half-frame.
    assert_eq!(high_short, Some(None));
    let high_cut = high_long.flatten().expect("high box cuts 140-char label");
    let low_cut = low_long.flatten().expect("low box cuts 140-char label");
    assert!(high_cut.ends_with('\u{2026}'));
    assert!(low_cut.ends_with('\u{2026}'));
    assert!(low_cut.len() < high_cut.len());
    // A bottom legend does not reduce the manual inner diagonal cap.
    assert_eq!(low_legend.flatten().as_deref(), Some(low_cut.as_str()));
    // An extreme tiny bottom room (cap <= line / sqrt(2)) fails closed.
    assert_eq!(tiny_long, None);
}

/// The manual plot area of a chart whose last label has `letters` letters, its axis at a quarter of
/// its height, and whether that label is drawn whole.
fn manual_place(
    letters: usize,
    moves: crate::quirks::ChartManualPlotMoves,
) -> (Edges<Length>, Length, bool) {
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let edges = LayoutBox::edge(
        decimal("0.12"),
        decimal("0.10"),
        decimal("0.80"),
        decimal("0.76"),
    );
    let chart = Columns {
        plot_place: PlotPlace::Manual(PlotLayout { inner: true, edges }),
        scale: SetScale {
            min: Some(decimal("-10")),
            max: Some(decimal("30")),
            major_unit: Some(decimal("10")),
            ..SetScale::default()
        },
        ..long_last_columns(letters, 'e', false)
    };
    let mut placed = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines).with_variant(moves),
        |layout| {
            let axis = ValueAxis::of(&chart).unwrap();
            let plot = layout.font_line_plot(&chart, &axis, frame).unwrap();
            let anchor = axis.along((plot.bottom, plot.top), axis.crossing).unwrap();
            let names = chart.category_names.as_ref().unwrap();
            let lines = layout.label_lines(&chart).unwrap();
            let across = (plot.top, plot.right - plot.left);
            let (form, _) = layout
                .drawn_form(&chart, names, (across, frame, anchor), lines)
                .unwrap();
            let cut = form.turned_cuts.last().cloned().flatten();
            placed = Some((plot, anchor, cut.is_none()));
        },
    );
    placed.unwrap()
}

#[test]
fn moves_a_manual_plot_area_up_for_turned_labels_that_hang_inside_it() {
    use crate::quirks::ChartManualPlotMoves;
    let kept = manual_place(24, ChartManualPlotMoves::Never);
    let moved = manual_place(24, ChartManualPlotMoves::ForTurnedLabels);
    // The plot area as the file writes it cuts the label, and the moved one shows it whole.
    assert!(!kept.2 && moved.2, "{kept:?} {moved:?}");
    assert!(
        moved.0.top < kept.0.top && moved.1 < kept.1,
        "{kept:?} {moved:?}"
    );
    assert_eq!((moved.0.left, moved.0.right), (kept.0.left, kept.0.right));
}

#[test]
fn draws_a_turned_label_whole_only_where_the_manual_plot_area_moved() {
    use crate::quirks::ChartManualPlotMoves;
    // Where the plot area stays, a label is cut as without the rule, also when it lacks less than
    // half a line of room.
    let pairs = (10..=30).map(|letters| {
        let kept = manual_place(letters, ChartManualPlotMoves::Never);
        (
            letters,
            kept,
            manual_place(letters, ChartManualPlotMoves::ForTurnedLabels),
        )
    });
    let (stays, moves): (Vec<_>, Vec<_>) = pairs.partition(|(_, kept, now)| kept.0 == now.0);
    assert!(stays.iter().all(|(_, kept, now)| kept == now), "{stays:?}");
    assert!(
        (moves.iter()).all(|(_, kept, now)| now.0.top < kept.0.top && now.2),
        "{moves:?}"
    );
    // Both occur, and among the plot areas that stay some cut the label.
    assert!(
        !moves.is_empty() && stays.iter().any(|(_, kept, _)| kept.2),
        "{stays:?}"
    );
}

#[test]
fn puts_the_ascent_of_a_label_on_dots_and_keeps_the_start_of_its_line() {
    let lines = |top| super::LabelLines {
        size: points(9),
        line: points(12),
        top: points(9),
        dot_top: top,
        single_top: points(9),
        single_line: points(12),
        taller_line: points(12),
    };
    let dot = Length::from_units(3_048);
    let (exact, up) = (lines(points(9)), lines(points(9) + dot));
    // The baselines go with the rounded ascent, and the line's start, from which turned labels
    // hang, does not.
    assert_eq!(
        up.value_baseline(),
        exact.value_baseline().map(|at| at + dot)
    );
    assert_eq!(
        up.category_baseline(),
        exact.category_baseline().map(|at| at + dot)
    );
    assert_eq!(up.category_start(), exact.category_start());
    assert_eq!(exact.category_start(), Some(points(6)));
    // The layout gives a face's labels their ascent on the dots of its device.
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            for size in [15, 17, 19, 21] {
                let chart = Columns {
                    label_size: half_points(size),
                    ..columns(219, -27)
                };
                let lines = layout.label_lines(&chart).unwrap();
                assert_eq!(lines.dot_top, layout.device.snap(lines.top), "{size}");
            }
        },
    );
}

#[test]
fn steps_wrapped_category_labels_by_the_single_line() {
    use super::categories::CategoryForm;
    // A face whose single line holds 2 pt of external leading above its win line.
    let lines = super::LabelLines {
        size: points(9),
        line: points(10),
        top: points(8),
        dot_top: points(8),
        single_top: points(9),
        single_line: points(12),
        taller_line: points(12),
    };
    let rows = |count: usize| CategoryForm::Upright(vec![vec!["a".to_owned(); count]]);
    assert_eq!(rows(1).room(lines), Some(Length::ZERO));
    assert_eq!(rows(3).room(lines), Some(points(24)));
}

#[test]
fn steps_wrapped_arabic_labels_by_the_height_of_the_faces_that_draw_them() {
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let mut chart = long_last_columns(20, 'm', false);
            let axis = layout.label_lines(&chart).unwrap();
            // The axis' face with external leading, which an Arabic row does not take over.
            let axis = super::LabelLines {
                single_line: axis.line + points(3),
                ..axis
            };
            let latin = layout.category_row(&chart, axis).unwrap();
            assert_eq!(latin.single_line, axis.single_line);
            chart.category_names = Some(vec!["\u{0627}\u{0628}".to_owned(); 6]);
            let arabic = layout.category_row(&chart, axis).unwrap();
            assert_eq!(arabic.single_line, arabic.line);
        },
    );
}

#[test]
fn stands_a_label_in_east_asian_letters_by_the_faces_that_draw_it() {
    use super::labels::{ChartText, TextHeights};
    let device = crate::grid::Device::per_inch(600).unwrap();
    let lines = super::LabelLines {
        size: points(9),
        line: points(12),
        top: points(9),
        dot_top: points(9),
        single_top: points(9),
        single_line: points(12),
        taller_line: points(12),
    };
    let text = |top, descent| ChartText {
        runs: Vec::new(),
        lead: Length::ZERO,
        trail: Length::ZERO,
        heights: None,
        east_asian: Some(TextHeights { top, descent }),
    };
    // A top 3 pt taller lowers the label by it, on whole dots of 0.12 pt.
    assert_eq!(
        text(points(12), points(3)).category_lower(lines, &device),
        points(3)
    );
    // A face lower than the axis' own changes nothing.
    let low = text(points(6), points(2));
    assert_eq!(low.category_lower(lines, &device), Length::ZERO);
    assert_eq!(low.legend_lower(lines, &device), Length::ZERO);
    // A legend entry centers its line: 3 pt more above and 1 pt more below lower it by 1 pt.
    assert_eq!(
        text(points(12), points(4)).legend_lower(lines, &device),
        points(1)
    );
}

#[test]
fn steps_wrapped_east_asian_labels_by_the_faces_that_draw_them() {
    use super::categories::CategoryForm;
    use super::labels::TextHeights;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let mut chart = long_last_columns(20, 'm', false);
            let lines = layout.label_lines(&chart).unwrap();
            // The larger top of the one face and the larger descent of the other.
            let own = TextHeights {
                top: lines.top + points(1),
                descent: lines.line - lines.top + points(2),
            };
            let row = own.row(lines);
            assert_eq!(row.single_line, lines.line + points(3));
            assert_eq!((row.top, row.dot_top), (lines.top, lines.dot_top));
            // The labels of the axis' own face, turned labels and Arabic ones keep its lines.
            let upright = CategoryForm::Upright(Vec::new());
            let turned = CategoryForm::Diagonal(Vec::new());
            let mut drawn = |chart: &Columns, form: &CategoryForm| {
                layout.drawn_category_lines(chart, form, lines).unwrap()
            };
            assert_eq!(drawn(&chart, &upright), lines);
            assert_eq!(drawn(&chart, &turned), lines);
            chart.category_names = Some(vec!["\u{0627}\u{0628}".to_owned(); 6]);
            assert_eq!(drawn(&chart, &upright), lines);
        },
    );
}

#[test]
fn thins_upright_labels_by_the_widest_word_of_all_labels() {
    use crate::chart::CategoryRotation;

    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    // Twelve labels of which only the second holds a long word, which an interval leaves out.
    let mut names: Vec<String> = (0..12).map(|k| format!("M{k:02}")).collect();
    names[1] = "Of Manufacturing".to_owned();
    let mut chart = Columns {
        categories: 12,
        category_names: Some(names),
        ..long_last_columns(20, 'm', false)
    };
    chart.axis_forms.category_rotation = CategoryRotation::Upright;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let props = super::category_props(&chart, chart.label_size);
            let word = layout.chart_text(&props, "Manufacturing").unwrap().width();
            let mut skip =
                |chart: &Columns, width| layout.below_form(chart, width, frame).unwrap().skip;
            // The axis holds as many words as every category, every second and every third one
            // has, and then a little less.
            let less = points(1);
            assert_eq!(skip(&chart, word * 12), 1);
            assert_eq!(skip(&chart, word * 12 - less), 2);
            assert_eq!(skip(&chart, word * 6), 2);
            assert_eq!(skip(&chart, word * 6 - less), 3);
            // Five words: every third category, though three together hold more than one word.
            assert_eq!(skip(&chart, word * 5), 3);
            // No room for one word.
            assert_eq!(skip(&chart, less), 12);
            // A written interval stays.
            chart.axis_forms.category_label_skip = Some(1);
            assert_eq!(skip(&chart, word * 6), 1);
        },
    );
}

#[test]
fn ends_the_plot_area_by_the_last_drawn_label() {
    use crate::chart::CategoryRotation;

    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    // Every second of six labels: the last drawn one is short, and a wide one stands before it.
    let names = ["Wide", "b", "Transportation", "d", "Mm", "f"];
    let mut chart = Columns {
        categories: 6,
        category_names: Some(names.map(str::to_owned).to_vec()),
        ..long_last_columns(20, 'm', false)
    };
    chart.axis_forms.category_rotation = CategoryRotation::Upright;
    chart.axis_forms.category_label_skip = Some(2);
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let props = super::category_props(&chart, chart.label_size);
            let half = |layout: &mut super::Layout<'_>, text: &str| {
                let width = layout.chart_text(&props, text).unwrap().width();
                width.div_toward_zero(2)
            };
            let (last, first) = (half(layout, "Mm"), half(layout, "Wide"));
            let lines = layout.label_lines(&chart).unwrap();
            let form = layout.below_form(&chart, points(396), frame).unwrap();
            let share = points(2);
            let past = |share, reversed| form.right_overhang(share, lines, reversed).unwrap();
            assert_eq!(past(share, false), last - points(1));
            assert_eq!(past(share, true), first - points(1));
            assert_eq!(past(points(66), false), Length::ZERO);
        },
    );
}

#[test]
fn turns_date_categories_by_the_width_of_the_first_label() {
    use super::categories::CategoryForm;
    use crate::chart::CategoryKind;

    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let base = long_last_columns(20, 'm', false);
            let chart = |names: [&str; 6], category_kind| Columns {
                category_names: Some(names.map(str::to_owned).to_vec()),
                axis_forms: AxisForms {
                    category_kind,
                    ..base.axis_forms
                },
                ..base.clone()
            };
            let long_first = ["100000", "1", "1", "1", "1", "1"];
            let long_last = ["1", "1", "1", "1", "1", "100000"];
            let props = super::category_props(&base, base.label_size);
            let width = layout.chart_text(&props, "100000").unwrap().width();
            let mut level = |chart: &Columns, fifths: i64| {
                let slot = width.checked_mul(fifths).unwrap().div_toward_zero(50);
                let span = slot.checked_mul(6).unwrap();
                let form = layout.below_form(chart, span, frame).unwrap().form;
                matches!(form, CategoryForm::Upright(_))
            };
            // Level from 1.2 times the first label's width on, in fiftieths of that width.
            assert!(!level(&chart(long_first, CategoryKind::UnspacedDates), 59));
            assert!(level(&chart(long_first, CategoryKind::UnspacedDates), 61));
            // Another long label and other categories need no more than their own width.
            assert!(level(&chart(long_last, CategoryKind::UnspacedDates), 51));
            assert!(level(&chart(long_first, CategoryKind::Other), 51));
        },
    );
}

#[test]
fn spaces_turned_dates_by_six_fifths_of_their_line() {
    use super::categories::CategoryForm;
    use crate::chart::CategoryKind;

    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let base = long_last_columns(20, 'm', false);
            let chart = |category_kind, category_label_skip| Columns {
                category_names: Some(vec!["Jan-2020".to_owned(); 20]),
                categories: 20,
                axis_forms: AxisForms {
                    category_label_skip,
                    category_kind,
                    ..base.axis_forms
                },
                ..base.clone()
            };
            let names = chart(CategoryKind::Other, None);
            let dates = chart(CategoryKind::UnspacedDates, None);
            let given = chart(CategoryKind::UnspacedDates, Some(1));
            let line = layout.label_lines(&names).unwrap().line;
            // The interval, and whether the labels stand at 45 degrees, in tenths of a line.
            let mut turned = |chart: &Columns, tenths| {
                let width = line.checked_mul(tenths).unwrap().div_toward_zero(10);
                let span = width.checked_mul(20).unwrap();
                let layout = layout.below_form(chart, span, frame).unwrap();
                (
                    layout.skip,
                    matches!(layout.form, CategoryForm::Diagonal(_)),
                )
            };
            assert_eq!((turned(&names, 11).0, turned(&dates, 11).0), (1, 2));
            assert_eq!((turned(&names, 13).0, turned(&dates, 13).0), (1, 1));
            // An interval that the file gives stands as it is.
            assert_eq!(turned(&given, 11).0, 1);
            // The square root of two of a line turns names by 45 degrees, and 1.70 lines dates.
            assert_eq!((turned(&names, 15).1, turned(&dates, 15).1), (true, false));
            assert!(turned(&dates, 18).1);
        },
    );
}

#[test]
fn cuts_turned_category_labels_by_the_room_below_an_axis_inside_the_plot_area() {
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    // The plot area ends 25.2 pt above the frame's bottom, too low for a label of 10 letters.
    let chart = |letters| Columns {
        plot_place: PlotPlace::Manual(PlotLayout {
            inner: true,
            edges: LayoutBox::edge(
                decimal("0.12"),
                decimal("0.10"),
                decimal("0.80"),
                decimal("0.80"),
            ),
        }),
        ..long_last_columns(letters, 'm', false)
    };
    // The letters that the last label keeps below an axis at `anchor`, `None` when it is whole.
    let kept = |letters, anchor| {
        let mut kept = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| {
                let form = layout
                    .below_form_at(&chart(letters), points(345), frame, Some(points(anchor)))
                    .unwrap();
                kept = form.turned_cuts.last().cloned().flatten();
            },
        );
        kept.map(|text| text.chars().count())
    };
    let at_bottom = kept(140, 227).unwrap();
    let inside = kept(140, 180).unwrap();
    assert!(at_bottom < inside, "{at_bottom} {inside}");
    // Half of the frame's height, 126 pt, stays the limit of an axis high in the plot area.
    assert_eq!(kept(140, 100), kept(140, 60));
    // A label that the room below the plot area would cut is whole below the axis.
    assert!(kept(20, 227).is_some());
    assert_eq!(kept(20, 126), None);
}

#[test]
fn draws_turned_category_labels_below_manual_inner_plot_areas() {
    use super::categories::CategoryForm;
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let turn_cats = [
        "Administration",
        "Manufacturing",
        "Transportation",
        "Communications",
        "Infrastructure",
        "Pharmaceuticals",
    ];
    let turned = manual_category_columns(true, "0.54", &turn_cats);
    let turned_low = manual_category_columns(true, "0.68", &turn_cats);
    let turned_tiny = manual_category_columns(true, "0.82", &turn_cats);
    let outer_turned = manual_category_columns(false, "0.68", &turn_cats);
    let plot = Edges {
        left: points(52),
        top: points(35),
        right: points(397),
        bottom: points(171),
    };
    let low_plot = Edges {
        bottom: points(207),
        ..plot
    };
    let tiny_plot = Edges {
        bottom: points(242),
        ..plot
    };
    let span = plot.right - plot.left;
    let mut results = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let lines = layout.label_lines(&turned).unwrap();
            let turn_form = layout.below_form(&turned, span, frame);
            let outer_form = layout.below_form(&outer_turned, span, frame);
            let turn_drawn = layout
                .category_labels(&turned, (plot, plot.bottom, frame, false), lines)
                .is_some();
            let low_items = layout.category_labels(
                &turned_low,
                (low_plot, low_plot.bottom, frame, false),
                lines,
            );
            let tiny_drawn = layout
                .category_labels(
                    &turned_tiny,
                    (tiny_plot, tiny_plot.bottom, frame, false),
                    lines,
                )
                .is_some();
            results = Some((turn_form, outer_form, turn_drawn, low_items, tiny_drawn));
        },
    );
    let (turn_form, outer_form, turn_drawn, low_items, tiny_drawn) = results.unwrap();
    let turned_diag = matches!(
        turn_form,
        Some(ref layout) if matches!(layout.form, CategoryForm::Diagonal(_)) && layout.skip == 1
    );
    // The labels at 45 degrees show no text, so a cut label is one with fewer glyphs than its
    // name has letters: a kept start and the ellipsis.
    let low_glyphs: Vec<usize> = low_items
        .expect("low manual inner box truncates rather than dropping")
        .into_iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) if run.text.is_empty() => Some(run.glyphs.len()),
            _ => None,
        })
        .collect();
    assert_eq!(low_glyphs.len(), turn_cats.len());
    assert!(
        low_glyphs
            .iter()
            .zip(turn_cats)
            .any(|(glyphs, name)| *glyphs < name.chars().count())
    );
    assert_eq!(
        (turned_diag, outer_form.is_none(), turn_drawn, tiny_drawn),
        (true, true, true, false)
    );
}

/// Checks what the count of the units leaves out: nothing for the overlaid title of `overlaid`,
/// the gap but for the insets of its box for the title of `normal`, and the whole room `below`
/// that it takes where the plot area is placed by hand.
fn assert_uncounted_title_rooms(
    layout: &mut crate::layout::Layout<'_>,
    (overlaid, normal): (&Columns, &Columns),
    below: Length,
) {
    let by_hand = Columns {
        plot_place: PlotPlace::Manual(PlotLayout {
            inner: true,
            edges: LayoutBox::edge(
                decimal("0.1"),
                decimal("0.1"),
                decimal("0.8"),
                decimal("0.6"),
            ),
        }),
        ..normal.clone()
    };
    let mut left_out = |chart| {
        layout
            .uncounted_title_room(chart, axis_title_frame())
            .unwrap()
    };
    let insets = crate::params::CHART_TITLE_CORNER_TOP * 2;
    assert_eq!(left_out(overlaid), Length::ZERO);
    assert_eq!(
        left_out(normal),
        crate::params::CHART_AXIS_TITLE_GAP - insets
    );
    assert_eq!(left_out(&by_hand), below);
}

#[test]
fn skips_room_for_overlay_chart_and_axis_titles_while_drawing_them() {
    use crate::chart::{AxisTitle, AxisTitles, Title, TitleAlong, TitleText};
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let title_text = |s: &str| TitleText {
        kern: 0,
        lines: vec![s.to_owned()],
        font: FontRef::MinorLatin,
        complex: crate::chart::ComplexText::default(),
        bold: true,
        italic: false,
        caps: crate::chart::TextCaps::None,
        fill: None,
        styled_lines: None,
    };
    let mk_title = |overlay| Title {
        lines: 1,
        size: half_points(28),
        font: FontRef::MinorLatin,
        text: Some(title_text("Overlay")),
        corner: None,
        overlay,
    };
    let mk_axis = |overlay| {
        Some(Box::new(AxisTitle {
            size: half_points(20),
            text: title_text("Axis"),
            corner: None,
            turn: None,
            along: TitleAlong::Middle,
            overlay,
        }))
    };
    let untitled = Columns {
        title: None,
        legend: Some(LegendPlace::Top),
        axis_titles: AxisTitles::Drawn {
            value: None,
            category: None,
        },
        ..named_columns()
    };
    let overlaid = Columns {
        title: Some(mk_title(true)),
        legend: Some(LegendPlace::Top),
        axis_titles: AxisTitles::Drawn {
            value: mk_axis(true),
            category: mk_axis(true),
        },
        ..named_columns()
    };
    let normal = Columns {
        title: Some(mk_title(false)),
        legend: Some(LegendPlace::Top),
        axis_titles: AxisTitles::Drawn {
            value: mk_axis(false),
            category: mk_axis(false),
        },
        ..named_columns()
    };
    let mut rooms = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let lines = layout.label_lines(&untitled).unwrap();
            let sides = SideLines {
                left: Some(lines),
                below: lines,
                left_values: true,
            };
            let u_top = layout.title_room(&untitled, sides, frame).unwrap();
            let o_top = layout.title_room(&overlaid, sides, frame).unwrap();
            let n_top = layout.title_room(&normal, sides, frame).unwrap();
            let o_ax = layout.axis_title_rooms(&overlaid, frame).unwrap();
            let n_ax = layout.axis_title_rooms(&normal, frame).unwrap();
            assert_uncounted_title_rooms(layout, (&overlaid, &normal), n_ax.1);
            let o_drawn = layout
                .chart_title(overlaid.title.as_ref().unwrap(), frame)
                .is_some();
            rooms = Some((u_top, o_top, n_top, o_ax, n_ax, o_drawn));
        },
    );
    let (u_top, o_top, n_top, o_ax, n_ax, o_drawn) = rooms.unwrap();
    assert_eq!(o_top, u_top);
    assert!(n_top > u_top);
    assert_eq!(o_ax, (Length::ZERO, Length::ZERO));
    assert!(n_ax.0 > Length::ZERO && n_ax.1 > Length::ZERO);
    assert!(o_drawn);
}

#[test]
fn skips_dense_category_labels_and_honors_explicit_skip_and_rotation() {
    use super::categories::CategoryForm;
    use crate::chart::CategoryRotation;
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let make_chart = |cats: Vec<String>, skip, rot| Columns {
        categories: cats.len(),
        category_names: Some(cats),
        legend: None,
        axis_forms: AxisForms {
            category_label_skip: skip,
            category_rotation: rot,
            ..AxisForms::default()
        },
        ..columns(219, -27)
    };
    // 1) Dense categories (n=45 -> skip=2 diagonal; n=120 -> skip=4 vertical).
    let dense_45 = make_chart(
        (0..45).map(|i| format!("T{i}")).collect(),
        None,
        CategoryRotation::Auto,
    );
    let dense_120 = make_chart(
        (0..120).map(|i| format!("{i:02}")).collect(),
        None,
        CategoryRotation::Auto,
    );
    // 2) Explicit tickLblSkip=12 with rot=0 stays upright and draws indices 0, 12, 24, ...
    let skipped_upright = make_chart(
        (1..=61).map(|i| format!("M{i:02}")).collect(),
        Some(12),
        CategoryRotation::Upright,
    );
    // 3) Explicit rot=-90deg and rot=-45deg force turned forms even when upright fits.
    let pair = || vec!["A".to_owned(), "B".to_owned()];
    let forced_vert = make_chart(pair(), None, CategoryRotation::Vertical);
    let forced_diag = make_chart(pair(), None, CategoryRotation::Diagonal);
    // 4) Embedded newline and repeated spaces trim cleanly on upright labels.
    let multiline = make_chart(
        vec!["III \n2021".to_owned(), "VI   2020".to_owned()],
        Some(1),
        CategoryRotation::Upright,
    );
    let mut out = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let span = points(396);
            let lu = layout.below_form(&skipped_upright, span, frame).unwrap();
            let overhang = lu
                .right_overhang(
                    span.div_toward_zero(61),
                    layout.label_lines(&skipped_upright).unwrap(),
                    false,
                )
                .unwrap();
            out = Some((
                layout.below_form(&dense_45, span, frame).unwrap(),
                layout.below_form(&dense_120, span, frame).unwrap(),
                lu,
                overhang,
                layout.below_form(&forced_vert, span, frame).unwrap(),
                layout.below_form(&forced_diag, span, frame).unwrap(),
                layout.below_form(&multiline, points(20), frame).unwrap(),
            ));
        },
    );
    let (l45, l120, lu, overhang, lv, ld, lm) = out.unwrap();
    let CategoryForm::Upright(rows) = lm.form else {
        panic!("expected upright rows");
    };
    assert_eq!(
        (
            l45.skip >= 2 && matches!(l45.form, CategoryForm::Diagonal(_)),
            l120.skip >= 3 && matches!(l120.form, CategoryForm::Vertical(_)),
            lu.skip,
            matches!(lu.form, CategoryForm::Upright(_)),
            overhang > Length::ZERO,
            matches!(lv.form, CategoryForm::Vertical(_)),
            matches!(ld.form, CategoryForm::Diagonal(_)),
            rows,
        ),
        (
            true,
            true,
            12,
            true,
            true,
            true,
            true,
            vec![
                vec!["III".to_owned(), "2021".to_owned()],
                vec!["VI".to_owned(), "2020".to_owned()],
            ],
        )
    );
}

/// Twice the signed area of each outline of `commands`, in square units of [`Length`], its
/// curves taken by their end points and nineteen points between.
fn outline_areas(commands: &[PathCommand]) -> Vec<i128> {
    const STEPS: i128 = 20;
    let place = |point: Point| (i128::from(point.x.units()), i128::from(point.y.units()));
    let mut outlines: Vec<Vec<(i128, i128)>> = Vec::new();
    let mut last = (0, 0);
    for command in commands {
        match *command {
            PathCommand::MoveTo(point) => {
                last = place(point);
                outlines.push(vec![last]);
            }
            PathCommand::LineTo(point) | PathCommand::QuadTo(_, point) => {
                last = place(point);
                outlines.last_mut().unwrap().push(last);
            }
            PathCommand::CubicTo(first, second, end) => {
                let controls = [last, place(first), place(second), place(end)];
                for step in 1..=STEPS {
                    let rest = STEPS - step;
                    let weights = [
                        rest * rest * rest,
                        3 * rest * rest * step,
                        3 * rest * step * step,
                        step * step * step,
                    ];
                    let along = |pick: fn((i128, i128)) -> i128| {
                        controls
                            .iter()
                            .zip(weights)
                            .map(|(&control, weight)| pick(control) * weight)
                            .sum::<i128>()
                            / (STEPS * STEPS * STEPS)
                    };
                    let across = along(|corner| corner.0);
                    let down = along(|corner| corner.1);
                    outlines.last_mut().unwrap().push((across, down));
                }
                last = place(end);
            }
            PathCommand::Close => {}
        }
    }
    outlines
        .iter()
        .map(|corners| {
            let next = corners.iter().cycle().skip(1);
            corners
                .iter()
                .zip(next)
                .map(|(from, to)| from.0 * to.1 - to.0 * from.1)
                .sum()
        })
        .collect()
}

#[test]
fn strokes_each_slice_after_its_fill_with_parts_that_all_turn_one_way() {
    use crate::layout::decisions::{SliceStroke, SolidPaint};
    let center = Point {
        x: points(200),
        y: points(300),
    };
    let red = Rgb { r: 255, g: 0, b: 0 };
    let blue = Rgb { r: 0, g: 0, b: 255 };
    let stroke = SliceStroke::Round {
        paint: SolidPaint::opaque(blue),
        width: points(2),
    };
    let angles = [(0, 90 * 60_000), (90 * 60_000, 270 * 60_000)];
    let items = super::pie::pie_slices(
        (center, points(100)),
        &angles,
        (
            &[
                super::pie::SlicePaint::Solid(SolidPaint::opaque(red)),
                super::pie::SlicePaint::Solid(SolidPaint::opaque(red)),
            ],
            &[stroke, SliceStroke::None],
        ),
        &[0, 0],
        &f_office_drawingml::color::SchemeColors::default(),
    )
    .unwrap();
    assert_eq!(
        items.iter().map(|(index, _)| *index).collect::<Vec<_>>(),
        vec![0, 1]
    );
    let items: Vec<Item> = items.into_iter().flat_map(|(_, drawn)| drawn).collect();
    let colors: Vec<Rgb> = items
        .iter()
        .map(|item| match item {
            Item::Path(path) => path.color,
            _ => panic!("not a path"),
        })
        .collect();
    // The first slice's fill and its outline, then the second slice's fill alone.
    assert_eq!(colors, vec![red, blue, red]);
    let Item::Path(outline) = &items[1] else {
        panic!("not a path");
    };
    let areas = outline_areas(&outline.commands);
    // The band of the arc, the bands of the two radii and the discs at the three corners.
    assert_eq!(areas.len(), 6);
    let square = i128::from(Length::UNITS_PER_POINT).pow(2);
    // A disc of radius 1 point: twice its area is 2π square points.
    let disc = areas[5];
    assert!(disc.abs() > 6 * square, "{areas:?}");
    assert!(
        areas.iter().all(|area| area.signum() == disc.signum()),
        "{areas:?}"
    );
    // The band of the arc is a quarter of the ring between radii 99 and 101 points: twice its
    // area is 200π square points.
    let ring = 628_318 * square / 1_000;
    assert!((areas[0].abs() - ring).abs() < 2 * square, "{areas:?}");
}

/// A series of `values` in black, without a name or labels.
fn black_series(values: &[&str]) -> Series {
    Series {
        fill: SeriesFill::Color(DrawColor::rgb(Rgb::BLACK)),
        values: values.iter().map(|value| Some(decimal(value))).collect(),
        name: None,
        labels: SeriesLabels::Hidden,
    }
}

/// The display units of the unit `unit`, without a label.
fn units_of(unit: &str) -> DisplayUnits {
    DisplayUnits {
        unit: decimal(unit),
        label: false,
    }
}

#[test]
fn divides_each_series_by_the_display_units_of_its_own_axis() {
    let mut chart = Columns::plain(
        vec![
            black_series(&["40000000", "45000000"]),
            black_series(&["2000", "9000"]),
        ],
        2,
        ChartGroup::Combo {
            gap: 150,
            overlap: 0,
            stacking: BarStacking::Clustered,
            bar_count: 1,
            second: crate::chart::ComboSecond::Lines {
                looks: vec![plain_look()],
                stacking: BarStacking::Clustered,
                extras: None,
            },
            bars_on_secondary: false,
        },
        None,
    );
    chart.display_units = Some(units_of("1E6"));
    chart.scale.max = Some(decimal("50000000"));
    chart.secondary_axis = Some(Box::new(SecondaryValueAxis {
        scale: SetScale::default(),
        format: LabelFormat::all_digits(),
        label_size: chart.value_label_size,
        font: FontRef::MinorLatin,
        style: crate::chart::AxisTextStyle::default(),
        label_fill: None,
        line: ShapeLook::plain(Geometry::Line, None, None),
        ticks: crate::chart::AxisTicks::NONE,
        labels_hidden: false,
        display_units: Some(units_of("1E3")),
        title: None,
        unit_label: None,
        gridlines: None,
        category_crossing: crate::chart::CategoryCrossing::AutoZero,
    }));
    let divided = chart.in_display_units().unwrap();
    let values = |chart: &Columns, index: usize| chart.series[index].values.clone();
    assert_eq!(
        values(&divided, 0),
        [Some(decimal("40")), Some(decimal("45"))]
    );
    assert_eq!(
        values(&divided, 1),
        [Some(decimal("2")), Some(decimal("9"))]
    );
    assert_eq!(divided.scale.max, Some(decimal("50")));
    // Without the secondary axis, every series stands on the value axis.
    chart.secondary_axis = None;
    let divided = chart.in_display_units().unwrap();
    let thousandths = [Some(decimal("0.002")), Some(decimal("0.009"))];
    assert_eq!(values(&divided, 1), thousandths);
}

/// The items of `chart` in a frame of 432 by 252 pt on font lines, with the display units
/// `units`, and whether they show the values in the units and hold the unit labels.
fn items_in_units(chart: &Columns, units: ChartDisplayUnits) -> (Vec<Item>, bool, bool) {
    let mut out = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines).with_variant(units),
        |layout| {
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(432),
                bottom: points(252),
            };
            out = layout.columns(chart, frame);
        },
    );
    let (items, drawn) = out.unwrap();
    (items, drawn.units.values, drawn.units.labels)
}

#[test]
fn lays_out_a_chart_in_display_units_as_its_twin_of_divided_values_where_the_target_divides() {
    let group = ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
    };
    let twin = Columns::plain(
        vec![black_series(&["612.4", "187.3"])],
        2,
        group.clone(),
        None,
    );
    let mut chart = Columns::plain(
        vec![black_series(&["612400000", "187300000"])],
        2,
        group,
        None,
    );
    chart.display_units = Some(units_of("1E6"));
    let (twin_items, ..) = items_in_units(&twin, ChartDisplayUnits::Divided);
    let divided = items_in_units(&chart, ChartDisplayUnits::Divided);
    assert_eq!(divided, (twin_items.clone(), true, true));
    let (whole_items, shown, _) = items_in_units(&chart, ChartDisplayUnits::Unknown);
    assert_ne!(whole_items, twin_items);
    assert!(!shown);
    chart.display_units = Some(DisplayUnits {
        label: true,
        ..units_of("1E6")
    });
    let (_, _, labels) = items_in_units(&chart, ChartDisplayUnits::Divided);
    assert!(!labels);
}

/// The text and the width of each line of the first data label of [`labelled_columns`] that
/// shows the category name `name` alone, in a chart frame 432 pt wide under the variant `wrap`.
fn label_rows_of(name: &str, wrap: crate::quirks::ChartLabelWrap) -> Vec<(String, Length)> {
    let mut chart = labelled_columns(ABOVE, (Length::ZERO, Length::ZERO));
    let SeriesLabels::Values(labels) = &mut chart.series[0].labels else {
        unreachable!("labelled columns show their values")
    };
    labels.parts.show_val = false;
    labels.parts.show_cat_name = true;
    let point = super::labels::LabelPoint {
        series_name: None,
        category_name: Some(name),
        category_index: 0,
        value: ABOVE,
        bubble_size: None,
        percent: None,
        rich_lines: None,
    };
    let props = super::labels::data_label_props(labels);
    let mut rows = Vec::new();
    with_layout_on(
        |p| p.with_variant(wrap),
        |layout| {
            let line_metrics = layout.lines_of(&props).unwrap();
            let lines = layout
                .data_label_lines(
                    &props,
                    labels,
                    &point,
                    (points(432), None, line_metrics),
                    None,
                )
                .unwrap();
            for (text, _) in lines.into_iter().flatten() {
                rows.push((text.plain_text(), text.width()));
            }
        },
    );
    rows
}

#[test]
fn wraps_a_data_label_of_its_parts_in_a_fifth_of_the_frame_where_the_target_does() {
    use crate::quirks::ChartLabelWrap;
    let name = "long words that wrap within a fifth of the frame on many rows";
    // Without the rule, the label stands on one line.
    let one = label_rows_of(name, ChartLabelWrap::Unknown);
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].0, name);
    // With it, each row fits in a fifth of 432 pt, the next word would not, and the rows hold
    // the words in order.
    let rows = label_rows_of(name, ChartLabelWrap::FifthOfFrame);
    assert!(rows.len() > 1);
    let joined: Vec<&str> = rows.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(joined.join(" "), name);
    assert!(
        rows.iter()
            .all(|(_, width)| *width <= points(432).div_toward_zero(5))
    );
    // A name that fits keeps its one line.
    assert_eq!(
        label_rows_of("short name", ChartLabelWrap::FifthOfFrame).len(),
        1
    );
}

#[test]
fn breaks_a_word_of_a_data_label_that_is_wider_than_its_room() {
    use crate::quirks::ChartLabelWrap;
    let unbroken = "x".repeat(40);
    let rows = label_rows_of(&unbroken, ChartLabelWrap::FifthOfFrame);
    assert!(rows.len() > 1);
    let joined: String = rows.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(joined, unbroken);
}

#[test]
fn keeps_a_level_data_label_inside_the_frame() {
    // The text box of a label with 150 pt above its text would pass the frame's top. It stands
    // at the top, so that ten more points above the text move the text ten points down.
    let baseline = |top| {
        let chart = labelled_columns(ABOVE, (points(top), Length::ZERO));
        let (runs, all) = data_label_runs(&chart, ChartDataLabels::OuterEnd, "2.25");
        assert_eq!((runs.len(), all), (2, Some(true)));
        runs[0].1
    };
    assert_eq!(baseline(160) - baseline(150), points(10));
    // A label with room above its bar stands at the bar, and its inset moves it up.
    assert_eq!(baseline(1) - baseline(3), points(2));
}

#[test]
fn takes_the_text_color_of_the_theme_for_a_label_without_a_color() {
    use f_office_drawingml::color::SchemeColors;
    let (blue, red) = (
        Rgb {
            r: 31,
            g: 78,
            b: 121,
        },
        Rgb { r: 192, g: 0, b: 0 },
    );
    let mut theme = crate::styles::Theme::default();
    let color_of = |theme: &crate::styles::Theme, fill: Option<DrawColor>| {
        let mut color = None;
        crate::layout::testing::with_layout_theme(
            &crate::layout::testing::Fake,
            theme,
            Clone::clone,
            |layout| color = Some(layout.label_color(fill.as_ref())),
        );
        color
    };
    // A theme without colors leaves the text black.
    assert_eq!(color_of(&theme, None), Some(Rgb::BLACK));
    let mut colors = [Rgb::WHITE; 12];
    colors[0] = blue;
    theme.shapes.colors = SchemeColors::new(colors);
    assert_eq!(color_of(&theme, None), Some(blue));
    assert_eq!(color_of(&theme, Some(DrawColor::rgb(red))), Some(red));
}

/// The squares and the glyph runs of the value `2.25` that [`labelled_columns`] without a legend
/// draws where the target draws its data labels at the outer end, the first series' labels showing the legend
/// key where `keyed`; and the lines of the labels.
fn keyed_label_items(
    keyed: bool,
) -> (Vec<f_office_paint::Rect>, Vec<(Length, Length)>, LabelLines) {
    let mut chart = labelled_columns(ABOVE, (Length::ZERO, Length::ZERO));
    chart.legend = None;
    if let SeriesLabels::Values(labels) = &mut chart.series[0].labels {
        labels.parts.legend_key = crate::chart::LabelKeyMode::of(keyed);
    }
    let (mut rects, mut runs, mut lines) = (Vec::new(), Vec::new(), None);
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartDataLabels::OuterEnd)
        },
        |layout| {
            let SeriesLabels::Values(labels) = &chart.series[1].labels else {
                panic!("labelled columns show their values");
            };
            lines = layout.lines_of(&super::labels::data_label_props(labels));
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(432),
                bottom: points(252),
            };
            let (items, drawn) = layout.columns(&chart, frame).unwrap();
            assert!(drawn.data_labels);
            for item in items {
                match item {
                    Item::Rect(rect) => rects.push(rect),
                    Item::Glyphs(run) if run.text == "2.25" => {
                        let first = run.glyphs.first().unwrap();
                        runs.push((first.x, first.y));
                    }
                    _ => {}
                }
            }
        },
    );
    // The squares of the labels' key side, which no bar is.
    let lines = lines.unwrap();
    let side = lines.of_line(crate::params::CHART_LEGEND_KEY).unwrap();
    rects.retain(|rect| (rect.width, rect.height) == (side, side));
    (rects, runs, lines)
}

#[test]
fn draws_the_legend_key_of_a_data_label_left_of_its_text_and_centers_the_line() {
    let (no_squares, plain, _) = keyed_label_items(false);
    assert!(no_squares.is_empty(), "{no_squares:?}");
    let (squares, keyed, lines) = keyed_label_items(true);
    // A key for each label of the first series, of its two categories: a square of the legend
    // key's side. The first stands left of the first category's label.
    let side = lines.of_line(crate::params::CHART_LEGEND_KEY).unwrap();
    assert_eq!(squares.len(), 2);
    let key = squares.iter().min_by_key(|rect| rect.x).unwrap();
    // The text starts the gap right of the key, and the second series' label does not move.
    let half = side.div_toward_zero(2);
    let gap = half + crate::params::CHART_LABEL_KEY_GAP;
    let lead = half + crate::params::CHART_LABEL_KEY_LEAD;
    let (start, baseline) = keyed[0];
    assert_within_a_dot(start - (key.x + side), gap);
    assert_eq!(keyed[1], plain[1]);
    // The line from the lead to the text's end stands where the text alone stood: it grows
    // by half the key's room at each side, on the same baseline.
    let half_room = (lead + side + gap).div_toward_zero(2);
    assert_within_a_dot(start - plain[0].0, half_room);
    assert_eq!(baseline, plain[0].1);
    // The key's middle lies half the win line below the top of the label's line.
    let key_middle = key.y + side.div_toward_zero(2);
    let line_middle = baseline - lines.single_top + lines.line.div_toward_zero(2);
    assert_within_a_dot(key_middle, line_middle);
}

/// Builds a plain pie `DataLabelText` showing values at `position`.
fn pie_value_label(position: crate::chart::DataLabelPosition) -> DataLabelText {
    use crate::chart::{DataLabelParts, LabelFormat, PercentMode};
    let (side_ins, end_ins) = crate::params::CHART_DATA_LABEL_INSETS;
    DataLabelText {
        position,
        turn: crate::chart::DataLabelTurn::None,
        size: half_points(20),
        font: FontRef::MinorLatin,
        bold: false,
        italic: false,
        caps: crate::chart::TextCaps::None,
        fill: None,
        insets: Edges {
            left: side_ins,
            top: end_ins,
            right: side_ins,
            bottom: end_ins,
        },
        format: LabelFormat::all_digits(),
        parts: DataLabelParts {
            legend_key: crate::chart::LabelKeyMode::Hidden,
            show_ser_name: false,
            show_cat_name: false,
            show_val: true,
            bubble_size: crate::chart::BubbleSizeMode::Hidden,
            percent: PercentMode::Hidden,
            separator: None,
        },
        show_default: true,
        point_formats: Vec::new(),
        point_overrides: Vec::new(),
        leader_lines: None,
        box_look: None,
        text_align: crate::chart::DataLabelTextAlign::default(),
        manual_size: None,
    }
}

/// Runs pie chart layout on `vals` with `labels` at `place` and returns `(data_labels_drawn, glyph_starts)`.
fn lay_out_pie_labels(
    vals: &[i64],
    labels: DataLabelText,
    place: crate::chart::PieLabelPlace,
) -> (bool, Vec<(String, Length, Length)>) {
    let (drawn, items) = lay_out_pie(vals, labels, place, None);
    let glyph_starts = items
        .into_iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) => run.glyphs.first().map(|g| (run.text, g.x, g.y)),
            _ => None,
        })
        .collect();
    (drawn, glyph_starts)
}

/// A pie of the values `vals` in black, without a legend or a title, with `labels` at `place`
/// and the leader lines `leaders`.
fn pie_columns(
    vals: &[i64],
    labels: DataLabelText,
    place: crate::chart::PieLabelPlace,
    leaders: Option<crate::chart::LeaderLines>,
) -> Columns {
    use crate::chart::{ChartGroup, PieExplosion, SeriesFill, SeriesLabels};
    use f_office_drawingml::color::DrawColor;

    let mut chart = drawn_text_columns();
    let n = vals.len();
    chart.categories = n;
    chart.legend = None;
    chart.title = None;
    chart.category_names = Some((1..=n).map(|i| format!("S{i}")).collect());
    let fills = vec![DrawColor::rgb(Rgb::default()); n];
    chart.series = vec![Series {
        name: None,
        fill: SeriesFill::Points(fills.clone()),
        values: vals.iter().map(|v| Some(decimal(&v.to_string()))).collect(),
        labels: SeriesLabels::Values(Box::new(labels)),
    }];
    chart.group = ChartGroup::Pie {
        first_angle: 0,
        view: None,
        fills: fills
            .into_iter()
            .map(crate::chart::SliceFill::Color)
            .collect(),
        labels: place,
        explosion: PieExplosion {
            series: 0,
            slices: vec![0; n],
        },
        outlines: vec![None; n],
        leaders: leaders.map(Box::new),
    };
    chart
}

/// Runs pie chart layout on `vals` with `labels` at `place` and the leader lines `leaders`, in a
/// frame of 432 by 252 pt, and returns whether it draws the data labels, and its items.
fn lay_out_pie(
    vals: &[i64],
    labels: DataLabelText,
    place: crate::chart::PieLabelPlace,
    leaders: Option<crate::chart::LeaderLines>,
) -> (bool, Vec<Item>) {
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let chart = pie_columns(vals, labels, place, leaders);
    let mut result = None;
    with_layout_on(
        |quirks| {
            quirks
                .with_variant(ChartPlotArea::FontLines)
                .with_variant(crate::quirks::ChartPies::Inscribed)
                .with_variant(ChartDataLabels::OuterEnd)
        },
        |layout| {
            let (items, drawn) = layout.columns(&chart, frame).unwrap();
            result = Some((drawn.data_labels, items));
        },
    );
    result.unwrap()
}

#[test]
fn keeps_a_moved_pie_label_of_every_position_inside_the_frame() {
    use crate::chart::{
        DataLabelPosition, PieLabelPlace, PointLabelLayout, PointLabelOverride, PointLabelSpec,
    };

    for position in [
        DataLabelPosition::Center,
        DataLabelPosition::InsideEnd,
        DataLabelPosition::OutsideEnd,
        DataLabelPosition::BestFit,
    ] {
        let mut label = pie_value_label(position);
        let spec = PointLabelSpec {
            label: label.clone(),
            rich_lines: None,
            layout: PointLabelLayout::Offset {
                dx: decimal("0"),
                dy: decimal("-1.0"),
            },
        };
        label.point_overrides = vec![(1, PointLabelOverride::Custom(Box::new(spec)))];
        let (drawn, glyphs) = lay_out_pie_labels(&[40, 60], label, PieLabelPlace::OuterEnd);
        // Its baseline stays in the frame's first 20 pt.
        assert!(drawn && glyphs[1].2 > Length::ZERO && glyphs[1].2 < points(20));
    }
}

#[test]
fn places_unmoved_and_moved_best_fit_and_zero_slice_pie_labels() {
    use crate::chart::{
        DataLabelPosition, PieLabelPlace, PointLabelLayout, PointLabelOverride, PointLabelSpec,
    };

    let moved_override = |idx: usize, dx: &str, dy: &str| {
        (
            idx,
            PointLabelOverride::Custom(Box::new(PointLabelSpec {
                label: pie_value_label(DataLabelPosition::BestFit),
                rich_lines: None,
                layout: PointLabelLayout::Offset {
                    dx: decimal(dx),
                    dy: decimal(dy),
                },
            })),
        )
    };

    // Moved bestFit at (0, 0) matches unmoved outEnd identically; large negative y clamps to frame.
    let (out_ok, out_glyphs) = lay_out_pie_labels(
        &[40, 60],
        pie_value_label(DataLabelPosition::OutsideEnd),
        PieLabelPlace::OuterEnd,
    );
    let mut moved_lbl = pie_value_label(DataLabelPosition::BestFit);
    moved_lbl.point_overrides = vec![moved_override(0, "0", "0"), moved_override(1, "0", "-1.0")];
    let (mov_ok, mov_glyphs) = lay_out_pie_labels(&[40, 60], moved_lbl, PieLabelPlace::BestFit);
    assert!(out_ok && mov_ok);
    assert_eq!(out_glyphs[0], mov_glyphs[0]);

    // Unmoved bestFit on a flat pie stands at the best fit, inside these wide slices: drawn,
    // and left of the outer end, toward the pie's center, on the first slice at the right.
    let (fit_ok, fit_glyphs) = lay_out_pie_labels(
        &[40, 60],
        pie_value_label(DataLabelPosition::BestFit),
        PieLabelPlace::BestFit,
    );
    assert!(fit_ok && fit_glyphs.len() == 2);
    assert!(fit_glyphs[0].1 < out_glyphs[0].1);
    assert!(mov_glyphs[1].2 > Length::ZERO && mov_glyphs[1].2 < points(20));

    // Zero-value slice: deleted zero slice skips cleanly; undeleted zero slice draws at start.
    let mut del_zero = pie_value_label(DataLabelPosition::BestFit);
    del_zero.point_overrides = vec![
        moved_override(0, "0", "0"),
        (1, PointLabelOverride::Deleted),
        moved_override(2, "0", "0"),
    ];
    let (dz_ok, dz_glyphs) = lay_out_pie_labels(&[30, 0, 70], del_zero, PieLabelPlace::BestFit);
    assert!(dz_ok && dz_glyphs.len() == 2);

    let (uz_ok, uz_glyphs) = lay_out_pie_labels(
        &[30, 0, 70],
        pie_value_label(DataLabelPosition::OutsideEnd),
        PieLabelPlace::OuterEnd,
    );
    assert!(uz_ok && uz_glyphs.len() == 3 && uz_glyphs[1].0 == "0");
}

#[test]
fn joins_a_moved_pie_label_to_its_slice_with_a_leader_line_only_where_the_pie_shows_them() {
    use crate::chart::{
        DataLabelPosition, LeaderLines, PieLabelPlace, PointLabelLayout, PointLabelOverride,
        PointLabelSpec,
    };
    let point = |idx: usize, (dx, dy): (&str, &str)| {
        (
            idx,
            PointLabelOverride::Custom(Box::new(PointLabelSpec {
                label: pie_value_label(DataLabelPosition::BestFit),
                rich_lines: None,
                layout: PointLabelLayout::Offset {
                    dx: decimal(dx),
                    dy: decimal(dy),
                },
            })),
        )
    };
    // The first label moves up and right, the second down and left, both far from the pie.
    let mut labels = pie_value_label(DataLabelPosition::BestFit);
    labels.point_overrides = vec![point(0, ("0.2", "-0.2")), point(1, ("-0.2", "0.2"))];
    let shown = || {
        Some(LeaderLines {
            look: None,
            dash: None,
        })
    };
    let paths = |items: &[Item]| {
        items
            .iter()
            .filter_map(|item| match item {
                Item::Path(path) => Some(path.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // Each label adds one black line where the pie shows them, and none where it does not.
    let (drawn, plain) = lay_out_pie(&[40, 60], labels.clone(), PieLabelPlace::BestFit, None);
    let (_, lined) = lay_out_pie(&[40, 60], labels, PieLabelPlace::BestFit, shown());
    assert!(drawn);
    let black = |items: &[Item]| {
        paths(items)
            .into_iter()
            .filter(|path| path.color == crate::params::CHART_LEADER_COLOR)
            .count()
    };
    // The helper's slices are black too: the lines are the two black paths more.
    assert_eq!(black(&lined), black(&plain) + 2);
    assert_eq!(paths(&lined).len(), paths(&plain).len() + 2);
}

/// Lays out a 4-slice 3-D pie rotated by `first_angle` with moved `OutsideEnd` data labels and
/// optional `leaders`, returning the leader paths painted in `CHART_LEADER_COLOR`.
fn lay_out_3d_pie_leaders(
    view: crate::chart::PieView,
    first_angle: i64,
    leaders: Option<crate::chart::LeaderLines>,
) -> Vec<f_office_paint::PathItem> {
    use crate::chart::{
        ChartGroup, DataLabelPosition, PieLabelPlace, PointLabelLayout, PointLabelOverride,
        PointLabelSpec,
    };
    let moved = |idx: usize, (dx, dy): (&str, &str)| {
        (
            idx,
            PointLabelOverride::Custom(Box::new(PointLabelSpec {
                label: pie_value_label(DataLabelPosition::OutsideEnd),
                rich_lines: None,
                layout: PointLabelLayout::Offset {
                    dx: decimal(dx),
                    dy: decimal(dy),
                },
            })),
        )
    };
    let mut labels = pie_value_label(DataLabelPosition::OutsideEnd);
    labels.point_overrides = vec![
        moved(0, ("0.10", "-0.04")),
        moved(1, ("0.02", "0.11")),
        moved(2, ("-0.10", "0.04")),
        moved(3, ("-0.02", "-0.11")),
    ];
    let mut chart = pie_columns(&[25, 25, 25, 25], labels, PieLabelPlace::OuterEnd, leaders);
    if let ChartGroup::Pie {
        first_angle: angle,
        view: pie_view,
        ..
    } = &mut chart.group
    {
        *angle = first_angle;
        *pie_view = Some(view);
    }
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let mut found = Vec::new();
    with_layout_on(
        |quirks| {
            quirks
                .with_variant(ChartPlotArea::FontLines)
                .with_variant(crate::quirks::ChartPies::Inscribed)
                .with_variant(crate::quirks::ChartPies3D::Picture)
                .with_variant(ChartDataLabels::OuterEnd)
        },
        |layout| {
            let (items, drawn) = layout.columns(&chart, frame).unwrap();
            assert!(drawn.data_labels);
            found = items
                .into_iter()
                .filter_map(|item| match item {
                    Item::Path(path) if path.color == crate::params::CHART_LEADER_COLOR => {
                        Some(path)
                    }
                    _ => None,
                })
                .collect();
        },
    );
    found
}

#[test]
fn draws_3d_pie_leader_lines_at_half_point_default_and_camera_facing_rim() {
    use crate::chart::{LeaderLines, PieView};
    let shown = || {
        Some(LeaderLines {
            look: None,
            dash: None,
        })
    };
    let persp = PieView {
        tilt: 25,
        field_of_view: 15,
        height_percent: 100,
    };
    assert_eq!(lay_out_3d_pie_leaders(persp, 44, None).len(), 0);
    let persp_leaders = lay_out_3d_pie_leaders(persp, 44, shown());
    assert_eq!(persp_leaders.len(), 4);
    let tail_thickness = |path: &f_office_paint::PathItem| {
        let pts: Vec<Point> = path
            .commands
            .iter()
            .filter_map(|cmd| match *cmd {
                f_office_paint::PathCommand::MoveTo(pt)
                | f_office_paint::PathCommand::LineTo(pt) => Some(pt),
                _ => None,
            })
            .collect();
        let max_x = pts.iter().map(|p| p.x).max().unwrap();
        let ys: Vec<Length> = pts.iter().filter(|p| p.x == max_x).map(|p| p.y).collect();
        ys.iter().copied().max().unwrap() - ys.iter().copied().min().unwrap()
    };
    assert_eq!(
        tail_thickness(&persp_leaders[0]),
        crate::params::CHART_BAR_LEADER_WIDTH
    );
    let start_y = |path: &f_office_paint::PathItem| match path.commands.first() {
        Some(f_office_paint::PathCommand::MoveTo(pt)) => pt.y,
        other => panic!("expected MoveTo, got {other:?}"),
    };
    // Under perspective (tilt=25, fov=15), slice 2 (179°) has a back-facing side wall so its
    // leader starts near slice 0's (359°) top-rim y, well above an orthographic 179° bottom rim.
    let persp_s0_y = start_y(&persp_leaders[0]);
    let persp_s2_y = start_y(&persp_leaders[2]);
    assert!(
        (persp_s2_y - persp_s0_y).units().abs() < points(5).units(),
        "perspective 179° start y ({persp_s2_y:?}) should sit on top rim near 359° ({persp_s0_y:?})"
    );
    let ortho = PieView {
        tilt: 25,
        field_of_view: 0,
        height_percent: 100,
    };
    let ortho_leaders = lay_out_3d_pie_leaders(ortho, 44, shown());
    assert_eq!(ortho_leaders.len(), 4);
    let ortho_s0_y = start_y(&ortho_leaders[0]);
    let ortho_s2_y = start_y(&ortho_leaders[2]);
    assert!(
        ortho_s2_y - ortho_s0_y > points(15),
        "orthographic 179° start y ({ortho_s2_y:?}) should drop to bottom rim below 359° ({ortho_s0_y:?})"
    );
}

#[test]
fn scales_3d_pie_thickness_with_h_percent_and_keeps_high_perspective_leaders_on_rim() {
    use crate::chart::{LeaderLines, PieView};
    let plot = Edges {
        left: points(83),
        top: points(122),
        right: points(493),
        bottom: points(338),
    };
    let angles = [(-5_400_000, 21_600_000)];
    let colors = [Rgb {
        r: 68,
        g: 114,
        b: 196,
    }];
    let make = |height_percent, field_of_view| {
        plain_pie_picture(
            plot,
            PieView {
                tilt: 30,
                field_of_view,
                height_percent,
            },
            &angles,
            &colors,
            &[0],
        )
    };
    // Increasing hPercent raises the top-face center higher in the plot box and thickens the
    // cylinder linearly through hPercent = 500 (T = 1.20 > 1.0).
    let thin_top = make(50, 15).label_center(0, 0).unwrap().y;
    let default_top = make(100, 15).label_center(0, 0).unwrap().y;
    let tall_top = make(500, 15).label_center(0, 0).unwrap().y;
    assert!(tall_top < default_top && default_top < thin_top);
    // Extreme perspective (240 => 120° FOV) draws a valid pie inside the plot box.
    let Item::Image(extreme) = make(200, 120).item() else {
        panic!("expected 3-D pie image");
    };
    let drawn = f_office_effects::draw(&extreme.image.load_bytes().unwrap(), u64::MAX).unwrap();
    assert!(
        drawn
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] == 255)
    );
    // Leaders on a thick high-perspective pie (hPercent=200, fov=45°) remain attached on all 4 slices.
    let high_persp_leaders = lay_out_3d_pie_leaders(
        PieView {
            tilt: 30,
            field_of_view: 45,
            height_percent: 200,
        },
        44,
        Some(LeaderLines {
            look: None,
            dash: None,
        }),
    );
    assert_eq!(high_persp_leaders.len(), 4);
}

#[test]
fn bends_a_leader_line_before_the_text_and_leaves_out_lines_that_turn_inward_or_start_near_it() {
    use super::pie::leader_points;
    let point = |x: i64, y: i64| Point {
        x: points(x),
        y: points(y),
    };
    let half = points(1).div_toward_zero(2);
    let text = |(left, top, right, bottom): (i64, i64, i64, i64)| Edges {
        left: points(left),
        top: points(top),
        right: points(right),
        bottom: points(bottom),
    };
    let boxed = |inner: Edges<Length>| Edges {
        left: inner.left - points(3),
        top: inner.top - points(3).div_toward_zero(2),
        right: inner.right + points(3),
        bottom: inner.bottom + points(3).div_toward_zero(2),
    };
    let circle = (point(200, 200), points(100));
    let line = |bisector: i64, edges: (i64, i64, i64, i64), baseline: Length| {
        let inner = text(edges);
        leader_points(
            circle,
            bisector,
            (inner, boxed(inner)),
            &[(inner, baseline)],
        )
    };
    let right = 0;
    let top = 270 * 60_000;
    // Beside the text: through the bend 4.5 pt before the end, 1.5 pt before the text.
    assert_eq!(
        line(right, (320, 190, 330, 201), points(199)),
        Some(vec![
            point(300, 200),
            Point {
                x: points(314),
                y: points(199)
            },
            Point {
                x: points(318) + half,
                y: points(199)
            },
        ])
    );
    // The start lies between the text and the bend: straight to the end.
    assert_eq!(
        line(top, (190, 70, 199, 81), points(79)),
        Some(vec![
            point(200, 100),
            Point {
                x: points(200) + half,
                y: points(79)
            }
        ])
    );
    // Under the text: up to its bottom.
    assert_eq!(
        line(top, (195, 70, 205, 81), points(79)),
        Some(vec![
            point(200, 100),
            Point {
                x: points(200),
                y: points(85) + half
            },
            point(200, 81)
        ])
    );
    // A start 5.5 pt below the text, or a bend toward the center, or a text box on the disc: no
    // line.
    let near = Edges {
        bottom: points(94) + half,
        ..text((195, 80, 205, 0))
    };
    assert_eq!(
        leader_points(circle, top, (near, boxed(near)), &[(near, points(92))]),
        None
    );
    assert_eq!(line(top, (195, 85, 205, 96), points(94)), None);
    assert_eq!(line(right, (280, 195, 290, 206), points(204)), None);
}

#[test]
fn ends_a_side_leader_line_on_the_line_whose_baseline_lies_nearest_the_lines_nearest_point() {
    use super::pie::leader_points;
    let point = |x: i64, y: i64| Point {
        x: points(x),
        y: points(y),
    };
    let half = points(1).div_toward_zero(2);
    let edges = |(left, top, right, bottom): (i64, i64, i64, i64)| Edges {
        left: points(left),
        top: points(top),
        right: points(right),
        bottom: points(bottom),
    };
    // The start lies at (300, 200), left of a label of two lines whose boxes touch at 208.
    let circle = (point(200, 200), points(100));
    let ends = |first: (i64, i64)| {
        let lines = [
            (edges((first.0, 196, first.1, 208)), points(205)),
            (edges((320, 208, 350, 220)), points(217)),
        ];
        let text = edges((320, 196, 350, 220));
        leader_points(circle, 0, (text, text), &lines)
    };
    // Lines of the same width: the nearest point lies on the first line's side at the start's
    // height, nearest the first baseline.
    assert_eq!(
        ends((320, 350)),
        Some(vec![
            point(300, 200),
            Point {
                x: points(314),
                y: points(205)
            },
            Point {
                x: points(318) + half,
                y: points(205)
            },
        ])
    );
    // A narrow first line: the nearest point is the wide second line's top corner, 9 pt from
    // its baseline and 10.4 pt from the first baseline's end. The line ends beside the second
    // line.
    assert_eq!(
        ends((330, 340)),
        Some(vec![
            point(300, 200),
            Point {
                x: points(314),
                y: points(217)
            },
            Point {
                x: points(318) + half,
                y: points(217)
            },
        ])
    );
}

#[test]
fn leaves_out_a_leader_line_whose_start_lies_near_the_text() {
    use super::pie::leader_points;
    let half = points(1).div_toward_zero(2);
    let boxed = |inner: Edges<Length>| Edges {
        left: inner.left - points(3),
        top: inner.top - points(3).div_toward_zero(2),
        right: inner.right + points(3),
        bottom: inner.bottom + points(3).div_toward_zero(2),
    };
    let circle = (
        Point {
            x: points(200),
            y: points(200),
        },
        points(100),
    );
    // Up and right of the center, the start just left of the text and below it: a straight line
    // to the end, drawn when the start lies 6 pt or more below the text's lines. 5.9 pt below:
    // none; 6.2 pt: a line.
    let diagonal = 315 * 60_000;
    let (start, _) =
        f_office_drawingml::custom::circle_arc(circle.0, circle.1, [diagonal, 0]).unwrap();
    let below = |gap: Length| {
        let inner = Edges {
            left: start.x + half,
            top: start.y - gap - points(11),
            right: start.x + points(10),
            bottom: start.y - gap,
        };
        leader_points(
            circle,
            diagonal,
            (inner, boxed(inner)),
            &[(inner, inner.bottom - points(2))],
        )
    };
    assert_eq!(below(points(59).div_toward_zero(10)), None);
    assert_eq!(
        below(points(62).div_toward_zero(10)).map(|line| line.len()),
        Some(2)
    );
    // The start 1 pt below the text and left of it: drawn when it lies 5.17 pt or more left of
    // the text. 5 pt: none; 5.4 pt: a line.
    let beside = |gap: Length| {
        let inner = Edges {
            left: start.x + gap,
            top: start.y - points(12),
            right: start.x + gap + points(10),
            bottom: start.y - points(1),
        };
        leader_points(
            circle,
            diagonal,
            (inner, boxed(inner)),
            &[(inner, inner.bottom - points(1))],
        )
    };
    assert_eq!(beside(points(5)), None);
    assert_eq!(
        beside(points(54).div_toward_zero(10)).map(|line| line.len()),
        Some(2)
    );
}

#[test]
fn places_3d_pie_outer_end_at_equator_on_bottom_silhouette_rim() {
    use crate::chart::{PieLabelPlace, PieView};

    let plot = Edges {
        left: points(100),
        top: points(100),
        right: points(500),
        bottom: points(300),
    };
    let view = PieView {
        tilt: 30,
        field_of_view: 15,
        height_percent: 100,
    };
    let angles = [(-5_400_000, 21_600_000)];
    let colors = [Rgb { r: 0, g: 0, b: 0 }];
    let picture = plain_pie_picture(plot, view, &angles, &colors, &[0]);
    let size = (points(18), points(10));
    let inner_left = picture
        .label_box_center(PieLabelPlace::InnerEnd, 180 * 60_000, 0, size)
        .unwrap();
    let outer_left = picture
        .label_box_center(PieLabelPlace::OuterEnd, 180 * 60_000, 0, size)
        .unwrap();
    assert!(outer_left.y > inner_left.y);
}

#[test]
fn expands_rich_label_fields_and_accounts_for_empty_paragraphs() {
    use crate::chart::{
        DataLabelPosition, PercentMode, PieLabelPlace, PointLabelLayout, PointLabelOverride,
        PointLabelSpec, RichLabelParagraph, RichLabelPart,
    };

    // Pie with dynamic CATEGORYNAME + "\n" + PERCENTAGE and a trailing empty paragraph on slice 1.
    let mut lbl = pie_value_label(DataLabelPosition::Center);
    lbl.parts.percent = PercentMode::Integer;
    let mut pt0_lbl = pie_value_label(DataLabelPosition::Center);
    pt0_lbl.parts.percent = PercentMode::Integer;
    let mut pt1_lbl = pie_value_label(DataLabelPosition::Center);
    pt1_lbl.parts.percent = PercentMode::Integer;
    lbl.point_overrides = vec![
        (
            0,
            PointLabelOverride::Custom(Box::new(PointLabelSpec {
                label: pt0_lbl,
                rich_lines: Some(vec![RichLabelParagraph {
                    parts: vec![
                        RichLabelPart::CategoryName,
                        RichLabelPart::Text("\n".to_owned()),
                        RichLabelPart::Percentage,
                    ],
                }]),
                layout: PointLabelLayout::Automatic,
            })),
        ),
        (
            1,
            PointLabelOverride::Custom(Box::new(PointLabelSpec {
                label: pt1_lbl,
                rich_lines: Some(vec![
                    RichLabelParagraph {
                        parts: vec![RichLabelPart::Value, RichLabelPart::Text("; ".to_owned())],
                    },
                    RichLabelParagraph { parts: Vec::new() },
                ]),
                layout: PointLabelLayout::Automatic,
            })),
        ),
    ];
    let (ok, glyphs) = lay_out_pie_labels(&[40, 60], lbl, PieLabelPlace::Center);
    assert!(ok);
    let texts: Vec<&str> = glyphs.iter().map(|(t, _, _)| t.as_str()).collect();
    assert_eq!(texts, vec!["S1", "40%", "60;"]);

    // Trailing empty paragraph shifts the centered label baseline upward relative to single-line.
    let mut single_lbl = pie_value_label(DataLabelPosition::Center);
    single_lbl.point_overrides = vec![(
        1,
        PointLabelOverride::Custom(Box::new(PointLabelSpec {
            label: pie_value_label(DataLabelPosition::Center),
            rich_lines: Some(vec![RichLabelParagraph {
                parts: vec![RichLabelPart::Value, RichLabelPart::Text(";".to_owned())],
            }]),
            layout: PointLabelLayout::Automatic,
        })),
    )];
    let (s_ok, s_glyphs) = lay_out_pie_labels(&[40, 60], single_lbl, PieLabelPlace::Center);
    assert!(s_ok);
    let y_with_empty = glyphs.iter().find(|(t, _, _)| t == "60;").unwrap().2;
    let y_single = s_glyphs.iter().find(|(t, _, _)| t == "60;").unwrap().2;
    assert!(y_with_empty < y_single);
}

fn lay_out_3d_column_labels(
    gap_depth: i64,
    overrides: Vec<(usize, crate::chart::PointLabelOverride)>,
    legend_key: crate::chart::LabelKeyMode,
    quirk: crate::quirks::ChartDataLabels,
) -> (Vec<Item>, super::DrawnParts) {
    use crate::chart::{ColumnView, DataLabelPosition};
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let mut chart = three_reds(ChartGroup::Columns3D {
        horizontal: false,
        gap: 150,
        gap_depth,
        stacking: BarStacking::Clustered,
        depth_series: false,
        view: ColumnView {
            tilt: 20,
            turn: 30,
            depth: 150,
            height_percent: None,
            perspective: None,
        },
        walls: Box::new([
            crate::chart::WallLook::default(),
            crate::chart::WallLook::default(),
            crate::chart::WallLook::default(),
        ]),
        shapes: Vec::new(),
    });
    let mut lbl = pie_value_label(DataLabelPosition::Default);
    lbl.parts.legend_key = legend_key;
    lbl.point_overrides = overrides;
    chart.series[1].labels = SeriesLabels::Values(Box::new(lbl));
    let mut out = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines).with_variant(quirk),
        |layout| out = layout.columns(&chart, frame),
    );
    out.unwrap()
}

fn rightmost_text_center(items: &[Item], target: &str) -> (Length, Length) {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) if run.text == target => {
                let first = run.glyphs.first()?;
                let last = run.glyphs.last()?;
                Some((first.x + (last.x - first.x).div_toward_zero(2), first.y))
            }
            _ => None,
        })
        .max_by_key(|&(x, _)| x)
        .unwrap()
}

#[test]
fn places_3d_column_data_labels_over_projected_front_top() {
    use crate::chart::LabelKeyMode;
    use crate::quirks::ChartDataLabels;

    let (items_0, parts_0) = lay_out_3d_column_labels(
        0,
        Vec::new(),
        LabelKeyMode::Hidden,
        ChartDataLabels::OuterEnd,
    );
    let (items_300, parts_300) = lay_out_3d_column_labels(
        300,
        Vec::new(),
        LabelKeyMode::Hidden,
        ChartDataLabels::OuterEnd,
    );
    assert!(parts_0.data_labels && parts_300.data_labels);
    let (s0_x, _) = rightmost_text_center(&items_0, "South");
    let (l0_x, l0_y) = rightmost_text_center(&items_0, "5");
    let (_, b0_y) = rightmost_text_center(&items_0, "2");
    let (s300_x, _) = rightmost_text_center(&items_300, "South");
    let (l300_x, _) = rightmost_text_center(&items_300, "5");
    assert!((l0_x - s0_x).units().abs() < points(3).units());
    assert!(l300_x > s300_x + points(5));
    assert!(l0_y < b0_y);
}

#[test]
fn applies_offsets_deletes_and_legend_keys_on_3d_column_data_labels() {
    use crate::chart::{
        DataLabelPosition, LabelKeyMode, PointLabelLayout, PointLabelOverride, PointLabelSpec,
    };
    use crate::quirks::ChartDataLabels;

    let (base_items, _) = lay_out_3d_column_labels(
        0,
        Vec::new(),
        LabelKeyMode::Hidden,
        ChartDataLabels::OuterEnd,
    );
    let (b0_x, b0_y) = rightmost_text_center(&base_items, "2");
    let overrides = vec![
        (
            0,
            PointLabelOverride::Custom(Box::new(PointLabelSpec {
                label: pie_value_label(DataLabelPosition::Default),
                rich_lines: None,
                layout: PointLabelLayout::Offset {
                    dx: decimal("0.05"),
                    dy: decimal("-0.04"),
                },
            })),
        ),
        (1, PointLabelOverride::Deleted),
    ];
    let (moved_items, moved_parts) = lay_out_3d_column_labels(
        0,
        overrides.clone(),
        LabelKeyMode::Hidden,
        ChartDataLabels::OuterEnd,
    );
    assert!(moved_parts.data_labels);
    let (xm, ym) = rightmost_text_center(&moved_items, "2");
    assert!((xm - b0_x - points(22)).units().abs() < points(2).units());
    assert!((ym - (b0_y - points(10))).units().abs() < points(1).units());
    assert!(!moved_items.iter().any(
        |item| matches!(item, Item::Glyphs(run) if run.text == "5" && run.glyphs[0].x > points(150))
    ));
    let (keyed_items, keyed_parts) = lay_out_3d_column_labels(
        0,
        Vec::new(),
        LabelKeyMode::Shown,
        ChartDataLabels::OuterEnd,
    );
    assert!(keyed_parts.data_labels);
    assert!(reds_of(&keyed_items).len() > reds_of(&base_items).len());
    let (_, left_out_parts) =
        lay_out_3d_column_labels(0, overrides, LabelKeyMode::Hidden, ChartDataLabels::LeftOut);
    assert!(!left_out_parts.data_labels);
}

#[test]
fn applies_legend_entry_deletions_in_display_order_and_empty_room() {
    use crate::chart::{LegendEntry, LegendText};

    let make_bars = |entries| Columns {
        legend: Some(LegendPlace::Right),
        legend_text: LegendText {
            entries,
            ..LegendText::default()
        },
        ..three_reds(ChartGroup::Bars {
            gap: 150,
            overlap: 0,
            stacking: BarStacking::Clustered,
        })
    };
    let bar_texts = |chart: &Columns| -> Vec<String> {
        font_line_items(chart)
            .0
            .into_iter()
            .filter_map(|item| match item {
                Item::Glyphs(run) if ["A", "B", "C"].contains(&run.text.as_str()) => Some(run.text),
                _ => None,
            })
            .collect()
    };
    // Horizontal bars display legend entries in reversed order [C, B, A], so idx 0 deletes C.
    assert_eq!(bar_texts(&make_bars(Vec::new())), vec!["C", "B", "A"]);
    assert_eq!(
        bar_texts(&make_bars(vec![LegendEntry {
            index: 0,
            deleted: true,
            style: None,
        }])),
        vec!["B", "A"]
    );

    // Deleting all entries of a bottom legend drops all swatches and shrinks legend room to pad.
    let all_del = Columns {
        legend: Some(LegendPlace::Bottom),
        legend_text: LegendText {
            entries: (0..3)
                .map(|index| LegendEntry {
                    index,
                    deleted: true,
                    style: None,
                })
                .collect(),
            ..LegendText::default()
        },
        ..three_reds(ChartGroup::Columns {
            gap: 150,
            overlap: 0,
            stacking: BarStacking::Clustered,
        })
    };
    let normal_bottom = Columns {
        legend_text: LegendText::default(),
        ..all_del.clone()
    };
    let (del_items, _) = font_line_items(&all_del);
    let (norm_items, _) = font_line_items(&normal_bottom);
    assert_eq!(bar_texts(&all_del), Vec::<String>::new());
    let cat_y = |items: &[Item]| {
        items
            .iter()
            .find_map(|i| match i {
                Item::Glyphs(run) if run.text == "North" => Some(run.glyphs[0].y),
                _ => None,
            })
            .unwrap()
    };
    assert!(cat_y(&del_items) > cat_y(&norm_items) + points(8));
}

#[test]
fn applies_per_entry_legend_txpr_color_and_max_size_scaling() {
    use crate::chart::{LegendEntry, LegendEntryStyle, LegendText};

    let red = DrawColor::rgb(Rgb { r: 192, g: 0, b: 0 });
    let styled = Columns {
        legend: Some(LegendPlace::Bottom),
        legend_text: LegendText {
            entries: vec![LegendEntry {
                index: 0,
                deleted: false,
                style: Some(LegendEntryStyle {
                    size: Some(half_points(24)),
                    bold: Some(true),
                    italic: None,
                    caps: None,
                    fill: Some(red.clone()),
                    font: None,
                }),
            }],
            ..LegendText::default()
        },
        ..three_reds(ChartGroup::Columns {
            gap: 150,
            overlap: 0,
            stacking: BarStacking::Clustered,
        })
    };
    let plain = Columns {
        legend_text: LegendText::default(),
        ..styled.clone()
    };
    let (styled_items, _) = font_line_items(&styled);
    let (plain_items, _) = font_line_items(&plain);
    let run_of = |items: &[Item], name: &str| {
        items
            .iter()
            .find_map(|i| match i {
                Item::Glyphs(run) if run.text == name => {
                    Some((run.color, run.size, run.glyphs[0].y))
                }
                _ => None,
            })
            .unwrap()
    };
    let (a_color, a_size, a_y) = run_of(&styled_items, "A");
    let (_, b_size, b_y) = run_of(&styled_items, "B");
    assert_eq!(a_color, Rgb { r: 192, g: 0, b: 0 });
    assert!(a_size > b_size);
    assert!(a_y > b_y);
    let max_key_h = |items: &[Item]| {
        reds_of(items)
            .into_iter()
            .filter(|(_, r)| r.width == r.height)
            .map(|(_, r)| r.height)
            .max()
            .unwrap()
    };
    assert!(max_key_h(&styled_items) > max_key_h(&plain_items));
}

#[test]
fn places_top_right_and_overlaid_legends() {
    use crate::params::CHART_LEGEND_ROW_PAD;
    let base = Columns {
        title: None,
        legend: None,
        legend_overlay: false,
        ..three_reds(ChartGroup::Columns {
            gap: 150,
            overlap: 0,
            stacking: BarStacking::Clustered,
        })
    };
    let right_ov0 = Columns {
        legend: Some(LegendPlace::Right),
        ..base.clone()
    };
    let tr_ov0 = Columns {
        legend: Some(LegendPlace::TopRight),
        ..base.clone()
    };
    let tr_ov1 = Columns {
        legend: Some(LegendPlace::TopRight),
        legend_overlay: true,
        ..base.clone()
    };
    let right_ov1 = Columns {
        legend: Some(LegendPlace::Right),
        legend_overlay: true,
        ..base.clone()
    };
    let frame = axis_title_frame();
    let axis = ValueAxis::of(&base).unwrap();
    let mut got = None;
    crate::layout::testing::with_layout_of(
        &crate::layout::testing::Fake,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let plain_plot = layout.font_line_plot(&base, &axis, frame).unwrap();
            let side_plot = layout.font_line_plot(&right_ov0, &axis, frame).unwrap();
            let corner_plot = layout.font_line_plot(&tr_ov0, &axis, frame).unwrap();
            let corner_overlay = layout.font_line_plot(&tr_ov1, &axis, frame).unwrap();
            let side_overlay = layout.font_line_plot(&right_ov1, &axis, frame).unwrap();
            let lines = layout.legend_lines(&tr_ov0).unwrap();
            let step = super::legend::row_step(lines).unwrap();
            got = Some((
                plain_plot,
                side_plot,
                corner_plot,
                corner_overlay,
                side_overlay,
                step,
            ));
        },
    );
    let (plain_plot, side_plot, corner_plot, corner_overlay, side_overlay, step) = got.unwrap();
    // Overlay=1 leaves the automatic plot area identical to no-legend.
    assert_eq!(corner_overlay, plain_plot);
    assert_eq!(side_overlay, plain_plot);
    // Non-overlaid TopRight shrinks plot.right like Right, plot.top by 3 * step, and plot.bottom by ROW_PAD.
    assert_eq!(corner_plot.right, side_plot.right);
    assert_eq!(corner_plot.top - plain_plot.top, step * 3);
    assert_eq!(plain_plot.bottom - corner_plot.bottom, CHART_LEGEND_ROW_PAD);
}

fn combo_with_secondary_title(
    legend: Option<LegendPlace>,
    title: Option<crate::chart::AxisTitle>,
) -> Columns {
    let mut chart = Columns::plain(
        vec![
            Series {
                fill: SeriesFill::Color(DrawColor::rgb(Rgb::BLACK)),
                values: vec![Some(decimal("40")), Some(decimal("45"))],
                name: Some("Bars".into()),
                labels: SeriesLabels::Hidden,
            },
            Series {
                fill: SeriesFill::Color(DrawColor::rgb(Rgb::BLACK)),
                values: vec![Some(decimal("2")), Some(decimal("9"))],
                name: Some("Rate".into()),
                labels: SeriesLabels::Hidden,
            },
        ],
        2,
        ChartGroup::Combo {
            gap: 150,
            overlap: 0,
            stacking: BarStacking::Clustered,
            bar_count: 1,
            second: crate::chart::ComboSecond::Lines {
                looks: vec![plain_look()],
                stacking: BarStacking::Clustered,
                extras: None,
            },
            bars_on_secondary: false,
        },
        None,
    );
    chart.category_names = Some(vec!["Q1".into(), "Q2".into()]);
    chart.legend = legend;
    chart.secondary_axis = Some(Box::new(SecondaryValueAxis {
        scale: SetScale::default(),
        format: LabelFormat::all_digits(),
        label_size: chart.value_label_size,
        font: FontRef::MinorLatin,
        style: crate::chart::AxisTextStyle::default(),
        label_fill: None,
        line: ShapeLook::plain(Geometry::Line, None, None),
        ticks: crate::chart::AxisTicks::NONE,
        labels_hidden: false,
        display_units: None,
        title,
        unit_label: None,
        gridlines: None,
        category_crossing: crate::chart::CategoryCrossing::AutoZero,
    }));
    chart
}

fn secondary_title(
    lines: &[&str],
    upward: bool,
    corner: Option<crate::chart::LayoutCorner>,
) -> crate::chart::AxisTitle {
    use crate::chart::AxisTitleTurn;
    crate::chart::AxisTitle {
        size: half_points(20),
        text: crate::chart::TitleText {
            kern: 0,
            lines: lines.iter().map(|s| (*s).into()).collect(),
            font: FontRef::Name("Calibri".into()),
            complex: crate::chart::ComplexText::default(),
            bold: false,
            italic: false,
            caps: crate::chart::TextCaps::None,
            fill: None,
            styled_lines: None,
        },
        corner,
        turn: Some(if upward {
            AxisTitleTurn::Upward
        } else {
            AxisTitleTurn::Downward
        }),
        along: crate::chart::TitleAlong::Middle,
        overlay: false,
    }
}

fn rotated_xs(items: &[Item]) -> Vec<(Length, bool)> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) => {
                let turn = run.turn?;
                let first = run.glyphs.first()?;
                Some((first.x, turn.yx < 0))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn places_secondary_value_axis_title_upward_and_downward() {
    use crate::params::CHART_AXIS_TITLE_GAP;

    let frame = axis_title_frame();
    let plain = combo_with_secondary_title(None, None);
    let up_two = combo_with_secondary_title(
        None,
        Some(secondary_title(&["First", "Second"], true, None)),
    );
    let down_two = combo_with_secondary_title(
        None,
        Some(secondary_title(&["First", "Second"], false, None)),
    );

    let mut out = None;
    crate::layout::testing::with_layout_of(
        &crate::layout::testing::Fake,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let axis = ValueAxis::of(&plain).unwrap();
            let p_plain = layout.font_line_plot(&plain, &axis, frame).unwrap();
            let p_up = layout.font_line_plot(&up_two, &axis, frame).unwrap();
            let p_down = layout.font_line_plot(&down_two, &axis, frame).unwrap();
            let (up_items, _) = layout.columns(&up_two, frame).unwrap();
            let (down_items, _) = layout.columns(&down_two, frame).unwrap();
            out = Some((
                p_plain,
                p_up,
                p_down,
                rotated_xs(&up_items),
                rotated_xs(&down_items),
            ));
        },
    );

    let (p_plain, p_up, p_down, up_xs, down_xs) = out.unwrap();
    assert_eq!(p_up.right, p_down.right);
    assert!(p_plain.right - p_up.right > CHART_AXIS_TITLE_GAP);
    assert_eq!(up_xs.len(), 2);
    assert_eq!(down_xs.len(), 2);
    assert!(up_xs[0].1 && up_xs[1].1 && up_xs[0].0 < up_xs[1].0);
    assert!(!down_xs[0].1 && !down_xs[1].1 && down_xs[0].0 > down_xs[1].0);
}

#[test]
fn keeps_right_legend_outside_secondary_axis_title_and_places_manual_corner() {
    use crate::chart::LayoutCorner;

    let frame = axis_title_frame();
    let plain_leg = combo_with_secondary_title(Some(LegendPlace::Right), None);
    let titled_leg = combo_with_secondary_title(
        Some(LegendPlace::Right),
        Some(secondary_title(&["Rate"], true, None)),
    );
    let manual = combo_with_secondary_title(
        None,
        Some(secondary_title(
            &["Rate"],
            true,
            Some(LayoutCorner::edge(decimal("0.88"), decimal("0.25"))),
        )),
    );

    let mut out = None;
    crate::layout::testing::with_layout_of(
        &crate::layout::testing::Fake,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let axis = ValueAxis::of(&plain_leg).unwrap();
            let p_leg_plain = layout.font_line_plot(&plain_leg, &axis, frame).unwrap();
            let p_leg_titled = layout.font_line_plot(&titled_leg, &axis, frame).unwrap();
            let (leg_plain_items, _) = layout.columns(&plain_leg, frame).unwrap();
            let (leg_titled_items, _) = layout.columns(&titled_leg, frame).unwrap();
            let (manual_items, _) = layout.columns(&manual, frame).unwrap();
            let legend_x = |items: &[Item]| -> Length {
                items
                    .iter()
                    .filter_map(|item| match item {
                        Item::Glyphs(run) if run.turn.is_none() => {
                            let first = run.glyphs.first()?;
                            (first.x > p_leg_plain.right).then_some(first.x)
                        }
                        _ => None,
                    })
                    .max()
                    .unwrap()
            };
            out = Some((
                p_leg_plain.right,
                p_leg_titled.right,
                legend_x(&leg_plain_items),
                legend_x(&leg_titled_items),
                rotated_xs(&manual_items),
            ));
        },
    );

    let (r_plain, r_titled, leg_plain, leg_titled, manual_xs) = out.unwrap();
    assert!(r_titled < r_plain);
    assert_eq!(leg_titled, leg_plain);
    assert_eq!(manual_xs.len(), 1);
    assert!(manual_xs[0].1);
}

#[test]
fn gives_chart_rectangles_as_paths_of_the_same_outline() {
    let rect = f_office_paint::Rect {
        x: points(10),
        y: points(20),
        width: points(30),
        height: points(1),
        color: Rgb::BLACK,
    };
    let group = Item::Group(f_office_paint::Group::new(vec![Item::Rect(rect.clone())]));
    let device = crate::grid::Device::per_inch(600).unwrap();
    let placed = super::written(
        vec![Item::Rect(rect.clone()), group],
        &super::ChartWriter {
            device: &device,
            width: &|_, _| None,
        },
    );
    let commands = super::rect_commands(&rect).unwrap();
    let is_path = |item: &Item| matches!(item, Item::Path(path) if path.commands == commands && path.color == Rgb::BLACK);
    let [first, Item::Group(group)] = placed.as_slice() else {
        panic!("{placed:?}");
    };
    assert!(is_path(first) && group.items.iter().all(is_path));
}

#[test]
fn moves_the_text_of_a_chart_by_the_offset_of_a_text_object() {
    let diagonal = f_office_paint::Turn {
        xx: 1,
        yx: -1,
        xy: 1,
        yy: 1,
    };
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let props = super::chart_props(&columns(219, -27), points(9));
            let text = layout.chart_text(&props, "Mm").unwrap();
            let items = text.into_items(points(400), points(50), Rgb::BLACK);
            let [Item::Glyphs(level)] = &items.unwrap()[..] else {
                panic!("one run");
            };
            let mut outlined = level.clone();
            outlined.turn = Some(diagonal);
            let object = crate::grid::TextObject::of(&layout.device);
            let moved = object.written_start_of(points(400)) - points(400);
            let items = vec![Item::Glyphs(level.clone()), Item::Glyphs(outlined.clone())];
            let written = super::written(
                items,
                &super::ChartWriter {
                    device: &layout.device,
                    width: &|font, glyph| layout.shaper.plain_written_width(font, glyph),
                },
            );
            let [Item::Glyphs(now), Item::Glyphs(kept)] = &written[..] else {
                panic!("two runs");
            };
            // The level run moves as its start does, with its glyphs on whole dots from there.
            // The diagonal one is drawn as outlines and stays.
            for (after, before) in now.glyphs.iter().zip(&level.glyphs) {
                let along = layout.device.snap(before.x - level.glyphs[0].x);
                // The writer's corrections are whole thousandths of the em.
                let off = after.x - (points(400) + moved + along);
                assert!(
                    off.units().abs() * 1_000 <= level.size.units() * 3,
                    "{off:?}"
                );
            }
            assert_eq!(kept.glyphs[0].x, outlined.glyphs[0].x);
        },
    );
}

#[test]
fn takes_half_a_line_at_the_top_for_value_labels_only() {
    let lines = super::LabelLines {
        size: points(20),
        line: points(24),
        top: points(18),
        dot_top: points(18),
        single_top: points(18),
        single_line: points(24),
        taller_line: points(24),
    };
    let sides = |left_values| SideLines {
        left: Some(lines),
        below: lines,
        left_values,
    };
    assert_eq!(sides(true).untitled_edge(), points(17));
    assert_eq!(sides(true).value_half_line(), points(12));
    // The category labels of horizontal bars lie beside the plot area.
    assert_eq!(sides(false).untitled_edge(), points(11));
    assert_eq!(sides(false).value_half_line(), Length::ZERO);
}

#[test]
fn measures_labels_at_the_size_as_written() {
    // 8.75 pt lies between the half points 8.5 and 9.
    let size = Length::from_units(875 * (Length::UNITS_PER_POINT / 100));
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let mut width = |size: Length| {
                let chart = Columns {
                    label_size: size,
                    ..columns(219, -27)
                };
                let props = super::category_props(&chart, chart.label_size);
                let lines = layout.label_lines(&chart).unwrap();
                assert_eq!(lines.size, size);
                layout.chart_text(&props, "Mmmm").unwrap().width()
            };
            let (below, own, above) = (width(half_points(17)), width(size), width(points(9)));
            assert!(below < own && own < above, "{below:?} {own:?} {above:?}");
        },
    );
}

#[test]
fn sizes_chart_title_at_sub_half_point_exact_length() {
    use crate::chart::TitleText;

    let exact_14_4 = Length::from_units(1440 * 254);
    let make = |size: Length| Title {
        lines: 1,
        size,
        font: FontRef::MinorLatin,
        text: Some(TitleText {
            kern: 0,
            lines: vec!["Results".into()],
            font: FontRef::MinorLatin,
            complex: crate::chart::ComplexText::default(),
            bold: true,
            italic: false,
            caps: crate::chart::TextCaps::None,
            fill: None,
            styled_lines: None,
        }),
        corner: None,
        overlay: false,
    };
    let t14 = make(half_points(28));
    let t14_4 = make(exact_14_4);
    let t14_5 = make(half_points(29));
    let frame = axis_title_frame();

    let mut out = None;
    crate::layout::testing::with_layout_of(
        &crate::layout::testing::Fake,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let items = layout.chart_title(&t14_4, frame).unwrap();
            let Item::Glyphs(run) = &items[0] else {
                panic!("expected glyph run for exact-sized title");
            };
            let h14 = layout.title_block_height(&t14, &t14.font, frame).unwrap();
            let h14_4 = layout
                .title_block_height(&t14_4, &t14_4.font, frame)
                .unwrap();
            let h14_5 = layout
                .title_block_height(&t14_5, &t14_5.font, frame)
                .unwrap();
            out = Some((run.size, h14, h14_4, h14_5));
        },
    );

    let (drawn_size, h14, h14_4, h14_5) = out.unwrap();
    assert_eq!(drawn_size, exact_14_4);
    assert!(h14 < h14_4 && h14_4 < h14_5);
}

fn multilevel_base_chart() -> (Columns, crate::chart::CategoryLevels) {
    let inner = ["Q1", "Q2", "Q3", "Q4", "Q1", "Q2"];
    let mut base = columns(219, -27);
    base.legend = None;
    base.title = None;
    base.axis = ShapeLook::plain(
        Geometry::Line,
        None,
        Some((Rgb::from_hex("D9D9D9").unwrap(), points(1))),
    );
    base.categories = 6;
    base.series.truncate(1);
    base.series[0].values = [10, 20, 30, 40, 50, 60]
        .into_iter()
        .map(|n| Some(decimal(&n.to_string())))
        .collect();
    base.category_names = Some(inner.iter().map(|&s| s.to_owned()).collect());
    let two_lvl = crate::chart::CategoryLevels {
        levels: vec![
            inner.iter().map(|&s| Some(s.to_owned())).collect(),
            vec![
                Some("2024".into()),
                None,
                Some("2025".into()),
                None,
                Some("2026".into()),
                None,
            ],
        ],
        flattened: false,
    };
    (base, two_lvl)
}

fn vertical_divider_heights(items: &[Item], y_top: Length) -> Vec<Length> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Rect(rect)
                if rect.y >= y_top - Length::from_units(15_000)
                    && rect.width <= points(1)
                    && rect.height > Length::from_units(100_000) =>
            {
                Some(rect.height)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn lays_out_multilevel_vertical_and_flattened_categories() {
    use crate::chart::CategoryLevels;

    let (base, two_lvl) = multilevel_base_chart();
    let mut col2 = base.clone();
    col2.category_levels = Some(two_lvl.clone());
    let mut col_flat = base.clone();
    col_flat.category_levels = Some(CategoryLevels {
        flattened: true,
        ..two_lvl.clone()
    });
    let mut col3 = base.clone();
    col3.category_levels = Some(CategoryLevels {
        levels: vec![
            two_lvl.levels[0].clone(),
            vec![
                Some("H1".into()),
                None,
                Some("H2".into()),
                None,
                Some("H1".into()),
                None,
            ],
            vec![Some("Y1".into()), None, None, None, Some("Y2".into()), None],
        ],
        flattened: false,
    });

    let frame = axis_title_frame();
    let mut out = None;
    crate::layout::testing::with_layout_of(
        &crate::layout::testing::Fake,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let axis = ValueAxis::of(&base).unwrap();
            let p_base = layout.font_line_plot(&base, &axis, frame).unwrap();
            let p_col2 = layout.font_line_plot(&col2, &axis, frame).unwrap();
            let p_flat = layout.font_line_plot(&col_flat, &axis, frame).unwrap();
            let p_col3 = layout.font_line_plot(&col3, &axis, frame).unwrap();
            let (items2, parts2) = layout.columns(&col2, frame).unwrap();
            let (items_flat, parts_flat) = layout.columns(&col_flat, frame).unwrap();
            let (items3, _) = layout.columns(&col3, frame).unwrap();
            out = Some((
                (p_base.bottom, p_col2.bottom, p_flat.bottom, p_col3.bottom),
                (parts2.axes_and_legend, parts_flat.axes_and_legend),
                vertical_divider_heights(&items2, p_col2.bottom),
                vertical_divider_heights(&items_flat, p_flat.bottom),
                vertical_divider_heights(&items3, p_col3.bottom),
            ));
        },
    );

    let ((b_base, b_col2, b_flat, b_col3), (ok2, ok_flat), div2, div_flat, div3) = out.unwrap();
    assert!(ok2 && ok_flat && b_col3 < b_col2 && b_col2 < b_flat && b_flat < b_base);
    assert_eq!((div2.len(), div_flat.len(), div3.len()), (4, 0, 4));
    assert!(div3.iter().max() > div3.iter().min());
}

#[test]
fn lays_out_multilevel_horizontal_bar_categories() {
    use crate::quirks::ChartHorizontalBars;

    let (mut bar_base, two_lvl) = multilevel_base_chart();
    bar_base.group = ChartGroup::Bars {
        gap: 150,
        overlap: 0,
        stacking: crate::chart::BarStacking::Clustered,
    };
    let mut bar_ml = bar_base.clone();
    bar_ml.category_levels = Some(two_lvl);

    let frame = axis_title_frame();
    let mut out = None;
    crate::layout::testing::with_layout_of(
        &crate::layout::testing::Fake,
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartHorizontalBars::Turned)
        },
        |layout| {
            let (base_items, _) = layout.columns(&bar_base, frame).unwrap();
            let (ml_items, ml_parts) = layout.columns(&bar_ml, frame).unwrap();
            let turned: Vec<String> = ml_items
                .iter()
                .filter_map(|item| match item {
                    Item::Glyphs(run) if run.turn.is_some() => Some(run.text.clone()),
                    _ => None,
                })
                .collect();
            let plot_left = |items: &[Item]| {
                items
                    .iter()
                    .filter_map(|item| match item {
                        Item::Rect(r)
                            if r.width > Length::from_units(50_000)
                                && r.height > Length::from_units(50_000) =>
                        {
                            Some(r.x)
                        }
                        _ => None,
                    })
                    .min()
                    .unwrap()
            };
            let zero_y = |items: &[Item]| {
                items
                    .iter()
                    .filter_map(|item| match item {
                        Item::Glyphs(run) if run.turn.is_none() && run.text == "0" => {
                            Some(run.glyphs.first()?.y)
                        }
                        _ => None,
                    })
                    .max()
                    .unwrap()
            };
            out = Some((
                ml_parts.axes_and_legend,
                turned,
                (plot_left(&base_items), plot_left(&ml_items)),
                (zero_y(&base_items), zero_y(&ml_items)),
            ));
        },
    );

    let (ok_bar, turned, (left_base, left_ml), (tick_base, tick_ml)) = out.unwrap();
    assert!(ok_bar && left_ml > left_base);
    assert_eq!(tick_ml, tick_base);
    assert_eq!(turned, vec!["2024", "2025", "2026"]);
}

#[test]
fn paints_bar_and_legend_pattern_fills_aligned_to_global_six_point_grid() {
    use crate::params::PATTERN_CELL;
    use f_office_drawingml::pattern::{PatternFill, PatternPreset};

    let black = DrawColor::rgb(Rgb::BLACK);
    let white = DrawColor::rgb(Rgb::WHITE);
    let mut chart = columns(219, -27);
    chart.title = None;
    chart.legend = Some(LegendPlace::Bottom);
    chart.category_names = Some((0..chart.categories).map(|i| format!("C{i}")).collect());
    chart.series.truncate(1);
    chart.series[0].name = Some("Stripes".into());
    chart.series[0].fill =
        SeriesFill::Pattern(PatternFill::new(PatternPreset::NarHorz, black, white));
    let frame = axis_title_frame();
    let mut tilings = Vec::new();
    crate::layout::testing::with_layout_of(
        &crate::layout::testing::Fake,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let (items, parts) = layout.columns(&chart, frame).unwrap();
            assert!(parts.axes_and_legend);
            tilings.extend(items.into_iter().filter_map(|item| match item {
                Item::Tiling(tiling) => Some(tiling),
                _ => None,
            }));
        },
    );
    // The bars and the legend key each fill their box with copies of one picture, one copy on
    // each square of 8 cells from the page's top left corner.
    assert!(tilings.len() >= 3);
    for tiling in &tilings {
        assert_eq!((tiling.x, tiling.y), (Length::ZERO, Length::ZERO));
        assert_eq!(
            (tiling.width, tiling.height),
            (PATTERN_CELL * 8, PATTERN_CELL * 8)
        );
        assert_eq!(tiling.image, tilings[0].image);
        assert!(tiling.turn.is_none());
    }
}

#[test]
fn lays_out_stacked_3d_columns_with_reversed_side_legend_centered_labels_walls_and_h_percent() {
    use crate::chart::{ColumnView, DataLabelPosition, WallLook};
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let gray = DrawColor::rgb(Rgb {
        r: 192,
        g: 192,
        b: 192,
    });
    let line = ShapeLook::plain(
        Geometry::Line,
        None,
        Some((
            Rgb {
                r: 128,
                g: 128,
                b: 128,
            },
            points(1),
        )),
    );
    let walls = Box::new([
        WallLook {
            fill: Some(gray.clone()),
            line: Some(line.clone()),
            default_line: false,
        },
        WallLook {
            fill: Some(gray.clone()),
            line: Some(line.clone()),
            default_line: false,
        },
        WallLook {
            fill: Some(gray),
            line: Some(line),
            default_line: false,
        },
    ]);
    let mut chart = three_reds(ChartGroup::Columns3D {
        horizontal: false,
        gap: 150,
        gap_depth: 0,
        stacking: BarStacking::Stacked,
        depth_series: false,
        view: ColumnView {
            tilt: 15,
            turn: 20,
            depth: 100,
            height_percent: Some(48),
            perspective: None,
        },
        walls,
        shapes: Vec::new(),
    });
    chart.legend = Some(LegendPlace::Right);
    chart.series[0].name = Some("Alpha".into());
    chart.series[1].name = Some("Beta".into());
    chart.series[0].values = vec![Some(decimal("40")), Some(decimal("20"))];
    chart.series[1].values = vec![Some(decimal("0")), Some(decimal("30"))];
    chart.series.truncate(2);
    chart.categories = 2;
    chart.category_names = Some(vec!["Q1".into(), "Q2".into()]);
    chart.series[0].labels =
        SeriesLabels::Values(Box::new(pie_value_label(DataLabelPosition::Default)));
    chart.series[1].labels =
        SeriesLabels::Values(Box::new(pie_value_label(DataLabelPosition::Default)));
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let mut out = None;
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(crate::quirks::ChartDataLabels::OuterEnd)
        },
        |layout| out = layout.columns(&chart, frame),
    );
    let (items, parts) = out.unwrap();
    assert!(parts.axes_and_legend && parts.data_labels);
    let Item::Image(img) = &items[0] else {
        panic!("expected 3-D column picture item");
    };
    // hPercent=48 makes the picture wider than half its width (squatter than auto-height).
    assert!(img.height.units() * 2 < img.width.units() + points(40).units());
    // Right legend is reversed for stacked 3-D columns: "Beta" stands above "Alpha".
    let (_, alpha_y) = rightmost_text_center(&items, "Alpha");
    let (_, beta_y) = rightmost_text_center(&items, "Beta");
    assert!(beta_y < alpha_y);
    // Data label "30" (upper segment 20..50) stands above "20" (lower segment 0..20).
    let (_, y20) = rightmost_text_center(&items, "20");
    let (_, y30) = rightmost_text_center(&items, "30");
    assert!(y30 < y20);
}

/// The items of a chart of three series of 3-D columns, or bars when `horizontal`, of `shape` in a
/// view with `perspective`, the last series with the fill `fill`; `None` when it is left out.
fn columns_3d_with_fill(
    fill: SeriesFill,
    (horizontal, shape, perspective): (bool, crate::chart::BarShape, Option<i64>),
) -> Option<Vec<Item>> {
    use crate::chart::{ColumnView, WallLook};
    let mut chart = three_reds(ChartGroup::Columns3D {
        horizontal,
        gap: 150,
        gap_depth: 150,
        stacking: BarStacking::Clustered,
        depth_series: false,
        view: ColumnView {
            tilt: 15,
            turn: 20,
            depth: 100,
            height_percent: None,
            perspective,
        },
        walls: Box::new([
            WallLook::default(),
            WallLook::default(),
            WallLook::default(),
        ]),
        shapes: vec![shape; 3],
    });
    chart.series[2].fill = fill;
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let mut out = None;
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(crate::quirks::TranslucentPaint::Layered)
        },
        |layout| out = layout.columns(&chart, frame),
    );
    out.map(|(items, _)| items)
}

#[test]
fn draws_a_gradient_on_the_upright_boxes_of_a_right_angle_view_only() {
    use crate::chart::BarShape;
    let gradient = || SeriesFill::Gradient(upward_gradient());
    let items = columns_3d_with_fill(gradient(), (false, BarShape::Box, None)).unwrap();
    let Item::Image(picture) = &items[0] else {
        panic!("expected the picture of the columns");
    };
    let drawn = f_office_effects::draw(&picture.image.load_bytes().unwrap(), u64::MAX).unwrap();
    // The rows of the fronts' brightest red, green and blue: the gradient runs upward.
    let row_of = |channel: usize| {
        let at = (drawn.pixels.as_chunks::<4>().0.iter())
            .position(|pixel| {
                pixel[3] == 255 && (0..3).all(|c| (pixel[c] > 230) == (c == channel)) && {
                    pixel[(channel + 1) % 3] < 60 && pixel[(channel + 2) % 3] < 60
                }
            })
            .unwrap();
        at / usize::try_from(drawn.width).unwrap()
    };
    assert!(row_of(2) < row_of(1) && row_of(1) < row_of(0));
    for form in [
        (true, BarShape::Box, None),
        (false, BarShape::Cylinder, None),
        (false, BarShape::Box, Some(30)),
    ] {
        assert!(columns_3d_with_fill(gradient(), form).is_none());
        let plain = SeriesFill::Color(DrawColor::rgb(Rgb { r: 9, g: 0, b: 0 }));
        assert!(columns_3d_with_fill(plain, form).is_some());
    }
}

/// The picture of three series of upright 3-D boxes over two categories, in rows when `rows`, with
/// gaps of `gap` percent between the columns the outline `floor` of the
/// floor and the outline `outline` of the last series.
fn picture_of_3d_columns(
    rows: bool,
    gap: i64,
    (floor, outline): (Option<ShapeLook>, Option<ShapeLook>),
) -> f_office_paint::ImageItem {
    use crate::chart::{ColumnView, WallLook};
    let floor = WallLook {
        line: floor,
        ..WallLook::default()
    };
    let mut chart = three_reds(ChartGroup::Columns3D {
        horizontal: false,
        gap,
        gap_depth: 150,
        stacking: BarStacking::Clustered,
        depth_series: rows,
        view: ColumnView {
            tilt: 15,
            turn: 20,
            depth: 100,
            height_percent: None,
            perspective: None,
        },
        walls: Box::new([floor, WallLook::default(), WallLook::default()]),
        shapes: Vec::new(),
    });
    chart.series_outlines = vec![None, None, outline];
    let (items, _) = font_line_items(&chart);
    let Some(Item::Image(picture)) = items.into_iter().next() else {
        panic!("expected the picture of the columns");
    };
    picture
}

#[test]
fn rows_of_3d_columns_are_as_deep_whatever_the_gap_between_the_columns() {
    let figure = |rows, gap| {
        let picture = picture_of_3d_columns(rows, gap, (None, None));
        (picture.width, picture.height)
    };
    assert_eq!(figure(true, 50), figure(true, 300));
    // Clustered columns are as deep as they are wide, so a wider gap makes a flatter figure.
    assert_ne!(figure(false, 50), figure(false, 300));
}

#[test]
fn boxes_of_a_right_angle_view_keep_the_opacity_of_their_fill() {
    use crate::chart::BarShape;
    let xml = format!(
        r#"<a:solidFill xmlns:a="{}"><a:srgbClr val="00C800"><a:alpha val="50000"/></a:srgbClr></a:solidFill>"#,
        crate::ns::A
    );
    let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
    let color = DrawColor::read(&doc, doc.root().unwrap(), &mut Warnings::new()).unwrap();
    let clear = || SeriesFill::Color(color.clone());
    let alphas = |form| {
        let items = columns_3d_with_fill(clear(), form).unwrap();
        let Item::Image(picture) = &items[0] else {
            panic!("expected the picture of the columns");
        };
        let drawn = f_office_effects::draw(&picture.image.load_bytes().unwrap(), u64::MAX);
        let pixels = drawn.unwrap().pixels;
        (pixels.as_chunks::<4>().0.iter())
            .filter(|pixel| pixel[1] > 150 && pixel[0] < 10 && pixel[3] == 128)
            .count()
    };
    assert!(alphas((false, BarShape::Box, None)) > 1_000);
    assert!(alphas((true, BarShape::Box, None)) > 1_000);
    // Other shapes and boxes in perspective are opaque.
    assert_eq!(alphas((false, BarShape::Cylinder, None)), 0);
    assert_eq!(alphas((false, BarShape::Box, Some(30))), 0);
}

#[test]
fn draws_the_outline_of_a_series_of_3d_columns_at_least_a_point_wide() {
    let green = Rgb { r: 0, g: 255, b: 0 };
    let drawn = |width| {
        let outline = ShapeLook::plain(Geometry::Line, None, Some((green, width)));
        let picture = picture_of_3d_columns(false, 150, (None, Some(outline)));
        f_office_effects::draw(&picture.image.load_bytes().unwrap(), u64::MAX)
            .unwrap()
            .pixels
    };
    let greens = |pixels: &[u8]| {
        (pixels.as_chunks::<4>().0.iter())
            .filter(|pixel| **pixel == [0, 255, 0, 255])
            .count()
    };
    let point = drawn(points(1));
    assert!(greens(&point) > 1_000);
    assert_eq!(drawn(points(1).div_toward_zero(4)), point);
    assert!(greens(&drawn(points(3))) > 2 * greens(&point));
}

#[test]
fn draws_3d_columns_whose_floor_line_has_no_style_in_the_theme() {
    let bare = ShapeLook::plain(Geometry::Line, None, None);
    let without = picture_of_3d_columns(false, 150, (None, None));
    let picture = picture_of_3d_columns(false, 150, (Some(bare), None));
    assert_eq!(picture.image.load_bytes(), without.image.load_bytes());
}

/// Returns `(item_index, rect)` for every filled rectangle in `items` matching `color`.
fn rects_of_color(items: &[Item], color: Rgb) -> Vec<(usize, &f_office_paint::Rect)> {
    items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| match item {
            Item::Rect(r) if r.color == color => Some((idx, r)),
            _ => None,
        })
        .collect()
}

/// Builds a two-series line chart with both `drop_lines` (blue) and `hi_low_lines` (red).
fn line_extras_chart(
    stacking: crate::chart::BarStacking,
    [v0, v1]: [Vec<Option<Decimal>>; 2],
    (blue, red): (Rgb, Rgb),
) -> Columns {
    use crate::chart::LineExtras;
    use f_office_drawingml::shape::{Geometry, ShapeLook};
    let mut chart = named_columns();
    chart.title = None;
    chart.legend = None;
    chart.categories = v0.len();
    chart.category_names = Some((1..=chart.categories).map(|i| format!("Q{i}")).collect());
    chart.series[0].values = v0;
    chart.series[1].values = v1;
    chart.group = ChartGroup::Lines {
        looks: vec![plain_look(); 2],
        stacking,
        extras: Some(Box::new(LineExtras {
            drop_lines: Some(ShapeLook::plain(
                Geometry::Line,
                None,
                Some((blue, points(1))),
            )),
            hi_low_lines: Some(ShapeLook::plain(
                Geometry::Line,
                None,
                Some((red, points(3))),
            )),
            up_down_bars: None,
        })),
        secondary: None,
    };
    chart
}

#[test]
fn draws_drop_and_hi_low_lines_with_crossing_spans_blank_skip_and_z_order() {
    let blue = Rgb {
        r: 0x2F,
        g: 0x55,
        b: 0x97,
    };
    let red = Rgb {
        r: 0xC0,
        g: 0x00,
        b: 0x00,
    };
    // cat 0: (-20, +35) spans both sides of 0; cat 1: (+40, None) skips hiLow; cat 2: (-30, -10).
    let chart = line_extras_chart(
        crate::chart::BarStacking::Clustered,
        [
            vec![
                Some(decimal("-20")),
                Some(decimal("40")),
                Some(decimal("-30")),
            ],
            vec![Some(decimal("35")), None, Some(decimal("-10"))],
        ],
        (blue, red),
    );
    let (items, _) = font_line_items(&chart);
    let last_series = items
        .iter()
        .rposition(|item| matches!(item, Item::Path(_)))
        .expect("series line paths");
    let drops = rects_of_color(&items, blue);
    let hi_lows = rects_of_color(&items, red);
    assert_eq!((drops.len(), hi_lows.len()), (3, 2));
    assert!(drops.iter().all(|(idx, _)| *idx > last_series));
    assert!(hi_lows.iter().all(|(idx, _)| *idx > drops[2].0));
    // Cat 0 mixed signs: drop and hiLow share exact min..max span.
    assert_eq!(
        (drops[0].1.y, drops[0].1.height),
        (hi_lows[0].1.y, hi_lows[0].1.height)
    );
    // Cat 2 both negative: drop reaches crossing (0) above hiLow and shares the bottom (-30).
    assert!(drops[2].1.y < hi_lows[1].1.y);
    assert_eq!(
        drops[2].1.y + drops[2].1.height,
        hi_lows[1].1.y + hi_lows[1].1.height
    );
}

#[test]
fn draws_stacked_line_drop_and_hi_low_lines() {
    let blue = Rgb {
        r: 0x2F,
        g: 0x55,
        b: 0x97,
    };
    let red = Rgb {
        r: 0xC0,
        g: 0x00,
        b: 0x00,
    };
    let chart = line_extras_chart(
        crate::chart::BarStacking::Stacked,
        [
            vec![Some(decimal("10")), Some(decimal("20"))],
            vec![Some(decimal("15")), Some(decimal("25"))],
        ],
        (blue, red),
    );
    let (items, _) = font_line_items(&chart);
    let drops = rects_of_color(&items, blue);
    let hi_lows = rects_of_color(&items, red);
    assert_eq!((drops.len(), hi_lows.len()), (2, 2));
    // Stacked drop line starts at cumulative top (25 and 45) and extends down to 0, while hiLow
    // spans 10..25 and 20..45 (same top, strictly shorter height).
    for i in 0..2 {
        assert_eq!(drops[i].1.y, hi_lows[i].1.y);
        assert!(drops[i].1.height > hi_lows[i].1.height);
    }
}

#[test]
fn stacks_a_category_without_any_value_at_zero() {
    use crate::chart::BarStacking;

    let values = || vec![Some(decimal("15")), None, Some(decimal("20")), None];
    for stacking in [BarStacking::Stacked, BarStacking::PercentStacked] {
        let chart = line_extras_chart(stacking, [values(), values()], (Rgb::BLACK, Rgb::BLACK));
        for line in super::bars::stacked_line_values(&chart).unwrap() {
            assert_eq!((line[1], line[3]), (Some(decimal("0")), Some(decimal("0"))));
        }
    }
}

#[test]
fn turns_labels_away_only_from_an_axis_that_the_file_puts_at_the_end() {
    use crate::chart::CategoryCrossing;

    let below = [decimal("-7"), decimal("-2")];
    let mut axis = ValueAxis::over(below.into_iter(), SetScale::default(), 10).unwrap();
    assert!(axis.crossing_at_end());
    let mut chart = columns(219, -27);
    for (crossing, away) in [
        (None, false),
        (Some(CategoryCrossing::AutoZero), false),
        (Some(CategoryCrossing::At(decimal("0"))), false),
        (Some(CategoryCrossing::Max), true),
    ] {
        chart.category_crossing = crossing;
        assert_eq!(super::turns_away_at_end(&chart, &axis), away);
        assert_eq!(super::category_labels_above(&chart, &axis), away);
    }
    // A reversed axis has its lowest value at the top, and the labels stand beside it.
    chart.category_crossing = Some(CategoryCrossing::AutoZero);
    (axis.reversed, axis.crossing) = (true, axis.low);
    assert!(super::turns_away_at_end(&chart, &axis));
}

#[test]
fn stops_stacked_and_percent_stacked_lines_at_shorter_series_length() {
    use crate::chart::BarStacking;

    let stacked_chart = line_extras_chart(
        BarStacking::Stacked,
        [
            vec![
                Some(decimal("15")),
                Some(decimal("25")),
                Some(decimal("20")),
                Some(decimal("30")),
            ],
            vec![Some(decimal("20")), Some(decimal("15"))],
        ],
        (Rgb::BLACK, Rgb::BLACK),
    );
    let stacked = super::bars::stacked_line_values(&stacked_chart).unwrap();
    assert_eq!(
        stacked[0],
        vec![
            Some(decimal("15")),
            Some(decimal("25")),
            Some(decimal("20")),
            Some(decimal("30")),
        ]
    );
    assert_eq!(
        stacked[1],
        vec![Some(decimal("35")), Some(decimal("40")), None, None]
    );

    let pct_chart = line_extras_chart(
        BarStacking::PercentStacked,
        [
            vec![
                Some(decimal("20")),
                Some(decimal("40")),
                Some(decimal("30")),
                Some(decimal("50")),
            ],
            vec![Some(decimal("20")), Some(decimal("40"))],
        ],
        (Rgb::BLACK, Rgb::BLACK),
    );
    let pct = super::bars::stacked_line_values(&pct_chart).unwrap();
    assert_eq!(
        pct[0],
        vec![
            Some(decimal("0.5")),
            Some(decimal("0.5")),
            Some(decimal("1")),
            Some(decimal("1")),
        ]
    );
    assert_eq!(
        pct[1],
        vec![Some(decimal("1")), Some(decimal("1")), None, None]
    );
}

#[test]
fn wraps_and_truncates_vertical_category_labels_on_manual_and_auto_plots() {
    use super::categories::CategoryForm;
    use crate::chart::{CategoryRotation, LegendPlace};
    use f_office_paint::Item;

    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let manual_plot = Edges {
        left: points(43),
        top: points(15),
        right: points(414),
        bottom: points(166),
    };
    let names = [
        "Short",
        "Tanger-Tetouan-Al Hoceima",
        "Grand Casablanca-Settat",
        "Very Long Category Label With Many Separate Words Here",
        "Alpha-Beta-Gamma-Delta Region",
        "Superlongunbreakablecategorywordwithoutspaces",
    ];
    let mut manual = manual_category_columns(true, "0.60", &names);
    manual.axis_forms.category_rotation = CategoryRotation::Vertical;
    manual.legend = Some(LegendPlace::Bottom);

    let mut auto = manual.clone();
    auto.plot_place = PlotPlace::Automatic;
    auto.legend = None;
    auto.category_names = Some(vec![
        "Short".into(),
        "Very Long Automatic Plot Area Category Label With Many Separate Words Here".into(),
        "Superlongunbreakablecategorywordwithoutanyspacesorhyphensatall".into(),
        "Mid".into(),
    ]);
    auto.categories = 4;

    let mut dense = manual.clone();
    dense.category_names = Some(
        (0..35)
            .map(|i| format!("{i} Regional Transport Event Name Extra Words"))
            .collect(),
    );
    dense.categories = 35;

    let mut out = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let lines = layout.label_lines(&manual).unwrap();
            let manual_items = layout
                .category_labels(
                    &manual,
                    (manual_plot, manual_plot.bottom, frame, false),
                    lines,
                )
                .unwrap();
            let auto_form = layout
                .below_form(&auto, manual_plot.right - manual_plot.left, frame)
                .unwrap();
            let dense_items = layout
                .category_labels(
                    &dense,
                    (manual_plot, manual_plot.bottom, frame, false),
                    lines,
                )
                .unwrap();
            out = Some((lines, manual_items, auto_form, dense_items));
        },
    );
    let (lines, manual_items, auto_form, dense_items) = out.unwrap();

    // Manual inner plot wraps vertical labels instead of dropping them, stepping by single_line.
    let manual_runs: Vec<(String, Length, Length)> = manual_items
        .into_iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) => Some((run.text, run.glyphs[0].x, run.glyphs[0].y)),
            _ => None,
        })
        .collect();
    assert!(manual_runs.len() > names.len());
    let tanger_idx = manual_runs
        .iter()
        .position(|(t, _, _)| t.starts_with("Tanger"))
        .unwrap();
    assert_eq!(
        manual_runs[tanger_idx + 1].1 - manual_runs[tanger_idx].1,
        lines.single_line
    );

    // Automatic plot area wraps vertical labels taller than half the available plot height.
    assert!(matches!(auto_form.form, CategoryForm::VerticalWrapped(..)));

    // Dense 35-category manual plot caps lines per band to 1 and appends '\u{2026}'.
    let dense_texts: Vec<String> = dense_items
        .into_iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) => Some(run.text),
            _ => None,
        })
        .collect();
    assert_eq!(dense_texts.len(), 35);
    assert!(dense_texts.iter().all(|t| t.ends_with('\u{2026}')));
}

fn area_test_chart(
    stacking: crate::chart::BarStacking,
    mid_cat: bool,
    with_extras: bool,
) -> Columns {
    use crate::chart::{LegendPlace, SeriesLabels};
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let blue = Rgb {
        r: 0x44,
        g: 0x72,
        b: 0xC4,
    };
    let orange = Rgb {
        r: 0xED,
        g: 0x7D,
        b: 0x31,
    };
    let drop_gray = Rgb {
        r: 0x59,
        g: 0x59,
        b: 0x59,
    };
    let outline_navy = Rgb {
        r: 0x1F,
        g: 0x4E,
        b: 0x79,
    };
    let mut chart = three_reds(ChartGroup::Areas {
        stacking,
        mid_cat,
        outlines: if with_extras {
            vec![
                Some(ShapeLook::plain(
                    Geometry::Line,
                    None,
                    Some((outline_navy, points(2))),
                )),
                None,
            ]
        } else {
            vec![None, None]
        },
        drop_lines: with_extras.then(|| {
            Box::new(ShapeLook::plain(
                Geometry::Line,
                None,
                Some((drop_gray, points(1))),
            ))
        }),
    });
    chart.categories = 3;
    chart.category_names = Some(vec!["Jan".into(), "Feb".into(), "MarchLong".into()]);
    chart.legend = Some(LegendPlace::Bottom);
    chart.series = vec![
        Series {
            name: Some("Alpha".into()),
            fill: SeriesFill::Color(DrawColor::rgb(blue)),
            values: vec![
                Some(decimal("20")),
                Some(decimal("40")),
                Some(decimal("30")),
            ],
            labels: SeriesLabels::Hidden,
        },
        Series {
            name: Some("Beta".into()),
            fill: SeriesFill::Color(DrawColor::rgb(orange)),
            values: vec![
                Some(decimal("10")),
                Some(decimal("20")),
                Some(decimal("15")),
            ],
            labels: SeriesLabels::Hidden,
        },
    ];
    chart
}

fn max_path_x_in(items: &[Item], color: Rgb) -> Length {
    use f_office_paint::PathCommand;
    items
        .iter()
        .flat_map(|item| match item {
            Item::Group(g) => g.items.as_slice(),
            other => std::slice::from_ref(other),
        })
        .filter_map(|item| match item {
            Item::Path(p) if p.color == color => Some(&p.commands),
            _ => None,
        })
        .flatten()
        .filter_map(|cmd| match cmd {
            PathCommand::MoveTo(pt) | PathCommand::LineTo(pt) => Some(pt.x),
            _ => None,
        })
        .max()
        .unwrap_or(Length::ZERO)
}

#[test]
fn draws_area_chart_mid_cat_between_outlines_and_drop_lines() {
    use crate::chart::BarStacking;

    let blue = Rgb {
        r: 0x44,
        g: 0x72,
        b: 0xC4,
    };
    let orange = Rgb {
        r: 0xED,
        g: 0x7D,
        b: 0x31,
    };
    let drop_gray = Rgb {
        r: 0x59,
        g: 0x59,
        b: 0x59,
    };
    let outline_navy = Rgb {
        r: 0x1F,
        g: 0x4E,
        b: 0x79,
    };

    let (mid_items, _) = font_line_items(&area_test_chart(BarStacking::Clustered, true, true));
    let (bet_items, _) = font_line_items(&area_test_chart(BarStacking::Clustered, false, false));
    assert!(max_path_x_in(&mid_items, blue) > max_path_x_in(&bet_items, blue));

    let area_group = mid_items
        .iter()
        .find_map(|item| match item {
            Item::Group(g) if g.clip.is_some() => Some(g),
            _ => None,
        })
        .expect("clipped area group");
    assert!(
        area_group
            .items
            .iter()
            .any(|i| matches!(i, Item::Path(p) if p.color == outline_navy))
    );
    let drop_count = area_group
        .items
        .iter()
        .filter(|i| matches!(i, Item::Rect(r) if r.color == drop_gray))
        .count();
    assert_eq!(drop_count, 3);

    let blue_keys = mid_items
        .iter()
        .filter(|i| matches!(i, Item::Rect(r) if r.color == blue && r.width == r.height))
        .count();
    let orange_keys = mid_items
        .iter()
        .filter(|i| matches!(i, Item::Rect(r) if r.color == orange && r.width == r.height))
        .count();
    assert_eq!((blue_keys, orange_keys), (1, 1));
}

#[test]
fn draws_stacked_and_percent_area_charts_with_data_labels() {
    use crate::chart::{
        BarStacking, DataLabelParts, DataLabelPosition, DataLabelText, LabelFormat, SeriesLabels,
    };

    let mut stacked = area_test_chart(BarStacking::Stacked, true, false);
    for series in &mut stacked.series {
        series.labels = SeriesLabels::Values(Box::new(DataLabelText {
            position: DataLabelPosition::Default,
            turn: crate::chart::DataLabelTurn::None,
            size: half_points(18),
            font: FontRef::MinorLatin,
            bold: false,
            italic: false,
            caps: crate::chart::TextCaps::None,
            fill: None,
            insets: Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: Length::ZERO,
                bottom: Length::ZERO,
            },
            format: LabelFormat::all_digits(),
            parts: DataLabelParts::default(),
            show_default: true,
            point_formats: Vec::new(),
            point_overrides: Vec::new(),
            leader_lines: None,
            box_look: None,
            text_align: crate::chart::DataLabelTextAlign::default(),
            manual_size: None,
        }));
    }
    let mut stacked_items = Vec::new();
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartDataLabels::OuterEnd)
        },
        |layout| {
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(432),
                bottom: points(252),
            };
            let (items, _) = layout.columns(&stacked, frame).unwrap();
            stacked_items = items;
        },
    );
    let texts: Vec<&str> = stacked_items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) => Some(run.text.as_str()),
            _ => None,
        })
        .collect();
    for expected in ["20", "40", "30", "10", "15"] {
        assert!(texts.contains(&expected), "missing data label {expected}");
    }

    let mut pct = area_test_chart(BarStacking::PercentStacked, true, false);
    pct.value_format = LabelFormat::code("0%", crate::NumberSeparators::new('.', ',').unwrap());
    let (pct_items, _) = font_line_items(&pct);
    assert!(
        pct_items
            .iter()
            .any(|i| matches!(i, Item::Glyphs(run) if run.text == "100%"))
    );
}

#[test]
fn scales_nonzero_auto_bounds_and_explicit_bound_headroom() {
    use crate::chart::BarStacking;
    let auto = [None; 3];
    let cases: [AxisCase; 11] = [
        // 5/6 threshold boundary on positive data: <= 5/6 stays at 0, > 5/6 moves above 0.
        (&["83.33", "100"], auto, ["0", "120", "20", "0"]),
        (&["83.34", "100"], auto, ["75", "105", "5", "75"]),
        (&["88", "100"], auto, ["82", "102", "2", "82"]),
        (&["90", "100"], auto, ["84", "102", "2", "84"]),
        (&["95", "100"], auto, ["92", "101", "1", "92"]),
        (
            &["85.11", "85.40", "85.26"],
            auto,
            ["84.95", "85.45", "0.05", "84.95"],
        ),
        (&["92.14", "96.43", "97.02"], auto, ["89", "98", "1", "89"]),
        // All-negative 5/6 symmetry.
        (&["-100", "-84"], auto, ["-105", "-75", "5", "-75"]),
        (&["-100", "-83"], auto, ["-120", "0", "20", "0"]),
        // Explicit c:min headroom uses (most - set_min), and explicit c:max joins the 5/6 check.
        (
            &["60.6", "87.3"],
            [Some("50"), None, None],
            ["50", "90", "5", "50"],
        ),
        (
            &["80", "88.4"],
            [Some("50"), None, None],
            ["50", "95", "5", "50"],
        ),
    ];
    for (values, set, expected) in cases {
        assert_eq!(
            axis_of(values, set),
            expected.map(str::to_owned),
            "{values:?} {set:?}"
        );
    }
    assert_eq!(
        axis_of(&["84", "90"], [None, Some("100"), None]),
        ["75", "100", "5", "75"].map(str::to_owned)
    );

    // Stacked charts always stay anchored at 0 even when cumulative totals exceed 5/6.
    let mut stacked = three_reds(ChartGroup::Columns {
        gap: 150,
        overlap: 100,
        stacking: BarStacking::Stacked,
    });
    stacked.categories = 2;
    stacked.series = vec![
        Series {
            name: Some("S1".into()),
            fill: SeriesFill::Color(DrawColor::rgb(Rgb::BLACK)),
            values: vec![Some(decimal("50")), Some(decimal("52"))],
            labels: crate::chart::SeriesLabels::Hidden,
        },
        Series {
            name: Some("S2".into()),
            fill: SeriesFill::Color(DrawColor::rgb(Rgb::BLACK)),
            values: vec![Some(decimal("40")), Some(decimal("42"))],
            labels: crate::chart::SeriesLabels::Hidden,
        },
    ];
    let axis = ValueAxis::of(&stacked).unwrap();
    assert_eq!(
        [axis.low, axis.high, axis.unit, axis.crossing].map(all_digits),
        ["0", "100", "10", "0"].map(str::to_owned)
    );
}

#[test]
fn scales_nonzero_auto_upper_headroom_from_inner_bound() {
    let auto = [None; 3];
    let cases: [AxisCase; 8] = [
        // 407..447: low_need = 387, high_need = 447 + 0.05*(447-387) = 450.00 -> 450.
        (&["407", "425", "447"], auto, ["380", "450", "10", "380"]),
        // 407..447.1: low_need = 386.95, high_need = 450.1075 > 450 -> 460.
        (&["407", "425", "447.1"], auto, ["380", "460", "10", "380"]),
        // 400..447: low_need = 376.5, high_need = 450.525 > 450 -> 460.
        (&["400", "425", "447"], auto, ["370", "460", "10", "370"]),
        // 407388..447035: low_need = 387564.5, high_need = 450008.525 > 450000 -> 460000.
        (
            &["407388", "447035"],
            auto,
            ["380000", "460000", "10000", "380000"],
        ),
        // Negative symmetry.
        (
            &["-447", "-425", "-407"],
            auto,
            ["-450", "-380", "10", "-380"],
        ),
        (
            &["-447", "-425", "-400"],
            auto,
            ["-460", "-370", "10", "-370"],
        ),
        // Independent scale 85..98.9 vs 85..99.0 (unit=5, threshold at 98.93).
        (&["85", "91", "98.9"], auto, ["75", "100", "5", "75"]),
        (&["85", "91", "99"], auto, ["75", "105", "5", "75"]),
    ];
    for (values, set, expected) in cases {
        assert_eq!(
            axis_of(values, set),
            expected.map(str::to_owned),
            "{values:?} {set:?}"
        );
    }
}

#[test]
fn explicit_value_axis_step_count_includes_top_tick_within_tolerance() {
    let axis_for = |values: &[&str], min: &str, max: &str, unit: &str| {
        let mut chart = three_reds(ChartGroup::Columns {
            gap: 150,
            overlap: 0,
            stacking: crate::chart::BarStacking::Clustered,
        });
        chart.categories = values.len();
        chart.series[0].values = values.iter().map(|v| Some(decimal(v))).collect();
        chart.scale.min = Some(decimal(min));
        chart.scale.max = Some(decimal(max));
        chart.scale.major_unit = Some(decimal(unit));
        ValueAxis::of(&chart).unwrap()
    };
    let cases: &[(&[&str], &str, &str, &str, i64)] = &[
        (
            &["0.02", "0.11"],
            "0",
            "0.12000000000000001",
            "0.020000000000000004",
            6,
        ),
        (&["0.02", "0.11"], "0", "0.11999999999998", "0.02", 6),
        (&["0.02", "0.11"], "0", "0.119999999999979", "0.02", 5),
        (&["0.02", "0.11"], "0", "0.119", "0.02", 5),
        (&["2", "9"], "0", "9.99999999999999", "2", 5),
        (&["2", "9"], "0", "9.99999999999995", "2", 4),
        (&["200", "900"], "0", "999.9999999999995", "200", 4),
        (
            &["0.0000002", "0.0000011"],
            "0",
            "0.00000119999999",
            "0.0000002",
            6,
        ),
        (
            &["0.12", "0.21"],
            "0.1",
            "0.22000000000000001",
            "0.020000000000000004",
            6,
        ),
    ];
    for &(values, min, max, unit, expected) in cases {
        assert_eq!(axis_for(values, min, max, unit).steps, expected);
    }
    // Negative-to-zero axis with IEEE-754 noise snaps the final tick residue (+1.4e-17) to exact 0.
    let neg_axis = axis_for(
        &["-0.11", "-0.02"],
        "-0.12000000000000001",
        "0",
        "0.020000000000000004",
    );
    assert_eq!((neg_axis.steps, neg_axis.label(6)), (6, Some(super::ZERO)));
}

/// Fixture chart with plot area `spPr`, legend box `spPr`, and series 0 bar outline.
fn element_looks_chart() -> (Columns, [Rgb; 6]) {
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let colors = [
        Rgb {
            r: 0xF2,
            g: 0xF2,
            b: 0xF2,
        }, // plot_bg
        Rgb {
            r: 0x22,
            g: 0x44,
            b: 0x66,
        }, // plot_border
        Rgb {
            r: 0x83,
            g: 0x3C,
            b: 0x0C,
        }, // bar_outline
        Rgb {
            r: 0xFF,
            g: 0xF2,
            b: 0xCC,
        }, // legend_bg
        Rgb {
            r: 0xBF,
            g: 0x90,
            b: 0x00,
        }, // legend_border
        Rgb {
            r: 0xD9,
            g: 0xD9,
            b: 0xD9,
        }, // grid_rgb
    ];
    let line = |rgb, emus| Some((rgb, Length::from_emus(emus).unwrap()));
    let mut chart = drawn_text_columns();
    chart.gridlines = Some(ShapeLook::plain(
        Geometry::Line,
        None,
        line(colors[5], 9_525),
    ));
    chart.plot_area_look = Some(Box::new(ShapeLook::plain(
        Geometry::Rect,
        Some(colors[0]),
        line(colors[1], 12_700),
    )));
    chart.legend_box_look = Some(Box::new(ShapeLook::plain(
        Geometry::Rect,
        Some(colors[3]),
        line(colors[4], 12_700),
    )));
    chart.series_outlines = vec![
        Some(ShapeLook::plain(
            Geometry::Rect,
            None,
            line(colors[2], 12_700),
        )),
        None,
    ];
    (chart, colors)
}

#[test]
fn paints_plot_area_sppr_bar_outlines_and_legend_box_in_word_z_order() {
    let (
        chart,
        [
            plot_bg,
            plot_border,
            bar_outline,
            legend_bg,
            legend_border,
            grid_rgb,
        ],
    ) = element_looks_chart();
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let mut painted = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| painted = layout.columns(&chart, frame),
    );
    let (items, drawn) = painted.unwrap();
    assert!(drawn.axes_and_legend);

    let rect_idx = |color| {
        items
            .iter()
            .position(|it| matches!(it, Item::Rect(r) if r.color == color))
            .unwrap()
    };
    let idx_bars = items
        .iter()
        .position(|it| matches!(it, Item::Group(g) if g.clip.is_some()))
        .unwrap();
    let order = [
        rect_idx(plot_bg),
        rect_idx(grid_rgb),
        rect_idx(plot_border),
        idx_bars,
        rect_idx(legend_bg),
        rect_idx(legend_border),
        rect_idx(bar_outline),
    ];
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");

    let Item::Group(bars_group) = &items[idx_bars] else {
        unreachable!();
    };
    let bar_outline_rects = bars_group
        .items
        .iter()
        .filter(|it| matches!(it, Item::Rect(r) if r.color == bar_outline))
        .count();
    assert!(bar_outline_rects >= 4);
}

#[test]
fn paints_legend_box_sppr_at_every_automatic_position() {
    let (mut chart, [_, _, _, legend_bg, legend_border, _]) = element_looks_chart();
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    for place in [
        LegendPlace::Bottom,
        LegendPlace::Top,
        LegendPlace::Right,
        LegendPlace::Left,
        LegendPlace::TopRight,
    ] {
        chart.legend = Some(place);
        let mut out = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| out = layout.columns(&chart, frame),
        );
        let (items, _) = out.unwrap();
        let has = |color| {
            items
                .iter()
                .any(|it| matches!(it, Item::Rect(r) if r.color == color))
        };
        assert_eq!(
            (has(legend_bg), has(legend_border)),
            (true, true),
            "{place:?}"
        );
    }
}

#[test]
fn formats_bar_data_labels_with_per_point_format_overrides() {
    let separators = crate::NumberSeparators::new('.', ',').unwrap();
    let mut chart = labelled_columns(decimal("2.085"), (Length::ZERO, Length::ZERO));
    chart.legend = None;
    chart.series[0].values = vec![Some(decimal("2.085")), Some(decimal("559.924"))];
    chart.series[1].labels = crate::chart::SeriesLabels::Hidden;
    let SeriesLabels::Values(labels) = &mut chart.series[0].labels else {
        panic!("expected value labels");
    };
    labels.point_formats = vec![(1, crate::chart::LabelFormat::code("0", separators).unwrap())];
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let mut out = None;
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartDataLabels::OuterEnd)
        },
        |layout| out = layout.columns(&chart, frame),
    );
    let (items, drawn) = out.unwrap();
    assert!(drawn.data_labels);
    let texts: Vec<String> = items
        .into_iter()
        .filter_map(|it| match it {
            Item::Glyphs(run) => Some(run.text),
            _ => None,
        })
        .collect();
    assert!(texts.iter().any(|t| t == "2.085"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "560"), "{texts:?}");
    assert!(!texts.iter().any(|t| t == "559.924"), "{texts:?}");
}

#[test]
fn shapes_and_paints_multiface_chart_text_continuously_upright_and_turned() {
    use super::categories::UPWARD;
    use super::labels::{ChartText, ChartTextRun};
    use f_office_fonts::FontId;

    let make = || ChartText {
        runs: vec![
            ChartTextRun {
                cell: super::labels::TextHeights {
                    top: points(9),
                    descent: points(2),
                },
                font: FontId::from_index(1),
                size: points(9),
                steps: chart_run_steps(points(9)),
                glyphs: vec![(10, "A".into())],
                advances: vec![points(6)],
            },
            ChartTextRun {
                cell: super::labels::TextHeights {
                    top: points(9),
                    descent: points(2),
                },
                font: FontId::from_index(2),
                size: points(9),
                steps: chart_run_steps(points(9)),
                glyphs: vec![(20, "\u{4E2D}".into())],
                advances: vec![points(9)],
            },
        ],
        lead: points(2),
        trail: Length::ZERO,
        heights: None,
        east_asian: None,
    };
    let text = make();
    assert_eq!(text.width(), points(17));

    // Upright multi-face text emits one GlyphRun per face with continuous x advance.
    let items = text.into_items(points(10), points(50), Rgb::BLACK).unwrap();
    let [Item::Glyphs(r0), Item::Glyphs(r1)] = items.as_slice() else {
        panic!("expected two face runs: {items:?}");
    };
    assert_eq!(
        (
            r0.font,
            r0.glyphs[0].x,
            r0.glyphs[0].y,
            r1.font,
            r1.glyphs[0].x,
            r1.glyphs[0].y,
        ),
        (
            FontId::from_index(1),
            points(12),
            points(50),
            FontId::from_index(2),
            points(18),
            points(50),
        )
    );

    // Rotated multi-face text advances `reached` continuously across face boundaries.
    let turned = make()
        .into_turned_items((points(30), points(100)), (UPWARD, Rgb::BLACK), |reached| {
            Some((Length::ZERO, -reached))
        })
        .unwrap();
    let [Item::Glyphs(t0), Item::Glyphs(t1)] = turned.as_slice() else {
        panic!("expected two turned face runs: {turned:?}");
    };
    assert_eq!(
        (t0.font, t0.glyphs[0].y, t1.font, t1.glyphs[0].y),
        (
            FontId::from_index(1),
            points(98),
            FontId::from_index(2),
            points(92)
        )
    );
}

#[test]
fn chart_text_at_45_degrees_shows_no_text_and_quarter_turns_keep_it() {
    use super::categories::{DOWNWARD, UPWARD};
    use super::labels::{ChartText, ChartTextRun};
    use f_office_fonts::FontId;
    use f_office_paint::Turn;

    let make = || ChartText {
        runs: vec![ChartTextRun {
            cell: super::labels::TextHeights {
                top: points(9),
                descent: points(2),
            },
            font: FontId::from_index(1),
            size: points(9),
            steps: chart_run_steps(points(9)),
            glyphs: vec![(10, "A".into()), (11, "b".into())],
            advances: vec![points(6), points(5)],
        }],
        lead: Length::ZERO,
        trail: Length::ZERO,
        heights: None,
        east_asian: None,
    };
    let run = |turn| {
        let items = make()
            .into_turned_items((points(30), points(100)), (turn, Rgb::BLACK), |reached| {
                Some((reached, -reached))
            })
            .unwrap();
        let [Item::Glyphs(run)] = items.as_slice() else {
            panic!("expected one run: {items:?}");
        };
        run.clone()
    };
    let shown = |run: &f_office_paint::GlyphRun| {
        run.glyphs
            .iter()
            .map(|glyph| {
                let range = run.glyph_range(glyph)?;
                run.text.get(range).map(str::to_owned)
            })
            .collect::<Option<Vec<String>>>()
    };
    // Up and down the page, Word's PDF keeps the text.
    for turn in [UPWARD, DOWNWARD] {
        assert_eq!(
            shown(&run(turn)),
            Some(vec!["A".to_owned(), "b".to_owned()])
        );
    }
    // At 45 degrees Word draws outlines: the same glyphs at the same places, without text.
    let diagonal = Turn {
        xx: 707_107,
        yx: -707_107,
        xy: 707_107,
        yy: 707_107,
    };
    let turned = run(diagonal);
    assert_eq!(turned.text, "");
    assert_eq!(shown(&turned), Some(vec![String::new(), String::new()]));
    let upward = run(UPWARD);
    let places = |run: &f_office_paint::GlyphRun| {
        run.glyphs
            .iter()
            .map(|glyph| (glyph.id, glyph.x, glyph.y))
            .collect::<Vec<_>>()
    };
    assert_eq!(places(&turned), places(&upward));
    assert_eq!(turned.turn, Some(diagonal));
}

fn clamped_manual_inner_plot(
    frame: Edges<Length>,
    edges: crate::chart::LayoutBox,
    positive_only: bool,
) -> (Edges<Length>, Length, SideLines) {
    use crate::chart::{PlotLayout, PlotPlace};

    let mut chart = drawn_text_columns();
    chart.title = None;
    chart.legend = None;
    chart.series[0].values = if positive_only {
        vec![
            Some(decimal("10")),
            Some(decimal("25")),
            Some(decimal("40")),
        ]
    } else {
        vec![
            Some(decimal("-3000")),
            Some(decimal("2000")),
            Some(decimal("5000")),
        ]
    };
    chart.plot_place = PlotPlace::Manual(PlotLayout { inner: true, edges });
    let mut out = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let (axis, _, plot) = layout
                .font_line_axes_and_plot(&chart, frame)
                .expect("clamped manual inner plot");
            let lines = layout.label_lines(&chart).unwrap();
            let sides = layout.plot_side_lines(&chart, lines).unwrap();
            let widest = layout.widest_label(&chart, &axis).unwrap();
            out = Some((plot, widest + sides.left_gap().unwrap(), sides));
        },
    );
    out.unwrap()
}

#[test]
fn clamps_manual_inner_plot_area_into_frame_preserving_span_until_collision() {
    use crate::chart::LayoutBox;
    use crate::params::CHART_LINES_OUTER_GAP;

    let frame = Edges {
        left: points(72),
        top: points(85),
        right: points(504),
        bottom: points(337),
    };
    let box_of = |x: &str, y: &str, w: &str, h: &str| {
        LayoutBox::edge(decimal(x), decimal(y), decimal(w), decimal(h))
    };

    let ctrl_box = box_of("0.15", "0.10", "0.75", "0.70");
    let (ctrl_plot, labels, sides) = clamped_manual_inner_plot(frame, ctrl_box, false);
    assert_eq!(ctrl_plot, layout_edges(frame, ctrl_box).unwrap());

    let left_box = box_of("0.01", "0.10", "0.80", "0.70");
    let (left_plot, _, _) = clamped_manual_inner_plot(frame, left_box, false);
    let min_left = frame.left + CHART_LINES_OUTER_GAP + labels;
    let raw_left = layout_edges(frame, left_box).unwrap();
    let (collide_plot, _, _) =
        clamped_manual_inner_plot(frame, box_of("0.02", "0.10", "0.95", "0.70"), false);
    assert_eq!(
        (
            left_plot.left,
            left_plot.right - left_plot.left,
            collide_plot.left,
            collide_plot.right,
        ),
        (
            min_left,
            raw_left.right - raw_left.left,
            min_left,
            frame.right
        )
    );

    let right_box = box_of("0.20", "0.10", "0.82", "0.70");
    let (right_plot, _, _) = clamped_manual_inner_plot(frame, right_box, false);
    let raw_right = layout_edges(frame, right_box).unwrap();
    let (tall_plot, _, _) =
        clamped_manual_inner_plot(frame, box_of("0.15", "0.005", "0.70", "0.95"), true);
    assert_eq!(
        (
            right_plot.right,
            right_plot.right - right_plot.left,
            tall_plot.top,
            tall_plot.bottom,
        ),
        (
            frame.right,
            raw_right.right - raw_right.left,
            frame.top + sides.left_half_line(),
            frame.bottom - (CHART_LINES_OUTER_GAP + sides.below.band() + sides.below.top_part()),
        )
    );
}

#[test]
fn widens_horizontal_bar_left_wrap_cap_when_value_axis_is_deleted() {
    use crate::chart::{BarStacking, ChartGroup};
    use crate::params::{CHART_LINES_LABEL_START, CHART_PLOT_RIGHT};
    use crate::quirks::ChartHorizontalBars;

    let frame = Edges {
        left: points(72),
        top: points(85),
        right: points(504),
        bottom: points(337),
    };
    let mut shown = drawn_text_columns();
    shown.group = ChartGroup::Bars {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
    };
    shown.title = None;
    shown.legend = None;
    let mut deleted = shown.clone();
    deleted.axis_forms.value_labels = ValueLabels::Deleted;

    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartHorizontalBars::Turned)
        },
        |layout| {
            let lines = layout.label_lines(&shown).unwrap();
            let gap = lines.label_gap().unwrap();
            let cap_shown = layout.horizontal_label_cap(&shown, None, frame).unwrap();
            let cap_deleted = layout.horizontal_label_cap(&deleted, None, frame).unwrap();
            let half = (frame.right - frame.left).div_toward_zero(2);
            assert_eq!(
                (cap_shown, cap_deleted),
                (
                    half - CHART_LINES_LABEL_START - gap,
                    half - CHART_PLOT_RIGHT
                )
            );
            assert!(cap_deleted > cap_shown);
        },
    );
}

#[test]
fn places_left_axis_title_after_non_overlay_left_legend() {
    use crate::chart::{AxisTitle, AxisTitles, LegendPlace, TitleAlong, TitleText};
    use crate::params::CHART_VALUE_TITLE_LEFT;

    let frame = Edges {
        left: points(72),
        top: points(85),
        right: points(504),
        bottom: points(337),
    };
    let make_chart = |overlay| {
        let mut chart = drawn_text_columns();
        chart.title = None;
        chart.legend = Some(LegendPlace::Left);
        chart.legend_overlay = overlay;
        chart.axis_titles = AxisTitles::Drawn {
            value: Some(Box::new(AxisTitle {
                size: half_points(20),
                text: TitleText {
                    kern: 0,
                    lines: vec!["Revenue".to_owned()],
                    font: chart.font.clone(),
                    complex: crate::chart::ComplexText::default(),
                    bold: false,
                    italic: false,
                    caps: crate::chart::TextCaps::None,
                    fill: None,
                    styled_lines: None,
                },
                corner: None,
                turn: None,
                along: TitleAlong::Middle,
                overlay: false,
            })),
            category: None,
        };
        chart
    };
    let non_overlay = make_chart(false);
    let overlay = make_chart(true);

    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let axis = ValueAxis::of(&non_overlay).unwrap();
            let leg_lines = layout.legend_lines(&non_overlay).unwrap();
            let side = layout.side_legend(&non_overlay, leg_lines, frame).unwrap();

            let (left_non_overlay, _) = layout
                .left_axis_title_anchor(
                    &non_overlay,
                    None,
                    (&axis, frame, frame),
                    (points(30), points(12)),
                )
                .unwrap();
            let (left_overlay, _) = layout
                .left_axis_title_anchor(
                    &overlay,
                    None,
                    (&axis, frame, frame),
                    (points(30), points(12)),
                )
                .unwrap();
            assert_eq!(left_overlay, frame.left + CHART_VALUE_TITLE_LEFT);
            assert_eq!(left_non_overlay, frame.left + side + CHART_VALUE_TITLE_LEFT);
        },
    );
}

#[test]
fn paints_3d_column_data_table_on_front_and_reverses_stacked_rows() {
    use crate::chart::{ColumnView, DataTable, DataTableBorders, WallLook};
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let border_rgb = Rgb {
        r: 0x86,
        g: 0x86,
        b: 0x86,
    };
    let make = |stacking| {
        let mut chart = three_reds(ChartGroup::Columns3D {
            horizontal: false,
            gap: 150,
            gap_depth: 150,
            stacking,
            depth_series: false,
            view: ColumnView {
                tilt: 15,
                turn: 20,
                depth: 100,
                height_percent: None,
                perspective: None,
            },
            walls: Box::new([
                WallLook::default(),
                WallLook::default(),
                WallLook::default(),
            ]),
            shapes: Vec::new(),
        });
        chart.legend = None;
        chart.title = None;
        chart.category_names = Some(vec!["Q1".into(), "Q2".into()]);
        chart.series.truncate(2);
        chart.series[0].name = Some("Alpha".into());
        chart.series[1].name = Some("Beta".into());
        chart.data_table = Some(Box::new(DataTable {
            borders: DataTableBorders {
                horz: true,
                vert: true,
                outline: true,
            },
            keys: true,
            border: ShapeLook::plain(Geometry::Line, None, Some((border_rgb, points(1)))),
            text_size: half_points(20),
            text_font: crate::props::FontRef::MinorLatin,
            text_fill: None,
            bold: false,
            italic: false,
            caps: crate::chart::TextCaps::None,
        }));
        chart
    };
    let render = |chart: &Columns| {
        let mut out = None;
        with_layout_on(
            |p| {
                p.with_variant(ChartPlotArea::FontLines)
                    .with_variant(crate::quirks::ChartColumns3D::Picture)
            },
            |layout| {
                let frame = Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: points(432),
                    bottom: points(252),
                };
                out = layout.columns(chart, frame);
            },
        );
        out.unwrap()
    };

    let (clustered_items, clustered_drawn) = render(&make(BarStacking::Clustered));
    let (stacked_items, stacked_drawn) = render(&make(BarStacking::Stacked));
    let borders: usize = clustered_items
        .iter()
        .filter(|item| matches!(item, Item::Rect(rect) if rect.color == border_rgb))
        .count();
    let y_of = |items: &[Item], name: &str| {
        runs_of(items)
            .into_iter()
            .find(|(text, _, _)| *text == name)
            .map(|(_, _, y)| y)
            .unwrap()
    };
    // 3-D omits the top horizontal border (7 border rects instead of 8 for 2x2 table),
    // draws Alpha above Beta when clustered, and reverses to Beta above Alpha when stacked.
    assert!(clustered_drawn.axes_and_legend);
    assert!(stacked_drawn.axes_and_legend);
    assert_eq!(borders, 7);
    assert!(y_of(&clustered_items, "Alpha") < y_of(&clustered_items, "Beta"));
    assert!(y_of(&stacked_items, "Beta") < y_of(&stacked_items, "Alpha"));
}

#[test]
fn handles_widely_separated_decimal_exponents_without_i128_overflow() {
    let tiny = decimal("-2.9902139269342621E-33");
    let big = decimal("8.456497361030959");
    let low = decimal("-8.377176389004656");

    // Axis scaling with a 1e-33 residual alongside O(10) values does not overflow i128.
    let mut chart = three_reds(ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
    });
    chart.series.truncate(1);
    chart.series[0].values = vec![Some(big), Some(tiny), Some(low)];
    chart.categories = 3;
    let axis = ValueAxis::of(&chart).expect("value axis should not overflow on 1e-33 residual");
    assert_eq!(
        (axis.low, axis.high, axis.unit),
        (decimal("-10"), decimal("10"), decimal("2"))
    );

    // sum() and share() handle extreme exponent gaps without overflowing.
    assert_eq!(super::sum(decimal("10"), tiny), Some(decimal("10")));
    assert_eq!(
        super::share(points(200), tiny, decimal("20")),
        Some(Length::ZERO)
    );
    assert_eq!(
        super::share(points(200), decimal("5"), decimal("20")),
        Some(points(50))
    );

    // 100%-stacked bars tolerate a 1e-33 residual alongside O(1) values.
    let mut pct = three_reds(ChartGroup::Columns {
        gap: 150,
        overlap: 100,
        stacking: BarStacking::PercentStacked,
    });
    pct.series[0].values = vec![Some(decimal("5"))];
    pct.series[1].values = vec![Some(decimal("5"))];
    pct.series[2].values = vec![Some(decimal("1E-33"))];
    pct.categories = 1;
    let segs = super::bars::stacked_segments(&pct)
        .expect("percent-stacked bars should not overflow on 1e-33 residual");
    assert_eq!(segs.get(0, 0), Some((decimal("0"), decimal("0.5"))));
    assert_eq!(segs.get(1, 0), Some((decimal("0.5"), decimal("1"))));
}

/// Renders a 2-bar (positive + negative) column chart with turned data labels and returns its
/// rotated glyph runs.
fn rotated_column_label_runs(
    turn: crate::chart::DataLabelTurn,
    position: crate::chart::DataLabelPosition,
) -> Vec<f_office_paint::GlyphRun> {
    use crate::chart::SeriesLabels;

    let mut chart = three_reds(ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
    });
    chart.series.truncate(1);
    chart.series[0].values = vec![Some(decimal("890")), Some(decimal("-320.5"))];
    chart.categories = 2;
    chart.category_names = Some(vec!["Q1".into(), "Q2".into()]);
    let mut lbl = outside_end_values_text();
    lbl.position = position;
    lbl.turn = turn;
    chart.series[0].labels = SeriesLabels::Values(Box::new(lbl));

    let frame = Edges {
        left: points(72),
        top: points(85),
        right: points(504),
        bottom: points(337),
    };
    let mut out = Vec::new();
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartDataLabels::OuterEnd)
        },
        |layout| {
            let (items, drawn) = layout.columns(&chart, frame).unwrap();
            assert!(drawn.data_labels);
            out = items
                .into_iter()
                .filter_map(|item| match item {
                    Item::Glyphs(run) if run.turn.is_some() => Some(run),
                    _ => None,
                })
                .collect();
        },
    );
    out
}

#[test]
fn places_upward_and_downward_rotated_column_data_labels_and_clamps_to_frame() {
    use crate::chart::{DataLabelPosition, DataLabelTurn};

    let up_out = rotated_column_label_runs(DataLabelTurn::Upward, DataLabelPosition::OutsideEnd);
    let down_out =
        rotated_column_label_runs(DataLabelTurn::Downward, DataLabelPosition::OutsideEnd);
    assert_eq!(
        (
            up_out.len(),
            down_out.len(),
            up_out[0].turn,
            down_out[0].turn
        ),
        (
            2,
            2,
            Some(super::categories::UPWARD),
            Some(super::categories::DOWNWARD)
        )
    );
    assert_eq!(
        (
            up_out[0].glyphs[0].y > up_out[0].glyphs.last().unwrap().y,
            down_out[0].glyphs[0].y < down_out[0].glyphs.last().unwrap().y,
            up_out[0].glyphs[0].x > down_out[0].glyphs[0].x,
            up_out[1].glyphs[0].y <= points(337),
            down_out[1].glyphs.last().unwrap().y <= points(337),
        ),
        (true, true, true, true, true)
    );
    for pos in [
        DataLabelPosition::Center,
        DataLabelPosition::InsideEnd,
        DataLabelPosition::InsideBase,
    ] {
        let runs = rotated_column_label_runs(DataLabelTurn::Upward, pos);
        assert_eq!(runs.len(), 2, "expected 2 rotated labels for {pos:?}");
    }
}

/// Builds an unoutlined 3-D `PiePicture` for layout unit tests.
fn plain_pie_picture(
    plot: Edges<Length>,
    view: crate::chart::PieView,
    angles: &[(i64, i64)],
    colors: &[Rgb],
    explosions: &[u32],
) -> super::pie::PiePicture {
    let paints: Vec<_> = colors
        .iter()
        .copied()
        .map(|color| {
            super::pie::SlicePaint::Solid(crate::layout::decisions::SolidPaint::opaque(color))
        })
        .collect();
    let strokes = vec![crate::layout::decisions::SliceStroke::None; colors.len()];
    super::pie::PiePicture::of(
        plot,
        view,
        angles,
        (&paints, &strokes),
        explosions,
        &f_office_drawingml::color::SchemeColors::default(),
    )
    .unwrap()
}

#[test]
fn draws_3d_pie_slice_outlines_under_round_joins_and_skips_under_unknown() {
    use crate::chart::{LineJoin, PieExplosion, PieLabelPlace, PieView, SliceOutline};
    use crate::quirks::ChartSliceOutline;
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let mut chart = three_reds(ChartGroup::Pie {
        first_angle: 0,
        view: Some(PieView {
            tilt: 30,
            field_of_view: 0,
            height_percent: 100,
        }),
        fills: vec![
            crate::chart::SliceFill::Color(DrawColor::rgb(Rgb {
                r: 68,
                g: 114,
                b: 196,
            })),
            crate::chart::SliceFill::Color(DrawColor::rgb(Rgb {
                r: 237,
                g: 125,
                b: 49,
            })),
        ],
        outlines: vec![
            Some(SliceOutline {
                look: ShapeLook::plain(Geometry::Line, None, Some((Rgb::WHITE, points(2)))),
                join: LineJoin::Unwritten,
                solid_fill: true,
                dashed: false,
            }),
            None,
        ],
        labels: PieLabelPlace::Center,
        explosion: PieExplosion {
            series: 0,
            slices: vec![0, 0],
        },
        leaders: None,
    });
    chart.series.truncate(1);
    chart.series[0].values = vec![Some(decimal("60")), Some(decimal("40"))];
    chart.categories = 2;
    chart.category_names = Some(vec!["A".into(), "B".into()]);

    let run = |mode: ChartSliceOutline| {
        let mut res = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines).with_variant(mode),
            |layout| {
                let frame = Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: points(432),
                    bottom: points(252),
                };
                res = layout.columns(&chart, frame);
            },
        );
        let (items, drawn) = res.unwrap();
        let bytes = items
            .into_iter()
            .find_map(|item| match item {
                Item::Image(img) => Some(img.image.data),
                _ => None,
            })
            .unwrap();
        let raw = bytes.bytes().unwrap();
        let rgba = f_office_effects::draw(&raw, u64::MAX).unwrap();
        let white_px = rgba
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| **px == [255, 255, 255, 255])
            .count();
        (drawn.slice_outlines, white_px)
    };

    let (ok, white_drawn) = run(ChartSliceOutline::RoundJoins);
    let (ok_unk, white_unk) = run(ChartSliceOutline::Unknown);
    assert_eq!((ok, ok_unk, white_unk), (true, false, 0));
    assert!(
        white_drawn > 500,
        "expected white 3-D outline pixels, got {white_drawn}"
    );
}

#[test]
fn skips_and_truncates_dense_horizontal_bar_category_labels() {
    let make_bars = |cats: Vec<String>, skip: Option<u32>| {
        let count = cats.len();
        let mut chart = Columns {
            group: ChartGroup::Bars {
                stacking: BarStacking::Clustered,
                gap: 150,
                overlap: 0,
            },
            categories: count,
            category_names: Some(cats),
            title: None,
            legend: None,
            axis_forms: AxisForms {
                category_label_skip: skip,
                ..AxisForms::default()
            },
            ..columns(150, 0)
        };
        chart.series.truncate(1);
        chart.series[0].values = (0..count)
            .map(|i| Some(decimal(&format!("{}", 10 + i))))
            .collect();
        chart
    };
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(98),
    };
    let row_cats = |n: usize| -> Vec<String> { (1..=n).map(|i| format!("Row {i:02}")).collect() };
    let mut blank_first = row_cats(8);
    blank_first[0].clear();
    let long_eight = (1..=8)
        .map(|i| {
            format!("Category {i:02} descriptive long multi-word label forcing wrap across lines")
        })
        .collect();

    let drawn_left = |chart: &Columns| {
        let mut res = None;
        with_layout_on(
            |p| {
                p.with_variant(ChartPlotArea::FontLines)
                    .with_variant(crate::quirks::ChartHorizontalBars::Turned)
            },
            |layout| res = layout.columns(chart, frame),
        );
        let (items, drawn) = res.unwrap();
        let texts: Vec<String> = runs_of(&items)
            .into_iter()
            .filter(|(t, _, _)| t.starts_with("Row ") || t.starts_with("Category "))
            .map(|(t, _, _)| t.to_owned())
            .collect();
        (drawn.axes_and_legend, texts)
    };

    let (ok8, labels8) = drawn_left(&make_bars(row_cats(8), None));
    let (ok30, labels30) = drawn_left(&make_bars(row_cats(30), None));
    let (ok_blank, labels_blank) = drawn_left(&make_bars(blank_first, None));
    let (ok_skip, labels_skip) = drawn_left(&make_bars(row_cats(6), Some(2)));
    let (ok_long, labels_long) = drawn_left(&make_bars(long_eight, None));
    assert!(ok8 && ok30 && ok_blank && ok_skip && ok_long);
    assert_eq!(labels8, ["Row 01", "Row 03", "Row 05", "Row 07"]);
    assert_eq!(
        labels30,
        ["Row 01", "Row 06", "Row 11", "Row 16", "Row 21", "Row 26"]
    );
    assert_eq!(labels_blank.len(), 7);
    assert_eq!(labels_skip, ["Row 01", "Row 03", "Row 05"]);
    assert_eq!(labels_long.len(), 4);
    assert!(labels_long.iter().all(|s| s.ends_with('\u{2026}')));
}

#[test]
fn draws_coexisting_primary_and_secondary_display_unit_labels() {
    use crate::chart::{AxisTitle, AxisTitles, TitleAlong, TitleText};
    use crate::quirks::ChartUnitLabel;
    let make_label = |text: &str, along: TitleAlong| {
        Box::new(AxisTitle {
            size: half_points(20),
            text: TitleText {
                kern: 0,
                lines: vec![text.to_owned()],
                font: crate::props::FontRef::MinorLatin,
                complex: crate::chart::ComplexText::default(),
                bold: false,
                italic: false,
                caps: crate::chart::TextCaps::None,
                fill: None,
                styled_lines: None,
            },
            corner: None,
            turn: None,
            along,
            overlay: false,
        })
    };
    let mut chart =
        combo_with_secondary_title(None, Some(secondary_title(&["Unit Count"], true, None)));
    chart.axis_titles = AxisTitles::Drawn {
        value: Some(make_label("Total Sales", TitleAlong::Middle)),
        category: None,
    };
    chart.display_units = Some(DisplayUnits {
        unit: decimal("1000000000"),
        label: true,
    });
    chart.unit_label = Some(make_label("Billions", TitleAlong::BelowTop));
    if let Some(sec) = chart.secondary_axis.as_deref_mut() {
        sec.display_units = Some(DisplayUnits {
            unit: decimal("1000000"),
            label: true,
        });
        sec.unit_label = Some(make_label("Millions", TitleAlong::BelowTop));
    }
    chart.series[0].values = vec![Some(decimal("120000000000")), Some(decimal("240000000000"))];
    chart.series[1].values = vec![Some(decimal("40000000")), Some(decimal("65000000"))];

    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(480),
        bottom: points(300),
    };
    let mut res = None;
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(crate::quirks::ChartDisplayUnits::Divided)
                .with_variant(ChartUnitLabel::TopOfAxis)
        },
        |layout| res = layout.columns(&chart, frame),
    );
    let (items, drawn) = res.unwrap();
    assert!(drawn.units.labels && drawn.axes_and_legend);
    let runs = runs_of(&items);
    let find_x = |needle: &str| {
        runs.iter()
            .find(|(t, _, _)| *t == needle)
            .map(|(_, x, y)| (*x, *y))
            .unwrap()
    };
    let (left_title_x, left_title_y) = find_x("Total Sales");
    let (left_unit_x, left_unit_y) = find_x("Billions");
    let (right_unit_x, right_unit_y) = find_x("Millions");
    let (right_title_x, right_title_y) = find_x("Unit Count");
    // Primary unit label stands right of primary title; secondary unit label stands left of secondary title.
    assert!(left_title_x < left_unit_x);
    assert!(right_unit_x < right_title_x);
    // Both unit labels stand near the top of the axis (above the centered axis titles).
    assert!(left_unit_y < left_title_y && right_unit_y < right_title_y);
}

fn wrapped_data_table_items(group: ChartGroup, categories: Vec<String>) -> Vec<Item> {
    use crate::chart::{DataTable, DataTableBorders, PlotPlace};
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let mut chart = three_reds(group);
    chart.legend = None;
    chart.title = None;
    chart.categories = categories.len();
    chart.category_names = Some(categories);
    chart.series.truncate(2);
    for (idx, name) in ["Alpha", "Beta"].into_iter().enumerate() {
        chart.series[idx].name = Some(name.into());
        chart.series[idx].values = vec![Some(decimal("20")); chart.categories];
    }
    chart.data_table = Some(Box::new(DataTable {
        borders: DataTableBorders {
            horz: true,
            vert: true,
            outline: true,
        },
        keys: true,
        border: ShapeLook::plain(Geometry::Line, None, Some((Rgb::BLACK, points(1)))),
        text_size: half_points(18),
        text_font: crate::props::FontRef::MinorLatin,
        text_fill: None,
        bold: false,
        italic: false,
        caps: crate::chart::TextCaps::None,
    }));
    chart.plot_place = PlotPlace::Automatic;
    let mut out = None;
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(crate::quirks::ChartColumns3D::Picture)
        },
        |layout| {
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(432),
                bottom: points(252),
            };
            out = layout.columns(&chart, frame);
        },
    );
    let (items, drawn) = out.unwrap();
    assert!(drawn.axes_and_legend);
    items
}

#[test]
fn wraps_data_table_category_headers_on_2d_and_3d_charts() {
    use crate::chart::{ColumnView, WallLook};

    let y_of = |items: &[Item], needle: &str| {
        runs_of(items)
            .into_iter()
            .find(|(t, _, _)| *t == needle)
            .map(|(_, _, y)| y)
            .unwrap()
    };

    // 2-D explicit 3-line vs 2-line vs 1-line: vertically centered inside the grown header row.
    let r2d = wrapped_data_table_items(
        ChartGroup::Columns {
            gap: 150,
            overlap: 0,
            stacking: crate::chart::BarStacking::Clustered,
        },
        vec![
            "Q1".into(),
            "Line One\nLine Two\nLine Three".into(),
            "Mid\nTerm".into(),
            "Q4".into(),
        ],
    );
    let (y_l1, y_l2, y_l3) = (
        y_of(&r2d, "Line One"),
        y_of(&r2d, "Line Two"),
        y_of(&r2d, "Line Three"),
    );
    let (y_single, y_mid, y_term) = (y_of(&r2d, "Q1"), y_of(&r2d, "Mid"), y_of(&r2d, "Term"));
    assert_eq!(
        (
            y_single,
            y_l1 < y_mid,
            y_mid < y_l2,
            y_l2 < y_term,
            y_term < y_l3
        ),
        (y_l2, true, true, true, true)
    );

    // 3-D wrapped multi-line + single-line: top-aligned in the grown header row.
    let r3d = wrapped_data_table_items(
        ChartGroup::Columns3D {
            horizontal: false,
            gap: 150,
            gap_depth: 150,
            stacking: crate::chart::BarStacking::Clustered,
            depth_series: false,
            view: ColumnView {
                tilt: 15,
                turn: 20,
                depth: 100,
                height_percent: None,
                perspective: None,
            },
            walls: Box::new([
                WallLook::default(),
                WallLook::default(),
                WallLook::default(),
            ]),
            shapes: Vec::new(),
        },
        vec![
            "North".into(),
            "South Central Valley".into(),
            "Superlongname".into(),
            "East".into(),
            "Mid".into(),
            "West".into(),
            "Far".into(),
        ],
    );
    let (y_north, y_south, y_central, y_valley) = (
        y_of(&r3d, "North"),
        y_of(&r3d, "South"),
        y_of(&r3d, "Central"),
        y_of(&r3d, "Valley"),
    );
    assert_eq!(
        (y_north, y_south < y_central, y_central < y_valley),
        (y_south, true, true)
    );
}

#[test]
fn places_scatter_x_labels_at_zero_crossing_when_y_spans_negative_values() {
    let mut scatter = five_points(ChartGroup::Scatter {
        x_values: vec![vec![
            Some(decimal("1")),
            Some(decimal("2")),
            Some(decimal("3")),
            Some(decimal("4")),
            Some(decimal("5")),
        ]],
        looks: vec![plain_look()],
        x_scale: SetScale::default(),
    });
    scatter.series[0].values = vec![
        Some(decimal("-2")),
        Some(decimal("-1")),
        Some(decimal("0")),
        Some(decimal("2")),
        Some(decimal("3")),
    ];
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let mut out = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| out = layout.columns(&scatter, frame),
    );
    let (items, drawn) = out.unwrap();
    assert!(drawn.axes_and_legend);
    let runs = runs_of(&items);
    let y_of = |needle: &str| {
        runs.iter()
            .find(|(t, _, _)| *t == needle)
            .map(|(_, _, y)| *y)
            .unwrap()
    };
    // X-axis label "5" sits below the y=0 crossing and above the negative y="-3" tick.
    let (y_zero, y_x5, y_neg) = (y_of("0"), y_of("5"), y_of("-3"));
    assert_eq!((y_zero < y_x5, y_x5 < y_neg), (true, true));
}

#[test]
fn scatter_x_gridlines_suppresses_crossing_only_when_value_axis_drawn() {
    let red = Rgb::from_hex("C00000").unwrap();
    let gray = Rgb::from_hex("868686").unwrap();
    let mut scatter = five_points(ChartGroup::Scatter {
        x_values: vec![vec![
            Some(decimal("1")),
            Some(decimal("2")),
            Some(decimal("3")),
            Some(decimal("4")),
            Some(decimal("5")),
        ]],
        looks: vec![plain_look()],
        x_scale: SetScale::default(),
    });
    scatter.x_gridlines = Some(ShapeLook::plain(
        Geometry::Line,
        None,
        Some((red, points(2))),
    ));
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let count_red_vertical = |chart: &Columns| -> usize {
        let mut out = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| out = layout.columns(chart, frame),
        );
        let (items, _) = out.unwrap();
        items
            .iter()
            .filter(|item| {
                matches!(
                    item,
                    Item::Rect(rect) if rect.color == red && rect.height > rect.width
                )
            })
            .count()
    };
    // Hidden left value-axis line: draws all x_axis.steps + 1 vertical gridlines including x = 0.
    let without_val_axis = count_red_vertical(&scatter);
    // Visible left value-axis line: suppresses x = 0 crossing, drawing one fewer vertical gridline.
    scatter.value_axis = ShapeLook::plain(Geometry::Line, None, Some((gray, points(1))));
    let with_val_axis = count_red_vertical(&scatter);
    assert!(without_val_axis >= 2);
    assert_eq!(without_val_axis, with_val_axis + 1);
}

#[test]
fn takes_the_room_of_a_legend_only_at_a_side_that_it_reserves() {
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let mut chart = columns(150, 0);
            for series in &mut chart.series {
                series.name = Some("One".into());
            }
            let mut room = |legend, overlay| {
                chart.legend = legend;
                chart.legend_overlay = overlay;
                layout.beside_legend_room(&chart, test_frame()).unwrap()
            };
            let right = room(Some(LegendPlace::Right), false);
            assert!(right > Length::ZERO);
            assert_eq!(room(Some(LegendPlace::Left), false), right);
            assert_eq!(room(Some(LegendPlace::TopRight), false), right);
            assert_eq!(room(Some(LegendPlace::Right), true), Length::ZERO);
            assert_eq!(room(Some(LegendPlace::Bottom), false), Length::ZERO);
            assert_eq!(room(None, false), Length::ZERO);
        },
    );
}

#[test]
fn horizontal_bars_measure_category_axis_in_its_own_font() {
    use crate::layout::testing::{Fake, with_layout_of};
    use f_office_fonts::FontId;

    struct TwoWidth;
    impl crate::Fonts for TwoWidth {
        fn face(
            &self,
            family: &f_office_fonts::FamilyName,
            bold: bool,
            italic: bool,
        ) -> Option<crate::ChosenFace> {
            let mut face = Fake.face(family, bold, italic)?;
            if family.as_str() == "Wide" {
                face.font = FontId::from_index(99);
            }
            Some(face)
        }
        fn glyph(&self, font: FontId, ch: char) -> Option<u32> {
            Fake.glyph(font, ch)
        }
        fn advance(&self, font: FontId, glyph: u32) -> Option<u16> {
            if font == FontId::from_index(99) {
                Some(900)
            } else {
                Fake.advance(font, glyph)
            }
        }
    }

    let mut narrow = three_reds(ChartGroup::Bars {
        gap: 150,
        overlap: 0,
        stacking: crate::chart::BarStacking::Clustered,
    });
    narrow.font = FontRef::Name("Narrow".into());
    narrow.category_names = Some(vec![
        "First category label".into(),
        "Long category label".into(),
        "Alpha".into(),
    ]);
    let mut mixed = narrow.clone();
    mixed.category_font = Some(FontRef::Name("Wide".into()));
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let cat_start_x = |chart: &Columns| -> Length {
        let mut out = None;
        with_layout_of(
            &TwoWidth,
            |p| {
                p.with_variant(ChartPlotArea::FontLines)
                    .with_variant(crate::quirks::ChartHorizontalBars::Turned)
            },
            |layout| out = layout.columns(chart, frame),
        );
        let (items, _) = out.unwrap();
        runs_of(&items)
            .into_iter()
            .find(|(text, _, _)| *text == "Alpha")
            .map(|(_, x, _)| x)
            .unwrap()
    };
    // "Wide" has 900-unit glyphs vs 500-unit for "Narrow", pushing plot.left and right-aligned
    // "Alpha" further right when category_font is set independently of the value-axis font.
    assert!(cat_start_x(&mixed) > cat_start_x(&narrow));
}

#[test]
fn bold_axis_labels_widen_value_plot_left_and_category_runs() {
    let mut regular = three_reds(ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: crate::chart::BarStacking::Clustered,
    });
    regular.category_names = Some(vec!["North".into(), "South".into(), "East".into()]);
    let mut bold_val = regular.clone();
    bold_val.axis_styles.value.bold = true;
    let mut bold_cat = regular.clone();
    bold_cat.axis_styles.category.bold = true;
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let north_x = |chart: &Columns| -> Length {
        let mut out = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| out = layout.columns(chart, frame),
        );
        let (items, _) = out.unwrap();
        runs_of(&items)
            .into_iter()
            .find(|(text, _, _)| *text == "North")
            .map(|(_, x, _)| x)
            .unwrap()
    };
    // Fake bold glyphs are 600 vs 500 units: bold value labels shift plot.left (and thus centered
    // "North") right, while bold category labels widen "North" so its centered start shifts left.
    assert!(north_x(&bold_val) > north_x(&regular));
    assert!(north_x(&bold_cat) < north_x(&regular));
}

#[test]
fn category_major_gridlines_draw_between_mid_cat_and_horizontal_bars() {
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let red = Rgb::from_hex("C00000").unwrap();
    let gray = Rgb::from_hex("868686").unwrap();
    let grid = ShapeLook::plain(Geometry::Line, None, Some((red, points(2))));
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let count_red = |chart: &Columns, vertical: bool| -> usize {
        let mut out = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| out = layout.columns(chart, frame),
        );
        let (items, _) = out.unwrap();
        items
            .iter()
            .filter(|item| {
                matches!(
                    item,
                    Item::Rect(r) if r.color == red && if vertical { r.height > r.width } else { r.width > r.height }
                )
            })
            .count()
    };

    let mut cols = three_reds(ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: crate::chart::BarStacking::Clustered,
    });
    cols.x_gridlines = Some(grid.clone());
    assert_eq!(count_red(&cols, true), 3);
    cols.value_axis = ShapeLook::plain(Geometry::Line, None, Some((gray, points(1))));
    assert_eq!(count_red(&cols, true), 2);

    let mut area = three_reds(ChartGroup::Areas {
        stacking: crate::chart::BarStacking::Clustered,
        mid_cat: true,
        outlines: Vec::new(),
        drop_lines: None,
    });
    area.x_gridlines = Some(grid.clone());
    assert_eq!(count_red(&area, true), 2);

    let mut bars = three_reds(ChartGroup::Bars {
        gap: 150,
        overlap: 0,
        stacking: crate::chart::BarStacking::Clustered,
    });
    bars.x_gridlines = Some(grid);
    assert_eq!(count_red(&bars, false), 3);
}

#[test]
fn reversed_categories_flip_bars_columns_value_axis_and_clustered_bar_legend() {
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let render = |chart: &Columns| -> Vec<(String, Length, Length)> {
        let mut out = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| out = layout.columns(chart, frame),
        );
        runs_of(&out.unwrap().0)
            .into_iter()
            .map(|(t, x, y)| (t.to_owned(), x, y))
            .collect()
    };
    let find = |runs: &[(String, Length, Length)], needle: &str| {
        runs.iter()
            .find(|(t, _, _)| t == needle)
            .map(|(_, x, y)| (*x, *y))
            .unwrap()
    };

    // Horizontal clustered bars: reversed puts "First" above "Second", moves value labels ("0")
    // above the plot, and keeps legend order forward ("A" left of "B").
    let mut bars = three_reds(ChartGroup::Bars {
        gap: 150,
        overlap: 0,
        stacking: crate::chart::BarStacking::Clustered,
    });
    bars.category_names = Some(vec!["First".into(), "Second".into()]);
    bars.legend = Some(crate::chart::LegendPlace::Bottom);
    let normal_bars = render(&bars);
    bars.axis_forms.category_order = crate::chart::CategoryOrder::Reversed;
    let rev_bars = render(&bars);
    assert!(find(&rev_bars, "First").1 < find(&rev_bars, "Second").1);
    assert!(find(&rev_bars, "0").1 < find(&normal_bars, "0").1);
    assert!(find(&rev_bars, "A").0 < find(&rev_bars, "B").0);

    // Vertical columns: reversed puts "First" right of "Second" and moves value labels ("0") to
    // the right of the plot area.
    let mut cols = three_reds(ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: crate::chart::BarStacking::Clustered,
    });
    cols.category_names = Some(vec!["First".into(), "Second".into()]);
    let normal_cols = render(&cols);
    cols.axis_forms.category_order = crate::chart::CategoryOrder::Reversed;
    let rev_cols = render(&cols);
    assert!(find(&rev_cols, "First").0 > find(&rev_cols, "Second").0);
    assert!(find(&rev_cols, "0").0 > find(&normal_cols, "0").0);
}

#[test]
fn draws_value_and_scatter_minor_gridlines_auto_and_explicit() {
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let red = Rgb::from_hex("C00000").unwrap();
    let grid = ShapeLook::plain(Geometry::Line, None, Some((red, points(2))));
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let count_red = |chart: &Columns, horiz: bool| -> usize {
        let mut out = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| out = layout.columns(chart, frame),
        );
        out.unwrap()
            .0
            .iter()
            .filter(|item| {
                matches!(
                    item,
                    Item::Rect(r) if r.color == red && if horiz { r.width > r.height } else { r.height > r.width }
                )
            })
            .count()
    };

    // Scale 0..=40, major_unit = 10 -> 4 major intervals.
    // Auto minor_unit = 10/5 = 2 -> 4 minor lines per interval = 16 horizontal minor gridlines.
    let mut cols = three_reds(ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: crate::chart::BarStacking::Clustered,
    });
    cols.scale = SetScale {
        min: Some(decimal("0")),
        max: Some(decimal("40")),
        major_unit: Some(decimal("10")),
        ..SetScale::default()
    };
    cols.minor_gridlines = Some(grid.clone());
    assert_eq!(count_red(&cols, true), 16);

    // Explicit minor_unit = 2.5 -> 3 minor lines per interval = 12 horizontal minor gridlines.
    cols.scale.minor_unit = Some(decimal("2.5"));
    assert_eq!(count_red(&cols, true), 12);

    // Horizontal bars draw vertical minor gridlines (12 vertical lines at minor_unit = 2.5).
    let mut bars = three_reds(ChartGroup::Bars {
        gap: 150,
        overlap: 0,
        stacking: crate::chart::BarStacking::Clustered,
    });
    bars.scale = cols.scale;
    bars.minor_gridlines = Some(grid);
    assert_eq!(count_red(&bars, false), 12);
}

#[test]
fn draws_column_line_and_bar_error_bars_and_extends_auto_scale() {
    use crate::chart::{ErrorBarType, ErrorBarValue, ErrorBars};
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let green = Rgb::from_hex("008000").unwrap();
    let look = ShapeLook::plain(Geometry::Line, None, Some((green, points(1))));
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let render_green = |chart: &Columns| -> (Vec<f_office_paint::Rect>, Vec<String>) {
        let mut out = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| out = layout.columns(chart, frame),
        );
        let items = out.unwrap().0;
        let rects = items
            .iter()
            .filter_map(|it| match it {
                Item::Rect(r) if r.color == green => Some(r.clone()),
                _ => None,
            })
            .collect();
        let texts = items
            .into_iter()
            .filter_map(|it| match it {
                Item::Glyphs(run) => Some(run.text),
                _ => None,
            })
            .collect();
        (rects, texts)
    };

    // Single series [12, 36]: without error bars auto max is 40; with fixedVal=5 tip hits 41 so
    // auto max expands to 45, and 2 bars * (1 vertical stem + 2 horizontal caps) = 6 green rects.
    let mut cols = three_reds(ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: crate::chart::BarStacking::Clustered,
    });
    cols.series = vec![black_series(&["12", "36"])];
    cols.categories = 2;
    cols.series_error_bars = vec![Some(ErrorBars {
        bar_type: ErrorBarType::Both,
        value: ErrorBarValue::Fixed(decimal("5")),
        end_cap: true,
        look: look.clone(),
    })];
    let (rects, texts) = render_green(&cols);
    assert_eq!(rects.len(), 6);
    assert!(texts.iter().any(|t| t == "45"), "{texts:?}");

    // noEndCap emits only the 2 stems (no caps).
    cols.series_error_bars[0].as_mut().unwrap().end_cap = false;
    assert_eq!(render_green(&cols).0.len(), 2);

    // Horizontal bars with stdDev draw identical x-centered stems around the series mean (24).
    let mut bars = cols;
    bars.group = ChartGroup::Bars {
        gap: 150,
        overlap: 0,
        stacking: crate::chart::BarStacking::Clustered,
    };
    bars.series_error_bars = vec![Some(ErrorBars {
        bar_type: ErrorBarType::Both,
        value: ErrorBarValue::StdDev(decimal("1")),
        end_cap: false,
        look,
    })];
    let (h_rects, _) = render_green(&bars);
    assert_eq!(h_rects.len(), 2);
    assert_eq!(h_rects[0].x, h_rects[1].x);
    assert_eq!(h_rects[0].width, h_rects[1].width);
}

#[test]
fn draws_dual_axis_line_charts_with_independent_scales() {
    use crate::chart::{LabelFormat, SecondaryValueAxis};
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let mut chart = three_reds(ChartGroup::Lines {
        looks: vec![plain_look(), plain_look()],
        stacking: crate::chart::BarStacking::Clustered,
        extras: None,
        secondary: Some((1, crate::chart::BarStacking::Clustered)),
    });
    chart.series = vec![black_series(&["10", "30"]), black_series(&["100", "300"])];
    chart.categories = 2;
    chart.scale = SetScale {
        min: Some(decimal("0")),
        max: Some(decimal("40")),
        major_unit: Some(decimal("20")),
        ..SetScale::default()
    };
    chart.secondary_axis = Some(Box::new(SecondaryValueAxis {
        scale: SetScale {
            min: Some(decimal("0")),
            max: Some(decimal("400")),
            major_unit: Some(decimal("200")),
            ..SetScale::default()
        },
        format: LabelFormat::all_digits(),
        label_size: chart.value_label_size,
        font: FontRef::MinorLatin,
        style: crate::chart::AxisTextStyle::default(),
        label_fill: None,
        line: ShapeLook::plain(Geometry::Line, None, None),
        ticks: crate::chart::AxisTicks::NONE,
        title: None,
        display_units: None,
        unit_label: None,
        labels_hidden: false,
        gridlines: None,
        category_crossing: crate::chart::CategoryCrossing::AutoZero,
    }));
    let mut out = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| out = layout.columns(&chart, frame),
    );
    let items = out.unwrap().0;
    let texts: Vec<String> = items
        .iter()
        .filter_map(|it| match it {
            Item::Glyphs(run) => Some(run.text.clone()),
            _ => None,
        })
        .collect();
    assert!(texts.iter().any(|t| t == "40"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "400"), "{texts:?}");
}

#[test]
fn paints_gradient_pie_slices_3d_pies_and_line_markers() {
    use crate::chart::{Marker, MarkerSymbol, PieExplosion, PieLabelPlace, PieView, SliceFill};
    use f_office_drawingml::gradient::LinearGradient;

    let grad_xml = format!(
        r#"<a:gradFill xmlns:a="{A}"><a:gsLst><a:gs pos="0"><a:srgbClr val="1F4E79"/></a:gs><a:gs pos="100000"><a:srgbClr val="D9E1F2"/></a:gs></a:gsLst><a:lin ang="5400000" scaled="1"/></a:gradFill>"#,
        A = crate::ns::A
    );
    let doc = f_office_xml::Document::parse(grad_xml.as_bytes(), &f_office_xml::Limits::default())
        .unwrap();
    let grad = LinearGradient::read(
        &doc,
        doc.root().unwrap(),
        &mut f_office_warnings::Warnings::new(),
    )
    .expect("linear gradient parses");
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let render = |chart: &Columns| {
        let mut out = None;
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| out = layout.columns(chart, frame),
        );
        out.unwrap().0
    };
    let grads = |items: &[Item]| {
        items
            .iter()
            .filter(|it| matches!(it, Item::Gradient(_)))
            .count()
    };

    let mut pie2d = three_reds(ChartGroup::Pie {
        first_angle: 0,
        view: None,
        fills: vec![
            SliceFill::Gradient(grad.clone()),
            SliceFill::Color(DrawColor::rgb(Rgb::BLACK)),
        ],
        outlines: vec![None; 2],
        labels: PieLabelPlace::Center,
        explosion: PieExplosion {
            series: 0,
            slices: vec![0; 2],
        },
        leaders: None,
    });
    pie2d.series = vec![black_series(&["40", "60"])];
    pie2d.categories = 2;
    pie2d.category_names = Some(vec!["North".into(), "South".into()]);
    pie2d.legend = Some(LegendPlace::Bottom);
    assert_eq!(grads(&render(&pie2d)), 2, "1 slice + 1 legend swatch");

    let mut pie3d = pie2d.clone();
    if let ChartGroup::Pie { view, .. } = &mut pie3d.group {
        *view = Some(PieView {
            tilt: 30,
            field_of_view: 15,
            height_percent: 100,
        });
    }
    let items3d = render(&pie3d);
    assert!(items3d.iter().any(|it| matches!(
        it,
        Item::Image(img) if img.image.format == f_office_paint::ImageFormat::EffectPicture
    )));
    assert_eq!(grads(&items3d), 1, "1 gradient legend swatch on 3-D pie");

    let mut lines = three_reds(ChartGroup::Lines {
        looks: vec![LineLook {
            marker: Some(Marker {
                symbol: MarkerSymbol::Circle,
                size: Some(points(10)),
                fill: None,
                gradient: Some(grad),
                outline: None,
                style_color: None,
            }),
            ..plain_look()
        }],
        stacking: crate::chart::BarStacking::Clustered,
        extras: None,
        secondary: None,
    });
    lines.series = vec![black_series(&["10", "20"])];
    lines.series[0].name = Some("S1".into());
    lines.categories = 2;
    lines.legend = Some(LegendPlace::Bottom);
    assert_eq!(grads(&render(&lines)), 3, "2 points + 1 legend key");
}

#[test]
fn connects_line_across_empty_date_slots_and_breaks_on_explicit_blank() {
    use crate::chart::ChartGroup;

    let red = Rgb::from_hex("FF0000").unwrap();
    let stroke_paths = |chart: &Columns| {
        let items = font_line_items(chart).0;
        items
            .into_iter()
            .filter(|it| matches!(it, Item::Path(p) if p.color == red))
            .count()
    };

    let make_line = |empty_slots: Vec<bool>| {
        let mut chart = three_reds(ChartGroup::Lines {
            looks: vec![plain_look()],
            stacking: crate::chart::BarStacking::Clustered,
            extras: None,
            secondary: None,
        });
        chart.categories = 4;
        chart.series = vec![Series {
            name: None,
            fill: SeriesFill::Color(DrawColor::rgb(red)),
            values: vec![Some(decimal("10")), None, None, Some(decimal("30"))],
            labels: SeriesLabels::Hidden,
        }];
        chart.empty_date_slots = vec![empty_slots];
        chart
    };

    // Unpopulated calendar slots connect into a single continuous line segment.
    assert_eq!(stroke_paths(&make_line(vec![false, true, true, false])), 1);
    // An explicit blank value in the middle breaks the line (no 2-point run on either side).
    assert_eq!(stroke_paths(&make_line(vec![false, false, true, false])), 0);
}

#[test]
fn draws_horizontal_3d_bars_with_vertical_gridlines_and_legend_order() {
    use crate::chart::{BarStacking, ChartGroup, ColumnView, LegendPlace, WallLook};

    let make = |stacking: BarStacking| {
        let mut chart = three_reds(ChartGroup::Columns3D {
            horizontal: true,
            gap: 150,
            gap_depth: 150,
            stacking,
            depth_series: false,
            view: ColumnView {
                tilt: 15,
                turn: 20,
                depth: 100,
                height_percent: None,
                perspective: None,
            },
            walls: Box::new([
                WallLook::default(),
                WallLook::default(),
                WallLook::default(),
            ]),
            shapes: Vec::new(),
        });
        chart.categories = 2;
        chart.category_names = Some(vec!["Q1".into(), "Q2".into()]);
        chart.legend = Some(LegendPlace::Bottom);
        chart.series = vec![
            Series {
                name: Some("Alpha".into()),
                ..black_series(&["40", "60"])
            },
            Series {
                name: Some("Beta".into()),
                ..black_series(&["30", "20"])
            },
        ];
        chart
    };
    let render = |chart: &Columns| {
        let mut out = None;
        with_layout_on(
            |p| {
                p.with_variant(ChartPlotArea::FontLines)
                    .with_variant(crate::quirks::ChartColumns3D::Picture)
                    .with_variant(crate::quirks::ChartHorizontalBars::Turned)
                    .with_variant(crate::quirks::ChartStackedBars::Stacked)
                    .with_variant(crate::quirks::ChartStyleLook::StyleTwo)
            },
            |layout| {
                let frame = Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: points(432),
                    bottom: points(252),
                };
                out = layout.columns(chart, frame);
            },
        );
        out.unwrap().0
    };

    let clustered = render(&make(BarStacking::Clustered));
    assert!(clustered.iter().any(|it| matches!(
        it,
        Item::Image(img) if img.image.format == f_office_paint::ImageFormat::EffectPicture
    )));
    let legend_x = |items: &[Item], name: &str| {
        runs_of(items)
            .into_iter()
            .find(|(t, _, _)| *t == name)
            .map(|(_, x, _)| x)
            .unwrap()
    };
    // Clustered horizontal 3-D bars reverse bottom legend (Beta before Alpha).
    assert!(legend_x(&clustered, "Beta") < legend_x(&clustered, "Alpha"));
    // Stacked horizontal 3-D bars keep forward bottom legend (Alpha before Beta).
    let stacked = render(&make(BarStacking::Stacked));
    assert!(legend_x(&stacked, "Alpha") < legend_x(&stacked, "Beta"));
}

/// The outer shadow of the effect list of a shape's properties that holds `effects`.
fn outer_shadow(effects: &str) -> f_office_drawingml::effect::OuterShadow {
    let doc = Document::parse(
        format!(
            r#"<a:spPr xmlns:a="{}"><a:effectLst>{effects}</a:effectLst></a:spPr>"#,
            crate::ns::A
        )
        .as_bytes(),
        &Limits::default(),
    )
    .unwrap();
    f_office_drawingml::effect::effects(&doc, doc.root().unwrap(), &mut Warnings::new()).unwrap()
}

/// The shadow of the chart styles of Word 2007: a blur of 3.15 pt, 1.81 pt down, black at 35%.
const WORD_2007_SHADOW: &str = r#"<a:outerShdw blurRad="40000" dist="23000" dir="5400000" rotWithShape="0"><a:srgbClr val="000000"><a:alpha val="35000"/></a:srgbClr></a:outerShdw>"#;

/// An opaque red shadow without a blur, 6 pt to the right.
const SHARP_RED_SHADOW: &str = r#"<a:outerShdw dist="76200" algn="ctr" rotWithShape="0"><a:srgbClr val="FF0000"/></a:outerShdw>"#;

/// Whether `item` is a picture.
fn is_picture(item: &Item) -> bool {
    matches!(item, Item::Image(_))
}

#[test]
fn casts_the_shadows_of_bar_series_before_every_bar_inside_the_plot_area_s_clip() {
    use crate::chart::{PointEffect, SeriesShadows};
    use crate::quirks::ChartShadows;
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let mut chart = drawn_text_columns();
    chart.series_shadows = vec![
        SeriesShadows {
            series: PointEffect::Own(Some(outer_shadow(WORD_2007_SHADOW))),
            points: Vec::new(),
        },
        SeriesShadows::default(),
    ];
    for (shadows, groups) in [(ChartShadows::Picture, 1), (ChartShadows::Unknown, 0)] {
        let mut painted = None;
        with_layout_on(
            |p| {
                p.with_variant(ChartPlotArea::FontLines)
                    .with_variant(shadows)
            },
            |layout| painted = layout.columns(&chart, frame),
        );
        let (items, _) = painted.unwrap();
        let cast: Vec<usize> = (0..items.len())
            .filter(|&at| {
                matches!(&items[at], Item::Group(group)
                    if group.clip.is_some() && group.items.iter().all(is_picture))
            })
            .collect();
        assert_eq!(cast.len(), groups, "{shadows:?}");
        assert!(!items.iter().any(is_picture), "{shadows:?}");
        if let [at] = cast[..] {
            // The first series' four bars cast one picture, and the first bar follows it.
            let Item::Group(group) = &items[at] else {
                unreachable!()
            };
            assert_eq!(group.items.len(), 1);
            assert!(matches!(items[at + 1], Item::Rect(_)));
        }
    }
}

#[test]
fn casts_the_shadow_of_each_slice_before_the_first_slice() {
    use crate::chart::{PieLabelPlace, PointEffect, SeriesLabels, SeriesShadows};
    use crate::quirks::ChartShadows;
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let mut chart = pie_columns(
        &[40, 60, 80],
        pie_value_label(crate::chart::DataLabelPosition::BestFit),
        PieLabelPlace::BestFit,
        None,
    );
    chart.series[0].labels = SeriesLabels::Hidden;
    // The second point writes an effect list without a shadow, and the third its own shadow.
    chart.series_shadows = vec![SeriesShadows {
        series: PointEffect::Own(Some(outer_shadow(WORD_2007_SHADOW))),
        points: vec![
            (1, PointEffect::Own(None)),
            (2, PointEffect::Own(Some(outer_shadow(SHARP_RED_SHADOW)))),
        ],
    }];
    let lay_out = |shadows: ChartShadows| {
        let mut painted = None;
        with_layout_on(
            |p| {
                p.with_variant(ChartPlotArea::FontLines)
                    .with_variant(crate::quirks::ChartPies::Inscribed)
                    .with_variant(shadows)
            },
            |layout| painted = layout.columns(&chart, frame),
        );
        painted.unwrap().0
    };
    let red = Rgb { r: 255, g: 0, b: 0 };
    let cast = lay_out(ChartShadows::Picture);
    // The first slice's picture inside the frame drawn inward to the dots, then the third
    // slice's red path without a clip, then the three slices.
    let Item::Group(group) = &cast[0] else {
        panic!("not a group: {:?}", cast[0]);
    };
    assert_eq!(
        (group.items.len(), group.items.iter().all(is_picture)),
        (1, true)
    );
    assert!(matches!(&cast[1], Item::Path(path) if path.color == red));
    assert!(
        cast[2..5]
            .iter()
            .all(|item| matches!(item, Item::Path(path) if path.color != red))
    );
    let plain = lay_out(ChartShadows::Unknown);
    assert_eq!(plain.len(), cast.len() - 2);
}

#[test]
fn draws_a_3d_pie_with_a_shadow_smaller_and_leaves_the_shadow_out() {
    use crate::chart::{PieLabelPlace, PieView, PointEffect, SeriesLabels, SeriesShadows};
    use crate::quirks::ChartShadows;
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let mut chart = pie_columns(
        &[40, 60, 80],
        pie_value_label(crate::chart::DataLabelPosition::BestFit),
        PieLabelPlace::BestFit,
        None,
    );
    chart.series[0].labels = SeriesLabels::Hidden;
    chart.series_shadows = vec![SeriesShadows {
        series: PointEffect::Theme,
        points: vec![(2, PointEffect::Own(Some(outer_shadow(WORD_2007_SHADOW))))],
    }];
    if let ChartGroup::Pie { view, .. } = &mut chart.group {
        *view = Some(PieView {
            tilt: 30,
            field_of_view: 15,
            height_percent: 100,
        });
    }
    // The opaque pixels of the only picture, and those of a low alpha, such as a shadow's of 35%.
    let pixels = |shadows: ChartShadows| {
        let mut painted = None;
        with_layout_on(
            |p| {
                p.with_variant(ChartPlotArea::FontLines)
                    .with_variant(crate::quirks::ChartPies::Inscribed)
                    .with_variant(shadows)
            },
            |layout| painted = layout.columns(&chart, frame),
        );
        let items = painted.unwrap().0;
        let [Item::Image(picture)] = items.as_slice() else {
            panic!("not one picture: {items:?}");
        };
        let data = picture.image.load_bytes().unwrap();
        let drawn = f_office_effects::draw(&data, u64::MAX).unwrap();
        let alphas = drawn.pixels.as_chunks::<4>().0.iter().map(|pixel| pixel[3]);
        (
            alphas.clone().filter(|alpha| *alpha == 255).count(),
            alphas.filter(|alpha| (1..=89).contains(alpha)).count(),
        )
    };
    let (cast, plain) = (pixels(ChartShadows::Picture), pixels(ChartShadows::Unknown));
    assert!(cast.0 < plain.0 * 97 / 100, "{cast:?} {plain:?}");
    assert!(cast.1 <= plain.1 * 11 / 10, "{cast:?} {plain:?}");
}

/// Lays out `group` with its first point's value label moved by `(dx, dy)` and red leader lines
/// enabled, returning the count of drawn red leader paths and their endpoint x-coordinates.
fn red_leader_paths(
    group: ChartGroup,
    frame: Edges<Length>,
    (dx, dy): (&str, &str),
) -> (usize, Vec<Length>) {
    use crate::chart::{
        DataLabelPosition, LeaderLines, PointLabelLayout, PointLabelOverride, PointLabelSpec,
        SeriesLabels,
    };
    use crate::quirks::ChartDataLabels;
    use f_office_paint::PathCommand;

    let red = Rgb::from_hex("C00000").unwrap();
    let mut base = outside_end_values_text();
    if matches!(group, ChartGroup::Lines { .. }) {
        base.position = DataLabelPosition::Default;
    }
    let point_label = base.clone();
    base.leader_lines = Some(LeaderLines {
        look: Some(ShapeLook::plain(
            Geometry::Line,
            None,
            Some((red, points(2))),
        )),
        dash: None,
    });
    base.point_overrides = vec![(
        0,
        PointLabelOverride::Custom(Box::new(PointLabelSpec {
            label: point_label,
            rich_lines: None,
            layout: PointLabelLayout::Offset {
                dx: decimal(dx),
                dy: decimal(dy),
            },
        })),
    )];
    let mut chart = three_reds(group);
    chart.series[0].labels = SeriesLabels::Values(Box::new(base));
    let mut out = None;
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartDataLabels::OuterEnd)
        },
        |layout| out = layout.columns(&chart, frame),
    );
    let items = out.unwrap().0;
    let leaders = items
        .iter()
        .filter(|i| matches!(i, Item::Path(p) if p.color == red))
        .count();
    let xs = items
        .iter()
        .filter_map(|i| match i {
            Item::Path(p) if p.color == red => Some(&p.commands),
            _ => None,
        })
        .flatten()
        .filter_map(|c| match c {
            PathCommand::MoveTo(pt) | PathCommand::LineTo(pt) => Some(pt.x),
            _ => None,
        })
        .collect();
    (leaders, xs)
}

#[test]
fn draws_bar_column_and_line_leader_lines_and_keeps_moved_labels_in_frame() {
    use crate::chart::{BarStacking, ColumnView, WallLook};

    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let cols = ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
    };
    let cols_3d = ChartGroup::Columns3D {
        horizontal: false,
        gap: 150,
        gap_depth: 0,
        stacking: BarStacking::Clustered,
        depth_series: false,
        view: ColumnView {
            tilt: 20,
            turn: 30,
            depth: 150,
            height_percent: None,
            perspective: None,
        },
        walls: Box::new([
            WallLook::default(),
            WallLook::default(),
            WallLook::default(),
        ]),
        shapes: Vec::new(),
    };
    let bars = ChartGroup::Bars {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
    };
    let lines = ChartGroup::Lines {
        looks: vec![plain_look(), plain_look(), plain_look()],
        stacking: BarStacking::Clustered,
        extras: None,
        secondary: None,
    };
    assert_eq!(
        red_leader_paths(cols.clone(), frame, ("-0.15", "-0.15")).0,
        1
    );
    assert_eq!(red_leader_paths(cols.clone(), frame, ("0", "0")).0, 0);
    assert_eq!(red_leader_paths(cols_3d, frame, ("0.15", "-0.15")).0, 1);
    assert_eq!(red_leader_paths(bars, frame, ("0.15", "-0.15")).0, 1);
    assert_eq!(red_leader_paths(lines, frame, ("-0.15", "-0.15")).0, 1);
    // Label pushed far past the left frame edge stays inside the frame.
    let (clamped, xs) = red_leader_paths(cols, frame, ("-0.9", "-0.05"));
    assert_eq!(clamped, 1);
    assert!(!xs.is_empty() && xs.iter().all(|&x| x >= frame.left && x <= frame.right));
}

#[test]
fn paints_data_label_box_fill_border_shadow_and_excludes_legend_key() {
    use crate::chart::{
        BarStacking, DataLabelBox, DataLabelParts, DataLabelPosition, LabelKeyMode, SeriesLabels,
    };
    use crate::quirks::{ChartDataLabels, ChartShadows};
    use f_office_drawingml::shape::{Geometry, ShapeLook};
    use f_office_warnings::Warnings;

    let fill_rgb = Rgb::from_hex("D9E1F2").unwrap();
    let line_rgb = Rgb::from_hex("2F5597").unwrap();
    let shadow_xml = concat!(
        r#"<a:spPr xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">"#,
        r#"<a:effectLst><a:outerShdw blurRad="50800" dist="38100" dir="2700000" algn="tl" rotWithShape="0">"#,
        r#"<a:prstClr val="black"><a:alpha val="40000"/></a:prstClr></a:outerShdw></a:effectLst></a:spPr>"#,
    );
    let shadow_doc =
        f_office_xml::Document::parse(shadow_xml.as_bytes(), &f_office_xml::Limits::default())
            .unwrap();
    let shadow = f_office_drawingml::effect::effects(
        &shadow_doc,
        shadow_doc.root().unwrap(),
        &mut Warnings::new(),
    );
    let box_look = DataLabelBox {
        look: ShapeLook::plain(Geometry::Rect, Some(fill_rgb), Some((line_rgb, points(1)))),
        gradient: None,
        shadow,
    };

    let render_items = |with_key: bool, shadows: ChartShadows| {
        let mut chart = three_reds(ChartGroup::Columns {
            gap: 150,
            overlap: 0,
            stacking: BarStacking::Clustered,
        });
        chart.series.truncate(1);
        let mut labels = outside_end_values_text();
        labels.position = DataLabelPosition::OutsideEnd;
        labels.parts = DataLabelParts {
            legend_key: LabelKeyMode::of(with_key),
            ..DataLabelParts::default()
        };
        labels.box_look = Some(Box::new(box_look.clone()));
        chart.series[0].labels = SeriesLabels::Values(Box::new(labels));

        let frame = Edges {
            left: points(72),
            top: points(85),
            right: points(504),
            bottom: points(337),
        };
        let mut out = None;
        with_layout_on(
            |p| {
                p.with_variant(ChartPlotArea::FontLines)
                    .with_variant(ChartDataLabels::OuterEnd)
                    .with_variant(shadows)
            },
            |layout| out = layout.columns(&chart, frame),
        );
        out.unwrap().0
    };

    let count_images = |items: &[Item]| -> usize {
        items
            .iter()
            .map(|it| match it {
                Item::Image(_) => 1,
                Item::Group(g) => g
                    .items
                    .iter()
                    .filter(|inner| matches!(inner, Item::Image(_)))
                    .count(),
                _ => 0,
            })
            .sum()
    };
    let fill_rects = |items: &[Item]| -> Vec<f_office_paint::Rect> {
        items
            .iter()
            .filter_map(|it| match it {
                Item::Rect(r) if r.color == fill_rgb => Some(r.clone()),
                _ => None,
            })
            .collect()
    };

    let no_shadow = render_items(false, ChartShadows::Unknown);
    assert_eq!(count_images(&no_shadow), 0);
    let plain_boxes = fill_rects(&no_shadow);
    assert_eq!(plain_boxes.len(), 2);

    let with_shadow = render_items(false, ChartShadows::Picture);
    assert_eq!(count_images(&with_shadow), 2);

    // Legend key stands outside to the left of the label box, so the painted box width stays equal
    // to the no-key box width while shifting right past the key.
    let with_key = render_items(true, ChartShadows::Unknown);
    let key_boxes = fill_rects(&with_key);
    assert_eq!(key_boxes.len(), 2);
    assert_eq!(key_boxes[0].width, plain_boxes[0].width);
    assert!(key_boxes[0].x > plain_boxes[0].x);
}

#[test]
fn boxed_pie_best_fit_places_full_box_inward_relative_to_plain_label() {
    use crate::chart::{
        DataLabelBox, DataLabelParts, DataLabelPosition, PercentMode, PieLabelPlace,
    };
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let run_pie = |with_box: bool| {
        let mut labels = pie_value_label(DataLabelPosition::BestFit);
        labels.parts = DataLabelParts {
            show_cat_name: true,
            show_val: false,
            percent: PercentMode::Integer,
            ..DataLabelParts::default()
        };
        if with_box {
            labels.box_look = Some(Box::new(DataLabelBox {
                look: ShapeLook::plain(
                    Geometry::Rect,
                    Some(Rgb::from_hex("404040").unwrap()),
                    None,
                ),
                gradient: None,
                shadow: None,
            }));
        }
        let (drawn, starts) = lay_out_pie_labels(&[29, 17, 24, 30], labels, PieLabelPlace::BestFit);
        assert!(drawn);
        starts
            .into_iter()
            .find_map(|(text, x, y)| (text == "S1").then_some((x, y)))
            .unwrap()
    };

    let plain_pos = run_pie(false);
    let boxed_pos = run_pie(true);
    // Boxed pie bestFit fits the full box + insets inside the top-right slice, shifting inward
    // (to the left) relative to bare line-span fitting.
    assert!(boxed_pos.0 < plain_pos.0);
}

#[test]
fn paints_gradient_gridlines_box_border_and_line_series_over_combined_bounds() {
    use f_office_drawingml::shape::ShapeLook;
    use f_office_warnings::Warnings;
    use f_office_xml::{Document, Limits};

    let read_ln = |ang: u32, alpha: bool| {
        let stops = if alpha {
            r#"<a:gs pos="100000"><a:srgbClr val="0000FF"><a:alpha val="40000"/></a:srgbClr></a:gs><a:gs pos="0"><a:srgbClr val="FF0000"><a:alpha val="60000"/></a:srgbClr></a:gs>"#
        } else {
            r#"<a:gs pos="0"><a:srgbClr val="FF0000"/></a:gs><a:gs pos="100000"><a:srgbClr val="0000FF"/></a:gs>"#
        };
        let xml = format!(
            r#"<c:spPr xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:ln w="38100"><a:gradFill><a:gsLst>{stops}</a:gsLst><a:lin ang="{ang}" scaled="0"/></a:gradFill></a:ln></c:spPr>"#
        );
        let doc = Document::parse(xml.as_bytes(), &Limits::default()).unwrap();
        ShapeLook::read_line(&doc, doc.root().ok(), &mut Warnings::new())
    };

    let mut chart = three_reds(ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
    });
    chart.gridlines = Some(read_ln(5_400_000, false));
    chart.plot_area_look = Some(Box::new(read_ln(0, false)));
    chart.axis = read_ln(0, false);

    let (items, _) = font_line_items(&chart);
    let grads = gradients_of(&items);
    // 1 combined gridlines group gradient + 1 plot-area border ring gradient + 1 catAx gradient.
    assert_eq!(grads.len(), 3);
    // Combined vertical gridlines gradient spans multiple horizontal lines vertically.
    assert!(grads[0].end.y > grads[0].start.y + points(40));
    // Plot-area border gradient spans left-to-right across the plot box.
    assert!(grads[1].end.x > grads[1].start.x + points(100));

    // Translucent unordered-stop gridlines paint one effect-picture gradient image.
    let mut trans_chart = three_reds(ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
    });
    trans_chart.gridlines = Some(read_ln(5_400_000, true));
    let (trans_items, _) = font_line_items(&trans_chart);
    let images: usize = trans_items
        .iter()
        .filter(|item| matches!(item, Item::Image(_)))
        .count();
    assert_eq!(images, 1);

    // Gradient line-chart series paints both the stroked polyline and legend key as gradients.
    let mut line_chart = three_reds(ChartGroup::Lines {
        looks: vec![crate::chart::LineLook {
            width: Some(crate::chart::StyleWidth::Set(points(4))),
            compound: f_office_drawingml::shape::CompoundLine::Single,
            dash: None,
            marker: None,
            form: crate::chart::LineForm::Straight,
        }],
        stacking: BarStacking::Clustered,
        secondary: None,
        extras: None,
    });
    line_chart.series.truncate(1);
    line_chart.series[0].fill = SeriesFill::Gradient(upward_gradient());
    let (line_items, _) = font_line_items(&line_chart);
    let line_grads = gradients_of(&line_items);
    assert_eq!(line_grads.len(), 2);
}

#[test]
fn paints_unwritten_marker_parts_in_style_color_not_explicit_line_color() {
    use crate::chart::{Marker, MarkerOutline, MarkerSymbol, StyleWidth};

    let orange = Rgb {
        r: 0xED,
        g: 0x7D,
        b: 0x31,
    };
    let green = Rgb {
        r: 0x00,
        g: 0x80,
        b: 0x00,
    };
    let mut chart = three_reds(ChartGroup::Lines {
        looks: vec![crate::chart::LineLook {
            width: Some(StyleWidth::Set(points(2))),
            compound: f_office_drawingml::shape::CompoundLine::Single,
            dash: None,
            marker: Some(Marker {
                symbol: MarkerSymbol::Circle,
                size: Some(points(8)),
                fill: None,
                gradient: None,
                outline: Some(MarkerOutline {
                    color: None,
                    width: StyleWidth::Set(points(1)),
                }),
                style_color: Some(DrawColor::rgb(orange)),
            }),
            form: crate::chart::LineForm::Straight,
        }],
        stacking: BarStacking::Clustered,
        secondary: None,
        extras: None,
    });
    chart.series.truncate(1);
    chart.series[0].fill = SeriesFill::Color(DrawColor::rgb(green));
    let (items, _) = font_line_items(&chart);
    let green_paths = items
        .iter()
        .filter(|it| matches!(it, Item::Path(p) if p.color == green))
        .count();
    let orange_paths = items
        .iter()
        .filter(|it| matches!(it, Item::Path(p) if p.color == orange))
        .count();
    assert!(
        green_paths >= 2,
        "line and legend key painted in explicit green, got {green_paths}"
    );
    assert!(
        orange_paths >= 3,
        "marker fill and outline painted in independent style color (#ED7D31), got {orange_paths}"
    );
}

fn mid_cat_test_line() -> Columns {
    use crate::chart::{AxisTicks, ChartTicks, LineForm, LineLook, StyleWidth, TickMark};

    let mut chart = three_reds(ChartGroup::Lines {
        looks: vec![LineLook {
            width: Some(StyleWidth::Set(points(2))),
            compound: f_office_drawingml::shape::CompoundLine::Single,
            dash: None,
            marker: None,
            form: LineForm::Straight,
        }],
        stacking: BarStacking::Clustered,
        secondary: None,
        extras: None,
    });
    chart.series.truncate(1);
    chart.categories = 3;
    chart.series[0].values = vec![
        Some(decimal("10")),
        Some(decimal("30")),
        Some(decimal("20")),
    ];
    chart.axis = f_office_drawingml::shape::ShapeLook::plain(
        f_office_drawingml::shape::Geometry::Line,
        None,
        Some((
            Rgb {
                r: 0x89,
                g: 0x89,
                b: 0x89,
            },
            points(1),
        )),
    );
    chart.ticks = ChartTicks {
        category: AxisTicks {
            major: TickMark::Outside,
            minor: TickMark::None,
        },
        value: AxisTicks::NONE,
    };
    chart.category_names = Some(vec!["Q1".into(), "Q2".into(), "Q3".into()]);
    chart
}

fn category_tick_xs(items: &[Item]) -> Vec<Length> {
    let mut xs: Vec<Length> = items
        .iter()
        .filter_map(|it| match it {
            Item::Rect(r) if r.width < r.height && r.height > points(1) && r.height < points(8) => {
                Some(r.x)
            }
            _ => None,
        })
        .collect();
    xs.sort();
    xs
}

fn first_line_x_span(items: &[Item], color: Rgb) -> (Length, Length) {
    use f_office_paint::PathCommand;

    let cmds = items
        .iter()
        .find_map(|it| match it {
            Item::Path(p) if p.color == color => Some(&p.commands),
            _ => None,
        })
        .unwrap();
    let xs = cmds.iter().filter_map(|cmd| match *cmd {
        PathCommand::MoveTo(pt) | PathCommand::LineTo(pt) => Some(pt.x),
        _ => None,
    });
    (xs.clone().min().unwrap(), xs.max().unwrap())
}

#[test]
fn places_mid_cat_lines_ticks_and_overhangs() {
    use crate::chart::CategoryCross;

    let color = Rgb { r: 1, g: 0, b: 0 };
    let line_between = mid_cat_test_line();
    let mut line_mid = line_between.clone();
    line_mid.axis_forms.category_cross = CategoryCross::symmetric(true);
    let mut line_mid_long = line_mid.clone();
    line_mid_long.category_names = Some(vec!["Q1".into(), "Q2".into(), "LongFinalCat".into()]);

    let (between_items, _) = font_line_items(&line_between);
    let (mid_items, _) = font_line_items(&line_mid);
    let (long_items, _) = font_line_items(&line_mid_long);
    assert_eq!(category_tick_xs(&between_items).len(), 4);
    assert_eq!(category_tick_xs(&mid_items).len(), 3);
    let (between_min, between_max) = first_line_x_span(&between_items, color);
    let (mid_min, mid_max) = first_line_x_span(&mid_items, color);
    let (_, long_max) = first_line_x_span(&long_items, color);
    assert!(mid_min < between_min);
    assert!(mid_max > between_max);
    assert!(long_max < mid_max);

    let mut single = line_mid;
    single.categories = 1;
    single.category_names = Some(vec!["VeryLongSingleCategoryName".into()]);
    single.series[0].values.truncate(1);
    let (single_items, _) = font_line_items(&single);
    let single_ticks = category_tick_xs(&single_items);
    assert_eq!(single_ticks.len(), 2);
    single.category_names = Some(vec!["A".into()]);
    let (short_items, _) = font_line_items(&single);
    assert!(single_ticks[0] > category_tick_xs(&short_items)[0]);
}

#[test]
fn places_mixed_dual_axis_cross_between_and_clips_mid_cat_columns() {
    use crate::chart::CategoryCross;

    let color = Rgb { r: 1, g: 0, b: 0 };
    let base = mid_cat_test_line();
    let mut sym_mid = base.clone();
    sym_mid.axis_forms.category_cross = CategoryCross::symmetric(true);
    let mut mixed = base.clone();
    mixed.axis_forms.category_cross = CategoryCross {
        start_mid: true,
        end_mid: false,
    };

    let (base_items, _) = font_line_items(&base);
    let (sym_items, _) = font_line_items(&sym_mid);
    let (mixed_items, _) = font_line_items(&mixed);
    let ticks = category_tick_xs(&mixed_items);
    assert_eq!(ticks.len(), 3);
    assert!(
        ((ticks[1] - ticks[0]) - (ticks[2] - ticks[1]))
            .units()
            .abs()
            <= points(1).units()
    );
    let (base_min, _) = first_line_x_span(&base_items, color);
    let (_, sym_max) = first_line_x_span(&sym_items, color);
    let (mixed_min, mixed_max) = first_line_x_span(&mixed_items, color);
    assert!(mixed_min < base_min);
    assert!(mixed_max < sym_max);

    let mut cols = three_reds(ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
    });
    cols.axis_forms.category_cross = CategoryCross::symmetric(true);
    let (col_items, _) = font_line_items(&cols);
    assert!(
        col_items
            .iter()
            .any(|it| matches!(it, Item::Group(g) if g.clip.is_some()))
    );
}

fn sized_pie_override(
    label: &DataLabelText,
    x: &str,
    y: &str,
    (w, h): (&str, &str),
    text_align: crate::chart::DataLabelTextAlign,
) -> crate::chart::PointLabelOverride {
    use crate::chart::{PointLabelLayout, PointLabelOverride, PointLabelSize, PointLabelSpec};

    let mut own = label.clone();
    own.text_align = text_align;
    own.manual_size = Some(PointLabelSize {
        width: decimal(w),
        height: decimal(h),
    });
    PointLabelOverride::Custom(Box::new(PointLabelSpec {
        label: own,
        rich_lines: None,
        layout: PointLabelLayout::Edge {
            x: decimal(x),
            y: decimal(y),
        },
    }))
}

#[test]
fn wraps_aligns_and_truncates_c15_manually_sized_data_labels() {
    use crate::chart::{
        DataLabelAlign, DataLabelAnchor, DataLabelPosition, DataLabelTextAlign, PieLabelPlace,
    };

    let mut base = pie_value_label(DataLabelPosition::BestFit);
    base.parts.show_cat_name = true;
    base.parts.show_val = false;
    base.parts.percent = crate::chart::PercentMode::Integer;
    let align = |vertical, horizontal, anchor_center| DataLabelTextAlign {
        vertical,
        horizontal,
        anchor_center,
    };
    base.point_overrides = vec![
        (
            0,
            sized_pie_override(
                &base,
                "0.04",
                "0.06",
                ("0.28", "0.22"),
                align(DataLabelAnchor::Top, DataLabelAlign::Left, false),
            ),
        ),
        (
            1,
            sized_pie_override(
                &base,
                "0.68",
                "0.06",
                ("0.28", "0.22"),
                align(DataLabelAnchor::Center, DataLabelAlign::Center, true),
            ),
        ),
        (
            2,
            sized_pie_override(
                &base,
                "0.68",
                "0.55",
                ("0.28", "0.22"),
                align(DataLabelAnchor::Bottom, DataLabelAlign::Right, false),
            ),
        ),
        (
            3,
            sized_pie_override(
                &base,
                "0.04",
                "0.55",
                ("0.12", "0.06"),
                align(DataLabelAnchor::Center, DataLabelAlign::Center, true),
            ),
        ),
    ];
    let mut chart = pie_columns(&[25, 25, 25, 25], base, PieLabelPlace::BestFit, None);
    chart.category_names = Some(vec![
        "Top Left Sector".into(),
        "Center Mid Sector".into(),
        "Bottom Right Sector".into(),
        "Very Short Box Sector".into(),
    ]);

    let (items, _) = font_line_items(&chart);
    let runs = runs_of(&items);
    let at = |prefix: &str| {
        runs.iter()
            .find(|(t, _, _)| t.starts_with(prefix))
            .copied()
            .unwrap_or_else(|| panic!("missing run starting with {prefix:?} in {runs:?}"))
    };
    let (_, x_top, y_top) = at("Top Left");
    let (_, x_ctr, y_ctr) = at("Center Mid");
    let (_, x_bot, y_bot) = at("Bottom Right");
    let (trunc_text, _, _) = at("Very");

    assert!(y_top < y_ctr);
    assert!(y_bot > y_ctr);
    assert!(x_top < x_ctr);
    assert!(x_bot > x_ctr);
    assert!(
        trunc_text.ends_with('\u{2026}'),
        "expected ellipsis truncation, got {trunc_text:?}"
    );
}

#[test]
fn scales_auto_axis_for_polynomial_trendline_and_places_auto_and_manual_labels() {
    use crate::chart::{Trendline, TrendlineLabel, TrendlineLabelLayout, TrendlineType};
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let make_tl = |manual_layout| Trendline {
        kind: TrendlineType::Poly { order: 4 },
        display_name: "Poly. (S1)".into(),
        look: Some(ShapeLook::plain(
            Geometry::Line,
            None,
            Some((Rgb::BLACK, points(1))),
        )),
        dash: None,
        forward: decimal("0"),
        backward: decimal("0"),
        intercept: None,
        disp_eq: true,
        disp_rsqr: true,
        label: Some(TrendlineLabel {
            rich_lines: None,
            size: half_points(18),
            font: FontRef::MinorLatin,
            bold: false,
            italic: false,
            fill: None,
            box_look: None,
            manual_layout,
        }),
    };

    let mut chart = Columns::plain(
        vec![Series {
            fill: SeriesFill::Color(DrawColor::rgb(Rgb::BLACK)),
            values: [0, 1, 0, 0, 0, 1, 2, 0, 0, 0]
                .map(|v| Some(decimal(&v.to_string())))
                .to_vec(),
            name: Some("S1".into()),
            labels: SeriesLabels::Hidden,
        }],
        10,
        ChartGroup::Columns {
            gap: 150,
            overlap: 0,
            stacking: crate::chart::BarStacking::Clustered,
        },
        None,
    );
    chart.category_names = Some((1..=10).map(|i| format!("C{i}")).collect());
    chart.legend = Some(LegendPlace::Bottom);
    chart.series_trendlines = vec![vec![make_tl(None)]];

    // The degree-4 polynomial dips below 0 between categories 3 and 4, extending the automatic
    // axis below 0 even though all data values are positive.
    let axis = super::ValueAxis::of(&chart).unwrap();
    assert!(
        axis.low < decimal("0"),
        "expected negative axis low from poly dip, got {:?}",
        axis.low
    );
    assert!(matches!(
        super::legend::Keys::of(&chart),
        super::legend::Keys::Lines(_)
    ));

    let (auto_items, _) = font_line_items(&chart);
    let auto_runs = runs_of(&auto_items);
    let auto_r2 = auto_runs
        .iter()
        .find(|(t, _, _)| t.contains("R\u{00B2}"))
        .copied()
        .expect("auto R² label should be painted");
    assert!(
        auto_runs.iter().any(|(t, _, _)| *t == "Poly. (S1)"),
        "legend should include trendline entry"
    );

    // Negative factor x shifts the label left by 0.2 * frame width (432 pt -> 86.4 pt).
    chart.series_trendlines = vec![vec![make_tl(Some(TrendlineLabelLayout {
        x: decimal("-0.2"),
        y: decimal("0"),
        x_edge: false,
        y_edge: false,
    }))]];
    let (shifted_items, _) = font_line_items(&chart);
    let shifted_r2 = runs_of(&shifted_items)
        .into_iter()
        .find(|(t, _, _)| t.contains("R\u{00B2}"))
        .expect("shifted R² label should be painted");
    assert!(shifted_r2.1 < auto_r2.1 - points(50));
}

#[test]
fn uses_automatic_plot_height_for_manual_inner_value_axis_room_units() {
    use crate::chart::{PlotLayout, PlotPlace};

    // Short manual inner plot box (`h = 0.28`) inside a tall chart frame: Word picks value-axis
    // `room_units` from the automatic plot height rather than the shrunk manual inner box height.
    let mut manual_inner = Columns::plain(
        vec![Series {
            fill: SeriesFill::Color(DrawColor::rgb(Rgb::BLACK)),
            values: [12, 20, 5, 3, 25]
                .map(|v| Some(decimal(&v.to_string())))
                .to_vec(),
            name: Some("S1".into()),
            labels: SeriesLabels::Hidden,
        }],
        5,
        ChartGroup::Columns {
            gap: 150,
            overlap: 0,
            stacking: crate::chart::BarStacking::Clustered,
        },
        None,
    );
    manual_inner.category_names = Some(vec![
        "A".into(),
        "B".into(),
        "C".into(),
        "D".into(),
        "E".into(),
    ]);
    manual_inner.legend = None;
    manual_inner.title = None;

    let mut auto_chart = manual_inner.clone();
    manual_inner.plot_place = PlotPlace::Manual(PlotLayout {
        inner: true,
        edges: LayoutBox::edge(
            decimal("0.12"),
            decimal("0.30"),
            decimal("0.80"),
            decimal("0.28"),
        ),
    });
    auto_chart.plot_place = PlotPlace::Automatic;

    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(288),
    };
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(crate::quirks::ChartAxisRoom::LabelLines)
        },
        |layout| {
            let (auto_axis, _, _) = layout.font_line_axes_and_plot(&auto_chart, frame).unwrap();
            let (inner_axis, _, _) = layout
                .font_line_axes_and_plot(&manual_inner, frame)
                .unwrap();
            assert_eq!(inner_axis.unit, auto_axis.unit);
            assert_eq!(inner_axis.high, auto_axis.high);
        },
    );
}

#[test]
fn title_room_and_styled_lines_use_tallest_title_face_line_height() {
    use crate::chart::{ComplexText, TitleParagraph, TitleRun, TitleText};

    let tall_font = FontRef::Name(TALL.family.to_owned());
    let plain_title = |font: FontRef, styled_lines: Option<Vec<TitleParagraph>>| Title {
        lines: 1,
        size: half_points(28),
        font: font.clone(),
        text: Some(TitleText {
            kern: 0,
            lines: vec!["Title".to_owned()],
            font,
            complex: ComplexText::default(),
            bold: false,
            italic: false,
            caps: crate::chart::TextCaps::None,
            fill: None,
            styled_lines,
        }),
        corner: None,
        overlay: false,
    };
    let make_run = |text: &str, font: FontRef| TitleRun {
        text: text.to_owned(),
        size: half_points(28),
        kern: 0,
        bold: false,
        italic: false,
        caps: crate::chart::TextCaps::None,
        font,
        complex: ComplexText::default(),
        fill: None,
        baseline: 0,
    };
    let mixed_para = TitleParagraph {
        runs: vec![
            make_run("Base ", FontRef::MinorLatin),
            make_run("Tall", tall_font.clone()),
        ],
        default_size: half_points(28),
    };

    let base_chart = tall_complex_columns();
    let base_titled = Columns {
        title: Some(plain_title(FontRef::MinorLatin, None)),
        ..base_chart.clone()
    };
    let tall_titled = Columns {
        title: Some(plain_title(tall_font, None)),
        ..base_chart.clone()
    };
    let mixed_titled = Columns {
        title: Some(plain_title(FontRef::MinorLatin, Some(vec![mixed_para]))),
        ..base_chart
    };
    let frame = test_frame();

    crate::layout::testing::with_layout_of(
        &TALL,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let axis = ValueAxis::of(&base_titled).unwrap();
            let base_plot = layout.font_line_plot(&base_titled, &axis, frame).unwrap();
            let tall_plot = layout.font_line_plot(&tall_titled, &axis, frame).unwrap();
            let mixed_plot = layout.font_line_plot(&mixed_titled, &axis, frame).unwrap();
            let delta = thousandths(4_200);
            assert_eq!(
                (
                    tall_plot.top - base_plot.top,
                    mixed_plot.top - base_plot.top
                ),
                (delta, delta)
            );
        },
    );
}

#[test]
fn wrapped_horizontal_legend_balances_columns_across_rows() {
    let base = Columns {
        title: None,
        legend: Some(LegendPlace::Bottom),
        ..named_columns()
    };
    let (_, lines) = font_line_items(&base);
    let side = lines.of_line(450).unwrap();
    let entry_w = name_widths(&base, &["Series_001"])[0] + side + side;
    let frame_for_most = |most: i64| {
        let cap = entry_w.checked_mul(most).unwrap() + entry_w.div_toward_zero(2);
        cap.checked_mul(1_000).unwrap().div_toward_zero(900)
    };
    let row_counts = |names: &[&str], most: i64| {
        let mut chart = named_columns();
        chart.legend = Some(LegendPlace::Bottom);
        chart.series = names
            .iter()
            .map(|name| Series {
                name: Some((*name).into()),
                ..black_series(&["10", "20"])
            })
            .collect();
        let mut items = Vec::new();
        with_layout_on(
            |p| p.with_variant(ChartPlotArea::FontLines),
            |layout| {
                let frame = Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: frame_for_most(most),
                    bottom: points(288),
                };
                items = layout.columns(&chart, frame).unwrap().0;
            },
        );
        let mut rows: Vec<(Length, usize)> = Vec::new();
        for (text, _, y) in runs_of(&items) {
            if !names.contains(&text) {
                continue;
            }
            if let Some((_, count)) = rows.iter_mut().find(|(ry, _)| *ry == y) {
                *count += 1;
            } else {
                rows.push((y, 1));
            }
        }
        rows.sort_by_key(|(y, _)| *y);
        rows.into_iter().map(|(_, n)| n).collect::<Vec<_>>()
    };

    let nine = [
        "Series_001",
        "Series_002",
        "Series_003",
        "Series_004",
        "Series_005",
        "Series_006",
        "Series_007",
        "Series_008",
        "Series_009",
    ];
    // most = 3: n=4 balances to 2+2 (not 3+1).
    assert_eq!(row_counts(&nine[..4], 3), vec![2, 2]);
    // most = 4: n=5 -> 3+2 (not 4+1), n=6 -> 3+3 (not 4+2), n=9 -> 3+3+3 (not 4+4+1).
    assert_eq!(row_counts(&nine[..5], 4), vec![3, 2]);
    assert_eq!(row_counts(&nine[..6], 4), vec![3, 3]);
    assert_eq!(row_counts(&nine, 4), vec![3, 3, 3]);
}

#[test]
fn clustered_inside_bar_labels_clamp_at_in_base_while_stacked_do_not() {
    use crate::chart::DataLabelPosition;
    let make_labels = |position| bar_data_label_values(position, 20);
    let place = |group: &ChartGroup, vals: &[&str], pos: DataLabelPosition, target: &str| {
        let mut chart = drawn_text_columns();
        chart.group = group.clone();
        chart.categories = vals.len();
        chart.category_names = Some((0..vals.len()).map(|i| format!("C{i}")).collect());
        chart.series = vec![Series {
            labels: make_labels(pos),
            ..black_series(vals)
        }];
        data_label_runs(&chart, ChartDataLabels::OuterEnd, target).0[0]
    };
    let col = ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
    };
    let vals = ["-40", "-1", "0", "1", "40"];
    // Clustered vertical columns: short positive (0, 1) and negative (-1) inEnd & ctr clamp to inBase.
    let assert_clamped_y = |val: &str| {
        let base_y = place(&col, &vals, DataLabelPosition::InsideBase, val).1;
        assert_eq!(
            place(&col, &vals, DataLabelPosition::InsideEnd, val).1,
            base_y
        );
        assert_eq!(place(&col, &vals, DataLabelPosition::Center, val).1, base_y);
    };
    assert_clamped_y("0");
    assert_clamped_y("1");
    assert_clamped_y("-1");
    // Tall positive (40) stays above inBase; tall negative (-40) stays below inBase.
    assert!(
        place(&col, &vals, DataLabelPosition::InsideEnd, "40").1
            < place(&col, &vals, DataLabelPosition::InsideBase, "40").1
    );
    assert!(
        place(&col, &vals, DataLabelPosition::InsideEnd, "-40").1
            > place(&col, &vals, DataLabelPosition::InsideBase, "-40").1
    );
    // Clustered horizontal bars: zero/short positive & negative inEnd & ctr clamp to inBase x.
    let bar = ChartGroup::Bars {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
    };
    let assert_clamped_x = |val: &str| {
        let base_x = place(&bar, &vals, DataLabelPosition::InsideBase, val).0;
        assert_eq!(
            place(&bar, &vals, DataLabelPosition::InsideEnd, val).0,
            base_x
        );
        assert_eq!(place(&bar, &vals, DataLabelPosition::Center, val).0, base_x);
    };
    assert_clamped_x("0");
    assert_clamped_x("-1");
    // Stacked columns do NOT clamp short/zero inEnd or ctr at inBase.
    let stacked = ChartGroup::Columns {
        gap: 150,
        overlap: 100,
        stacking: BarStacking::Stacked,
    };
    let pos_vals = ["0", "40"];
    assert!(
        place(&stacked, &pos_vals, DataLabelPosition::InsideEnd, "0").1
            > place(&stacked, &pos_vals, DataLabelPosition::InsideBase, "0").1
    );
}

#[test]
fn omits_zero_length_bars_even_when_plot_edge_is_off_device_grid() {
    let fill_rgb = Rgb::from_hex("B4C7E7").unwrap();
    let outline_rgb = Rgb::from_hex("C00000").unwrap();
    let mut chart = named_columns();
    chart.legend = None;
    chart.categories = 3;
    chart.category_names = Some(vec!["Z0".into(), "Pos".into(), "Z1".into()]);
    chart.series = vec![Series {
        fill: SeriesFill::Color(DrawColor::rgb(fill_rgb)),
        values: vec![
            Some(Decimal {
                digits: 0,
                exponent: -2,
            }),
            Some(decimal("40")),
            Some(decimal("0")),
        ],
        name: Some("S1".into()),
        labels: SeriesLabels::Hidden,
    }];
    chart.series_outlines = vec![Some(ShapeLook::plain(
        Geometry::Rect,
        None,
        Some((outline_rgb, Length::from_emus(19_050).unwrap())),
    ))];
    let mut items = Vec::new();
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            // Frame bottom off the 0.25 pt device grid so crossing != device.snap(crossing).
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(360),
                bottom: thousandths(252_130),
            };
            items = layout.columns(&chart, frame).unwrap().0;
        },
    );
    let bar_fills = items
        .iter()
        .flat_map(|item| match item {
            Item::Group(group) => group.items.as_slice(),
            other => std::slice::from_ref(other),
        })
        .filter(|item| matches!(item, Item::Rect(r) if r.color == fill_rgb))
        .count();
    assert_eq!(
        bar_fills, 1,
        "only the non-zero bar should be emitted, not the two zero bars"
    );
}

fn tick_test_rects(ticks: crate::chart::ChartTicks) -> Vec<f_office_paint::Rect> {
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let gray = Rgb {
        r: 0x89,
        g: 0x89,
        b: 0x89,
    };
    let axis_line = ShapeLook::plain(
        Geometry::Line,
        None,
        Some((gray, Length::from_emus(6_350).unwrap())),
    );
    let mut chart = three_reds(ChartGroup::Columns {
        stacking: BarStacking::Clustered,
        gap: 150,
        overlap: 0,
    });
    chart.categories = 4;
    chart.series.truncate(1);
    chart.series[0].values = vec![
        Some(decimal("10")),
        Some(decimal("20")),
        Some(decimal("30")),
        Some(decimal("35")),
    ];
    chart.scale.min = Some(decimal("0"));
    chart.scale.max = Some(decimal("40"));
    chart.scale.major_unit = Some(decimal("20"));
    chart.scale.minor_unit = Some(decimal("5"));
    chart.value_axis = axis_line.clone();
    chart.axis = axis_line;
    chart.ticks = ticks;
    let mut items = Vec::new();
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(360),
                bottom: points(240),
            };
            items = layout.columns(&chart, frame).unwrap().0;
        },
    );
    items
        .into_iter()
        .filter_map(|it| match it {
            Item::Rect(r) if r.color == gray => Some(r),
            _ => None,
        })
        .collect()
}

#[test]
fn draws_major_and_minor_axis_ticks_for_in_out_and_cross_forms() {
    use crate::chart::{AxisTicks, ChartTicks, TickMark};

    let rects = tick_test_rects(ChartTicks {
        category: AxisTicks {
            major: TickMark::Cross,
            minor: TickMark::Outside,
        },
        value: AxisTicks {
            major: TickMark::Inside,
            minor: TickMark::Cross,
        },
    });
    // Value axis: 3 major inside (top/3) + 9 minor cross (2 * top/4).
    let h_ticks: Vec<_> = rects
        .iter()
        .filter(|r| r.height < points(1) && r.width > points(1) && r.width < points(10))
        .collect();
    assert_eq!(h_ticks.len(), 12);
    let min_w = h_ticks.iter().map(|r| r.width).min().unwrap();
    let max_w = h_ticks.iter().map(|r| r.width).max().unwrap();
    assert!(max_w > min_w);
    let major_in: Vec<_> = h_ticks.iter().filter(|r| r.width == min_w).collect();
    let minor_cross: Vec<_> = h_ticks.iter().filter(|r| r.width == max_w).collect();
    assert_eq!((major_in.len(), minor_cross.len()), (3, 9));
    let axis_x = major_in[0].x;
    assert!(minor_cross[0].x < axis_x && minor_cross[0].x + minor_cross[0].width > axis_x);

    // Category axis (4 bands): 5 major cross (2 * top/3) + 5 minor outside (4 midpoints + end).
    let v_ticks: Vec<_> = rects
        .iter()
        .filter(|r| r.width < points(1) && r.height > points(1) && r.height < points(10))
        .collect();
    assert_eq!(v_ticks.len(), 10);
    let min_h = v_ticks.iter().map(|r| r.height).min().unwrap();
    let max_h = v_ticks.iter().map(|r| r.height).max().unwrap();
    assert!(max_h > min_h);
    let cat_major = v_ticks.iter().filter(|r| r.height == max_h).count();
    let cat_minor = v_ticks.iter().filter(|r| r.height == min_h).count();
    assert_eq!((cat_major, cat_minor), (5, 5));
}

#[test]
fn strokes_doughnut_slices_and_pie_legend_swatches_from_style_outlines() {
    use f_office_drawingml::color::DrawColor;
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let mut chart = three_reds(ChartGroup::Doughnut {
        first_angle: 0,
        hole_size: 50,
        ring_outlines: Vec::new(),
    });
    chart.categories = 3;
    chart.series.truncate(1);
    chart.series[0].fill = SeriesFill::Points(vec![
        DrawColor::rgb(Rgb {
            r: 91,
            g: 155,
            b: 213,
        }),
        DrawColor::rgb(Rgb {
            r: 237,
            g: 125,
            b: 49,
        }),
        DrawColor::rgb(Rgb {
            r: 165,
            g: 165,
            b: 165,
        }),
    ]);
    chart.series[0].values = vec![
        Some(decimal("10")),
        Some(decimal("20")),
        Some(decimal("30")),
    ];
    chart.legend = Some(LegendPlace::Bottom);
    chart.category_names = Some(vec!["A".into(), "B".into(), "C".into()]);
    chart.series_outlines = vec![
        Some(ShapeLook::plain(
            Geometry::Line,
            None,
            Some((Rgb::WHITE, Length::from_emus(6_350).unwrap())),
        ));
        3
    ];
    let ring_outlines = vec![chart.series_outlines.clone()];
    let mut items = Vec::new();
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(crate::quirks::ChartPies::Inscribed)
        },
        |layout| {
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(300),
                bottom: points(200),
            };
            items = layout
                .doughnut(&chart, (0, 50, &ring_outlines), frame)
                .unwrap()
                .0;
        },
    );
    let white_paths = items
        .iter()
        .filter(|it| matches!(it, Item::Path(p) if p.color == Rgb::WHITE))
        .count();
    let white_swatch_rects = items
        .iter()
        .filter(|it| matches!(it, Item::Rect(r) if r.color == Rgb::WHITE))
        .count();
    assert_eq!(
        white_paths, 3,
        "each doughnut slice gets a white outline path"
    );
    assert_eq!(
        white_swatch_rects, 12,
        "each of the 3 legend swatches gets 4 white border edge rects"
    );
}

fn doughnut_percent_labels() -> SeriesLabels {
    use crate::chart::{
        DataLabelParts, DataLabelPosition, DataLabelText, DataLabelTextAlign, DataLabelTurn,
        PercentMode, TextCaps,
    };
    SeriesLabels::Values(Box::new(DataLabelText {
        position: DataLabelPosition::Default,
        turn: DataLabelTurn::None,
        size: half_points(18),
        font: FontRef::MinorLatin,
        bold: false,
        italic: false,
        caps: TextCaps::None,
        fill: None,
        insets: Edges {
            left: Length::ZERO,
            top: Length::ZERO,
            right: Length::ZERO,
            bottom: Length::ZERO,
        },
        format: LabelFormat::all_digits(),
        parts: DataLabelParts {
            show_val: false,
            percent: PercentMode::Integer,
            ..DataLabelParts::default()
        },
        show_default: true,
        point_formats: Vec::new(),
        point_overrides: Vec::new(),
        leader_lines: None,
        box_look: None,
        text_align: DataLabelTextAlign::default(),
        manual_size: None,
    }))
}

#[test]
fn doughnut_all_zero_spacer_ring_preserves_band_and_paints_labels_above_all_rings() {
    use crate::chart::{Series, SeriesFill};
    use f_office_drawingml::color::DrawColor;
    let blue = Rgb {
        r: 91,
        g: 155,
        b: 213,
    };
    let orange = Rgb {
        r: 237,
        g: 125,
        b: 49,
    };
    let ring_fill = || SeriesFill::Points(vec![DrawColor::rgb(blue), DrawColor::rgb(orange)]);
    let mut chart = three_reds(ChartGroup::Doughnut {
        first_angle: 0,
        hole_size: 50,
        ring_outlines: Vec::new(),
    });
    chart.categories = 2;
    chart.legend = None;
    chart.title = None;
    chart.series = vec![
        Series {
            fill: ring_fill(),
            values: vec![Some(decimal("50")), Some(decimal("50"))],
            name: Some("Inner".into()),
            labels: doughnut_percent_labels(),
        },
        Series {
            fill: ring_fill(),
            values: vec![Some(decimal("0")), Some(decimal("0"))],
            name: Some("Spacer".into()),
            labels: doughnut_percent_labels(),
        },
        Series {
            fill: ring_fill(),
            values: vec![Some(decimal("50")), Some(decimal("50"))],
            name: Some("Outer".into()),
            labels: SeriesLabels::Hidden,
        },
    ];
    let ring_outlines = vec![vec![None; 2]; 3];
    let mut items = Vec::new();
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(crate::quirks::ChartPies::Inscribed)
        },
        |layout| {
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(300),
                bottom: points(300),
            };
            items = layout
                .doughnut(&chart, (0, 50, &ring_outlines), frame)
                .unwrap()
                .0;
        },
    );
    let is_slice = |it: &Item| matches!(it, Item::Path(p) if p.color == blue || p.color == orange);
    let last_slice = items.iter().rposition(is_slice).expect("slice paths drawn");
    let first_glyph = items
        .iter()
        .position(|it| matches!(it, Item::Glyphs(_)))
        .expect("data labels drawn");
    assert!(first_glyph > last_slice);
    assert_eq!(items.iter().filter(|it| is_slice(it)).count(), 4);
}

fn render_perspective_3d_test(horizontal: bool, turn: i64, perspective: Option<i64>) -> Vec<Item> {
    use crate::chart::{BarStacking, ColumnView, WallLook};
    use crate::quirks::{ChartColumns3D, ChartHorizontalBars};
    use f_office_drawingml::color::DrawColor;

    let walls = Box::new([
        WallLook {
            fill: Some(DrawColor::rgb(Rgb::from_hex("C8D8E8").unwrap())),
            line: None,
            default_line: false,
        },
        WallLook {
            fill: Some(DrawColor::rgb(Rgb::from_hex("E8D8C8").unwrap())),
            line: None,
            default_line: false,
        },
        WallLook {
            fill: Some(DrawColor::rgb(Rgb::from_hex("D8E8C8").unwrap())),
            line: None,
            default_line: false,
        },
    ]);
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(288),
    };
    let mut chart = three_reds(ChartGroup::Columns3D {
        horizontal,
        gap: 150,
        gap_depth: 150,
        stacking: BarStacking::Clustered,
        depth_series: false,
        view: ColumnView {
            tilt: 15,
            turn,
            depth: 100,
            height_percent: None,
            perspective,
        },
        walls,
        shapes: Vec::new(),
    });
    chart.series.truncate(1);
    let mut items = Vec::new();
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartColumns3D::Picture)
                .with_variant(ChartHorizontalBars::Turned)
        },
        |layout| {
            let ChartGroup::Columns3D {
                horizontal,
                gap,
                gap_depth,
                stacking,
                depth_series,
                view,
                ref walls,
                ref shapes,
            } = chart.group
            else {
                unreachable!()
            };
            items = layout
                .columns_3d(
                    &chart,
                    super::columns_3d::Bars3dForm {
                        horizontal,
                        gap,
                        gap_depth,
                        stacking,
                        depth_series,
                        view,
                        walls,
                        shapes,
                    },
                    frame,
                )
                .unwrap()
                .0;
        },
    );
    items
}

#[test]
fn draws_perspective_3d_column_and_horizontal_bar_charts() {
    use f_office_effects::Picture;

    let img_of = |items: &[Item]| {
        items
            .iter()
            .find_map(|it| match it {
                Item::Image(img) => Some(img.clone()),
                _ => None,
            })
            .unwrap()
    };
    let label_xs = |items: &[Item]| -> Vec<Length> {
        items
            .iter()
            .filter_map(|it| match it {
                Item::Glyphs(run) => run.glyphs.first().map(|g| g.x),
                _ => None,
            })
            .collect()
    };

    let obl_img = img_of(&render_perspective_3d_test(false, 20, None));
    let persp_img = img_of(&render_perspective_3d_test(false, 20, Some(30)));
    assert!(persp_img.width > obl_img.width);
    let persp_bytes = persp_img.image.data.bytes().unwrap();
    assert!(f_office_effects::draw(&persp_bytes, u64::MAX).is_ok());

    let hbar_20 = render_perspective_3d_test(true, 20, Some(30));
    let hbar_330 = render_perspective_3d_test(true, 330, Some(30));
    let hbar_bytes = img_of(&hbar_20).image.data.bytes().unwrap();
    assert!(f_office_effects::draw(&hbar_bytes, u64::MAX).is_ok());
    assert!(Picture::encoded_header(&hbar_bytes).is_some());
    assert_ne!(label_xs(&hbar_20), label_xs(&hbar_330));
}

#[test]
fn resolves_all_manual_layout_axis_mode_pairs_and_explicit_legend_target() {
    use crate::chart::LayoutMode;

    let hundredths = |pt_x100: i64| Length::from_emus(pt_x100 * 127).unwrap();
    // 1. Unified axis-span resolver across all 4 (pos_mode, size_mode) combinations.
    let frame = (points(72), points(432));
    let auto_c = points(288);
    assert_eq!(
        super::resolve_axis_span(
            frame,
            auto_c,
            (decimal("0.15"), LayoutMode::Edge),
            (decimal("0.85"), LayoutMode::Edge),
        ),
        Some((hundredths(13_680), hundredths(43_920)))
    );
    assert_eq!(
        super::resolve_axis_span(
            frame,
            auto_c,
            (decimal("0.15"), LayoutMode::Factor),
            (decimal("0.82"), LayoutMode::Edge),
        ),
        // center = 288 + 0.15*432 = 352.8; right = 72 + 0.82*432 = 426.24; left = 2*352.8 - 426.24 = 279.36
        Some((hundredths(27_936), hundredths(42_624)))
    );
    assert_eq!(
        super::resolve_axis_span(
            frame,
            auto_c,
            (decimal("-0.10"), LayoutMode::Factor),
            (decimal("0.50"), LayoutMode::Factor),
        ),
        // center = 288 - 43.2 = 244.8; width = 216 -> [136.8 .. 352.8]
        Some((hundredths(13_680), hundredths(35_280)))
    );

    // 2. Explicit layoutTarget on a manual legend stops plot-room reservation.
    let mut base = named_columns();
    base.legend = Some(LegendPlace::Bottom);
    let edges = LayoutBox::edge(
        decimal("0.60"),
        decimal("0.12"),
        decimal("0.32"),
        decimal("0.22"),
    );
    let mut no_target = base.clone();
    no_target.legend_box = LegendBox::Manual(LegendLayout {
        edges,
        has_target: false,
    });
    let mut with_target = base.clone();
    with_target.legend_box = LegendBox::Manual(LegendLayout {
        edges,
        has_target: true,
    });
    let chart_frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(288),
    };
    let mut plots = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let p_no = layout.font_line_axes_and_plot(&no_target, chart_frame);
            let p_yes = layout.font_line_axes_and_plot(&with_target, chart_frame);
            plots = Some((p_no.map(|(_, _, p)| p), p_yes.map(|(_, _, p)| p)));
        },
    );
    let (Some(p_no), Some(p_yes)) = plots.unwrap() else {
        panic!("expected both plots to lay out");
    };
    assert!(p_yes.bottom > p_no.bottom + points(15));
}

#[test]
fn lays_out_outer_manual_data_table_with_capped_wrapping_stub_and_factor_title() {
    use crate::chart::{DataTable, DataTableBorders, LayoutCorner, LayoutMode, TitleText};

    let hundredths = |pt_x100: i64| Length::from_emus(pt_x100 * 127).unwrap();
    let mut chart = named_columns();
    chart.legend = None;
    chart.series[0].name = Some("Revenue North".to_owned());
    chart.series[1].name = Some("Expenses South".to_owned());
    chart.plot_place = PlotPlace::Manual(PlotLayout {
        inner: false,
        edges: LayoutBox::edge(
            decimal("0.10"),
            decimal("0.15"),
            decimal("0.80"),
            decimal("0.70"),
        ),
    });
    chart.data_table = Some(Box::new(DataTable {
        borders: DataTableBorders {
            horz: true,
            vert: true,
            outline: true,
        },
        keys: true,
        text_font: chart.font.clone(),
        text_size: half_points(20),
        bold: false,
        italic: false,
        caps: crate::chart::TextCaps::None,
        text_fill: None,
        border: ShapeLook::plain(
            Geometry::Line,
            None,
            Some((
                Rgb {
                    r: 0x86,
                    g: 0x86,
                    b: 0x86,
                },
                points(1),
            )),
        ),
    }));
    let frame = Edges {
        left: points(72),
        top: points(85),
        right: points(504),
        bottom: points(373),
    };
    let mut plot_out = None;
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(crate::quirks::ChartStyleLook::StyleTwo)
        },
        |layout| {
            let (_, _, plot) = layout.font_line_axes_and_plot(&chart, frame).unwrap();
            let drawn = layout.columns(&chart, frame);
            plot_out = Some((plot, drawn.is_some()));
        },
    );
    let (plot, drawn) = plot_out.unwrap();
    assert!(drawn);
    // outer.left = 72 + 43.2 = 115.2; stub_left = 115.2 + 12 = 127.2; stub_cap = 43.2 -> plot.left = 170.4 pt.
    assert!((plot.left - hundredths(17_040)).units().abs() <= 1_000);

    // Factor-mode title shifts relative to automatic title top & center.
    let make_title = |corner| Title {
        lines: 1,
        size: half_points(28),
        font: chart.font.clone(),
        text: Some(TitleText {
            lines: vec!["Factor Title".to_owned()],
            font: chart.font.clone(),
            bold: true,
            italic: false,
            caps: crate::chart::TextCaps::None,
            fill: None,
            kern: 24,
            styled_lines: None,
            complex: crate::chart::ComplexText::default(),
        }),
        corner,
        overlay: false,
    };
    let auto_t = make_title(None);
    let fac_t = make_title(Some(LayoutCorner {
        x: decimal("0.12"),
        y: decimal("0.06"),
        h: None,
        modes: [LayoutMode::Factor; 2],
    }));
    let mut baselines = None;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let a = layout.chart_title(&auto_t, frame).unwrap();
            let f = layout.chart_title(&fac_t, frame).unwrap();
            baselines = Some((runs_of(&a)[0].2, runs_of(&f)[0].2));
        },
    );
    let (ya, yf) = baselines.unwrap();
    assert!(((yf - ya) - hundredths(1_728)).units().abs() <= 1_000);
}

#[test]
fn lays_out_varied_multilevel_bar_and_trendline_suppressed_legends() {
    use crate::chart::{CategoryLevels, Trendline, TrendlineType, VaryPoints};

    // 1. Explicit-fill single-series bar chart with vary_points lists multi-level flattened categories.
    let mut bar = columns(150, 0);
    bar.series.truncate(1);
    bar.series[0].name = Some("Series 1".into());
    bar.categories = 4;
    bar.series[0].values = vec![
        Some(decimal("10")),
        Some(decimal("20")),
        Some(decimal("15")),
        Some(decimal("25")),
    ];
    bar.category_names = Some(vec!["Q1".into(), "Q2".into(), "Q1".into(), "Q2".into()]);
    bar.category_levels = Some(CategoryLevels {
        levels: vec![
            vec![
                Some("Q1".into()),
                Some("Q2".into()),
                Some("Q1".into()),
                Some("Q2".into()),
            ],
            vec![Some("2025".into()), None, Some("2026".into()), None],
        ],
        flattened: false,
    });
    bar.vary_points = Some(VaryPoints {
        colors: Vec::new(),
        vary_line: false,
        legend_names: Vec::new(),
    });
    let bar_entries = super::legend::legend_entries(&bar);
    let bar_names: Vec<_> = bar_entries.iter().map(|e| e.name.as_deref()).collect();
    assert_eq!(
        bar_names,
        vec![
            Some("2025 Q1"),
            Some("2025 Q2"),
            Some("2026 Q1"),
            Some("2026 Q2"),
        ]
    );

    // 2. Adding a trendline suppresses category legend so series + trendline appear instead.
    let mut bar_tl = bar.clone();
    bar_tl.series_trendlines = vec![vec![Trendline {
        kind: TrendlineType::Linear,
        display_name: "Linear (Series 1)".into(),
        look: None,
        dash: None,
        forward: decimal("0"),
        backward: decimal("0"),
        intercept: None,
        disp_eq: false,
        disp_rsqr: false,
        label: None,
    }]];
    let tl_entries = super::legend::legend_entries(&bar_tl);
    let tl_names: Vec<_> = tl_entries.iter().map(|e| e.name.as_deref()).collect();
    assert_eq!(tl_names, vec![Some("Series 1"), Some("Linear (Series 1)")]);
}

#[test]
fn trendline_dash_widens_legend_keys_and_auto_label_clamps_to_plot() {
    use crate::chart::{LineDash, Trendline, TrendlineLabel, TrendlineType};
    use crate::params::{CHART_LINE_KEY_AREA, CHART_LINE_KEY_DASHED_AREA};
    use f_office_drawingml::shape::{Geometry, ShapeLook};

    let make_tl = |look, dash| Trendline {
        kind: TrendlineType::Linear,
        display_name: "Linear (S1)".into(),
        look,
        dash,
        forward: decimal("0"),
        backward: decimal("0"),
        intercept: None,
        disp_eq: true,
        disp_rsqr: true,
        label: Some(TrendlineLabel {
            rich_lines: None,
            size: half_points(20),
            font: FontRef::MinorLatin,
            bold: false,
            italic: false,
            fill: None,
            box_look: None,
            manual_layout: None,
        }),
    };
    let solid_look = || {
        Some(ShapeLook::plain(
            Geometry::Line,
            None,
            Some((Rgb::BLACK, points(1))),
        ))
    };

    let mut chart = Columns::plain(
        vec![Series {
            fill: SeriesFill::Color(DrawColor::rgb(Rgb::BLACK)),
            values: [29, 39, 49, 59]
                .map(|v| Some(decimal(&v.to_string())))
                .to_vec(),
            name: Some("S1".into()),
            labels: SeriesLabels::Hidden,
        }],
        4,
        ChartGroup::Columns {
            gap: 150,
            overlap: 0,
            stacking: crate::chart::BarStacking::Clustered,
        },
        None,
    );
    chart.category_names = Some((1..=4).map(|i| format!("C{i}")).collect());
    chart.legend = Some(LegendPlace::Bottom);
    chart.scale.min = Some(decimal("0"));
    chart.scale.max = Some(decimal("60"));

    // Hidden trendline keeps square keys; solid uses CHART_LINE_KEY_AREA; dashed uses DASHED_AREA.
    chart.series_trendlines = vec![vec![make_tl(None, None)]];
    assert_eq!(
        super::legend::Keys::of(&chart),
        super::legend::Keys::Squares
    );

    chart.series_trendlines = vec![vec![make_tl(solid_look(), None)]];
    assert_eq!(
        super::legend::Keys::of(&chart),
        super::legend::Keys::Lines(CHART_LINE_KEY_AREA)
    );

    chart.series_trendlines = vec![vec![make_tl(solid_look(), Some(LineDash::Dash))]];
    assert_eq!(
        super::legend::Keys::of(&chart),
        super::legend::Keys::Lines(CHART_LINE_KEY_DASHED_AREA)
    );

    // Near-top endpoint (y=59 of 60) clamps the auto trendline label inside plot.top + 6 pt.
    let (items_top, _) = font_line_items(&chart);
    let eq_top_y = runs_of(&items_top)
        .into_iter()
        .find(|(t, _, _)| t.contains("10x"))
        .map(|(_, _, y)| y)
        .expect("near-top equation label");

    // Constant series formats "y = 30" and "R² = #N/A" without "0x +".
    chart.series[0].values = [30, 30, 30, 30]
        .map(|v| Some(decimal(&v.to_string())))
        .to_vec();
    let (items_flat, _) = font_line_items(&chart);
    let flat_runs = runs_of(&items_flat);
    assert!(
        flat_runs.iter().any(|(t, _, _)| *t == "y = 30"),
        "{flat_runs:?}"
    );
    assert!(
        flat_runs.iter().any(|(t, _, _)| *t == "R\u{00B2} = #N/A"),
        "{flat_runs:?}"
    );
    let eq_mid_y = flat_runs
        .into_iter()
        .find(|(t, _, _)| *t == "y = 30")
        .map(|(_, _, y)| y)
        .expect("mid-plot flat equation");
    assert!(
        eq_top_y < eq_mid_y && eq_top_y > points(15),
        "clamped top label y={eq_top_y:?} should sit inside plot above mid y={eq_mid_y:?}"
    );
}

#[test]
fn lays_out_varied_scatter_x_value_legend_and_marker_colors() {
    use crate::chart::{ChartGroup, Marker, MarkerSymbol, StyleWidth, VaryPoints};
    use crate::quirks::ChartScatter;
    use f_office_drawingml::shape::CompoundLine;

    let mut scatter = five_points(ChartGroup::Scatter {
        looks: vec![LineLook {
            width: Some(StyleWidth::Set(points(2))),
            marker: Some(Marker {
                symbol: MarkerSymbol::Circle,
                size: Some(points(6)),
                fill: None,
                gradient: None,
                outline: Some(crate::chart::MarkerOutline {
                    color: None,
                    width: StyleWidth::Set(points(1)),
                }),
                style_color: None,
            }),
            form: LineForm::Straight,
            dash: None,
            compound: CompoundLine::Single,
        }],
        x_values: vec![vec![
            Some(decimal("1")),
            Some(decimal("2.5")),
            Some(decimal("4")),
        ]],
        x_scale: SetScale::default(),
    });
    scatter.series.truncate(1);
    scatter.categories = 3;
    scatter.series[0].values = vec![
        Some(decimal("10")),
        Some(decimal("20")),
        Some(decimal("15")),
    ];
    scatter.vary_points = Some(VaryPoints {
        colors: vec![
            DrawColor::rgb(Rgb {
                r: 0x5B,
                g: 0x9B,
                b: 0xD5,
            }),
            DrawColor::rgb(Rgb {
                r: 0xED,
                g: 0x7D,
                b: 0x31,
            }),
            DrawColor::rgb(Rgb {
                r: 0xA5,
                g: 0xA5,
                b: 0xA5,
            }),
        ],
        vary_line: false,
        legend_names: Vec::new(),
    });
    let scat_entries = super::legend::legend_entries(&scatter);
    let scat_names: Vec<_> = scat_entries.iter().map(|e| e.name.as_deref()).collect();
    assert_eq!(scat_names, vec![Some("1"), Some("2.5"), Some("4")]);

    let frame = Edges {
        left: points(72),
        top: points(72),
        right: points(504),
        bottom: points(360),
    };
    let mut painted_colors = std::collections::BTreeSet::new();
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartScatter::Drawn)
        },
        |layout| {
            let (items, _) = layout
                .columns(&scatter, frame)
                .expect("varied scatter renders");
            for item in items {
                if let Item::Path(p) = item {
                    painted_colors.insert((p.color.r, p.color.g, p.color.b));
                }
            }
        },
    );
    assert!(painted_colors.contains(&(0x5B, 0x9B, 0xD5)));
    assert!(painted_colors.contains(&(0xED, 0x7D, 0x31)));
    assert!(painted_colors.contains(&(0xA5, 0xA5, 0xA5)));
}

#[test]
fn lays_out_bar_area_combo_and_extended_axis_crossings() {
    use crate::chart::{
        BarStacking, CategoryCrossing, ChartGroup, ComboSecond, ValueCrossing, ValueLabels,
    };
    let frame = Edges {
        left: points(72),
        top: points(72),
        right: points(504),
        bottom: points(360),
    };
    let mut combo = three_reds(ChartGroup::Combo {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
        bar_count: 1,
        second: ComboSecond::Areas {
            stacking: BarStacking::Clustered,
            outlines: vec![None, None],
            drop_lines: None,
            areas_first_in_legend: true,
        },
        bars_on_secondary: false,
    });
    combo.series[0].name = Some("Cols".into());
    combo.series[1].name = Some("Area1".into());
    combo.series[2].name = Some("Area2".into());
    let legend_names: Vec<_> = super::legend::legend_entries(&combo)
        .into_iter()
        .map(|e| e.name.map(std::borrow::Cow::into_owned))
        .collect();
    assert_eq!(
        (
            legend_names,
            matches!(
                super::legend::Keys::of(&combo),
                super::legend::Keys::Squares
            ),
        ),
        (
            vec![
                Some("Area1".into()),
                Some("Area2".into()),
                Some("Cols".into())
            ],
            true,
        )
    );

    let mut crossed = three_reds(ChartGroup::Columns {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
    });
    crossed.category_names = Some(vec!["A".into(), "B".into(), "C".into()]);
    crossed.categories = 3;
    crossed.category_crossing = Some(CategoryCrossing::Max);
    crossed.value_crossing = ValueCrossing::At(decimal("10"));
    let mut hbar = crossed.clone();
    hbar.group = ChartGroup::Bars {
        gap: 150,
        overlap: 0,
        stacking: BarStacking::Clustered,
    };
    hbar.value_crossing = ValueCrossing::Max;
    hbar.axis_forms.value_labels = ValueLabels::High;

    let mut rendered = (false, false, false);
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            rendered = (
                layout.columns(&combo, frame).is_some(),
                layout.columns(&crossed, frame).is_some(),
                layout.columns(&hbar, frame).is_some(),
            );
        },
    );
    assert_eq!(rendered, (true, true, true));
}

#[test]
fn lays_out_negative_x_scatter_charts() {
    use crate::chart::{
        BlankSpan, DataLabelParts, DataLabelPosition, DataLabelText, DataLabelTextAlign,
        DataLabelTurn, LabelFormat, LineLook, ScatterCrossBetween, SeriesFill, SeriesLabels,
        SetScale, TextCaps, ValueLabels,
    };
    use crate::quirks::{ChartDataLabels, ChartScatter};

    // Zero-straddling axes accept a unit whose needed span fits in `most`
    // even when snapping both ends outward yields `most + 1` steps.
    let xy_axis = ValueAxis::over(
        [decimal("-4"), decimal("5")].into_iter(),
        SetScale::default(),
        10,
    )
    .unwrap();
    assert_eq!(
        (xy_axis.low, xy_axis.high, xy_axis.unit, xy_axis.steps),
        (decimal("-5"), decimal("6"), decimal("1"), 11)
    );

    let frame = Edges {
        left: points(72),
        top: points(72),
        right: points(504),
        bottom: points(360),
    };
    let mut scatter = Columns::plain(
        vec![crate::chart::Series {
            name: Some("S1".into()),
            fill: SeriesFill::Color(DrawColor::rgb(Rgb::from_hex("4472C4").unwrap())),
            values: vec![Some(decimal("-4")), None, Some(decimal("5"))],
            labels: SeriesLabels::Values(Box::new(DataLabelText {
                position: DataLabelPosition::Top,
                turn: DataLabelTurn::None,
                size: half_points(18),
                font: FontRef::MinorLatin,
                bold: false,
                italic: false,
                caps: TextCaps::None,
                fill: None,
                insets: Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: Length::ZERO,
                    bottom: Length::ZERO,
                },
                format: LabelFormat::all_digits(),
                point_formats: Vec::new(),
                parts: DataLabelParts {
                    show_cat_name: true,
                    show_val: true,
                    ..DataLabelParts::default()
                },
                show_default: true,
                point_overrides: Vec::new(),
                leader_lines: None,
                box_look: None,
                text_align: DataLabelTextAlign::default(),
                manual_size: None,
            })),
        }],
        3,
        ChartGroup::Scatter {
            looks: vec![LineLook {
                width: Some(crate::chart::StyleWidth::Set(points(1))),
                dash: None,
                compound: f_office_drawingml::shape::CompoundLine::Single,
                form: crate::chart::LineForm::Straight,
                marker: None,
            }],
            x_values: vec![["-4", "0", "5"].map(Decimal::parse).to_vec()],
            x_scale: SetScale::default(),
        },
        None,
    );
    scatter.span_blanks = BlankSpan::Span;
    scatter.scatter_cross_between = ScatterCrossBetween {
        x_between: true,
        y_between: true,
        ..ScatterCrossBetween::default()
    };
    let mut scatter_low = scatter.clone();
    scatter_low.axis_forms.value_labels = ValueLabels::Low;

    let mut results = None;
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartScatter::Drawn)
                .with_variant(ChartDataLabels::OuterEnd)
        },
        |layout| {
            let s_items = layout.columns(&scatter, frame).unwrap().0;
            let s_low_items = layout.columns(&scatter_low, frame).unwrap().0;
            let has_label =
                |items: &[Item], needle: &str| runs_of(items).iter().any(|r| r.0.contains(needle));
            results = Some((
                has_label(&s_items, "-4, -4"),
                has_label(&s_low_items, "-4, -4"),
            ));
        },
    );
    assert_eq!(results, Some((true, true)));
}

#[test]
fn lays_out_2d_bubble_charts() {
    use crate::chart::{
        BubbleGroup, BubbleSizeMode, BubbleSizeRepresents, DataLabelParts, DataLabelPosition,
        DataLabelText, DataLabelTextAlign, DataLabelTurn, LabelFormat, LegendPlace, SeriesFill,
        SeriesLabels, SetScale, TextCaps,
    };
    use crate::quirks::{ChartDataLabels, ChartScatter};

    let bub_axis = ValueAxis::over_bubble(
        [decimal("2"), decimal("9.5")].into_iter(),
        SetScale::default(),
        10,
        100,
    )
    .unwrap();
    assert_eq!(
        (bub_axis.low, bub_axis.high, bub_axis.unit),
        (decimal("0"), decimal("12"), decimal("2"))
    );

    let frame = Edges {
        left: points(72),
        top: points(72),
        right: points(504),
        bottom: points(360),
    };
    let mut bubble = Columns::plain(
        vec![crate::chart::Series {
            name: Some("B1".into()),
            fill: SeriesFill::Color(DrawColor::rgb(Rgb::from_hex("4472C4").unwrap())),
            values: vec![Some(decimal("15")), Some(decimal("60"))],
            labels: SeriesLabels::Values(Box::new(DataLabelText {
                position: DataLabelPosition::Top,
                turn: DataLabelTurn::None,
                size: half_points(18),
                font: FontRef::MinorLatin,
                bold: false,
                italic: false,
                caps: TextCaps::None,
                fill: None,
                insets: Edges {
                    left: Length::ZERO,
                    top: Length::ZERO,
                    right: Length::ZERO,
                    bottom: Length::ZERO,
                },
                format: LabelFormat::all_digits(),
                point_formats: Vec::new(),
                parts: DataLabelParts {
                    show_val: false,
                    bubble_size: BubbleSizeMode::Shown,
                    ..DataLabelParts::default()
                },
                show_default: true,
                point_overrides: Vec::new(),
                leader_lines: None,
                box_look: None,
                text_align: DataLabelTextAlign::default(),
                manual_size: None,
            })),
        }],
        2,
        ChartGroup::Bubble(Box::new(BubbleGroup {
            outlines: vec![None],
            x_values: vec![vec![Some(decimal("2")), Some(decimal("9.5"))]],
            sizes: vec![vec![Some(decimal("-12")), Some(decimal("48"))]],
            x_scale: SetScale::default(),
            bubble_scale: 100,
            size_represents: BubbleSizeRepresents::Area,
            show_neg_bubbles: true,
        })),
        None,
    );
    bubble.legend = Some(LegendPlace::Bottom);

    let mut results = None;
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartScatter::Drawn)
                .with_variant(ChartDataLabels::OuterEnd)
        },
        |layout| {
            let b_items = layout.columns(&bubble, frame).unwrap().0;
            let has_label =
                |items: &[Item], needle: &str| runs_of(items).iter().any(|r| r.0.contains(needle));
            let has_clip_group = b_items.iter().any(|it| matches!(it, Item::Group(_)));
            results = Some((
                has_label(&b_items, "-12") && has_label(&b_items, "48"),
                has_clip_group,
                matches!(
                    super::legend::Keys::of(&bubble),
                    super::legend::Keys::Squares
                ),
            ));
        },
    );
    assert_eq!(results, Some((true, true, true)));
}

#[test]
fn lays_out_logarithmic_and_reversed_value_axes() {
    let make_log = |vals: &[&str], base: &str| {
        ValueAxis::over(
            vals.iter().map(|v| decimal(v)),
            SetScale {
                log_base: Some(decimal(base)),
                ..SetScale::default()
            },
            10,
        )
        .expect("log axis")
    };
    let span = (points(300), points(100));
    let log10 = make_log(&["25", "80", "900"], "10");
    let log_sub = make_log(&["0.5", "420"], "10");
    let log2 = make_log(&["1", "64"], "2");
    let y_10 = log10.along(span, decimal("10")).unwrap();
    let y_100 = log10.along(span, decimal("100")).unwrap();
    assert_eq!(
        (
            [log10.low, log10.high, log10.crossing].map(all_digits),
            log10.labels().map(all_digits).collect::<Vec<_>>(),
            log10.minor_steps(None).len(),
            (y_10.units() - points(233).units()).abs() < points(1).units(),
            (y_100.units() - points(167).units()).abs() < points(1).units(),
        ),
        (
            ["1".into(), "1000".into(), "1".into()],
            vec!["1".into(), "10".into(), "100".into(), "1000".into()],
            24,
            true,
            true,
        )
    );
    let rev = ValueAxis::over(
        [decimal("10"), decimal("55")].into_iter(),
        SetScale {
            reversed: true,
            ..SetScale::default()
        },
        10,
    )
    .expect("reversed axis");
    assert_eq!(
        (
            [log_sub.low, log_sub.high, log_sub.crossing].map(all_digits),
            log2.steps,
            log2.minor_steps(None).len(),
            rev.crossing_at_end(),
            rev.crossing_at_start(),
            rev.along(span, rev.low),
            rev.along(span, rev.high),
        ),
        (
            ["0.1".into(), "1000".into(), "1".into()],
            6,
            0,
            true,
            false,
            Some(points(100)),
            Some(points(300)),
        )
    );
}

#[test]
fn lays_out_stock_of_pie_and_radar_charts() {
    let rules =
        crate::reader::settings::PlotRules::with_area(crate::quirks::ChartPlotArea::FontLines)
            .with_style_look(crate::quirks::ChartStyleLook::StyleTwo)
            .with_pies(crate::quirks::ChartPies::Inscribed)
            .with_marker_looks(crate::quirks::ChartMarkerLooks::StyleParts);
    let axes = r#"<c:catAx><c:axId val="10"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="20"/><c:crosses val="autoZero"/></c:catAx><c:valAx><c:axId val="20"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="l"/><c:crossAx val="10"/><c:crosses val="autoZero"/></c:valAx>"#;
    let s2 = |i: u8, a: i32, b: i32| {
        format!(
            r#"<c:ser><c:idx val="{i}"/><c:order val="{i}"/><c:spPr><a:ln w="12700" cap="rnd"><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill><a:round/></a:ln></c:spPr><c:marker><c:symbol val="none"/></c:marker><c:cat><c:strRef><c:strCache><c:ptCount val="2"/><c:pt idx="0"><c:v>D1</c:v></c:pt><c:pt idx="1"><c:v>D2</c:v></c:pt></c:strCache></c:strRef></c:cat><c:val><c:numRef><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>{a}</c:v></c:pt><c:pt idx="1"><c:v>{b}</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>"#
        )
    };
    let bodies = [
        (
            "stock",
            format!(
                r#"<c:stockChart>{}{}{}{}<c:hiLowLines><c:spPr><a:ln w="9525"><a:solidFill><a:srgbClr val="333333"/></a:solidFill></a:ln></c:spPr></c:hiLowLines><c:upDownBars><c:upBars><c:spPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill><a:ln w="9525"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:ln></c:spPr></c:upBars><c:downBars><c:spPr><a:solidFill><a:srgbClr val="000000"/></a:solidFill></c:spPr></c:downBars></c:upDownBars><c:axId val="10"/><c:axId val="20"/></c:stockChart>{axes}"#,
                s2(0, 10, 18),
                s2(1, 20, 22),
                s2(2, 8, 9),
                s2(3, 16, 12),
            ),
            4_usize,
        ),
        (
            "of_pie",
            r#"<c:ofPieChart><c:ofPieType val="bar"/><c:varyColors val="0"/><c:ser><c:idx val="0"/><c:order val="0"/><c:spPr><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill></c:spPr><c:cat><c:strRef><c:strCache><c:ptCount val="5"/><c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="1"><c:v>B</c:v></c:pt><c:pt idx="2"><c:v>C</c:v></c:pt><c:pt idx="3"><c:v>D</c:v></c:pt><c:pt idx="4"><c:v>E</c:v></c:pt></c:strCache></c:strRef></c:cat><c:val><c:numRef><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="5"/><c:pt idx="0"><c:v>45</c:v></c:pt><c:pt idx="1"><c:v>25</c:v></c:pt><c:pt idx="2"><c:v>15</c:v></c:pt><c:pt idx="3"><c:v>10</c:v></c:pt><c:pt idx="4"><c:v>5</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:serLines><c:spPr><a:ln w="9525"><a:solidFill><a:srgbClr val="808080"/></a:solidFill></a:ln></c:spPr></c:serLines></c:ofPieChart>"#.to_owned(),
            8_usize,
        ),
        (
            "radar",
            format!(
                r#"<c:radarChart><c:radarStyle val="marker"/><c:varyColors val="0"/><c:ser><c:idx val="0"/><c:order val="0"/><c:spPr><a:ln w="19050" cap="rnd"><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill><a:round/></a:ln></c:spPr><c:cat><c:strRef><c:strCache><c:ptCount val="4"/><c:pt idx="0"><c:v>N</c:v></c:pt><c:pt idx="1"><c:v>E</c:v></c:pt><c:pt idx="2"><c:v>S</c:v></c:pt><c:pt idx="3"><c:v>W</c:v></c:pt></c:strCache></c:strRef></c:cat><c:val><c:numRef><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="4"/><c:pt idx="0"><c:v>-20</c:v></c:pt><c:pt idx="1"><c:v>40</c:v></c:pt><c:pt idx="2"><c:v>60</c:v></c:pt><c:pt idx="3"><c:v>10</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:axId val="10"/><c:axId val="20"/></c:radarChart>{axes}"#
            ),
            6_usize,
        ),
    ];
    let (styles, settings) = (crate::styles::Styles::default(), crate::Settings::default());
    let theme = crate::reader::settings::ReaderSettings::base().template_theme();
    let table = crate::FontTable::default();
    let mut context = super::super::testing::base_context(&styles, &settings);
    (context.device, context.quirks) =
        super::super::testing::on_base_with(|p| p.with_variant(ChartPlotArea::FontLines));
    let shaper =
        crate::text::ShaperSettings::of(&settings, &context.quirks, context.device.dot_size());
    let stories = context.for_stories();
    let sections = crate::Sections::one(crate::SectionLayout::plain(
        &crate::body::Section::default(),
        0,
    ));
    let mut layout = super::super::Layout::new(
        (&context, &stories),
        &sections,
        crate::text::Shaper::new(&super::super::testing::Fake, &theme, &table, &shaper),
    );
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    for (name, body, min_items) in bodies {
        let xml = format!(
            r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:style val="2"/><c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:layout/>{body}</c:plotArea></c:chart></c:chartSpace>"#
        );
        let doc = f_office_xml::Document::parse(xml.as_bytes(), &f_office_xml::Limits::default())
            .expect("parse chart xml");
        let part = crate::chart::read(
            &mut crate::reader::PartReader::new(&doc),
            doc.root().unwrap(),
            rules,
        )
        .unwrap_or_else(|e| panic!("{name}: read chart failed: {e:?}"));
        let (items, _) = layout
            .columns(&part.columns, frame)
            .unwrap_or_else(|| panic!("{name}: layout returned None"));
        assert!(
            items.len() >= min_items,
            "{name}: got {} items",
            items.len()
        );
    }
}

#[test]
fn chart_and_floating_gradient_strokes_match_for_zero_and_odd_widths() {
    use f_office_drawingml::shape::{Geometry, ShapeLook};
    use f_office_paint::Item;

    let read_look = |geom: &str, width_emu: i64, translucent: bool| {
        let (a0, a1) = if translucent {
            (r#"<a:alpha val="60000"/>"#, r#"<a:alpha val="40000"/>"#)
        } else {
            ("", "")
        };
        let xml = format!(
            r#"<a:spPr xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:prstGeom prst="{geom}"><a:avLst/></a:prstGeom><a:noFill/><a:ln w="{width_emu}"><a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="FF0000">{a0}</a:srgbClr></a:gs><a:gs pos="100000"><a:srgbClr val="0000FF">{a1}</a:srgbClr></a:gs></a:gsLst><a:lin ang="5400000" scaled="0"/></a:gradFill></a:ln></a:spPr>"#
        );
        let doc = f_office_xml::Document::parse(xml.as_bytes(), &f_office_xml::Limits::default())
            .unwrap();
        ShapeLook::read(
            &doc,
            (doc.root().ok(), None),
            &mut f_office_warnings::Warnings::new(),
        )
    };
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let frame = Edges {
                left: points(72),
                top: points(100),
                right: points(272),
                bottom: points(100),
            };
            // Width 0 (widens to THINNEST) and odd EMU width 19_051 (38_102 half-EMUs, plus
            // odd half-EMU 30_001 tested directly in f-office-drawingml).
            for width_emu in [0_i64, 19_051] {
                let opaque = read_look("line", width_emu, false);
                let trans = read_look("line", width_emu, true);
                assert_eq!(opaque.geometry, Geometry::Line);
                let opaque_items = layout.chart_rule(&opaque, (frame.left, frame.right), frame.top);
                let trans_items = layout.chart_rule(&trans, (frame.left, frame.right), frame.top);
                let [Item::Gradient(chart_grad)] = opaque_items.as_slice() else {
                    panic!("expected chart gradient item, got {opaque_items:?}");
                };
                let [Item::Image(chart_img)] = trans_items.as_slice() else {
                    panic!("expected chart translucent gradient image, got {trans_items:?}");
                };
                let width = Length::from_emus(width_emu).unwrap();
                let shape_box = opaque.stroke_gradient_box(frame, width);
                assert_eq!(
                    (chart_grad.start.y, chart_grad.end.y),
                    (shape_box.top, shape_box.bottom)
                );
                assert_eq!(
                    (chart_img.y, chart_img.y + chart_img.height),
                    (shape_box.top, shape_box.bottom)
                );
            }
        },
    );
}

#[test]
fn scales_3d_depth_series_front_height() {
    use crate::chart::{ColumnView, WallLook};
    let view = ColumnView {
        tilt: 20,
        turn: 25,
        depth: 100,
        height_percent: None,
        perspective: None,
    };
    let plot = Edges {
        left: points(0),
        top: points(0),
        right: points(400),
        bottom: points(200),
    };
    let mut base_chart = three_reds(ChartGroup::Columns3D {
        horizontal: false,
        gap: 150,
        gap_depth: 150,
        stacking: BarStacking::Clustered,
        depth_series: true,
        view,
        walls: Box::new([
            WallLook::default(),
            WallLook::default(),
            WallLook::default(),
        ]),
        shapes: Vec::new(),
    });
    base_chart.categories = 4;
    // The height factor floor((C + S) / 2) / C: C=4, S=3 -> 3/4 * 200 = 150 pt.
    assert_eq!(
        super::columns_3d::front_height(&base_chart, view, plot, true),
        Some(points(150))
    );
    // Explicit hPercent=60 on 3-axis chart: 3/4 * (60% of 400) = 180 pt.
    let hp60 = ColumnView {
        height_percent: Some(60),
        ..view
    };
    assert_eq!(
        super::columns_3d::front_height(&base_chart, hp60, plot, true),
        Some(points(180))
    );
    // Series and categories count alike: with 3 series, C=2 -> 2/2, C=5 -> 4/5, C=7 -> 5/7.
    for (categories, height) in [
        (2, points(200)),
        (5, points(160)),
        (7, points(1000).div_toward_zero(7)),
    ] {
        let mut chart = base_chart.clone();
        chart.categories = categories;
        assert_eq!(
            super::columns_3d::front_height(&chart, view, plot, true),
            Some(height)
        );
    }
    // 2-axis chart keeps full plot height (200 pt) and full hPercent (240 pt).
    assert_eq!(
        super::columns_3d::front_height(&base_chart, view, plot, false),
        Some(points(200))
    );
    assert_eq!(
        super::columns_3d::front_height(&base_chart, hp60, plot, false),
        Some(points(240))
    );
}

#[test]
fn lays_out_3d_line_area_and_surface_scene_charts() {
    use crate::chart::{
        AxisTextStyle, ColumnView, Scene3DGroup, Scene3DKind, SeriesAxis, StylePalette, WallLook,
    };
    let view = ColumnView {
        tilt: 20,
        turn: 25,
        depth: 100,
        height_percent: None,
        perspective: None,
    };
    let top_down = ColumnView {
        tilt: 90,
        turn: 0,
        depth: 100,
        height_percent: None,
        perspective: Some(0),
    };
    let walls = Box::new([
        WallLook::default(),
        WallLook::default(),
        WallLook::default(),
    ]);
    let groups = [
        ChartGroup::Scene3D(Box::new(Scene3DGroup {
            kind: Scene3DKind::Lines,
            gap_depth: 150,
            view,
            walls: walls.clone(),
        })),
        ChartGroup::Scene3D(Box::new(Scene3DGroup {
            kind: Scene3DKind::Areas {
                stacking: BarStacking::Clustered,
            },
            gap_depth: 150,
            view,
            walls: walls.clone(),
        })),
        ChartGroup::Scene3D(Box::new(Scene3DGroup {
            kind: Scene3DKind::Surface {
                wireframe: false,
                top_down: false,
                palette: Some(StylePalette::Colorful),
            },
            gap_depth: 150,
            view,
            walls: walls.clone(),
        })),
        ChartGroup::Scene3D(Box::new(Scene3DGroup {
            kind: Scene3DKind::Surface {
                wireframe: false,
                top_down: true,
                palette: Some(StylePalette::Colorful),
            },
            gap_depth: 150,
            view: top_down,
            walls,
        })),
    ];
    for group in groups {
        let mut chart = three_reds(group);
        chart.series_axis = Some(Box::new(SeriesAxis {
            hidden: false,
            font: chart.font.clone(),
            label_size: chart.label_size,
            style: AxisTextStyle::default(),
            label_fill: None,
            line: ShapeLook::plain(Geometry::Line, None, None),
            ticks: crate::chart::AxisTicks::NONE,
        }));
        chart.legend = Some(LegendPlace::Bottom);
        let (items, _) = font_line_items(&chart);
        assert!(items.iter().any(|item| matches!(item, Item::Image(_))));
    }
}

/// The names of a series axis take the widest one's width, half a line and 6.5 pt in the place of
/// the 11 pt at the plot area's right, and nothing when the axis is hidden.
#[test]
fn leaves_the_names_of_a_series_axis_half_a_line_and_the_start_of_the_labels() {
    let mut chart = three_reds(test_3d_group(false, true, None));
    for (series, name) in chart.series.iter_mut().zip(["I", "Weekend", "II"]) {
        series.name = Some(name.to_owned());
    }
    chart.series_axis = Some(Box::new(crate::chart::SeriesAxis {
        hidden: false,
        font: chart.font.clone(),
        label_size: chart.label_size,
        style: crate::chart::AxisTextStyle::default(),
        label_fill: None,
        line: ShapeLook::plain(Geometry::Line, None, None),
        ticks: crate::chart::AxisTicks::NONE,
    }));
    with_layout_on(
        |profile| profile.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let axis = chart.series_axis.as_deref().unwrap();
            let props = super::styled_props(&axis.font, axis.label_size, axis.style);
            let half_line = layout.lines_of(&props).unwrap().line.div_toward_zero(2);
            let widest = layout.chart_text(&props, "Weekend").unwrap().width();
            assert_eq!(
                layout.series_axis_room(&chart, true),
                Some(widest + half_line + half_points(13) - points(11))
            );
            assert_eq!(layout.series_axis_room(&chart, false), Some(Length::ZERO));
            chart.series_axis.as_mut().unwrap().hidden = true;
            assert_eq!(layout.series_axis_room(&chart, true), Some(Length::ZERO));
        },
    );
}

fn o07_bevel_test_theme() -> crate::Theme {
    use std::fmt::Write as _;
    let mut clr_slots = String::new();
    for (tag, rgb) in [
        ("dk1", "000000"),
        ("lt1", "FFFFFF"),
        ("dk2", "1F497D"),
        ("lt2", "EEECE1"),
        ("accent1", "4F81BD"),
        ("accent2", "C0504D"),
        ("accent3", "9BBB59"),
        ("accent4", "8064A2"),
        ("accent5", "4BACC6"),
        ("accent6", "F79646"),
        ("hlink", "0000FF"),
        ("folHlink", "800080"),
    ] {
        let _ = write!(clr_slots, r#"<a:{tag}><a:srgbClr val="{rgb}"/></a:{tag}>"#);
    }
    let theme_xml = format!(
        concat!(
            r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="O07"><a:themeElements>"#,
            r#"<a:clrScheme name="O07">{}</a:clrScheme>"#,
            r#"<a:fmtScheme name="O07">"#,
            r#"<a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#,
            r#"<a:gradFill rotWithShape="1"><a:gsLst><a:gs pos="0"><a:schemeClr val="phClr"><a:shade val="51000"/></a:schemeClr></a:gs><a:gs pos="100000"><a:schemeClr val="phClr"><a:shade val="94000"/></a:schemeClr></a:gs></a:gsLst><a:lin ang="16200000" scaled="0"/></a:gradFill></a:fillStyleLst>"#,
            r#"<a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst>"#,
            r#"<a:effectStyleLst>"#,
            r#"<a:effectStyle><a:effectLst><a:outerShdw blurRad="40000" dist="20000" dir="5400000"><a:srgbClr val="000000"><a:alpha val="38000"/></a:srgbClr></a:outerShdw></a:effectLst></a:effectStyle>"#,
            r#"<a:effectStyle><a:effectLst><a:outerShdw blurRad="40000" dist="23000" dir="5400000"><a:srgbClr val="000000"><a:alpha val="35000"/></a:srgbClr></a:outerShdw></a:effectLst></a:effectStyle>"#,
            r#"<a:effectStyle><a:effectLst><a:outerShdw blurRad="40000" dist="23000" dir="5400000"><a:srgbClr val="000000"><a:alpha val="35000"/></a:srgbClr></a:outerShdw></a:effectLst><a:scene3d><a:camera prst="orthographicFront"/><a:lightRig rig="threePt" dir="t"><a:rot lat="0" lon="0" rev="1200000"/></a:lightRig></a:scene3d><a:sp3d><a:bevelT w="63500" h="25400"/></a:sp3d></a:effectStyle>"#,
            r#"</a:effectStyleLst>"#,
            r#"<a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst>"#,
            r#"</a:fmtScheme></a:themeElements></a:theme>"#,
        ),
        clr_slots,
    );
    let doc = f_office_xml::Document::parse(theme_xml.as_bytes(), &f_office_xml::Limits::default())
        .unwrap();
    let mut theme = crate::Theme::default();
    theme.shapes = f_office_drawingml::theme::ShapeTheme::read(
        &doc,
        doc.root().unwrap(),
        &mut f_office_warnings::Warnings::new(),
    );
    theme
}

fn count_effect_picture_kinds(items: &[Item]) -> (usize, usize) {
    use f_office_effects::{Picture, SceneKind};
    let mut stack: Vec<&Item> = items.iter().collect();
    let (mut shdw, mut bev) = (0, 0);
    while let Some(item) = stack.pop() {
        match item {
            Item::Image(img) if img.image.format == f_office_paint::ImageFormat::EffectPicture => {
                if let Some(bytes) = img.image.load_bytes()
                    && let Some((_, _, kind)) = Picture::encoded_header(&bytes)
                {
                    shdw += usize::from(kind == SceneKind::Shadow);
                    bev += usize::from(kind == SceneKind::Bevel);
                }
            }
            Item::Group(g) => stack.extend(&g.items),
            _ => {}
        }
    }
    (shdw, bev)
}

#[test]
fn paints_office_2007_style_row_gradients_shadows_and_bevels_on_pies_and_columns() {
    use crate::chart::{PieLabelPlace, PointEffect, SeriesAutoFills, SeriesLabels, SeriesShadows};
    use crate::layout::testing::Fake;
    use crate::quirks::ChartShadows;

    let theme = o07_bevel_test_theme();
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };

    let mut pie = pie_columns(
        &[40, 60, 80],
        pie_value_label(crate::chart::DataLabelPosition::BestFit),
        PieLabelPlace::BestFit,
        None,
    );
    pie.series[0].labels = SeriesLabels::Hidden;
    pie.legend = Some(LegendPlace::Bottom);
    pie.category_names = Some(vec!["A".into(), "B".into(), "C".into()]);
    pie.style_fill_index = Some(3);
    pie.style_effect_index = Some(3);
    pie.series_auto_fills = vec![SeriesAutoFills {
        series: true,
        overridden: Vec::new(),
    }];
    let mut painted = None;
    crate::layout::testing::with_layout_theme(
        &Fake,
        &theme,
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(crate::quirks::ChartPies::Inscribed)
                .with_variant(ChartShadows::Picture)
        },
        |layout| {
            painted = layout.columns(&pie, frame);
        },
    );
    assert_eq!(count_effect_picture_kinds(&painted.unwrap().0), (3, 6));

    let mut cols = drawn_text_columns();
    cols.style_fill_index = Some(3);
    cols.style_effect_index = Some(3);
    cols.series_auto_fills = vec![
        SeriesAutoFills {
            series: false,
            overridden: Vec::new(),
        },
        SeriesAutoFills {
            series: true,
            overridden: Vec::new(),
        },
    ];
    cols.series_shadows = vec![
        SeriesShadows {
            series: PointEffect::Own(None),
            points: Vec::new(),
        },
        SeriesShadows::default(),
    ];
    let mut painted_cols = None;
    crate::layout::testing::with_layout_theme(
        &Fake,
        &theme,
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartShadows::Picture)
        },
        |layout| {
            painted_cols = layout.columns(&cols, frame);
        },
    );
    assert_eq!(count_effect_picture_kinds(&painted_cols.unwrap().0), (2, 6));
}

fn test_3d_group(horizontal: bool, depth_series: bool, perspective: Option<i64>) -> ChartGroup {
    use crate::chart::{BarShape, ColumnView, WallLook};

    ChartGroup::Columns3D {
        horizontal,
        gap: 150,
        gap_depth: 150,
        stacking: BarStacking::Clustered,
        depth_series,
        view: ColumnView {
            tilt: 15,
            turn: 20,
            depth: 100,
            height_percent: None,
            perspective,
        },
        walls: Box::new([
            WallLook::default(),
            WallLook::default(),
            WallLook::default(),
        ]),
        shapes: vec![BarShape::Box],
    }
}

#[test]
fn draws_3d_axis_lines_and_ticks_for_columns_and_bars() {
    use crate::chart::{AxisTicks, ChartTicks, TickMark};

    let red = Rgb::from_hex("CC0000").unwrap();
    let blue = Rgb::from_hex("0044CC").unwrap();
    let line_of = |rgb: Rgb| ShapeLook::plain(Geometry::Line, None, Some((rgb, points(1))));
    let mut col = three_reds(test_3d_group(false, false, None));
    col.value_axis = line_of(blue);
    col.axis = line_of(red);
    col.ticks = ChartTicks {
        category: AxisTicks {
            major: TickMark::Outside,
            minor: TickMark::Inside,
        },
        value: AxisTicks {
            major: TickMark::Outside,
            minor: TickMark::Cross,
        },
    };
    let (items, _) = font_line_items(&col);
    let rects = |list: &[Item], rgb: Rgb| {
        list.iter()
            .filter(|i| matches!(i, Item::Rect(r) if r.color == rgb))
            .count()
    };
    assert!(rects(&items, blue) > 2);
    assert!(rects(&items, red) > 4);

    let mut hbar = three_reds(test_3d_group(true, false, None));
    hbar.value_axis = line_of(blue);
    hbar.axis = line_of(red);
    hbar.ticks = ChartTicks {
        category: AxisTicks {
            major: TickMark::Outside,
            minor: TickMark::None,
        },
        value: AxisTicks {
            major: TickMark::Outside,
            minor: TickMark::None,
        },
    };
    let (h_items, _) = font_line_items(&hbar);
    assert!(rects(&h_items, blue) >= 3);
    assert!(rects(&h_items, red) >= 4);
}

#[test]
fn draws_3d_perspective_axis_paths_and_serax_ticks() {
    use crate::chart::{AxisTextStyle, AxisTicks, ChartTicks, SeriesAxis, TickMark};

    let red = Rgb::from_hex("CC0000").unwrap();
    let blue = Rgb::from_hex("0044CC").unwrap();
    let green = Rgb::from_hex("008800").unwrap();
    let line_of = |rgb: Rgb| ShapeLook::plain(Geometry::Line, None, Some((rgb, points(1))));
    let mut persp = three_reds(test_3d_group(false, true, Some(30)));
    persp.value_axis = line_of(blue);
    persp.axis = line_of(red);
    persp.ticks = ChartTicks {
        category: AxisTicks {
            major: TickMark::Outside,
            minor: TickMark::None,
        },
        value: AxisTicks {
            major: TickMark::Outside,
            minor: TickMark::None,
        },
    };
    persp.series_axis = Some(Box::new(SeriesAxis {
        hidden: false,
        font: persp.font.clone(),
        label_size: persp.label_size,
        style: AxisTextStyle::default(),
        label_fill: None,
        line: line_of(green),
        ticks: AxisTicks {
            major: TickMark::Outside,
            minor: TickMark::None,
        },
    }));
    let (p_items, _) = font_line_items(&persp);
    let has_path = |rgb: Rgb| {
        p_items
            .iter()
            .any(|i| matches!(i, Item::Path(p) if p.color == rgb))
    };
    assert!(has_path(blue));
    assert!(has_path(red));
    assert!(has_path(green));
    let green_ticks = p_items
        .iter()
        .filter(|i| matches!(i, Item::Rect(r) if r.color == green))
        .count();
    assert_eq!(green_ticks, 4);
}

fn baseline_title_run(text: &str, size: i64, baseline: i64) -> crate::chart::TitleRun {
    crate::chart::TitleRun {
        text: text.to_owned(),
        size: half_points(size),
        font: FontRef::MinorLatin,
        complex: crate::chart::ComplexText::default(),
        bold: false,
        italic: false,
        caps: crate::chart::TextCaps::None,
        fill: None,
        kern: 0,
        baseline,
    }
}

fn baseline_title_text(
    lines: &[&str],
    runs_per_line: Vec<(i64, Vec<crate::chart::TitleRun>)>,
) -> crate::chart::TitleText {
    let styled = runs_per_line
        .into_iter()
        .map(|(size, runs)| crate::chart::TitleParagraph {
            runs,
            default_size: half_points(size),
        })
        .collect();
    crate::chart::TitleText {
        bold: false,
        styled_lines: Some(styled),
        ..plain_title_text(lines)
    }
}

#[test]
fn lays_out_chart_title_baseline_shifts_and_script_scale() {
    let base_title = Title {
        lines: 2,
        size: half_points(36),
        font: FontRef::MinorLatin,
        text: Some(baseline_title_text(
            &["CO2m3", "SUP"],
            vec![
                (
                    36,
                    vec![
                        baseline_title_run("CO", 36, 0),
                        baseline_title_run("2", 36, -25_000),
                        baseline_title_run("m", 36, 0),
                        baseline_title_run("3", 36, 30_000),
                    ],
                ),
                (36, vec![baseline_title_run("SUP", 36, 30_000)]),
            ],
        )),
        corner: None,
        overlay: false,
    };
    let chart = columns(219, -27);
    let frame = Edges {
        left: points(72),
        top: points(85),
        right: points(504),
        bottom: points(337),
    };
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let h18 = layout.chart_line(&chart, half_points(36)).unwrap();
            let block = layout
                .title_block_height(&base_title, &chart.font, frame)
                .unwrap();
            let items = layout.chart_title(&base_title, frame).unwrap();
            let runs: Vec<_> = items
                .iter()
                .filter_map(|i| match i {
                    Item::Glyphs(g) => Some((g.glyphs[0].y, g.size)),
                    _ => None,
                })
                .collect();
            let normal_y = runs[0].0;
            let lift_30 = Length::from_units(18 * Length::UNITS_PER_POINT * 30 / 100);
            let drop_25 = Length::from_units(18 * Length::UNITS_PER_POINT * 25 / 100);
            assert_eq!(
                (
                    block,
                    runs.len(),
                    runs[1].0 - normal_y,
                    normal_y - runs[3].0,
                    (normal_y + h18) - runs[4].0,
                    runs[1].1,
                    runs[3].1,
                ),
                (
                    h18 + h18,
                    5,
                    drop_25,
                    lift_30,
                    lift_30,
                    points(12),
                    points(12)
                )
            );
            let mut visited = Vec::new();
            super::title::title_text_looks(
                base_title.text.as_ref().unwrap(),
                &base_title.font,
                base_title.size,
                &mut |props, txt| {
                    if txt.is_some() {
                        visited.push(props.exact_size);
                    }
                },
            );
            assert!(visited.contains(&Some(points(12))));
        },
    );
}

fn baseline_axis_title(label: &str, runs: Vec<crate::chart::TitleRun>) -> crate::chart::AxisTitle {
    crate::chart::AxisTitle {
        size: half_points(20),
        text: baseline_title_text(&[label], vec![(20, runs)]),
        corner: None,
        turn: None,
        along: crate::chart::TitleAlong::Middle,
        overlay: false,
    }
}

fn baseline_secondary_axis(
    title: crate::chart::AxisTitle,
) -> Box<crate::chart::SecondaryValueAxis> {
    Box::new(crate::chart::SecondaryValueAxis {
        scale: crate::chart::SetScale::default(),
        format: crate::chart::LabelFormat::all_digits(),
        label_size: half_points(18),
        font: FontRef::MinorLatin,
        style: crate::chart::AxisTextStyle::default(),
        label_fill: None,
        line: f_office_drawingml::shape::ShapeLook::plain(
            f_office_drawingml::shape::Geometry::Line,
            None,
            None,
        ),
        ticks: crate::chart::AxisTicks::default(),
        labels_hidden: false,
        display_units: None,
        title: Some(crate::chart::AxisTitle {
            turn: Some(crate::chart::AxisTitleTurn::Downward),
            ..title
        }),
        unit_label: None,
        gridlines: None,
        category_crossing: crate::chart::CategoryCrossing::AutoZero,
    })
}

#[test]
fn lays_out_rotated_and_bottom_axis_title_baseline_shifts() {
    use crate::chart::AxisTitles;

    let mut chart = columns(219, -27);
    chart.axis_titles = AxisTitles::Drawn {
        value: Some(Box::new(baseline_axis_title(
            "H2O-1",
            vec![
                baseline_title_run("H", 20, 0),
                baseline_title_run("2", 20, -25_000),
                baseline_title_run("O", 20, 0),
                baseline_title_run("-1", 20, 30_000),
            ],
        ))),
        category: Some(Box::new(baseline_axis_title(
            "X0y2",
            vec![
                baseline_title_run("X", 20, 0),
                baseline_title_run("0", 20, -25_000),
                baseline_title_run("y", 20, 0),
                baseline_title_run("2", 20, 30_000),
            ],
        ))),
    };
    chart.secondary_axis = Some(baseline_secondary_axis(baseline_axis_title(
        "Sn0",
        vec![
            baseline_title_run("S", 20, 0),
            baseline_title_run("n", 20, 30_000),
            baseline_title_run("0", 20, -25_000),
        ],
    )));
    let frame = Edges {
        left: points(72),
        top: points(85),
        right: points(504),
        bottom: points(337),
    };
    let plot = Edges {
        left: points(110),
        top: points(100),
        right: points(480),
        bottom: points(280),
    };
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let axis = ValueAxis::of(&chart).unwrap();
            let ax_items = layout
                .axis_title_items(&chart, (&axis, plot), frame)
                .unwrap();
            let sec_items = layout
                .secondary_axis_title_items(&chart, Some(&axis), plot, frame)
                .unwrap();
            let coords = |items: &[Item], rotated: bool| -> Vec<(Length, Length)> {
                items
                    .iter()
                    .filter_map(|i| match i {
                        Item::Glyphs(g) if g.turn.is_some() == rotated => {
                            Some((g.glyphs[0].x, g.glyphs[0].y))
                        }
                        _ => None,
                    })
                    .collect()
            };
            let left_xy = coords(&ax_items, true);
            let bot_xy = coords(&ax_items, false);
            let right_xy = coords(&sec_items, true);
            let drop_25 = Length::from_units(10 * Length::UNITS_PER_POINT * 25 / 100);
            let lift_30 = Length::from_units(10 * Length::UNITS_PER_POINT * 30 / 100);
            assert_eq!(
                (
                    left_xy[1].0 - left_xy[0].0,
                    left_xy[0].0 - left_xy[3].0,
                    bot_xy[1].1 - bot_xy[0].1,
                    bot_xy[0].1 - bot_xy[3].1,
                    right_xy[1].0 - right_xy[0].0,
                    right_xy[0].0 - right_xy[2].0,
                ),
                (drop_25, lift_30, drop_25, lift_30, lift_30, drop_25)
            );
        },
    );
}

#[test]
fn casts_explicit_line_series_shadows_before_strokes_without_markers_or_style_inheritance() {
    use crate::chart::{Marker, MarkerSymbol, PointEffect, SeriesShadows};
    use crate::quirks::ChartShadows;
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let make_line = |marker: Option<Marker>| {
        let mut chart = five_points(ChartGroup::Lines {
            looks: vec![LineLook {
                marker,
                ..plain_look()
            }],
            stacking: crate::chart::BarStacking::Clustered,
            extras: None,
            secondary: None,
        });
        chart.series_shadows = vec![SeriesShadows {
            series: PointEffect::Own(Some(outer_shadow(WORD_2007_SHADOW))),
            points: Vec::new(),
        }];
        chart
    };
    let render_shadow_images = |chart: &Columns, shadows: ChartShadows| -> Vec<(Length, Length)> {
        let mut painted = None;
        with_layout_on(
            |p| {
                p.with_variant(ChartPlotArea::FontLines)
                    .with_variant(shadows)
            },
            |layout| painted = layout.columns(chart, frame),
        );
        let (items, _) = painted.unwrap();
        items
            .iter()
            .filter_map(|item| match item {
                Item::Group(group)
                    if group.clip.is_some()
                        && group.places == f_office_paint::GroupPlaces::Own
                        && !group.items.is_empty()
                        && group.items.iter().all(is_picture) =>
                {
                    Some(
                        group
                            .items
                            .iter()
                            .filter_map(|i| match i {
                                Item::Image(img) => Some((img.width, img.height)),
                                _ => None,
                            })
                            .collect::<Vec<_>>(),
                    )
                }
                _ => None,
            })
            .flatten()
            .collect()
    };

    // Explicit shadow casts one clipped picture on ChartShadows::Picture and none on Unknown.
    let bare = make_line(None);
    let bare_imgs = render_shadow_images(&bare, ChartShadows::Picture);
    assert_eq!(bare_imgs.len(), 1);
    assert_eq!(
        render_shadow_images(&bare, ChartShadows::Unknown),
        Vec::new()
    );

    // Series-level shadow casts from the line stroke only: adding markers keeps the exact same
    // shadow bitmap dimensions.
    let with_marker = make_line(Some(Marker {
        symbol: MarkerSymbol::Square,
        size: Some(points(9)),
        fill: None,
        gradient: None,
        outline: None,
        style_color: None,
    }));
    assert_eq!(
        render_shadow_images(&with_marker, ChartShadows::Picture),
        bare_imgs
    );

    // Unstyled line series under style row 2 (style_effect_index = Some(1)) do not inherit theme
    // effectStyleLst shadows, while explicit outerShdw on the same row still casts.
    let mut style_unstyled = make_line(None);
    style_unstyled.series_shadows.clear();
    style_unstyled.style_effect_index = Some(1);
    assert_eq!(
        render_shadow_images(&style_unstyled, ChartShadows::Picture),
        Vec::new()
    );

    let mut style_explicit = make_line(None);
    style_explicit.style_effect_index = Some(1);
    assert_eq!(
        render_shadow_images(&style_explicit, ChartShadows::Picture),
        bare_imgs
    );
}

#[test]
fn casts_multiple_sharp_line_shadows_in_series_order_before_strokes() {
    use crate::chart::{PointEffect, SeriesShadows};
    use crate::quirks::ChartShadows;
    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let mut chart = five_points(ChartGroup::Lines {
        looks: vec![plain_look(), plain_look()],
        stacking: crate::chart::BarStacking::Clustered,
        extras: None,
        secondary: None,
    });
    chart.series.push(chart.series[0].clone());
    chart.series_shadows = vec![
        SeriesShadows {
            series: PointEffect::Own(Some(outer_shadow(SHARP_RED_SHADOW))),
            points: Vec::new(),
        },
        SeriesShadows {
            series: PointEffect::Own(Some(outer_shadow(SHARP_RED_SHADOW))),
            points: Vec::new(),
        },
    ];
    let mut painted = None;
    with_layout_on(
        |p| {
            p.with_variant(ChartPlotArea::FontLines)
                .with_variant(ChartShadows::Picture)
        },
        |layout| painted = layout.columns(&chart, frame),
    );
    let (items, _) = painted.unwrap();
    let red = Rgb::from_hex("FF0000").unwrap();
    let shadow_group = items.iter().position(|item| {
        matches!(
            item,
            Item::Group(g)
                if g.clip.is_some()
                    && g.places == f_office_paint::GroupPlaces::Own
                    && g.items.len() == 2
                    && g.items.iter().all(|i| matches!(i, Item::Path(p) if p.color == red))
        )
    });
    assert!(
        shadow_group.is_some(),
        "expected one clipped shadow group holding both sharp red line shadow paths"
    );
}

#[test]
fn formats_scatter_x_axis_labels_and_overhangs_with_x_format() {
    use crate::chart::{Decimal, LabelFormat};
    use crate::quirks::ChartScatter;
    let mut plain = five_points(ChartGroup::Scatter {
        looks: vec![plain_look()],
        x_values: vec![vec![Decimal::parse("0"), Decimal::parse("1")]],
        x_scale: crate::chart::SetScale::default(),
    });
    plain.series[0].values = vec![Decimal::parse("10"), Decimal::parse("20")];
    plain.x_format = None;

    let mut percent = plain.clone();
    percent.x_format =
        Some(LabelFormat::code("0.00%", crate::NumberSeparators::default()).unwrap());

    let frame = Edges {
        left: Length::ZERO,
        top: Length::ZERO,
        right: points(432),
        bottom: points(252),
    };
    let run = |chart: &Columns| {
        let mut out = None;
        with_layout_on(
            |p| {
                p.with_variant(ChartPlotArea::FontLines)
                    .with_variant(ChartScatter::Drawn)
            },
            |layout| out = layout.columns(chart, frame).map(|(items, _)| items),
        );
        out.unwrap()
    };
    let plain_items = run(&plain);
    let pct_items = run(&percent);
    let has_text = |items: &[Item], needle: &str| {
        items
            .iter()
            .any(|i| matches!(i, Item::Glyphs(g) if g.text == needle))
    };
    assert!(has_text(&plain_items, "1"));
    assert!(has_text(&pct_items, "100.00%"));
    assert!(!has_text(&pct_items, "1"));
}

#[test]
fn reserves_inset_only_room_for_axis_title_without_value_labels() {
    use crate::chart::ValueLabels;
    use crate::params::{CHART_AXIS_TITLE_GAP, CHART_TITLE_CORNER_TOP};
    let (_, shown, _) = axis_title_charts();
    let mut hidden = shown.clone();
    hidden.axis_forms.value_labels = ValueLabels::Hidden;
    let mut deleted = shown.clone();
    deleted.axis_forms.value_labels = ValueLabels::Deleted;

    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let (shown_left, _) = layout.axis_title_rooms(&shown, axis_title_frame()).unwrap();
            let (hidden_left, _) = layout
                .axis_title_rooms(&hidden, axis_title_frame())
                .unwrap();
            let (deleted_left, _) = layout
                .axis_title_rooms(&deleted, axis_title_frame())
                .unwrap();
            let expected_diff =
                CHART_AXIS_TITLE_GAP - (CHART_TITLE_CORNER_TOP + CHART_TITLE_CORNER_TOP);
            assert_eq!(shown_left - hidden_left, expected_diff);
            assert_eq!(hidden_left, deleted_left);
        },
    );
}

#[test]
fn breaks_long_names_beside_the_plot_area_at_a_third_of_the_frame() {
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let mut chart = columns(150, 0);
            chart.legend = Some(crate::chart::LegendPlace::Right);
            for series in &mut chart.series {
                series.name = Some("One".into());
            }
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(300),
                bottom: points(200),
            };
            let lines = layout.legend_lines(&chart).unwrap();
            let short = layout.side_legend(&chart, lines, frame).unwrap();
            chart.series[0].name = Some("One One One One One One One One One One One".into());
            let broken = layout.side_names(&chart, lines, frame).unwrap();
            assert!(broken.most_lines() > 1);
            assert!(broken.widest < points(100));
            assert_eq!(
                broken.further_lines(lines).unwrap(),
                lines
                    .of_line(990 * (i64::try_from(broken.most_lines()).unwrap() - 1))
                    .unwrap()
            );
            let long = layout.side_legend(&chart, lines, frame).unwrap();
            assert!(short < long && long < points(120));
            // In a chart three times as wide the name stands on one line.
            let wide = Edges {
                right: points(1_200),
                ..frame
            };
            let whole = layout.side_names(&chart, lines, wide).unwrap();
            assert_eq!(whole.most_lines(), 1);
            assert_eq!(whole.further_lines(lines), Some(Length::ZERO));
        },
    );
}

#[test]
fn draws_downward_category_labels_from_the_axis_and_moves_them_by_their_offset() {
    use crate::chart::CategoryRotation;
    use f_office_paint::Item;

    let frame = test_frame();
    let plot = Edges {
        left: points(43),
        top: points(15),
        right: points(414),
        bottom: points(166),
    };
    let mut upward = manual_category_columns(true, "0.60", &["Harbour", "Quay", "Mill", "Weir"]);
    upward.axis_forms.category_rotation = CategoryRotation::Vertical;
    let mut downward = upward.clone();
    downward.axis_forms.category_rotation = CategoryRotation::Downward;
    let mut far = downward.clone();
    far.axis_forms.category_label_offset = Some(300);

    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let lines = layout.label_lines(&upward).unwrap();
            let mut first = |chart: &Columns| {
                let items = layout
                    .category_labels(chart, (plot, plot.bottom, frame, false), lines)
                    .unwrap();
                match items.into_iter().next() {
                    Some(Item::Glyphs(run)) => (run.turn, run.glyphs[0].x, run.glyphs[0].y),
                    other => panic!("no glyphs: {other:?}"),
                }
            };
            let (up_turn, up_x, _) = first(&upward);
            let (down_turn, down_x, down_y) = first(&downward);
            let (_, far_x, far_y) = first(&far);
            assert_eq!(up_turn, Some(super::categories::UPWARD));
            assert_eq!(down_turn, Some(super::categories::DOWNWARD));
            let middle = plot.left + (plot.right - plot.left).div_toward_zero(8);
            assert_eq!(up_x - middle, middle - down_x);
            assert_eq!(down_y, plot.bottom + lines.category_start().unwrap());
            let step = lines.line.div_toward_zero(4).max(points(3));
            assert_eq!((far_x, far_y), (down_x, down_y + step * 2));
        },
    );
}

#[test]
fn leaves_room_at_the_right_for_labels_that_their_flow_turns() {
    use crate::chart::CategoryRotation;

    let names = ["Mill", "Quay", "Weir", "Harbour office and stores"];
    let mut chart = manual_category_columns(true, "0.60", &names);
    chart.plot_place = PlotPlace::Automatic;
    chart.axis_forms.category_rotation = CategoryRotation::Downward;
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let lines = layout.label_lines(&chart).unwrap();
            let mut overhang = |chart: &Columns| {
                layout
                    .below_form(chart, points(200), test_frame())
                    .unwrap()
                    .right_overhang(points(50), lines, false)
                    .unwrap()
            };
            assert_eq!(overhang(&chart), Length::ZERO);
            chart.axis_forms.category_turned_by = crate::chart::LabelTurnedBy::Flow;
            assert!(overhang(&chart) > points(25));
        },
    );
}

/// The start of a title of `dots` dots in a chart `twips` twentieths of a point wide, in units of
/// 1/14,400 inch from the chart's left edge.
fn title_start_units(twips: i64, dots: i64) -> i64 {
    let device = crate::grid::Device::per_inch(600).unwrap();
    let chart = Length::from_units(twips * Length::UNITS_PER_TWIP);
    let share = crate::params::CHART_TITLE_START_SHARE;
    let line = device.dots(dots);
    let moved = super::title::rounded_start(&device, (chart, share), line);
    let start = (chart - line).div_toward_zero(2) + moved;
    let unit = crate::params::CHART_TEXT_UNIT.units();
    assert_eq!(start.units() % unit, 0);
    start.units() / unit
}

/// Word rounds the start of a title once: it lies as many units as the chart has twentieths of a
/// point, and whole dots of 24 units, right of the chart's left edge.
#[test]
fn starts_a_title_whole_dots_beside_the_width_of_its_chart() {
    // A width of a multiple of 6 gives the exact middle, with the half of an odd width rounded up.
    assert_eq!(title_start_units(8_640, 1_000), 43_200 - 12_000);
    assert_eq!(title_start_units(8_640, 1_001), 43_200 - 12_024);
    // Two over: 8 units left of the exact start for even dots, 4 right of it for odd ones.
    assert_eq!(title_start_units(8_000, 1_000), 40_000 - 12_000 - 8);
    assert_eq!(title_start_units(8_000, 1_001), 40_000 - 12_012 + 4);
    // Five over: 4 units right of it.
    assert_eq!(title_start_units(8_309, 1_000), 41_545 - 12_000 + 4);
}

/// A data label counts the chart's width once where a title counts it four times, and rounds its
/// start once too: here 3 and 14 units from the middle of the label for an even number of dots.
#[test]
fn starts_a_data_label_whole_dots_beside_the_width_of_its_chart() {
    let device = crate::grid::Device::per_inch(600).unwrap();
    let share = crate::params::CHART_LABEL_START_SHARE;
    let unit = crate::params::CHART_TEXT_UNIT.units();
    let moved = |twips: i64, dots: i64| {
        let chart = Length::from_units(twips * Length::UNITS_PER_TWIP);
        super::title::rounded_start(&device, (chart, share), device.dots(dots)).units() / unit
    };
    assert_eq!(
        [moved(7_731, 200), moved(8_640, 200), moved(8_203, 200)],
        [-3, 0, 5]
    );
    assert_eq!([moved(8_532, 200), moved(8_532, 201)], [-12, 0]);
    assert_eq!(moved(7_402, 201), 2);
}

/// The steps of a run of the size `size` in a face of the test fonts.
fn chart_run_steps(size: Length) -> super::labels::RunSteps {
    super::labels::RunSteps {
        font: f_office_fonts::FontId::from_index(1),
        size,
        written: size,
        per_em: 1_000,
    }
}

/// A title on whole dots steps each letter by the dots of its width, and the space before a word
/// brings the word to the dot nearest its exact place.
#[test]
fn steps_a_title_by_whole_dots_and_starts_its_words_at_their_places() {
    use super::labels::{ChartText, ChartTextRun, LineDots, TextHeights};
    let (device, _) = crate::layout::testing::on_base();
    let dot = device.dots(1);
    // Letters of 1.4 dots and a space of 2 dots: "aaa b".
    let parts = |tenths: i64| (dot * tenths).div_round(10);
    let make = || ChartText {
        runs: vec![ChartTextRun {
            cell: TextHeights {
                top: dot,
                descent: dot,
            },
            font: f_office_fonts::FontId::from_index(1),
            size: points(9),
            steps: chart_run_steps(points(9)),
            glyphs: ["a", "a", "a", " ", "b"]
                .map(|letter| (1, letter.to_owned()))
                .to_vec(),
            advances: [14, 14, 14, 20, 14].map(parts).to_vec(),
        }],
        lead: Length::ZERO,
        trail: Length::ZERO,
        heights: None,
        east_asian: None,
    };
    let mut line = LineDots::default();
    let mut dots = |text: ChartText| -> Vec<_> {
        let stepped = text.on_dots(&device, &mut line, |_, _, advance| device.snap(advance));
        (stepped.runs[0].advances.iter())
            .map(|&advance| device.count(advance, crate::grid::Rounding::HalfUp))
            .collect()
    };
    // The exact end of the space is 6.2 dots.
    assert_eq!(dots(make()), [1, 1, 1, 3, 1]);
    // A next run of the line goes on with "b": its word ends 3 dots after 7, and the space goes
    // to the exact 13.8 dots of both runs.
    assert_eq!(dots(make()), [1, 1, 1, 4, 1]);
}

/// A chart of one blue series of the values 10, -20 and 40, without a legend.
fn columns_above_and_below_zero(color: Rgb) -> Columns {
    let mut chart = named_columns();
    chart.legend = None;
    chart.categories = 3;
    chart.category_names = Some(vec!["A".into(), "B".into(), "C".into()]);
    chart.series = vec![Series {
        fill: SeriesFill::Color(DrawColor::rgb(color)),
        values: ["10", "-20", "40"].map(|value| Some(decimal(value))).into(),
        name: Some("S1".into()),
        labels: SeriesLabels::Hidden,
    }];
    chart
}

/// How many rectangles of each of `colors` the chart draws.
fn rectangles_of<const N: usize>(chart: &Columns, colors: [Rgb; N]) -> [usize; N] {
    let mut items = Vec::new();
    with_layout_on(
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let frame = Edges {
                left: Length::ZERO,
                top: Length::ZERO,
                right: points(360),
                bottom: points(252),
            };
            items = layout.columns(chart, frame).unwrap().0;
        },
    );
    let drawn = |item: &Item, color: Rgb| match item {
        Item::Group(group) => (group.items.iter())
            .filter(|item| matches!(item, Item::Rect(rect) if rect.color == color))
            .count(),
        item => usize::from(matches!(item, Item::Rect(rect) if rect.color == color)),
    };
    colors.map(|color| items.iter().map(|item| drawn(item, color)).sum())
}

#[test]
fn draws_an_inverted_bar_white_with_a_line_or_in_the_files_color() {
    use crate::chart::inversions::Inversions;

    let [blue, green] = ["4472C4", "70AD47"].map(|hex| Rgb::from_hex(hex).unwrap());
    let colors = [blue, green, Rgb::WHITE, Rgb::BLACK];
    let mut chart = columns_above_and_below_zero(blue);
    let [bars, _, white, black] = rectangles_of(&chart, colors);
    assert_eq!(bars, 3);
    chart.series_inversions = vec![Some(Inversions::plain(None, None))];
    // The four sides of the line are black.
    assert_eq!(rectangles_of(&chart, colors), [2, 0, white + 1, black + 4]);
    chart.series_inversions = vec![Some(Inversions::plain(Some(DrawColor::rgb(green)), None))];
    assert_eq!(rectangles_of(&chart, colors), [2, 1, white, black]);
}

#[test]
fn inverts_the_bars_that_run_down_from_the_category_axis() {
    use crate::chart::CategoryCrossing;
    use crate::chart::inversions::Inversions;

    let mut chart = columns_above_and_below_zero(Rgb::BLACK);
    chart.series_inversions = vec![Some(Inversions::plain(None, None))];
    let inverted = [
        CategoryCrossing::AutoZero,
        CategoryCrossing::At(decimal("30")),
        CategoryCrossing::Max,
        CategoryCrossing::Min,
    ]
    .map(|crossing| {
        chart.category_crossing = Some(crossing);
        ["10", "-20", "40"]
            .map(|value| super::inverted::of_bar(&chart, (0, 0), decimal(value)).is_some())
    });
    assert_eq!(
        inverted,
        [
            [false, true, false],
            [true, true, false],
            [true; 3],
            [false; 3],
        ]
    );
}

#[test]
fn between_shifts_a_set_crossing_by_half_a_unit_of_value() {
    use crate::chart::CategoryCrossing;
    let axis = |crossing, between| {
        let values = ["-4", "6"].map(decimal).into_iter();
        let mut axis = ValueAxis::over(values, SetScale::default(), 10).unwrap();
        axis.cross(crossing, between);
        all_digits(axis.crossing)
    };
    let at = |value| CategoryCrossing::At(decimal(value));
    assert_eq!(
        [
            axis(at("3"), false),
            axis(at("3"), true),
            axis(at("100"), true),
            axis(CategoryCrossing::AutoZero, true),
            axis(CategoryCrossing::Min, true),
        ],
        ["3", "2.5", "8", "-0.5", "-6"]
    );
}

/// The plot area of `chart` in [`axis_title_frame`] and the places of its value and category
/// titles, or of the only one.
fn titled_plot(chart: &Columns) -> (Edges<Length>, Vec<(Length, Length)>) {
    let mut found = None;
    crate::layout::testing::with_layout_of(
        &crate::layout::testing::Fake,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let frame = axis_title_frame();
            let axis = ValueAxis::of(chart).unwrap();
            let plot = layout.font_line_plot(chart, &axis, frame).unwrap();
            let items = layout.axis_title_items(chart, (&axis, plot), frame);
            let places = (items.unwrap().iter())
                .map(|item| match item {
                    Item::Glyphs(run) => (run.glyphs[0].x, run.glyphs[0].y),
                    other => panic!("{other:?}"),
                })
                .collect();
            found = Some((plot, places));
        },
    );
    found.unwrap()
}

#[test]
fn a_title_stands_on_the_side_of_its_axis_and_not_of_the_labels() {
    use crate::chart::{CategoryCrossing, ValueCrossing, ValueLabels};
    let (_, titled, _) = axis_title_charts();
    let (usual, _) = titled_plot(&titled);
    let at_max = Columns {
        value_crossing: ValueCrossing::Max,
        ..titled.clone()
    };
    let mut low = at_max.clone();
    low.axis_forms.value_labels = ValueLabels::Low;
    let mut high = titled.clone();
    high.axis_forms.value_labels = ValueLabels::High;
    let right = [&at_max, &low, &high].map(|chart| {
        let (plot, places) = titled_plot(chart);
        (places[0].0 > plot.right, plot.left < usual.left)
    });
    // Labels at the other side leave the title its own insets only.
    assert_eq!(right, [(true, true), (true, true), (false, true)]);
    let top = Columns {
        category_crossing: Some(CategoryCrossing::Max),
        ..titled
    };
    let (plot, places) = titled_plot(&top);
    assert!(places[1].1 < plot.top && plot.bottom > usual.bottom);
}

#[test]
fn moves_a_placed_scatter_plot_area_left_until_its_last_x_label_fits() {
    use crate::chart::PlotLayout;
    let mut chart = five_points(ChartGroup::Scatter {
        looks: vec![plain_look()],
        x_values: quarter_x_values(),
        x_scale: SetScale::default(),
    });
    chart.plot_place = PlotPlace::Manual(PlotLayout {
        inner: true,
        edges: plot_box(),
    });
    let mut hidden = chart.clone();
    hidden.axis_forms.category_hidden = true;
    let frame = axis_title_frame();
    let ends = (points(100), points(432));
    let mut found = None;
    crate::layout::testing::with_layout_of(
        &crate::layout::testing::Fake,
        |p| p.with_variant(ChartPlotArea::FontLines),
        |layout| {
            let axis = ValueAxis::of(&chart).unwrap();
            let mut placed = |chart: &Columns, ends| {
                (layout.placed_ends(chart, (&axis, &axis), frame, ends)).unwrap()
            };
            found = Some((
                placed(&chart, ends),
                placed(&chart, (points(100), points(300))),
                placed(&hidden, ends),
            ));
        },
    );
    let ((left, right), roomy, without) = found.unwrap();
    assert!(right < points(426));
    assert_eq!(right - left, points(332));
    assert_eq!((roomy, without), ((points(100), points(300)), ends));
}
