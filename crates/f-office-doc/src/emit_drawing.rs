//! OOXML DrawingML emitter for inline pictures (`<wp:inline>`), floating pictures, basic shapes,
//! and textboxes (`<wp:anchor>` + `<pic:pic>` / `<wps:wsp>` + `<wps:txbx>`).

use std::fmt::Write as _;

use crate::emit::{DocModel, EmitState, emit_block_sequence, split_story_paragraphs};
use crate::legacy_shapes::legacy_preset;
use crate::odraw::{
    BlipData, BlipEffects, CastShadow, CropRect, FloatAnchor, GroupChild, ImageKind, InlinePicture,
    InlineRule, ShapeGroup, ShapeProps, TextboxBodyProps, TextboxStory,
};

const WP_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PIC_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const WPS_NS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
const WPG_NS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup";
const V_NS: &str = "urn:schemas-microsoft-com:vml";
const W10_NS: &str = "urn:schemas-microsoft-com:office:word";
const O_NS: &str = "urn:schemas-microsoft-com:office:office";

mod wordart;

/// Emits a bare inline `<w:drawing><wp:inline>...</wp:inline></w:drawing>` element without a
/// surrounding `<w:r>` wrapper (used by both body inline pictures and `<w:numPicBullet>`).
pub(crate) fn emit_inline_drawing(xml: &mut String, pic: &InlinePicture, state: &mut EmitState) {
    let rid = state.add_media(&pic.blip);
    let doc_pr_id = state.next_doc_pr_id();
    let _ = write!(
        xml,
        "<w:drawing><wp:inline xmlns:wp=\"{WP_NS}\" distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">\
         <wp:extent cx=\"{}\" cy=\"{}\"/>\
         <wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/>\
         <wp:docPr id=\"{doc_pr_id}\" name=\"Picture {doc_pr_id}\"/>\
         <wp:cNvGraphicFramePr/>",
        pic.cx_emu, pic.cy_emu
    );
    emit_pic_graphic(
        xml,
        (&rid, doc_pr_id),
        (pic.cx_emu, pic.cy_emu),
        (pic.src_rect, pic.effects),
        (pic.rot_60k, pic.flip_flags),
        None,
    );
    xml.push_str("</wp:inline></w:drawing>");
}

/// Emits an inline picture (`<w:r>{rpr}<w:drawing><wp:inline>...</wp:inline></w:drawing></w:r>`).
pub(crate) fn emit_inline_picture(
    xml: &mut String,
    pic: &InlinePicture,
    rpr: &str,
    state: &mut EmitState,
) {
    let _ = write!(xml, "<w:r>{rpr}");
    emit_inline_drawing(xml, pic, state);
    xml.push_str("</w:r>");
}

/// Emits the horizontal rule `rule` of an inline shape as a VML rectangle with `o:hr` in a run
/// of the properties `rpr`: the rule's own size, its share of its room (`o:hrpct`) and place
/// in it (`o:hralign`) where the shape sets them, `o:hrstd` and `o:hrnoshade` where the shape
/// sets them on, and the shape's fill and line where it sets them, VML's defaults (a white fill
/// and a black line of 0.75 pt) being those of the shape's properties.
pub(crate) fn emit_inline_rule(xml: &mut String, rule: &InlineRule, rpr: &str) {
    let mut style = String::from("width:");
    emit_emu_pt(&mut style, i64::try_from(rule.cx_emu).unwrap_or(0));
    style.push_str(";height:");
    emit_emu_pt(&mut style, i64::try_from(rule.cy_emu).unwrap_or(0));
    let _ = write!(
        xml,
        "<w:r>{rpr}<w:pict><v:rect xmlns:v=\"{V_NS}\" xmlns:o=\"{O_NS}\" style=\"{style}\""
    );
    let props = rule.shape.rule;
    if let Some(share) = props.share {
        let _ = write!(xml, " o:hrpct=\"{share}\"");
    }
    if let Some(align) = props.align.and_then(rule_align) {
        let _ = write!(xml, " o:hralign=\"{align}\"");
    }
    for (name, on) in [("hrstd", props.standard), ("hrnoshade", props.no_shade)] {
        if on == Some(true) {
            let _ = write!(xml, " o:{name}=\"t\"");
        }
    }
    xml.push_str(" o:hr=\"t\"");
    emit_vml_rule_look(xml, &rule.shape);
    xml.push_str("/></w:pict></w:r>");
}

/// The place of a horizontal rule in its room (`o:hralign`) for the shape's `alignHR`.
const fn rule_align(align: u32) -> Option<&'static str> {
    match align {
        0 => Some("left"),
        1 => Some("center"),
        2 => Some("right"),
        _ => None,
    }
}

