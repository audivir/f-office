//! The VML of a `WordArt` shape: a shape of the types 136 to 175 with the text of a
//! `gtextUNICODE` property. A shape of the type 136 (plain text), 172 (slant up) or 173 (slant
//! down) takes its shape type, written once in each part before the first shape of the type,
//! whose path holds the two rails of its text and whose handle holds its adjust value. The shape
//! takes its adjust values, fill, line and text, and its text path takes the face, size, bold,
//! italic, kerning and alignment of the text, and each fit that the shape sets.

use std::fmt::Write as _;

use f_office_xml::escaped;

use super::{O_NS, V_NS, W10_NS, emit_emu_pt, emit_vml_shadow, emit_vml_wrap, vml_floating_style};
use crate::emit::EmitState;
use crate::odraw::{FloatAnchor, GtextProps, ShapeProps};

/// The shape type of plain text (136), as Word writes it: rails along the top and the bottom of
/// the box, whose ends the adjust value pulls in, held between 6629 and 14971.
const PLAIN_TEXT: &str = concat!(
    r#" id="_x0000_t136" coordsize="21600,21600" o:spt="136" adj="10800" path="m@7,l@8,m@5,21600l@6,21600e">"#,
    r#"<v:formulas><v:f eqn="sum #0 0 10800"/><v:f eqn="prod #0 2 1"/><v:f eqn="sum 21600 0 @1"/>"#,
    r#"<v:f eqn="sum 0 0 @2"/><v:f eqn="sum 21600 0 @3"/><v:f eqn="if @0 @3 0"/>"#,
    r#"<v:f eqn="if @0 21600 @1"/><v:f eqn="if @0 0 @2"/><v:f eqn="if @0 @4 21600"/>"#,
    r#"<v:f eqn="mid @5 @6"/><v:f eqn="mid @8 @5"/><v:f eqn="mid @7 @8"/><v:f eqn="mid @6 @7"/>"#,
    r#"<v:f eqn="sum @6 0 @5"/></v:formulas>"#,
    r#"<v:path textpathok="t" o:connecttype="custom" o:connectlocs="@9,0;@10,10800;@11,21600;@12,10800" o:connectangles="270,180,90,0"/>"#,
    r#"<v:textpath on="t" fitshape="t"/>"#,
    r##"<v:handles><v:h position="#0,bottomRight" xrange="6629,14971"/></v:handles>"##,
    r#"<o:lock v:ext="edit" text="t" shapetype="t"/>"#,
);

/// The shape type of slant up (172): the top rail rises from the adjust value at the left to the
/// top right corner, and the bottom rail from the bottom left corner to the adjust value less
/// than the height at the right; the adjust value is held between 0 and 15429.
const SLANT_UP: &str = concat!(
    r#" id="_x0000_t172" coordsize="21600,21600" o:spt="172" adj="12000" path="m0@0l21600,m,21600l21600@1e">"#,
    r#"<v:formulas><v:f eqn="val #0"/><v:f eqn="sum 21600 0 #0"/></v:formulas>"#,
    r#"<v:path textpathok="t"/><v:textpath on="t" fitshape="t"/>"#,
    r##"<v:handles><v:h position="topLeft,#0" yrange="0,15429"/></v:handles>"##,
    r#"<o:lock v:ext="edit" text="t" shapetype="t"/>"#,
);

/// The shape type of slant down (173): the top rail falls from the top left corner to the height
/// less the adjust value at the right, and the bottom rail from the adjust value at the left to
/// the bottom right corner; the adjust value is held between 6171 and 21600.
const SLANT_DOWN: &str = concat!(
    r#" id="_x0000_t173" coordsize="21600,21600" o:spt="173" adj="9600" path="m,l21600@1m,@0l21600,21600e">"#,
    r#"<v:formulas><v:f eqn="val #0"/><v:f eqn="sum 21600 0 #0"/></v:formulas>"#,
    r#"<v:path textpathok="t"/><v:textpath on="t" fitshape="t"/>"#,
    r##"<v:handles><v:h position="topLeft,#0" yrange="6171,21600"/></v:handles>"##,
    r#"<o:lock v:ext="edit" text="t" shapetype="t"/>"#,
);

/// The attributes and content of the shape type of the `WordArt` type `spt`, after its tag's
/// name and namespaces, or `None` for a type without one.
const fn shape_type(spt: u16) -> Option<&'static str> {
    match spt {
        136 => Some(PLAIN_TEXT),
        172 => Some(SLANT_UP),
        173 => Some(SLANT_DOWN),
        _ => None,
    }
}

/// The size of `WordArt` text that does not set one (`gtextSize`), in 16.16 fixed points: 36 pt.
const DEFAULT_SIZE: u32 = 36 << 16;

