//! OOXML DrawingML emitter for inline pictures (`<wp:inline>`), floating pictures, basic shapes,
//! and textboxes (`<wp:anchor>` + `<pic:pic>` / `<wps:wsp>` + `<wps:txbx>`).

use std::fmt::Write as _;

use crate::emit::{DocModel, EmitState, emit_block_sequence, split_story_paragraphs};
use crate::odraw::{
    BlipData, CropRect, FloatAnchor, InlinePicture, ShapeProps, TextboxStory, msospt_to_prst,
};

const WP_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PIC_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const WPS_NS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";

/// Emits an inline picture (`<w:r>{rpr}<w:drawing><wp:inline>...</wp:inline></w:drawing></w:r>`).
pub(crate) fn emit_inline_picture(
    xml: &mut String,
    pic: &InlinePicture,
    rpr: &str,
    state: &mut EmitState,
) {
    let rid = state.add_media(&pic.blip);
    let doc_pr_id = state.next_doc_pr_id();
    let _ = write!(
        xml,
        "<w:r>{rpr}<w:drawing><wp:inline xmlns:wp=\"{WP_NS}\" distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">\
         <wp:extent cx=\"{}\" cy=\"{}\"/>\
         <wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/>\
         <wp:docPr id=\"{doc_pr_id}\" name=\"Picture {doc_pr_id}\"/>\
         <wp:cNvGraphicFramePr/>",
        pic.cx_emu, pic.cy_emu
    );
    emit_pic_graphic(xml, &rid, doc_pr_id, pic.cx_emu, pic.cy_emu, pic.src_rect);
    xml.push_str("</wp:inline></w:drawing></w:r>");
}

/// Emits a floating picture, basic shape, or textbox anchored at `anchor`.
pub(crate) fn emit_floating_anchor(
    xml: &mut String,
    doc: &DocModel,
    anchor: &FloatAnchor,
    state: &mut EmitState,
    in_main_story: bool,
) {
    let shape = doc.drawings.shape_by_spid(anchor.spid);
    let blip = shape.and_then(|s| resolve_shape_blip(doc, s));
    let doc_pr_id = state.next_doc_pr_id();
    let behind = u8::from(anchor.behind_doc);
    let name = if blip.is_some() {
        format!("Picture {doc_pr_id}")
    } else {
        format!("Shape {doc_pr_id}")
    };

    let _ = write!(
        xml,
        "<w:r><w:drawing><wp:anchor xmlns:wp=\"{WP_NS}\" distT=\"0\" distB=\"0\" distL=\"114300\" distR=\"114300\" \
         simplePos=\"0\" relativeHeight=\"{doc_pr_id}\" behindDoc=\"{behind}\" locked=\"0\" layoutInCell=\"1\" allowOverlap=\"1\">\
         <wp:simplePos x=\"0\" y=\"0\"/>\
         <wp:positionH relativeFrom=\"{}\"><wp:posOffset>{}</wp:posOffset></wp:positionH>\
         <wp:positionV relativeFrom=\"{}\"><wp:posOffset>{}</wp:posOffset></wp:positionV>\
         <wp:extent cx=\"{}\" cy=\"{}\"/>\
         <wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/>",
        anchor.rel_h, anchor.left_emu, anchor.rel_v, anchor.top_emu, anchor.cx_emu, anchor.cy_emu
    );
    emit_wrap_element(xml, anchor.wrap_mode, anchor.wrap_side);
    let _ = write!(
        xml,
        "<wp:docPr id=\"{doc_pr_id}\" name=\"{name}\"/><wp:cNvGraphicFramePr/>"
    );

    if let Some(blip_data) = blip {
        let rid = state.add_media(blip_data);
        emit_pic_graphic(xml, &rid, doc_pr_id, anchor.cx_emu, anchor.cy_emu, None);
    } else {
        let default_shape = ShapeProps::default();
        let s = shape.unwrap_or(&default_shape);
        let txbx = find_textbox_story(doc, s, in_main_story);
        emit_shape_graphic(xml, doc, s, txbx, (anchor.cx_emu, anchor.cy_emu), state);
    }
    xml.push_str("</wp:anchor></w:drawing></w:r>");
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

fn emit_wrap_element(xml: &mut String, wrap_mode: u8, wrap_side: &str) {
    match wrap_mode {
        1 => xml.push_str("<wp:wrapTopAndBottom/>"),
        0 | 2 | 4 | 5 => {
            let _ = write!(xml, "<wp:wrapSquare wrapText=\"{wrap_side}\"/>");
        }
        _ => xml.push_str("<wp:wrapNone/>"),
    }
}

fn emit_pic_graphic(
    xml: &mut String,
    rid: &str,
    id: usize,
    cx: u64,
    cy: u64,
    src_rect: Option<CropRect>,
) {
    let _ = write!(
        xml,
        "<a:graphic xmlns:a=\"{A_NS}\"><a:graphicData uri=\"{PIC_NS}\">\
         <pic:pic xmlns:pic=\"{PIC_NS}\">\
         <pic:nvPicPr><pic:cNvPr id=\"{id}\" name=\"Image {id}\"/><pic:cNvPicPr/></pic:nvPicPr>\
         <pic:blipFill><a:blip r:embed=\"{rid}\"/>"
    );
    if let Some(c) = src_rect {
        let _ = write!(
            xml,
            "<a:srcRect l=\"{}\" t=\"{}\" r=\"{}\" b=\"{}\"/>",
            c.l, c.t, c.r, c.b
        );
    }
    let _ = write!(
        xml,
        "<a:stretch><a:fillRect/></a:stretch></pic:blipFill>\
         <pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>\
         <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr>\
         </pic:pic></a:graphicData></a:graphic>"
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
    let prst = msospt_to_prst(shape.shape_type);
    let tx_attr = if txbx.is_some() || shape.shape_type == 202 {
        " txBox=\"1\""
    } else {
        ""
    };
    let _ = write!(
        xml,
        "<a:graphic xmlns:a=\"{A_NS}\"><a:graphicData uri=\"{WPS_NS}\">\
         <wps:wsp xmlns:wps=\"{WPS_NS}\"><wps:cNvSpPr{tx_attr}/>\
         <wps:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>\
         <a:prstGeom prst=\"{prst}\"><a:avLst/></a:prstGeom>"
    );
    emit_shape_fill_and_line(xml, shape);
    xml.push_str("</wps:spPr>");

    if let Some(story) = txbx
        && let Ok(chars) = doc
            .pieces
            .extract_range(&doc.word_doc, story.cp_start, story.cp_end)
    {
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

    xml.push_str("<wps:bodyPr/></wps:wsp></a:graphicData></a:graphic>");
}

fn emit_shape_fill_and_line(xml: &mut String, shape: &ShapeProps) {
    if shape.filled == Some(false) {
        xml.push_str("<a:noFill/>");
    } else if let Some(ref hex) = shape.fill_rgb {
        let _ = write!(xml, "<a:solidFill><a:srgbClr val=\"{hex}\"/></a:solidFill>");
    }

    if shape.stroked == Some(false) {
        xml.push_str("<a:ln><a:noFill/></a:ln>");
    } else if shape.line_rgb.is_some() || shape.line_width_emu.is_some() {
        let w = shape.line_width_emu.unwrap_or(9525);
        let color = shape.line_rgb.as_deref().unwrap_or("000000");
        let _ = write!(
            xml,
            "<a:ln w=\"{w}\"><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill></a:ln>"
        );
    }
}