/// Emits the fill and line attributes of the VML rectangle of the shape `s`: no fill or line
/// where it sets them off, and otherwise the colors and the line width that it sets.
fn emit_vml_rule_look(xml: &mut String, s: &ShapeProps) {
    if s.filled == Some(false) {
        xml.push_str(" filled=\"f\"");
    } else if let Some(rgb) = &s.fill_rgb {
        let _ = write!(xml, " fillcolor=\"#{rgb}\"");
    }
    if s.stroked == Some(false) {
        xml.push_str(" stroked=\"f\"");
        return;
    }
    if let Some(rgb) = &s.line_rgb {
        let _ = write!(xml, " strokecolor=\"#{rgb}\"");
    }
    if let Some(emu) = s.line_width_emu {
        xml.push_str(" strokeweight=\"");
        emit_emu_pt(xml, i64::from(emu));
        xml.push('"');
    }
}

/// Emits a floating (or `fPseudoInline`) picture, basic shape, group, or textbox anchored at `anchor`.
pub(crate) fn emit_floating_anchor(
    xml: &mut String,
    doc: &DocModel,
    anchor: &FloatAnchor,
    rpr: &str,
    state: &mut EmitState,
    in_main_story: bool,
) {
    let group = doc.drawings.group_by_spid(anchor.spid);
    let shape = doc.drawings.shape_by_spid(anchor.spid);
    let default_shape = ShapeProps::default();
    let s = group.map(|g| &g.head).or(shape).unwrap_or(&default_shape);
    let blip = if group.is_some() {
        None
    } else {
        shape.and_then(|sp| resolve_shape_blip(doc, sp))
    };
    let doc_pr_id = state.next_doc_pr_id();
    let stack = drawing_stack(doc, anchor.spid, doc_pr_id);
    let name = if blip.is_some() {
        format!("Picture {doc_pr_id}")
    } else {
        format!("Shape {doc_pr_id}")
    };

    if group.is_none()
        && blip.is_none()
        && (136..=175).contains(&s.shape_type)
        && let Some(ref text) = s.gtext_unicode
    {
        wordart::emit_wordart_vml(xml, (anchor, s, stack), text, rpr, state);
        return;
    }

    if group.is_none()
        && !s.anchor.pseudo_inline
        && let Some(blip_data) = blip
        && blip_data.kind == ImageKind::Wmf
    {
        emit_floating_wmf_vml(xml, anchor, s, blip_data, (doc_pr_id, stack), rpr, state);
        return;
    }

    if s.anchor.pseudo_inline {
        let _ = write!(
            xml,
            "<w:r>{rpr}<w:drawing><wp:inline xmlns:wp=\"{WP_NS}\" distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">\
             <wp:extent cx=\"{}\" cy=\"{}\"/><wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/>\
             <wp:docPr id=\"{doc_pr_id}\" name=\"{name}\"/><wp:cNvGraphicFramePr/>",
            anchor.cx_emu, anchor.cy_emu
        );
        emit_anchor_graphic(
            xml,
            doc,
            (anchor, group, s, blip, doc_pr_id),
            state,
            in_main_story,
        );
        xml.push_str("</wp:inline></w:drawing></w:r>");
        return;
    }

    emit_anchor_open(xml, anchor, s, (doc_pr_id, stack), &name);
    emit_anchor_graphic(
        xml,
        doc,
        (anchor, group, s, blip, doc_pr_id),
        state,
        in_main_story,
    );
    xml.push_str("</wp:anchor></w:drawing></w:r>");
}

/// The place of a floating drawing among the drawings of its layer, behind the text or in front
/// of it: one more than its place in the order of the records of its drawing, so that a later
/// record lies above an earlier one. A drawing that no drawing holds at its top lies above all of
/// them, in the order of its anchor.
fn drawing_stack(doc: &DocModel, spid: u32, doc_pr_id: usize) -> usize {
    let drawings = &doc.drawings;
    drawings
        .stack_place(spid)
        .map_or(drawings.stack.len() + doc_pr_id, |place| place + 1)
}

