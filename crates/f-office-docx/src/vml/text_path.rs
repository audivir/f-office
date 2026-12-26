//! The text of a VML shape whose shape type has a text path (`v:textpath`, `v:path
//! textpathok`): `WordArt` and watermarks.

use f_office_fonts::{FaceStyle, FamilyName};
use f_office_paint::{Opacity, Rgb};
use f_office_vml::css::{self, Style};
use f_office_vml::path::{self as vml_path, Step};
use f_office_vml::shape_type;
use f_office_xml::{Document, NodeId};

use super::{
    adjust_values, equations, fill_is_on, fill_opacity, on_unless_off, outlined, pair,
    path_attribute, shape_coord_size, vml_path_string, vml_stroke_weight,
};
use crate::floating::{TextPath, TextPathAlign, TextPathFit, TextPathRails};
use crate::ns::V;
use crate::on_off::vml_true_false;
use crate::params::{VML_STROKE_WEIGHT, VML_TEXT_PATH_DEFAULT_SIZE};
use crate::reader::PartReader;

/// The text of the shape `shape` whose text path (`v:textpath`) gives its `string` and the
/// `font-family` of its CSS style, and whose shape type's path gives the two rails of the text
/// ([`rails`]); a shape of the type 136 (plain text) without a shape type in the part takes the
/// rails of its whole box, as a watermark does. The shape's text path, or else its shape type's,
/// turns the text on or off (`on`, on when missing) and fits the letters' ink to the rails
/// (`trim`) or their advances and em (no `trim`). Its style sets the bold and italic faces
/// (`font-weight` bold or 600 and more, `font-style` italic or oblique), the kerning
/// (`v-text-kern`) and the alignment of the rows (`v-text-align`). The letters fill with the
/// shape's `fillcolor` (white by default) mixed with white by the `opacity` of its `v:fill`
/// unless the fill is off ([`fill_is_on`]), and stroke with its line unless that is off
/// ([`outlined`], or `stroked` off on the shape type): the color and weight of its `v:stroke`,
/// or else its `strokecolor` and `strokeweight`, black and 0.75 pt by default. The `rotation`
/// of the shape's CSS `style` turns them. The text path's own size is not read. Another shape
/// gives `None`.
pub(super) fn text_path(reader: &mut PartReader, shape: NodeId, style: &Style) -> Option<TextPath> {
    let doc = reader.doc;
    let id = doc
        .attribute(shape, None, "type")
        .map(|raw| raw.trim_start_matches('#'));
    let kind = id.and_then(|id| reader.shape_type(id));
    let rails = match (id, kind) {
        (_, Some(kind)) => rails(doc, shape, kind)?,
        (Some("_x0000_t136"), None) => TextPathRails::BOX,
        (None, None) => inline_rails(doc, shape)?,
        (Some(_), None) => return None,
    };
    let path = doc.child(shape, V, "textpath")?;
    let kind_path = kind.and_then(|kind| doc.child(kind, V, "textpath"));
    let flag = |name: &str| {
        doc.attribute(path, None, name)
            .or_else(|| kind_path.and_then(|kind_path| doc.attribute(kind_path, None, name)))
    };
    if !on_unless_off(flag("on")) {
        return None;
    }
    let string = doc.attribute(path, None, "string")?;
    let path_style = Style::new(doc.attribute(path, None, "style").unwrap_or(""));
    let face = path_style
        .get("font-family")?
        .trim()
        .trim_matches(['"', '\'']);
    let fit_shape = match flag("fitshape") {
        Some(value) => set(value),
        None => id.is_some(),
    };
    let font_size = (!fit_shape).then(|| {
        path_style
            .get("font-size")
            .and_then(css::length)
            .unwrap_or(VML_TEXT_PATH_DEFAULT_SIZE)
    });
    let color = reader
        .or_missing_in(shape, (None, "fillcolor"), css::color)
        .unwrap_or(Rgb::WHITE);
    let opacity = doc
        .child(shape, V, "fill")
        .and_then(|fill| reader.or_missing_in(fill, (None, "opacity"), css::fixed_fraction))
        .map_or(Opacity::FULL, fill_opacity);
    let rotation = reader
        .style_value(shape, style, "rotation", css::angle)
        .unwrap_or(0);
    let line = line(reader, shape, kind);
    Some(TextPath {
        string: string.to_owned(),
        face: FamilyName::new(face),
        style: FaceStyle::of(
            path_style.get("font-weight").is_some_and(bold),
            path_style.get("font-style").is_some_and(italic),
        ),
        kern: path_style.get("v-text-kern").is_some_and(set),
        align: path_style
            .get("v-text-align")
            .map_or(TextPathAlign::Center, align),
        fit: if flag("trim").is_some_and(set) {
            TextPathFit::Ink
        } else {
            TextPathFit::Em
        },
        rails,
        filled: fill_is_on(doc, shape, kind),
        color,
        opacity,
        line,
        rotation,
        font_size,
    })
}

/// Whether the VML boolean `value` is set (`t`, `true` and the like).
fn set(value: &str) -> bool {
    vml_true_false(&value.trim().to_ascii_lowercase()) == Some(true)
}

/// Whether the CSS `font-weight` `value` is bold, as CSS reads it in any case.
fn bold(value: &str) -> bool {
    f_office_svg::bold_weight(&value.trim().to_ascii_lowercase())
}

/// Whether the CSS `font-style` `value` is italic, as CSS reads it in any case.
fn italic(value: &str) -> bool {
    f_office_svg::italic_style(&value.trim().to_ascii_lowercase())
}

