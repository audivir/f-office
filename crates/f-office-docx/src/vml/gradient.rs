//! VML gradient fills (`<v:fill type="gradient"|"gradientRadial"/>`, ECMA-376 Part 4, 14.1.2.5):
//! translates VML `color`/`color2`/`colors`, `opacity`/`o:opacity2`, `angle`, `focus`,
//! `focusposition`, and `rotate` into DrawingML [`ShapeLook`] linear and rectangular gradients.

use f_office_drawingml::shape::ShapeLook;
use f_office_paint::{Opacity, Rgb};
use f_office_units::div_round;
use f_office_units::scale::{DRAWING_WHOLE, FULL_TURN, QUARTER_TURN};
use f_office_vml::css;
use f_office_xml::NodeId;

use super::vml_color_fraction;
use crate::ns::O;
use crate::on_off::vml_true_false;
use crate::reader::PartReader;

type Stop = (i64, Rgb, Opacity);

/// Applies a VML `<v:fill type="gradient"/>` or `<v:fill type="gradientRadial"/>` fill onto
/// `look`, replacing the shape's solid fill color with the resolved gradient.
pub(super) fn apply_vml_gradient(
    reader: &mut PartReader,
    shape: NodeId,
    fill: NodeId,
    radial: bool,
    look: ShapeLook,
) -> ShapeLook {
    let doc = reader.doc;
    let color1 = reader
        .or_missing_in(fill, (None, "color"), css::color)
        .or_else(|| reader.or_missing_in(shape, (None, "fillcolor"), css::color))
        .unwrap_or(Rgb::WHITE);
    let color2 = reader
        .or_missing_in(fill, (None, "color2"), css::color)
        .unwrap_or(Rgb::WHITE);
    let op1 = reader
        .or_missing_in(fill, (None, "opacity"), vml_color_fraction)
        .map_or(Opacity::FULL, Opacity::clamped);
    let op2 = reader
        .or_missing_in(fill, (Some(O), "opacity2"), vml_color_fraction)
        .map_or(Opacity::FULL, Opacity::clamped);
    let rot_with_shape = doc
        .attribute(fill, None, "rotate")
        .and_then(vml_true_false)
        .unwrap_or(false);
    let stops = doc
        .attribute(fill, None, "colors")
        .and_then(|text| parse_colors(text, op1, op2))
        .unwrap_or_else(|| vec![(0, color1, op1), (DRAWING_WHOLE, color2, op2)]);
    if radial {
        let focus = parse_focus_position(doc.attribute(fill, None, "focusposition"));
        let reversed = reverse_stops(stops);
        return look.with_rect_gradient(reversed, focus, rot_with_shape);
    }
    let vml_angle = reader
        .or_missing_in(fill, (None, "angle"), css::angle)
        .unwrap_or(0);
    // VML angle=0 runs bottom-to-top (DrawingML 270°) and increases counter-clockwise, while
    // negative VML angles (-45°, -90°, -135°, -180°) shift by +180° (135°, 90°, 45°, 0°) before
    // converting to DrawingML's clockwise angle with `scaled = true`.
    let effective_angle = if vml_angle < 0 {
        vml_angle + FULL_TURN / 2
    } else {
        vml_angle
    };
    let dml_angle = (FULL_TURN - QUARTER_TURN - effective_angle).rem_euclid(FULL_TURN);
    let focus = parse_signed_fraction(doc.attribute(fill, None, "focus")).unwrap_or(0);
    let stops = apply_focus(stops, focus);
    look.with_linear_gradient(stops, dml_angle, true, rot_with_shape)
}

/// Parses VML `colors="pos color;pos color;..."` into sorted `(place, rgb, opacity)` stops,
/// interpolating opacity linearly between `op1` (at `0`) and `op2` (at `100_000`).
fn parse_colors(text: &str, op1: Opacity, op2: Opacity) -> Option<Vec<Stop>> {
    let mut stops = Vec::new();
    for entry in text.split(';') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let (pos_str, col_str) = entry.split_once(char::is_whitespace)?;
        let pos = vml_color_fraction(pos_str.trim())?.clamp(0, DRAWING_WHOLE);
        let rgb = css::color(col_str.trim())?;
        let share = op1.share() + div_round((op2.share() - op1.share()) * pos, DRAWING_WHOLE);
        stops.push((pos, rgb, Opacity::clamped(share)));
    }
    if stops.len() < 2 {
        return None;
    }
    stops.sort_by_key(|(pos, _, _)| *pos);
    Some(stops)
}

/// Parses a VML `focusposition="x,y"` attribute into `(fx, fy)` in `0..=100_000`, defaulting to
/// `(0, 0)`.
fn parse_focus_position(text: Option<&str>) -> (i64, i64) {
    let Some(text) = text else {
        return (0, 0);
    };
    let mut parts = text.split(',');
    let parse = |part: Option<&str>| {
        part.map(str::trim)
            .and_then(vml_color_fraction)
            .map_or(0, |v| v.clamp(0, DRAWING_WHOLE))
    };
    (parse(parts.next()), parse(parts.next()))
}

/// Parses a signed VML fraction (e.g. `50%`, `-50%`, `0.5`, `-100%`) in `-100_000..=100_000`.
fn parse_signed_fraction(text: Option<&str>) -> Option<i64> {
    Some(vml_color_fraction(text?)?.clamp(-DRAWING_WHOLE, DRAWING_WHOLE))
}

/// Reverses gradient stops along `0..=100_000`.
fn reverse_stops(stops: Vec<Stop>) -> Vec<Stop> {
    stops
        .into_iter()
        .rev()
        .map(|(pos, rgb, op)| (DRAWING_WHOLE - pos, rgb, op))
        .collect()
}

/// Applies VML linear `focus` (`-100_000..=100_000`) to `stops`: `0` keeps `stops`; `±100%`
/// reverses them; intermediate positive `f` mirrors `stops` across `0..f` and `f..100%`;
/// intermediate negative `f` reverses first and mirrors at `100% + f`.
fn apply_focus(stops: Vec<Stop>, focus: i64) -> Vec<Stop> {
    if focus == 0 {
        return stops;
    }
    if focus.abs() >= DRAWING_WHOLE {
        return reverse_stops(stops);
    }
    let (base, pivot) = if focus > 0 {
        (stops, focus)
    } else {
        (reverse_stops(stops), DRAWING_WHOLE + focus)
    };
    let mut out = Vec::with_capacity(base.len() * 2 - 1);
    for &(pos, rgb, op) in &base {
        out.push((div_round(pos * pivot, DRAWING_WHOLE), rgb, op));
    }
    let rest = DRAWING_WHOLE - pivot;
    for &(pos, rgb, op) in base.iter().rev().skip(1) {
        let mirrored = pivot + div_round((DRAWING_WHOLE - pos) * rest, DRAWING_WHOLE);
        out.push((mirrored, rgb, op));
    }
    out
}