fn emit_anchor_open(
    xml: &mut String,
    anchor: &FloatAnchor,
    s: &ShapeProps,
    (doc_pr_id, stack): (usize, usize),
    name: &str,
) {
    let behind = u8::from(s.anchor.behind_doc.unwrap_or(anchor.behind_doc));
    let layout_in_cell = u8::from(s.anchor.layout_in_cell.unwrap_or(true));
    let allow_overlap = u8::from(s.anchor.allow_overlap.unwrap_or(true));
    let dist_t = s.anchor.dist_t.unwrap_or(0);
    let dist_b = s.anchor.dist_b.unwrap_or(0);
    let dist_l = s.anchor.dist_l.unwrap_or(114_300);
    let dist_r = s.anchor.dist_r.unwrap_or(114_300);
    let rel_h = s.anchor.rel_h.unwrap_or(anchor.rel_h);
    let rel_v = s.anchor.rel_v.unwrap_or(anchor.rel_v);

    let _ = write!(
        xml,
        "<w:r><w:drawing><wp:anchor xmlns:wp=\"{WP_NS}\" distT=\"{dist_t}\" distB=\"{dist_b}\" \
         distL=\"{dist_l}\" distR=\"{dist_r}\" simplePos=\"0\" relativeHeight=\"{stack}\" \
         behindDoc=\"{behind}\" locked=\"0\" layoutInCell=\"{layout_in_cell}\" allowOverlap=\"{allow_overlap}\">\
         <wp:simplePos x=\"0\" y=\"0\"/>"
    );
    emit_anchor_pos(
        xml,
        "wp:positionH",
        rel_h,
        s.anchor.align_h,
        anchor.left_emu,
    );
    emit_anchor_pos(xml, "wp:positionV", rel_v, s.anchor.align_v, anchor.top_emu);
    let _ = write!(
        xml,
        "<wp:extent cx=\"{}\" cy=\"{}\"/><wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/>",
        anchor.cx_emu, anchor.cy_emu
    );
    emit_wrap_element(xml, anchor.wrap_mode, anchor.wrap_side, &s.wrap_polygon);
    let _ = write!(
        xml,
        "<wp:docPr id=\"{doc_pr_id}\" name=\"{name}\"/><wp:cNvGraphicFramePr/>"
    );
}

fn emit_anchor_graphic(
    xml: &mut String,
    doc: &DocModel,
    (anchor, group, s, blip, doc_pr_id): (
        &FloatAnchor,
        Option<&ShapeGroup>,
        &ShapeProps,
        Option<&BlipData>,
        usize,
    ),
    state: &mut EmitState,
    in_main_story: bool,
) {
    if let Some(grp) = group {
        emit_group_graphic(
            xml,
            doc,
            grp,
            (anchor.cx_emu, anchor.cy_emu),
            state,
            in_main_story,
        );
    } else if let Some(blip_data) = blip {
        let rid = state.add_media(blip_data);
        emit_pic_graphic(
            xml,
            (&rid, doc_pr_id),
            (anchor.cx_emu, anchor.cy_emu),
            (s.src_rect, s.effects),
            (s.rot_60k, s.flip_flags),
            s.cast_shadow().as_ref(),
        );
    } else {
        let txbx = find_textbox_story(doc, s, in_main_story);
        emit_shape_graphic(xml, doc, s, txbx, (anchor.cx_emu, anchor.cy_emu), state);
    }
}

fn emit_group_graphic(
    xml: &mut String,
    doc: &DocModel,
    grp: &ShapeGroup,
    (cx, cy): (u64, u64),
    state: &mut EmitState,
    in_main_story: bool,
) {
    let _ = write!(
        xml,
        "<a:graphic xmlns:a=\"{A_NS}\"><a:graphicData uri=\"{WPG_NS}\">\
         <wpg:wgp xmlns:wpg=\"{WPG_NS}\"><wpg:cNvGrpSpPr/><wpg:grpSpPr>"
    );
    emit_group_xfrm(
        xml,
        (0, 0, cx, cy),
        grp.rcg_bounds,
        grp.head.rot_60k,
        grp.head.flip_flags,
    );
    xml.push_str("</wpg:grpSpPr>");
    for child in &grp.children {
        emit_group_child(xml, doc, child, state, in_main_story);
    }
    xml.push_str("</wpg:wgp></a:graphicData></a:graphic>");
}

fn emit_group_child(
    xml: &mut String,
    doc: &DocModel,
    child: &GroupChild,
    state: &mut EmitState,
    in_main_story: bool,
) {
    match child {
        GroupChild::Group(sub) => {
            let box_rect = rect_to_off_ext(sub.head.child_anchor.unwrap_or([0, 0, 1, 1]));
            xml.push_str("<wpg:grpSp><wpg:cNvGrpSpPr/><wpg:grpSpPr>");
            emit_group_xfrm(
                xml,
                box_rect,
                sub.rcg_bounds,
                sub.head.rot_60k,
                sub.head.flip_flags,
            );
            xml.push_str("</wpg:grpSpPr>");
            for grand in &sub.children {
                emit_group_child(xml, doc, grand, state, in_main_story);
            }
            xml.push_str("</wpg:grpSp>");
        }
        GroupChild::Shape(sp) => {
            let box_rect = rect_to_off_ext(sp.child_anchor.unwrap_or([0, 0, 1, 1]));
            if let Some(blip) = resolve_shape_blip(doc, sp) {
                let rid = state.add_media(blip);
                let id = state.next_doc_pr_id();
                emit_pic_element(
                    xml,
                    (&rid, id),
                    box_rect,
                    (sp.src_rect, sp.effects),
                    (sp.rot_60k, sp.flip_flags),
                    sp.cast_shadow().as_ref(),
                );
            } else {
                let txbx = find_textbox_story(doc, sp, in_main_story);
                emit_wsp_element(xml, doc, sp, txbx, box_rect, state);
            }
        }
    }
}