/// The alignment of the rows that the `v-text-align` `value` names, centered for another.
fn align(value: &str) -> TextPathAlign {
    match value.trim().to_ascii_lowercase().as_str() {
        "left" => TextPathAlign::Left,
        "right" => TextPathAlign::Right,
        "stretch-justify" => TextPathAlign::Stretch,
        "letter-justify" => TextPathAlign::LetterJustify,
        "justify" => TextPathAlign::WordJustify,
        _ => TextPathAlign::Center,
    }
}

/// The color and width of the line that strokes the letters of `shape` of the shape type
/// `kind`, or `None` when its line is off.
fn line(
    reader: &mut PartReader,
    shape: NodeId,
    kind: Option<NodeId>,
) -> Option<(Rgb, f_office_units::Length)> {
    let doc = reader.doc;
    let kind_stroked = kind.and_then(|kind| doc.attribute(kind, None, "stroked"));
    if !outlined(doc, shape) || !on_unless_off(kind_stroked) {
        return None;
    }
    let stroke = doc.child(shape, V, "stroke");
    let color = stroke
        .and_then(|stroke| reader.or_missing_in(stroke, (None, "color"), css::color))
        .or_else(|| reader.or_missing_in(shape, (None, "strokecolor"), css::color))
        .unwrap_or(Rgb::BLACK);
    let width = stroke
        .and_then(|stroke| doc.attribute(stroke, None, "weight"))
        .or_else(|| doc.attribute(shape, None, "strokeweight"))
        .and_then(vml_stroke_weight)
        .unwrap_or(VML_STROKE_WEIGHT);
    Some((color, width))
}

/// The rails of an inline `<v:shape>` without a `type` attribute whose own `v:path` has
/// `textpathok` set.
fn inline_rails(doc: &Document, shape: NodeId) -> Option<TextPathRails> {
    if !path_attribute(doc, [shape, shape], "textpathok").is_some_and(set) {
        return None;
    }
    let text = vml_path_string(doc, shape)?;
    let origin = doc
        .attribute(shape, None, "coordorigin")
        .map_or(Some((0, 0)), pair)?;
    let (width, height) = shape_coord_size(doc, [shape, shape])?;
    let subpaths = vml_path::parse_with(text, origin, &[], &[])?;
    let steps: Vec<Step> = subpaths
        .into_iter()
        .flat_map(|subpath| subpath.steps)
        .collect();
    rails_from_steps(&steps, [width, height])
}

/// Converts either a single-line `[Move, Line]` path or a two-rail `[Move, Line, Move, Line]`
/// path into [`TextPathRails`].
fn rails_from_steps(steps: &[Step], size: [i64; 2]) -> Option<TextPathRails> {
    match steps {
        [Step::Move(start), Step::Line(end)] => {
            Some(TextPathRails::new([*start, *end], [*start, *end], size))
        }
        [
            Step::Move(top_start),
            Step::Line(top_end),
            Step::Move(bottom_start),
            Step::Line(bottom_end),
        ] => Some(TextPathRails::new(
            [*top_start, *top_end],
            [*bottom_start, *bottom_end],
            size,
        )),
        _ => None,
    }
}

/// The rails of the text of `shape` of the shape type `kind`: the two straight lines of the
/// type's path, the top one first, or a single straight line when the shape is unstretched.
fn rails(doc: &Document, shape: NodeId, kind: NodeId) -> Option<TextPathRails> {
    let nodes = [shape, kind];
    if !path_attribute(doc, nodes, "textpathok").is_some_and(set) {
        return None;
    }
    let text = vml_path_string(doc, shape).or_else(|| vml_path_string(doc, kind))?;
    let origin = nodes
        .into_iter()
        .find_map(|node| doc.attribute(node, None, "coordorigin"))
        .map_or(Some((0, 0)), pair)?;
    let (width, height) = shape_coord_size(doc, nodes)?;
    let mut adjust = adjust_values(doc, shape, kind)?;
    held(doc, kind, &mut adjust);
    let values = shape_type::formulas(&equations(doc, nodes), &adjust, (width, height))?;
    let subpaths = vml_path::parse_with(text, origin, &values, &adjust)?;
    let steps: Vec<Step> = subpaths
        .into_iter()
        .flat_map(|subpath| subpath.steps)
        .collect();
    rails_from_steps(&steps, [width, height])
}

/// Holds each adjust value of `adjust` inside the range of each handle of the shape type
/// `kind` that moves it (`v:handles`): the `xrange` of a handle whose `position` across is
/// `#n`, and the `yrange` of one whose position down is `#n`, for the adjust value `n`.
fn held(doc: &Document, kind: NodeId, adjust: &mut [i64]) {
    let Some(handles) = doc.child(kind, V, "handles") else {
        return;
    };
    for handle in doc.child_elements(handles).filter(|h| doc.is(*h, V, "h")) {
        let Some(position) = doc.attribute(handle, None, "position") else {
            continue;
        };
        let mut places = position.split(',');
        for range in ["xrange", "yrange"] {
            let place = places.next().map(str::trim);
            let index = place
                .and_then(|place| place.strip_prefix('#'))
                .and_then(|index| index.parse::<usize>().ok());
            if let Some(index) = index
                && let Some((low, high)) = doc.attribute(handle, None, range).and_then(pair)
                && let Some(value) = adjust.get_mut(index)
            {
                *value = (*value).clamp(low.min(high), low.max(high));
            }
        }
    }
}