/// Writes the `WordArt` shape `s` with the text `text` and the anchor `anchor`, at the place
/// `stack` in the stack of drawings, in a run of the properties `rpr`: the shape type of its type
/// first when `state` has not written it in this part.
pub(super) fn emit_wordart_vml(
    xml: &mut String,
    (anchor, s, stack): (&FloatAnchor, &ShapeProps, usize),
    text: &str,
    rpr: &str,
    state: &mut EmitState,
) {
    let spt = s.shape_type;
    let _ = write!(xml, "<w:r>{rpr}<w:pict>");
    if let Some(kind) = shape_type(spt)
        && state.first_shape_type_in_part(spt)
    {
        let _ = write!(
            xml,
            "<v:shapetype xmlns:v=\"{V_NS}\" xmlns:o=\"{O_NS}\"{kind}</v:shapetype>"
        );
    }
    let style = vml_floating_style(anchor, s, stack);
    let _ = write!(
        xml,
        "<v:shape xmlns:v=\"{V_NS}\" xmlns:w10=\"{W10_NS}\" type=\"#_x0000_t{spt}\" style=\"{style}\""
    );
    emit_adjust(xml, s);
    let fill_hex = s.fill_rgb.as_deref().unwrap_or("FFFFFF");
    let _ = write!(xml, " fillcolor=\"#{fill_hex}\"");
    if s.filled == Some(false) {
        xml.push_str(" filled=\"f\"");
    }
    emit_line(xml, s);
    xml.push('>');
    if let Some(op) = s.fill_opacity_fixed
        && op < 65_536
    {
        let frac = (u64::from(op) * 10_000 + 32_768) / 65_536;
        let _ = write!(xml, "<v:fill opacity=\"0.{frac:04}\"/>");
    }
    emit_vml_shadow(xml, s.cast_shadow().as_ref());
    emit_text_path(xml, s, text);
    emit_vml_wrap(xml, anchor.wrap_mode, anchor.wrap_side);
    xml.push_str("</v:shape></w:pict></w:r>");
}

/// Writes the adjust values of `s` (`adj`), up to the last that it sets, with an empty place for
/// each one before that it does not set.
fn emit_adjust(xml: &mut String, s: &ShapeProps) {
    let Some(last) = s.adjusts.iter().rposition(Option::is_some) else {
        return;
    };
    xml.push_str(" adj=\"");
    for (index, adjust) in s.adjusts.iter().take(last + 1).enumerate() {
        if index > 0 {
            xml.push(',');
        }
        if let Some(value) = adjust {
            let _ = write!(xml, "{value}");
        }
    }
    xml.push('"');
}

/// Writes the line of `s`: off (`stroked="f"`), or its color and weight where it sets them.
fn emit_line(xml: &mut String, s: &ShapeProps) {
    if s.stroked == Some(false) {
        xml.push_str(" stroked=\"f\"");
        return;
    }
    if let Some(hex) = &s.line_rgb {
        let _ = write!(xml, " strokecolor=\"#{hex}\"");
    }
    if let Some(width) = s.line_width_emu {
        xml.push_str(" strokeweight=\"");
        emit_emu_pt(xml, i64::from(width));
        xml.push('"');
    }
}

/// Writes the text path of `s` with the text `text`: the face (Calibri when the shape names
/// none), the size, bold, italic, kerning and alignment of its style, and each of the text's on,
/// stretch, shrink and best fit booleans that the shape sets (`on`, `fitshape`, `trim` and
/// `fitpath`).
fn emit_text_path(xml: &mut String, s: &ShapeProps, text: &str) {
    let gtext = &s.gtext;
    let font = s.gtext_font.as_deref().unwrap_or("Calibri");
    let _ = write!(
        xml,
        "<v:textpath style=\"font-family:&quot;{}&quot;;font-size:",
        escaped(font)
    );
    emit_fixed_pt(xml, gtext.size.unwrap_or(DEFAULT_SIZE));
    if gtext.flag(GtextProps::BOLD) == Some(true) {
        xml.push_str(";font-weight:bold");
    }
    if gtext.flag(GtextProps::ITALIC) == Some(true) {
        xml.push_str(";font-style:italic");
    }
    if gtext.flag(GtextProps::KERN) == Some(true) {
        xml.push_str(";v-text-kern:t");
    }
    if let Some(align) = gtext.align.and_then(text_align) {
        let _ = write!(xml, ";v-text-align:{align}");
    }
    xml.push('"');
    for (bit, name) in [
        (GtextProps::ON, "on"),
        (GtextProps::STRETCH, "fitshape"),
        (GtextProps::SHRINK_FIT, "trim"),
        (GtextProps::BEST_FIT, "fitpath"),
    ] {
        if let Some(value) = gtext.flag(bit) {
            let _ = write!(xml, " {name}=\"{}\"", if value { 't' } else { 'f' });
        }
    }
    let _ = write!(xml, " string=\"{}\"/>", escape_vml_textpath_string(text));
}

/// The `v-text-align` of the `gtextAlign` value `align`: stretch (0), left (2), right (3), letter
/// justify (4) and word justify (5); `None` for center (1), the default, and other values.
const fn text_align(align: u32) -> Option<&'static str> {
    match align {
        0 => Some("stretch-justify"),
        2 => Some("left"),
        3 => Some("right"),
        4 => Some("letter-justify"),
        5 => Some("justify"),
        _ => None,
    }
}

/// Writes the size `fixed`, in 16.16 fixed points, in points: whole, or with the fraction to four
/// decimal places without the zeros at its end.
fn emit_fixed_pt(xml: &mut String, fixed: u32) {
    let ten_thousandths = (u64::from(fixed) * 10_000 + 32_768) >> 16;
    let (whole, fraction) = (ten_thousandths / 10_000, ten_thousandths % 10_000);
    if fraction == 0 {
        let _ = write!(xml, "{whole}pt");
    } else {
        let digits = format!("{fraction:04}");
        let _ = write!(xml, "{whole}.{}pt", digits.trim_end_matches('0'));
    }
}

/// The text `text` for a `string` attribute, each line break, `\r`, `\n` or `\r\n`, as one line
/// feed.
fn escape_vml_textpath_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\r' => {
                let _ = chars.next_if_eq(&'\n');
                out.push_str("&#xA;");
            }
            '\n' => out.push_str("&#xA;"),
            _ => out.push(ch),
        }
    }
    out
}