/// The offset and size of a child box of a group, with a zero side kept as zero.
fn rect_to_off_ext([left, top, right, bottom]: [i32; 4]) -> (i64, i64, u64, u64) {
    let width = i64::from(right).saturating_sub(i64::from(left)).max(0);
    let height = i64::from(bottom).saturating_sub(i64::from(top)).max(0);
    (
        i64::from(left),
        i64::from(top),
        u64::try_from(width).unwrap_or(0),
        u64::try_from(height).unwrap_or(0),
    )
}

fn emit_group_xfrm(
    xml: &mut String,
    (x, y, cx, cy): (i64, i64, u64, u64),
    rcg: [i32; 4],
    rot_60k: Option<i32>,
    flip_flags: u8,
) {
    let (child_left, child_top, child_w, child_h) = rect_to_off_ext(rcg);
    emit_xfrm_open(xml, rot_60k, flip_flags);
    let _ = write!(
        xml,
        "><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/>\
         <a:chOff x=\"{child_left}\" y=\"{child_top}\"/><a:chExt cx=\"{child_w}\" cy=\"{child_h}\"/></a:xfrm>"
    );
}

fn emit_anchor_pos(xml: &mut String, tag: &str, rel: &str, align: Option<&str>, offset_emu: i64) {
    let _ = write!(xml, "<{tag} relativeFrom=\"{rel}\">");
    if let Some(a) = align {
        let _ = write!(xml, "<wp:align>{a}</wp:align>");
    } else {
        let _ = write!(xml, "<wp:posOffset>{offset_emu}</wp:posOffset>");
    }
    let _ = write!(xml, "</{tag}>");
}

fn resolve_shape_blip<'a>(doc: &'a DocModel, shape: &'a ShapeProps) -> Option<&'a BlipData> {
    if let Some(pib) = shape.pib
        && let Some(blip) = doc.drawings.blip_by_pib(pib)
    {
        return Some(blip);
    }
    shape.embedded_blip.as_ref()
}

fn find_textbox_story<'a>(
    doc: &'a DocModel,
    shape: &ShapeProps,
    in_main_story: bool,
) -> Option<&'a TextboxStory> {
    let list = if in_main_story {
        &doc.textboxes
    } else {
        &doc.hdr_textboxes
    };
    if let Some(found) = list.iter().find(|t| t.lid == shape.spid && t.lid != 0) {
        return Some(found);
    }
    let idx = shape.txid.map(|id| id >> 16).filter(|&i| i > 0)?;
    list.iter().find(|t| t.index_1based == idx)
}

fn emit_wrap_element(
    xml: &mut String,
    wrap_mode: u8,
    wrap_side: &str,
    wrap_polygon: &[(i32, i32)],
) {
    match wrap_mode {
        1 => xml.push_str("<wp:wrapTopAndBottom/>"),
        0 | 2 => {
            let _ = write!(xml, "<wp:wrapSquare wrapText=\"{wrap_side}\"/>");
        }
        4 => {
            let _ = write!(xml, "<wp:wrapTight wrapText=\"{wrap_side}\">");
            emit_wrap_polygon(xml, wrap_polygon);
            xml.push_str("</wp:wrapTight>");
        }
        5 => {
            let _ = write!(xml, "<wp:wrapThrough wrapText=\"{wrap_side}\">");
            emit_wrap_polygon(xml, wrap_polygon);
            xml.push_str("</wp:wrapThrough>");
        }
        _ => xml.push_str("<wp:wrapNone/>"),
    }
}

fn emit_wrap_polygon(xml: &mut String, vertices: &[(i32, i32)]) {
    xml.push_str("<wp:wrapPolygon edited=\"0\">");
    if let Some((&(x0, y0), rest)) = vertices.split_first()
        && rest.len() >= 2
    {
        let _ = write!(xml, "<wp:start x=\"{x0}\" y=\"{y0}\"/>");
        for &(x, y) in rest {
            let _ = write!(xml, "<wp:lineTo x=\"{x}\" y=\"{y}\"/>");
        }
        if rest.last() != Some(&(x0, y0)) {
            let _ = write!(xml, "<wp:lineTo x=\"{x0}\" y=\"{y0}\"/>");
        }
    } else {
        xml.push_str(
            "<wp:start x=\"0\" y=\"0\"/><wp:lineTo x=\"0\" y=\"21600\"/>\
             <wp:lineTo x=\"21600\" y=\"21600\"/><wp:lineTo x=\"21600\" y=\"0\"/>\
             <wp:lineTo x=\"0\" y=\"0\"/>",
        );
    }
    xml.push_str("</wp:wrapPolygon>");
}

fn emit_pic_graphic(
    xml: &mut String,
    (rid, id): (&str, usize),
    (cx, cy): (u64, u64),
    pic_props: (Option<CropRect>, BlipEffects),
    transform: (Option<i32>, u8),
    shadow: Option<&CastShadow>,
) {
    let _ = write!(
        xml,
        "<a:graphic xmlns:a=\"{A_NS}\"><a:graphicData uri=\"{PIC_NS}\">"
    );
    emit_pic_element(xml, (rid, id), (0, 0, cx, cy), pic_props, transform, shadow);
    xml.push_str("</a:graphicData></a:graphic>");
}

fn emit_pic_element(
    xml: &mut String,
    (rid, id): (&str, usize),
    box_rect: (i64, i64, u64, u64),
    (src_rect, effects): (Option<CropRect>, BlipEffects),
    (rot_60k, flip_flags): (Option<i32>, u8),
    shadow: Option<&CastShadow>,
) {
    let _ = write!(
        xml,
        "<pic:pic xmlns:pic=\"{PIC_NS}\">\
         <pic:nvPicPr><pic:cNvPr id=\"{id}\" name=\"Image {id}\"/><pic:cNvPicPr/></pic:nvPicPr>\
         <pic:blipFill>"
    );
    emit_blip_tag(xml, rid, effects);
    if let Some(c) = src_rect {
        let _ = write!(
            xml,
            "<a:srcRect l=\"{}\" t=\"{}\" r=\"{}\" b=\"{}\"/>",
            c.l, c.t, c.r, c.b
        );
    }
    xml.push_str("<a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr>");
    emit_xfrm(xml, box_rect, rot_60k, flip_flags);
    xml.push_str("<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>");
    emit_shadow_effect(xml, shadow);
    xml.push_str("</pic:spPr></pic:pic>");
}

/// Writes the shadow of a shape or picture as an outer shadow without blur, at the distance and
/// angle of its offsets, in its color at its opacity (`<a:effectLst>`).
fn emit_shadow_effect(xml: &mut String, shadow: Option<&CastShadow>) {
    let Some(shadow) = shadow else {
        return;
    };
    let (dist, dir) = shadow_dist_dir(shadow.offset_x_emu, shadow.offset_y_emu);
    let _ = write!(
        xml,
        "<a:effectLst><a:outerShdw blurRad=\"0\" dist=\"{dist}\" dir=\"{dir}\" \
         rotWithShape=\"0\">"
    );
    emit_srgb_color(xml, &shadow.rgb, Some(shadow.opacity_fixed));
    xml.push_str("</a:outerShdw></a:effectLst>");
}

/// The distance in EMUs and the angle in 60,000ths of a degree, clockwise from the right and
/// from 0 up to a whole turn, of a shadow `dx` EMUs right of its shape and `dy` EMUs below it.
fn shadow_dist_dir(dx: i32, dy: i32) -> (u64, u32) {
    let (across, down) = (f64::from(dx), f64::from(dy));
    let dist = across.hypot(down).round();
    let dir = if dist == 0.0 {
        0.0
    } else {
        (down.atan2(across).to_degrees() * 60_000.0)
            .round()
            .rem_euclid(21_600_000.0)
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the distance is below 2^32 and the angle from 0 below 21,600,000"
    )]
    let found = (dist as u64, dir as u32);
    found
}

/// Writes the shadow of a VML shape (`<v:shadow>`): on, at its offsets in points, in its color
/// at its opacity.
fn emit_vml_shadow(xml: &mut String, shadow: Option<&CastShadow>) {
    let Some(shadow) = shadow else {
        return;
    };
    let mut offset = String::new();
    emit_emu_pt(&mut offset, i64::from(shadow.offset_x_emu));
    offset.push(',');
    emit_emu_pt(&mut offset, i64::from(shadow.offset_y_emu));
    let _ = write!(
        xml,
        "<v:shadow on=\"t\" color=\"#{}\" offset=\"{offset}\"",
        shadow.rgb
    );
    if shadow.opacity_fixed < 65_536 {
        let _ = write!(xml, " opacity=\"{}f\"", shadow.opacity_fixed);
    }
    xml.push_str("/>");
}

fn emit_blip_tag(xml: &mut String, rid: &str, effects: BlipEffects) {
    if effects.is_empty() {
        let _ = write!(xml, "<a:blip r:embed=\"{rid}\"/>");
        return;
    }
    let _ = write!(xml, "<a:blip r:embed=\"{rid}\">");
    if effects.grayscale {
        xml.push_str("<a:grayscl/>");
    }
    if let Some((bright, contrast)) = effects.ooxml_lum() {
        let _ = write!(xml, "<a:lum bright=\"{bright}\" contrast=\"{contrast}\"/>");
    }
    if effects.bi_level {
        xml.push_str("<a:biLevel thresh=\"50000\"/>");
    }
    xml.push_str("</a:blip>");
}

fn emit_xfrm_open(xml: &mut String, rot_60k: Option<i32>, flip_flags: u8) {
    xml.push_str("<a:xfrm");
    if let Some(rot) = rot_60k
        && rot != 0
    {
        let _ = write!(xml, " rot=\"{rot}\"");
    }
    if (flip_flags & 0x40) != 0 {
        xml.push_str(" flipH=\"1\"");
    }
    if (flip_flags & 0x80) != 0 {
        xml.push_str(" flipV=\"1\"");
    }
}

fn emit_xfrm(
    xml: &mut String,
    (x, y, cx, cy): (i64, i64, u64, u64),
    rot_60k: Option<i32>,
    flip_flags: u8,
) {
    emit_xfrm_open(xml, rot_60k, flip_flags);
    let _ = write!(
        xml,
        "><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>"
    );
}

fn emit_shape_graphic(
    xml: &mut String,
    doc: &DocModel,
    shape: &ShapeProps,
    txbx: Option<&TextboxStory>,
    (cx, cy): (u64, u64),
    state: &mut EmitState,
) {
    let _ = write!(
        xml,
        "<a:graphic xmlns:a=\"{A_NS}\"><a:graphicData uri=\"{WPS_NS}\">"
    );
    emit_wsp_element(xml, doc, shape, txbx, (0, 0, cx, cy), state);
    xml.push_str("</a:graphicData></a:graphic>");
}

fn emit_wsp_element(
    xml: &mut String,
    doc: &DocModel,
    shape: &ShapeProps,
    txbx: Option<&TextboxStory>,
    box_rect: (i64, i64, u64, u64),
    state: &mut EmitState,
) {
    let tx_attr = if txbx.is_some() || shape.shape_type == 202 {
        " txBox=\"1\""
    } else {
        ""
    };
    let _ = write!(
        xml,
        "<wps:wsp xmlns:wps=\"{WPS_NS}\"><wps:cNvSpPr{tx_attr}/><wps:spPr>"
    );
    emit_xfrm(xml, box_rect, shape.rot_60k, shape.flip_flags);
    let (_, _, width, height) = box_rect;
    legacy_preset(shape.shape_type).write_geometry(xml, &shape.adjusts, (width, height));
    emit_shape_fill_and_line(xml, shape);
    emit_shadow_effect(xml, shape.cast_shadow().as_ref());
    xml.push_str("</wps:spPr>");

    if let Some(story) = txbx
        && let Ok(mut chars) = doc
            .pieces
            .extract_range(&doc.word_doc, story.cp_start, story.cp_end)
    {
        if chars.len() >= 2
            && chars.last().is_some_and(|pc| pc.ch == '\r')
            && chars.get(chars.len() - 2).is_some_and(|pc| pc.ch == '\r')
        {
            chars.pop();
        }
        xml.push_str("<wps:txbx><w:txbxContent>");
        let saved_fields = std::mem::take(&mut state.field_stack);
        let paras = split_story_paragraphs(doc, &chars, false);
        emit_block_sequence(xml, doc, &paras, state, false);
        state.field_stack = saved_fields;
        if paras.is_empty() {
            xml.push_str("<w:p/>");
        }
        xml.push_str("</w:txbxContent></wps:txbx>");
    }

    emit_body_pr(xml, &shape.body);
    xml.push_str("</wps:wsp>");
}

fn emit_body_pr(xml: &mut String, b: &TextboxBodyProps) {
    xml.push_str("<wps:bodyPr");
    for (attr, val) in [
        ("lIns", b.l_ins),
        ("tIns", b.t_ins),
        ("rIns", b.r_ins),
        ("bIns", b.b_ins),
    ] {
        if let Some(v) = val {
            let _ = write!(xml, " {attr}=\"{v}\"");
        }
    }
    if b.wrap_none {
        xml.push_str(" wrap=\"none\"");
    }
    if let Some(a) = b.anchor {
        let _ = write!(xml, " anchor=\"{a}\"");
    }
    if let Some(v) = b.vert {
        let _ = write!(xml, " vert=\"{v}\"");
    }
    if b.auto_fit {
        xml.push_str("><a:spAutoFit/></wps:bodyPr>");
    } else {
        xml.push_str("/>");
    }
}

fn emit_emu_pt(out: &mut String, emu: i64) {
    let scaled = emu.saturating_mul(10_000) / 12_700;
    if scaled < 0 {
        out.push('-');
    }
    let abs = scaled.unsigned_abs();
    let _ = write!(out, "{}.{:04}pt", abs / 10_000, abs % 10_000);
}

fn vml_rel_h(rel: &str) -> &str {
    match rel {
        "column" => "text",
        "character" => "char",
        "leftMargin" => "left-margin-area",
        "rightMargin" => "right-margin-area",
        "insideMargin" => "inner-margin-area",
        "outsideMargin" => "outer-margin-area",
        other => other,
    }
}

fn vml_rel_v(rel: &str) -> &str {
    match rel {
        "paragraph" => "text",
        "topMargin" => "top-margin-area",
        "bottomMargin" => "bottom-margin-area",
        "insideMargin" => "inner-margin-area",
        "outsideMargin" => "outer-margin-area",
        other => other,
    }
}

fn vml_floating_style(anchor: &FloatAnchor, s: &ShapeProps, stack: usize) -> String {
    let rel_h = vml_rel_h(s.anchor.rel_h.unwrap_or(anchor.rel_h));
    let rel_v = vml_rel_v(s.anchor.rel_v.unwrap_or(anchor.rel_v));
    let behind = s.anchor.behind_doc.unwrap_or(anchor.behind_doc);

    let mut style = String::from("position:absolute;margin-left:");
    emit_emu_pt(&mut style, anchor.left_emu);
    style.push_str(";margin-top:");
    emit_emu_pt(&mut style, anchor.top_emu);
    style.push_str(";width:");
    emit_emu_pt(&mut style, i64::try_from(anchor.cx_emu).unwrap_or(0));
    style.push_str(";height:");
    emit_emu_pt(&mut style, i64::try_from(anchor.cy_emu).unwrap_or(0));
    let _ = write!(
        style,
        ";mso-position-horizontal-relative:{rel_h};mso-position-vertical-relative:{rel_v}"
    );
    if let Some(ah) = s.anchor.align_h {
        let _ = write!(style, ";mso-position-horizontal:{ah}");
    }
    if let Some(av) = s.anchor.align_v {
        let _ = write!(style, ";mso-position-vertical:{av}");
    }
    if let Some(rot) = s.rot_60k
        && rot != 0
    {
        let deg_100 = i64::from(rot) / 600;
        if deg_100 < 0 {
            let abs = deg_100.unsigned_abs();
            let _ = write!(style, ";rotation:-{}.{:02}", abs / 100, abs % 100);
        } else {
            let _ = write!(style, ";rotation:{}.{:02}", deg_100 / 100, deg_100 % 100);
        }
    }
    match (s.flip_flags & 0x40 != 0, s.flip_flags & 0x80 != 0) {
        (true, true) => style.push_str(";flip:xy"),
        (true, false) => style.push_str(";flip:x"),
        (false, true) => style.push_str(";flip:y"),
        (false, false) => {}
    }
    let sign = if behind { "-" } else { "" };
    let _ = write!(style, ";z-index:{sign}{stack}");
    style
}

fn emit_floating_wmf_vml(
    xml: &mut String,
    anchor: &FloatAnchor,
    s: &ShapeProps,
    blip: &BlipData,
    (doc_pr_id, stack): (usize, usize),
    rpr: &str,
    state: &mut EmitState,
) {
    let rid = state.add_media(blip);
    let mut style = vml_floating_style(anchor, s, stack);
    for (side, val) in [
        ("top", s.anchor.dist_t),
        ("bottom", s.anchor.dist_b),
        ("left", s.anchor.dist_l),
        ("right", s.anchor.dist_r),
    ] {
        if let Some(emu) = val {
            let _ = write!(style, ";mso-wrap-distance-{side}:");
            emit_emu_pt(&mut style, i64::from(emu));
        }
    }
    let _ = write!(
        xml,
        "<w:r>{rpr}<w:pict><v:shape xmlns:v=\"{V_NS}\" xmlns:w10=\"{W10_NS}\" \
         id=\"Picture {doc_pr_id}\" style=\"{style}\" stroked=\"f\" filled=\"f\">"
    );
    emit_vml_shadow(xml, s.cast_shadow().as_ref());
    let _ = write!(xml, "<v:imagedata r:id=\"{rid}\"");
    if let Some(c) = s.src_rect {
        for (attr, val) in [
            ("cropleft", c.l),
            ("croptop", c.t),
            ("cropright", c.r),
            ("cropbottom", c.b),
        ] {
            if val != 0 {
                let fixed = (i64::from(val) * 65_536 + 50_000) / 100_000;
                let _ = write!(xml, " {attr}=\"{fixed}f\"");
            }
        }
    }
    emit_vml_imagedata_effects(xml, s.effects);
    xml.push_str("/>");
    emit_vml_wrap(xml, anchor.wrap_mode, anchor.wrap_side);
    xml.push_str("</v:shape></w:pict></w:r>");
}

fn emit_vml_imagedata_effects(xml: &mut String, effects: BlipEffects) {
    if effects.grayscale {
        xml.push_str(" grayscale=\"t\"");
    }
    if let Some(c) = effects.contrast_fixed
        && c != 65_536
    {
        let _ = write!(xml, " gain=\"{c}f\"");
    }
    if let Some(b) = effects.brightness_fixed
        && b != 0
    {
        let _ = write!(xml, " blacklevel=\"{b}f\"");
    }
    if effects.bi_level {
        xml.push_str(" bilevel=\"t\"");
    }
}

fn emit_vml_wrap(xml: &mut String, wrap_mode: u8, wrap_side: &str) {
    match wrap_mode {
        1 => xml.push_str("<w10:wrap type=\"topAndBottom\"/>"),
        0 | 2 | 4 | 5 => {
            let wrap_type = match wrap_mode {
                4 => "tight",
                5 => "through",
                _ => "square",
            };
            let side = match wrap_side {
                "bothSides" => "both",
                other => other,
            };
            let _ = write!(xml, "<w10:wrap type=\"{wrap_type}\" side=\"{side}\"/>");
        }
        _ => {}
    }
}

fn emit_shape_fill_and_line(xml: &mut String, shape: &ShapeProps) {
    let is_open_line = shape.shape_type == 20 || (32..=40).contains(&shape.shape_type);
    if shape.filled == Some(false) {
        xml.push_str("<a:noFill/>");
    } else if let Some(ref hex) = shape.fill_rgb {
        emit_solid_fill(xml, hex, shape.fill_opacity_fixed);
    } else if !is_open_line {
        // [MS-ODRAW] section 2.3.7.43: closed shapes default to `fFilled = true` (white).
        emit_solid_fill(xml, "FFFFFF", shape.fill_opacity_fixed);
    }

    if shape.stroked == Some(false) {
        xml.push_str("<a:ln><a:noFill/></a:ln>");
    } else {
        // [MS-ODRAW] sections 2.3.8.2 & 2.3.8.8: shapes default to `fLine = true`,
        // `lineWidth = 9525` EMU (0.75 pt), `lineColor = 000000` (black).
        let w = shape.line_width_emu.unwrap_or(9525);
        let color = shape.line_rgb.as_deref().unwrap_or("000000");
        let _ = write!(xml, "<a:ln w=\"{w}\"");
        if let Some(cap) = shape.line_cap {
            let _ = write!(xml, " cap=\"{cap}\"");
        }
        if let Some(cmpd) = shape.line_cmpd {
            let _ = write!(xml, " cmpd=\"{cmpd}\"");
        }
        let _ = write!(
            xml,
            "><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill>"
        );
        if let Some(dash) = shape.line_dash {
            let _ = write!(xml, "<a:prstDash val=\"{dash}\"/>");
        }
        xml.push_str("</a:ln>");
    }
}

fn emit_solid_fill(xml: &mut String, hex: &str, opacity_fixed: Option<u32>) {
    xml.push_str("<a:solidFill>");
    emit_srgb_color(xml, hex, opacity_fixed);
    xml.push_str("</a:solidFill>");
}

/// Writes the color `hex` (`<a:srgbClr>`), with its opacity `opacity_fixed` in 16.16 fixed point
/// as an alpha when it is below 1.
fn emit_srgb_color(xml: &mut String, hex: &str, opacity_fixed: Option<u32>) {
    if let Some(op) = opacity_fixed
        && op < 65_536
    {
        let alpha = (u64::from(op) * 100_000 + 32_768) / 65_536;
        let _ = write!(
            xml,
            "<a:srgbClr val=\"{hex}\"><a:alpha val=\"{alpha}\"/></a:srgbClr>"
        );
    } else {
        let _ = write!(xml, "<a:srgbClr val=\"{hex}\"/>");
    }
}
