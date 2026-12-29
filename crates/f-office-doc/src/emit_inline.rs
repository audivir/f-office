//! Inline paragraph content emitter: runs, fields, hyperlinks, tracked changes (`w:ins`/`w:del`),
//! footnote/endnote references, and comment range anchors.

use std::fmt::Write as _;

use f_office_xml::escaped;

use crate::bytes::{read_u16, read_u32, records_that_fit};
use crate::emit::{DocModel, EmitState};
use crate::emit_drawing::{emit_floating_anchor, emit_inline_picture, emit_inline_rule};
use crate::fonts::FontTable;
use crate::odraw::{parse_inline_picture, parse_inline_rule};
use crate::piece::PieceChar;
use crate::sprm::{CharProps, ToggleVal, lcid_to_bcp47, ooxml_font_hint, ooxml_underline};
use crate::stories::decode_dttm;
use crate::styles::{InheritedToggles, StyleSheet};

const CHAR_INLINE_PIC: char = '\x01';
const CHAR_NOTE_REF: char = '\x02';
const CHAR_COMMENT_REF: char = '\x05';
const CHAR_FLOAT_DRAWING: char = '\x08';
const CHAR_FIELD_BEGIN: char = '\x13';
const CHAR_FIELD_SEP: char = '\x14';
const CHAR_FIELD_END: char = '\x15';
/// Byte length of the `NilPICFAndBinData` header preceding an `FFData` structure in the Data stream.
const NIL_PICF_AND_BIN_DATA_LEN: usize = 68;
/// `FFData` version marker (`[MS-DOC]` section 2.9.78).
const FFDATA_VERSION: u32 = 0xFFFF_FFFF;
/// `FFData.bits.iRes` sentinel meaning "not set; use `wDef`".
const FFDATA_IRES_USE_DEFAULT: u16 = 25;

/// Emits all inline content for one paragraph's characters into `xml`.
pub(crate) fn emit_inline_body(
    xml: &mut String,
    doc: &DocModel,
    body: &[PieceChar],
    para_istd: u16,
    state: &mut EmitState,
    in_main_story: bool,
) {
    let mut i = 0usize;
    while i < body.len() {
        let Some(&pc) = body.get(i) else {
            break;
        };
        if in_main_story {
            emit_annotation_boundaries(xml, doc, pc.cp);
        }
        if state.field_stack.last().is_none_or(|&(in_res, _)| in_res)
            && pc.ch == CHAR_FIELD_BEGIN
            && let Some(end_idx) = find_matching_field_end(body, i)
        {
            let slice = body.get(i..=end_idx).unwrap_or(&[]);
            emit_field(xml, doc, slice, para_istd, state, in_main_story);
            i = end_idx + 1;
            continue;
        }
        if handle_cross_para_field_char(xml, doc, pc, para_istd, state) {
            i += 1;
            continue;
        }
        let next = find_plain_segment_end(body, i, doc, state, in_main_story);
        let seg = body.get(i..next).unwrap_or(&[]);
        if state.field_stack.last().is_some_and(|&(in_res, _)| !in_res) {
            emit_field_instr_segment(xml, doc, seg, para_istd, state);
        } else {
            emit_plain_segment(xml, doc, seg, para_istd, state, in_main_story);
        }
        i = next;
    }
}

fn handle_cross_para_field_char(
    xml: &mut String,
    doc: &DocModel,
    pc: PieceChar,
    para_istd: u16,
    state: &mut EmitState,
) -> bool {
    let fld_type = match pc.ch {
        CHAR_FIELD_BEGIN => {
            state.field_stack.push((false, Some(pc.cp)));
            "begin"
        }
        CHAR_FIELD_SEP if !state.field_stack.is_empty() => {
            if let Some(top) = state.field_stack.last_mut() {
                top.0 = true;
                top.1 = None;
            }
            "separate"
        }
        CHAR_FIELD_END if !state.field_stack.is_empty() => {
            state.field_stack.pop();
            "end"
        }
        _ => return false,
    };
    let rpr = rpr_for_char(doc, Some(pc), para_istd);
    let _ = write!(
        xml,
        "<w:r>{rpr}<w:fldChar w:fldCharType=\"{fld_type}\"/></w:r>"
    );
    true
}

fn emit_field_instr_segment(
    xml: &mut String,
    doc: &DocModel,
    seg: &[PieceChar],
    para_istd: u16,
    state: &mut EmitState,
) {
    let raw: String = seg
        .iter()
        .map(|pc| pc.ch)
        .filter(|&c| is_valid_xml_text_char(c))
        .collect();
    if raw.is_empty() {
        return;
    }
    let text = if raw.trim().is_empty() {
        raw
    } else if let Some(top) = state.field_stack.last_mut()
        && let Some(begin_cp) = top.1.take()
    {
        normalize_field_instruction(&raw, doc.field_type_at(begin_cp))
    } else {
        raw
    };
    let rpr = rpr_for_char(doc, seg.first().copied(), para_istd);
    let _ = write!(
        xml,
        "<w:r>{rpr}<w:instrText xml:space=\"preserve\">{}</w:instrText></w:r>",
        escaped(&text)
    );
}

fn find_matching_field_end(body: &[PieceChar], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, pc) in body.get(start..)?.iter().enumerate() {
        match pc.ch {
            CHAR_FIELD_BEGIN => depth += 1,
            CHAR_FIELD_END => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(start + offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_plain_segment_end(
    body: &[PieceChar],
    start: usize,
    doc: &DocModel,
    state: &EmitState,
    in_main_story: bool,
) -> usize {
    let mut j = start + 1;
    let in_field = !state.field_stack.is_empty();
    while j < body.len() {
        let Some(&pc) = body.get(j) else {
            break;
        };
        if pc.ch == CHAR_FIELD_BEGIN
            || (in_field && matches!(pc.ch, CHAR_FIELD_SEP | CHAR_FIELD_END))
        {
            break;
        }
        if in_main_story && has_annotation_boundary(doc, pc.cp) {
            break;
        }
        j += 1;
    }
    j
}

fn has_annotation_boundary(doc: &DocModel, cp: u32) -> bool {
    doc.bookmark_cps.binary_search(&cp).is_ok()
        || doc
            .comments
            .iter()
            .any(|c| c.range_start_cp == cp || c.range_end_cp == cp)
}

fn emit_annotation_boundaries(xml: &mut String, doc: &DocModel, cp: u32) {
    emit_annotation_ends_at(xml, doc, cp);
    for c in &doc.comments {
        if c.range_start_cp == cp {
            let _ = write!(xml, "<w:commentRangeStart w:id=\"{}\"/>", c.id);
            if c.range_end_cp == cp {
                let _ = write!(xml, "<w:commentRangeEnd w:id=\"{}\"/>", c.id);
            }
        }
    }
}

fn emit_bookmark_boundaries(xml: &mut String, doc: &DocModel, cp: u32) {
    for b in &doc.bookmarks {
        if b.end_cp == cp && b.start_cp < cp {
            let _ = write!(xml, "<w:bookmarkEnd w:id=\"{}\"/>", b.id);
        }
    }
    for b in &doc.bookmarks {
        if b.start_cp == cp {
            let _ = write!(
                xml,
                "<w:bookmarkStart w:id=\"{}\" w:name=\"{}\"/>",
                b.id,
                escaped(&b.name)
            );
            if b.end_cp == cp {
                let _ = write!(xml, "<w:bookmarkEnd w:id=\"{}\"/>", b.id);
            }
        }
    }
}

pub(crate) fn emit_annotation_ends_at(xml: &mut String, doc: &DocModel, cp: u32) {
    if doc.bookmark_cps.binary_search(&cp).is_ok() {
        emit_bookmark_boundaries(xml, doc, cp);
    }
    for c in &doc.comments {
        if c.range_end_cp == cp && c.range_start_cp < cp {
            let _ = write!(xml, "<w:commentRangeEnd w:id=\"{}\"/>", c.id);
        }
    }
}

fn emit_field(
    xml: &mut String,
    doc: &DocModel,
    field: &[PieceChar],
    para_istd: u16,
    state: &mut EmitState,
    in_main_story: bool,
) {
    let inner = field.get(1..field.len().saturating_sub(1)).unwrap_or(&[]);
    let sep_pos = find_top_level_sep(inner);
    let (instr_slice, result_slice) = match sep_pos {
        Some(pos) => (
            inner.get(..pos).unwrap_or(&[]),
            inner.get(pos + 1..).unwrap_or(&[]),
        ),
        None => (inner, &[][..]),
    };

    let raw_instr: String = instr_slice
        .iter()
        .map(|pc| pc.ch)
        .filter(|&c| is_valid_xml_text_char(c))
        .collect();
    let flt = field.first().and_then(|pc| doc.field_type_at(pc.cp));
    let instr_text = normalize_field_instruction(&raw_instr, flt);

    if let Some(target) = parse_hyperlink_instruction(&instr_text)
        && (in_main_story || matches!(target, HyperlinkTarget::Anchor(_)))
    {
        emit_hyperlink(
            xml,
            doc,
            &target,
            result_slice,
            para_istd,
            state,
            in_main_story,
        );
        return;
    }

    let begin_rpr = rpr_for_char(doc, field.first().copied(), para_istd);
    let instr_rpr = rpr_for_char(doc, instr_slice.first().copied(), para_istd);
    let end_rpr = rpr_for_char(doc, field.last().copied(), para_istd);

    let parts = FieldParts {
        inner,
        sep_pos,
        instr_slice,
        result_slice,
        instr_text: &instr_text,
        para_istd,
    };

    if try_emit_form_checkbox(
        xml,
        doc,
        (&instr_text, instr_slice, para_istd),
        (&begin_rpr, &instr_rpr, &end_rpr),
    ) || try_emit_form_dropdown(
        xml,
        doc,
        &parts,
        (&begin_rpr, &instr_rpr, &end_rpr),
        state,
        in_main_story,
    ) {
        return;
    }

    let _ = write!(
        xml,
        "<w:r>{begin_rpr}<w:fldChar w:fldCharType=\"begin\"/></w:r>"
    );
    emit_field_instr_runs(xml, doc, instr_slice, flt, para_istd);
    emit_field_result(xml, doc, &parts, state, in_main_story);
    let _ = write!(
        xml,
        "<w:r>{end_rpr}<w:fldChar w:fldCharType=\"end\"/></w:r>"
    );
}

struct FieldParts<'a> {
    inner: &'a [PieceChar],
    sep_pos: Option<usize>,
    instr_slice: &'a [PieceChar],
    result_slice: &'a [PieceChar],
    instr_text: &'a str,
    para_istd: u16,
}

/// Emits `<w:instrText>` runs for `instr_slice`, preserving per-character `CHPX` run properties
/// (e.g. formatted display text inside `MACROBUTTON`/`GOTOBUTTON` codes) and normalizing any
/// localized field keyword using `flt`.
fn emit_field_instr_runs(
    xml: &mut String,
    doc: &DocModel,
    instr_slice: &[PieceChar],
    flt: Option<u8>,
    para_istd: u16,
) {
    let mut normalized = false;
    let mut current_rpr: Option<String> = None;
    let mut current_text = String::new();
    for &pc in instr_slice {
        if !is_valid_xml_text_char(pc.ch) {
            continue;
        }
        let rpr = rpr_for_char(doc, Some(pc), para_istd);
        if current_rpr.as_deref() != Some(rpr.as_str()) {
            flush_instr_run(
                xml,
                current_rpr.as_deref(),
                &mut current_text,
                flt,
                &mut normalized,
            );
            current_rpr = Some(rpr);
        }
        current_text.push(pc.ch);
    }
    flush_instr_run(
        xml,
        current_rpr.as_deref(),
        &mut current_text,
        flt,
        &mut normalized,
    );
}

fn flush_instr_run(
    xml: &mut String,
    rpr: Option<&str>,
    text: &mut String,
    flt: Option<u8>,
    normalized: &mut bool,
) {
    let Some(rpr) = rpr else {
        return;
    };
    if text.is_empty() {
        return;
    }
    let chunk = if !*normalized && !text.trim().is_empty() {
        *normalized = true;
        normalize_field_instruction(text, flt)
    } else {
        std::mem::take(text)
    };
    text.clear();
    let _ = write!(
        xml,
        "<w:r>{rpr}<w:instrText xml:space=\"preserve\">{}</w:instrText></w:r>",
        escaped(&chunk)
    );
}

fn emit_field_result(
    xml: &mut String,
    doc: &DocModel,
    parts: &FieldParts<'_>,
    state: &mut EmitState,
    in_main_story: bool,
) {
    if let Some(pos) = parts.sep_pos {
        let sep_rpr = rpr_for_char(doc, parts.inner.get(pos).copied(), parts.para_istd);
        let _ = write!(
            xml,
            "<w:r>{sep_rpr}<w:fldChar w:fldCharType=\"separate\"/></w:r>"
        );
        emit_inline_body(
            xml,
            doc,
            parts.result_slice,
            parts.para_istd,
            state,
            in_main_story,
        );
    }
}

fn try_emit_form_dropdown(
    xml: &mut String,
    doc: &DocModel,
    parts: &FieldParts<'_>,
    (begin_rpr, instr_rpr, end_rpr): (&str, &str, &str),
    state: &mut EmitState,
    in_main_story: bool,
) -> bool {
    if !parts.instr_text.trim().eq_ignore_ascii_case("FORMDROPDOWN") {
        return false;
    }
    let Some((dd, dd_props)) = resolve_form_field(doc, parts.instr_slice, parse_ffdata_dropdown)
    else {
        return false;
    };
    let mut fallback = String::new();
    let base = doc
        .styles
        .inherited_toggles(Some(parts.para_istd), dd_props.istd);
    emit_rpr(&mut fallback, &dd_props, &doc.fonts, &doc.styles, base);
    let code_rpr = if instr_rpr.is_empty() {
        fallback.as_str()
    } else {
        instr_rpr
    };
    let tail_rpr = if end_rpr.is_empty() {
        code_rpr
    } else {
        end_rpr
    };
    emit_dropdown_field(xml, (begin_rpr, code_rpr), parts.instr_text, &dd);
    emit_field_result(xml, doc, parts, state, in_main_story);
    let _ = write!(
        xml,
        "<w:r>{tail_rpr}<w:fldChar w:fldCharType=\"end\"/></w:r>"
    );
    true
}

fn try_emit_form_checkbox(
    xml: &mut String,
    doc: &DocModel,
    (instr_text, instr_slice, para_istd): (&str, &[PieceChar], u16),
    (begin_rpr, instr_rpr, end_rpr): (&str, &str, &str),
) -> bool {
    if !instr_text.trim().eq_ignore_ascii_case("FORMCHECKBOX") {
        return false;
    }
    let Some((cb, cb_props)) = resolve_form_field(doc, instr_slice, parse_ffdata_checkbox) else {
        return false;
    };
    let mut fallback = String::new();
    let cb_rpr = if begin_rpr.is_empty() {
        let base = doc.styles.inherited_toggles(Some(para_istd), cb_props.istd);
        emit_rpr(&mut fallback, &cb_props, &doc.fonts, &doc.styles, base);
        fallback.as_str()
    } else {
        begin_rpr
    };
    let tail_rpr = if end_rpr.is_empty() { cb_rpr } else { end_rpr };
    emit_checkbox_field(xml, (cb_rpr, instr_rpr, tail_rpr), instr_text, cb);
    true
}

/// Normalizes a localized `[MS-DOC]` field keyword (e.g. Spanish `PÁGINA` / `SEC`) to its
/// canonical English OOXML field keyword using the language-independent `flt` from `PlcfFld*`
/// (`[MS-DOC]` section 2.8.25).
fn normalize_field_instruction(raw: &str, flt: Option<u8>) -> String {
    let Some(canon) = flt.and_then(canonical_field_keyword) else {
        return raw.to_owned();
    };
    let trimmed = raw.trim_start();
    let lead_len = raw.len() - trimmed.len();
    let tok_len = trimmed
        .find(|c: char| c.is_whitespace() || c == '\\')
        .unwrap_or(trimmed.len());
    if tok_len == 0 {
        return raw.to_owned();
    }
    let tok = &trimmed[..tok_len];
    if tok.eq_ignore_ascii_case(canon) {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len() - tok_len + canon.len());
    out.push_str(&raw[..lead_len]);
    out.push_str(canon);
    out.push_str(&trimmed[tok_len..]);
    out
}

/// Maps `[MS-DOC]` `PlcfFld` `flt` codes (section 2.8.25) to canonical ECMA-376 field keywords.
const fn canonical_field_keyword(flt: u8) -> Option<&'static str> {
    match flt {
        3 => Some("REF"),
        12 => Some("SEQ"),
        13 => Some("TOC"),
        14 => Some("INFO"),
        15 => Some("TITLE"),
        16 => Some("SUBJECT"),
        17 => Some("AUTHOR"),
        18 => Some("KEYWORDS"),
        19 => Some("COMMENTS"),
        20 => Some("LASTSAVEDBY"),
        21 => Some("CREATEDATE"),
        22 => Some("SAVEDATE"),
        23 => Some("PRINTDATE"),
        24 => Some("REVNUM"),
        25 => Some("EDITTIME"),
        26 => Some("NUMPAGES"),
        27 => Some("NUMWORDS"),
        28 => Some("NUMCHARS"),
        29 => Some("FILENAME"),
        30 => Some("TEMPLATE"),
        31 => Some("DATE"),
        32 => Some("TIME"),
        33 => Some("PAGE"),
        35 => Some("QUOTE"),
        37 => Some("PAGEREF"),
        38 => Some("ASK"),
        39 => Some("FILLIN"),
        49 => Some("EQ"),
        50 => Some("GOTOBUTTON"),
        51 => Some("MACROBUTTON"),
        52 => Some("AUTONUMOUT"),
        53 => Some("AUTONUMLGL"),
        54 => Some("AUTONUM"),
        57 => Some("SYMBOL"),
        59 => Some("MERGEFIELD"),
        60 => Some("USERNAME"),
        61 => Some("USERINITIALS"),
        62 => Some("USERADDRESS"),
        64 => Some("STYLEREF"),
        65 => Some("SECTION"),
        66 => Some("SECTIONPAGES"),
        67 => Some("INCLUDEPICTURE"),
        68 => Some("INCLUDETEXT"),
        70 => Some("FORMTEXT"),
        71 => Some("FORMCHECKBOX"),
        74 => Some("COMPARE"),
        83 => Some("FORMDROPDOWN"),
        84 => Some("ADVANCE"),
        85 => Some("DOCPROPERTY"),
        88 => Some("HYPERLINK"),
        89 => Some("AUTOTEXTLIST"),
        90 => Some("LISTNUM"),
        93 => Some("ADDRESSBLOCK"),
        94 => Some("GREETINGLINE"),
        95 => Some("SHAPE"),
        _ => None,
    }
}

fn rpr_for_char(doc: &DocModel, pc: Option<PieceChar>, para_istd: u16) -> String {
    let Some(pc) = pc else {
        return String::new();
    };
    let p_grp = doc.pieces.piece_grpprl(pc.piece_idx);
    let props = doc.chpx.props_at(pc.fc, p_grp);
    let base = doc.styles.inherited_toggles(Some(para_istd), props.istd);
    let mut s = String::new();
    emit_rpr(&mut s, &props, &doc.fonts, &doc.styles, base);
    s
}

#[derive(Clone, Copy)]
struct FormCheckBox {
    size_hps: Option<u16>,
    default_checked: bool,
    checked: bool,
}

fn emit_checkbox_field(
    xml: &mut String,
    (begin_rpr, instr_rpr, end_rpr): (&str, &str, &str),
    instr_text: &str,
    cb: FormCheckBox,
) {
    let _ = write!(
        xml,
        "<w:r>{begin_rpr}<w:fldChar w:fldCharType=\"begin\"><w:ffData><w:checkBox>"
    );
    if let Some(hps) = cb.size_hps {
        let _ = write!(xml, "<w:size w:val=\"{hps}\"/>");
    } else {
        xml.push_str("<w:sizeAuto/>");
    }
    let _ = write!(
        xml,
        "<w:default w:val=\"{}\"/><w:checked w:val=\"{}\"/>\
         </w:checkBox></w:ffData></w:fldChar></w:r>\
         <w:r>{instr_rpr}<w:instrText xml:space=\"preserve\">{}</w:instrText></w:r>\
         <w:r>{end_rpr}<w:fldChar w:fldCharType=\"end\"/></w:r>",
        u8::from(cb.default_checked),
        u8::from(cb.checked),
        escaped(instr_text)
    );
}

struct FfDataHead {
    field_type: u16,
    i_res: u16,
    bits: u16,
    hps: u16,
    w_def: u16,
    after_w_def: usize,
}

fn resolve_form_field<T>(
    doc: &DocModel,
    instr_slice: &[PieceChar],
    parse: fn(&[u8], usize) -> Option<T>,
) -> Option<(T, CharProps)> {
    for &pc in instr_slice {
        if pc.ch != CHAR_INLINE_PIC {
            continue;
        }
        let p_grp = doc.pieces.piece_grpprl(pc.piece_idx);
        let props = doc.chpx.props_at(pc.fc, p_grp);
        let loc = usize::try_from(props.pic_location?).ok()?;
        if let Some(value) = parse(&doc.data_stream, loc + NIL_PICF_AND_BIN_DATA_LEN) {
            return Some((value, props));
        }
    }
    None
}

fn parse_ffdata_head(data: &[u8], start: usize) -> Option<FfDataHead> {
    if read_u32(data, start, "FFData version").ok()? != FFDATA_VERSION {
        return None;
    }
    let bits = read_u16(data, start + 4, "FFData bits").ok()?;
    let hps = read_u16(data, start + 8, "FFData hps").ok()?;
    let pos = skip_xstz(data, start + 10)?; // version(4)+bits(2)+cch(2)+hps(2)+xstzName
    let w_def = read_u16(data, pos, "FFData wDef").ok().unwrap_or(0);
    Some(FfDataHead {
        field_type: bits & 0x03,
        i_res: (bits >> 2) & 0x1F,
        bits,
        hps,
        w_def,
        after_w_def: pos + 2,
    })
}

fn parse_ffdata_checkbox(data: &[u8], start: usize) -> Option<FormCheckBox> {
    let head = parse_ffdata_head(data, start)?;
    if head.field_type != 1 {
        return None;
    }
    let f_size = (head.bits >> 10) & 0x01;
    let default_checked = head.w_def != 0;
    let checked = if head.i_res == FFDATA_IRES_USE_DEFAULT {
        default_checked
    } else {
        head.i_res != 0
    };
    let size_hps = (f_size != 0 && head.hps > 0).then_some(head.hps);
    Some(FormCheckBox {
        size_hps,
        default_checked,
        checked,
    })
}

struct FormDropDown {
    result: Option<usize>,
    default: usize,
    entries: Vec<String>,
}

fn emit_dropdown_field(
    xml: &mut String,
    (begin_rpr, instr_rpr): (&str, &str),
    instr_text: &str,
    dd: &FormDropDown,
) {
    let _ = write!(
        xml,
        "<w:r>{begin_rpr}<w:fldChar w:fldCharType=\"begin\"><w:ffData><w:ddList>"
    );
    if let Some(res) = dd.result {
        let _ = write!(xml, "<w:result w:val=\"{res}\"/>");
    }
    let _ = write!(xml, "<w:default w:val=\"{}\"/>", dd.default);
    for entry in &dd.entries {
        let _ = write!(xml, "<w:listEntry w:val=\"{}\"/>", escaped(entry));
    }
    let _ = write!(
        xml,
        "</w:ddList></w:ffData></w:fldChar></w:r>\
         <w:r>{instr_rpr}<w:instrText xml:space=\"preserve\">{}</w:instrText></w:r>",
        escaped(instr_text)
    );
}

fn parse_ffdata_dropdown(data: &[u8], start: usize) -> Option<FormDropDown> {
    let head = parse_ffdata_head(data, start)?;
    if head.field_type != 2 || (head.bits & 0x8000) == 0 {
        return None;
    }
    let mut pos = head.after_w_def;
    for _ in 0..5 {
        pos = skip_xstz(data, pos)?; // format, help, stat, entryMcr, exitMcr
    }
    let entries = read_hsttb_entries(data, pos)?;
    if entries.is_empty() {
        return None;
    }
    let result = (head.i_res != FFDATA_IRES_USE_DEFAULT).then_some(usize::from(head.i_res));
    Some(FormDropDown {
        result,
        default: usize::from(head.w_def),
        entries,
    })
}

fn read_hsttb_entries(data: &[u8], mut pos: usize) -> Option<Vec<String>> {
    if read_u16(data, pos, "hsttbDropList fExtend").ok()? != 0xFFFF {
        return None;
    }
    let c_data = usize::from(read_u16(data, pos + 2, "hsttbDropList cData").ok()?);
    let cb_extra = usize::from(read_u16(data, pos + 4, "hsttbDropList cbExtra").ok()?);
    pos += 6;
    // Each entry takes at least its 2-byte `cch`.
    let mut entries =
        Vec::with_capacity(records_that_fit(c_data, data.len().saturating_sub(pos), 2));
    for _ in 0..c_data {
        let cch = usize::from(read_u16(data, pos, "dropList cch").ok()?);
        pos += 2;
        let byte_len = cch.checked_mul(2)?;
        let raw = data.get(pos..pos.checked_add(byte_len)?)?;
        pos += byte_len + cb_extra;
        entries.push(decode_utf16le_exact(raw, cch)?);
    }
    Some(entries)
}

fn decode_utf16le_exact(raw: &[u8], cch: usize) -> Option<String> {
    let mut units = Vec::with_capacity(cch);
    for k in 0..cch {
        units.push(read_u16(raw, k * 2, "dropList char").ok()?);
    }
    Some(String::from_utf16_lossy(&units))
}

fn skip_xstz(data: &[u8], pos: usize) -> Option<usize> {
    let cch = usize::from(read_u16(data, pos, "xstz cch").ok()?);
    let next = pos
        .checked_add(2)?
        .checked_add(cch.checked_mul(2)?)?
        .checked_add(2)?;
    (next <= data.len()).then_some(next)
}

fn find_top_level_sep(inner: &[PieceChar]) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, pc) in inner.iter().enumerate() {
        match pc.ch {
            CHAR_FIELD_BEGIN => depth += 1,
            CHAR_FIELD_END => depth = depth.saturating_sub(1),
            CHAR_FIELD_SEP if depth == 0 => return Some(idx),
            _ => {}
        }
    }
    None
}

enum HyperlinkTarget {
    External(String),
    Anchor(String),
}

fn parse_hyperlink_instruction(instr: &str) -> Option<HyperlinkTarget> {
    let trimmed = instr.trim();
    let rest = trimmed
        .strip_prefix("HYPERLINK")
        .or_else(|| trimmed.strip_prefix("hyperlink"))?
        .trim();
    if let Some(after_l) = rest.strip_prefix("\\l") {
        let anchor = extract_quoted_or_token(after_l.trim())?;
        return Some(HyperlinkTarget::Anchor(anchor));
    }
    let url = extract_quoted_or_token(rest)?;
    Some(HyperlinkTarget::External(url))
}

fn extract_quoted_or_token(s: &str) -> Option<String> {
    if let Some(after_quote) = s.strip_prefix('"') {
        let end = after_quote.find('"')?;
        let val = after_quote.get(..end)?.trim();
        return (!val.is_empty()).then(|| val.to_owned());
    }
    let tok = s.split_whitespace().next()?;
    (!tok.is_empty()).then(|| tok.to_owned())
}

fn emit_hyperlink(
    xml: &mut String,
    doc: &DocModel,
    target: &HyperlinkTarget,
    result_slice: &[PieceChar],
    para_istd: u16,
    state: &mut EmitState,
    in_main_story: bool,
) {
    match target {
        HyperlinkTarget::External(url) => {
            let rid = state.add_hyperlink(url);
            let _ = write!(xml, "<w:hyperlink r:id=\"{rid}\">");
        }
        HyperlinkTarget::Anchor(anchor) => {
            let _ = write!(xml, "<w:hyperlink w:anchor=\"{}\">", escaped(anchor));
        }
    }
    emit_inline_body(xml, doc, result_slice, para_istd, state, in_main_story);
    xml.push_str("</w:hyperlink>");
}

fn emit_plain_segment(
    xml: &mut String,
    doc: &DocModel,
    seg: &[PieceChar],
    para_istd: u16,
    state: &mut EmitState,
    in_main_story: bool,
) {
    let mut cur_props: Option<CharProps> = None;
    let mut run_chars: Vec<PieceChar> = Vec::new();

    for &pc in seg {
        let p_grp = doc.pieces.piece_grpprl(pc.piece_idx);
        let props = doc.chpx.props_at(pc.fc, p_grp);
        if cur_props.as_ref() != Some(&props) || doc.starts_text_object(pc) {
            if let Some(prev) = cur_props.take() {
                flush_styled_run(xml, doc, &prev, &run_chars, para_istd, state, in_main_story);
                run_chars.clear();
            }
            cur_props = Some(props);
        }
        run_chars.push(pc);
    }
    if let Some(last) = cur_props {
        flush_styled_run(xml, doc, &last, &run_chars, para_istd, state, in_main_story);
    }
}

fn flush_styled_run(
    xml: &mut String,
    doc: &DocModel,
    props: &CharProps,
    chars: &[PieceChar],
    para_istd: u16,
    state: &mut EmitState,
    in_main_story: bool,
) {
    let mut rpr = String::new();
    let base = doc.styles.inherited_toggles(Some(para_istd), props.istd);
    emit_rpr(&mut rpr, props, &doc.fonts, &doc.styles, base);
    let starts_object = chars.first().is_some_and(|&pc| doc.starts_text_object(pc));
    let start = run_start(props, starts_object);
    let run = RunMarkup {
        start: &start,
        rpr: &rpr,
    };

    let rev_kind = if props.del_rmark {
        Some(RevKind::Del)
    } else if props.ins_rmark {
        Some(RevKind::Ins)
    } else {
        None
    };

    if let Some(kind) = rev_kind {
        emit_revision_open(xml, doc, props, kind, state);
        emit_run_inner(
            xml,
            doc,
            (run, props),
            chars,
            (kind == RevKind::Del, in_main_story),
            state,
        );
        xml.push_str(if kind == RevKind::Del {
            "</w:del>"
        } else {
            "</w:ins>"
        });
    } else {
        emit_run_inner(xml, doc, (run, props), chars, (false, in_main_story), state);
    }
}

/// The markup that opens one styled run: the start tag of its `w:r` and its `w:rPr`.
#[derive(Clone, Copy)]
struct RunMarkup<'a> {
    start: &'a str,
    rpr: &'a str,
}

/// The start tag of a styled run's `w:r`, with the revision IDs of its text as the
/// attributes `w:rsidR`, `w:rsidRPr` and `w:rsidDel`, so that two
/// runs of the same properties from different editing sessions stay two runs, and with the
/// mark `to:start="1"` when `starts_object` says that the run starts a text object of Word's
/// layout of the file (`crate::to_docx_for_layout`).
fn run_start(props: &CharProps, starts_object: bool) -> String {
    let mut start = String::from("<w:r");
    if starts_object {
        start.push_str(" to:start=\"1\"");
    }
    for (name, id) in [
        ("w:rsidR", props.rsid_text),
        ("w:rsidRPr", props.rsid_prop),
        ("w:rsidDel", props.rsid_del),
    ] {
        if let Some(id) = id {
            let _ = write!(start, " {name}=\"{id:08X}\"");
        }
    }
    start.push('>');
    start
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RevKind {
    Ins,
    Del,
}

fn emit_revision_open(
    xml: &mut String,
    doc: &DocModel,
    props: &CharProps,
    kind: RevKind,
    state: &mut EmitState,
) {
    let rev_id = state.next_revision_id();
    let (ibst, dttm, tag) = match kind {
        RevKind::Ins => (props.ibst_rmark, props.dttm_rmark, "w:ins"),
        RevKind::Del => (props.ibst_rmark_del, props.dttm_rmark_del, "w:del"),
    };
    let author = ibst
        .and_then(|idx| usize::try_from(idx).ok())
        .and_then(|idx| doc.rmark_authors.get(idx))
        .map_or("Author", String::as_str);
    let _ = write!(
        xml,
        "<{tag} w:id=\"{rev_id}\" w:author=\"{}\"",
        escaped(author)
    );
    if let Some(date) = dttm.and_then(decode_dttm) {
        let _ = write!(xml, " w:date=\"{date}\"");
    }
    xml.push('>');
}

fn emit_run_inner(
    xml: &mut String,
    doc: &DocModel,
    (run, props): (RunMarkup<'_>, &CharProps),
    chars: &[PieceChar],
    (is_del, in_main_story): (bool, bool),
    state: &mut EmitState,
) {
    let mut pending = String::new();
    let mut opened = false;

    for &pc in chars {
        emit_run_char(
            xml,
            doc,
            pc,
            (run, props),
            (is_del, in_main_story),
            (&mut opened, &mut pending),
            state,
        );
    }
    if !pending.is_empty() {
        open_run(xml, run, &mut opened);
        flush_text(xml, &mut pending, is_del);
    }
    if opened {
        xml.push_str("</w:r>");
    }
}

fn emit_run_char(
    xml: &mut String,
    doc: &DocModel,
    pc: PieceChar,
    (run, props): (RunMarkup<'_>, &CharProps),
    (is_del, in_main_story): (bool, bool),
    (opened, pending): (&mut bool, &mut String),
    state: &mut EmitState,
) {
    match pc.ch {
        '\t' | '\x0B' | '\x0C' | '\x0E' | '\x1E' | '\x1F' => {
            open_run(xml, run, opened);
            flush_text(xml, pending, is_del);
            emit_control_elem(xml, pc.ch);
        }
        '(' if !is_del && props.symbol.is_some() => {
            emit_symbol_char(
                xml,
                doc,
                (pc.cp, run, props.symbol),
                (opened, pending),
                (is_del, in_main_story),
            );
        }
        CHAR_INLINE_PIC if props.spec && !is_del && !run.rpr.contains("<w:vanish/>") => {
            emit_inline_pic_at(xml, doc, (run.rpr, props), (opened, pending), state);
        }
        CHAR_FLOAT_DRAWING if !is_del => {
            emit_float_at(
                xml,
                doc,
                (pc.cp, run.rpr),
                (opened, pending),
                state,
                in_main_story,
            );
        }
        CHAR_NOTE_REF if in_main_story => {
            emit_note_ref(xml, doc, pc.cp, false, (opened, pending), run, is_del);
        }
        CHAR_NOTE_REF => {
            emit_story_note_ref(xml, state.note_ref_tag, run, (opened, pending), is_del);
        }
        CHAR_COMMENT_REF if in_main_story => {
            emit_comment_ref(xml, doc, pc.cp, opened, pending, run.rpr, is_del);
        }
        c if is_valid_xml_text_char(c) => {
            emit_plain_run_char(
                xml,
                doc,
                pc,
                run,
                (is_del, in_main_story),
                (opened, pending),
            );
        }
        _ => {}
    }
}

fn emit_plain_run_char(
    xml: &mut String,
    doc: &DocModel,
    pc: PieceChar,
    run: RunMarkup<'_>,
    (is_del, in_main_story): (bool, bool),
    (opened, pending): (&mut bool, &mut String),
) {
    if in_main_story && !is_del {
        emit_note_ref(xml, doc, pc.cp, true, (opened, pending), run, false);
    }
    pending.push(pc.ch);
}

fn emit_symbol_char(
    xml: &mut String,
    doc: &DocModel,
    (cp, run, symbol): (u32, RunMarkup<'_>, Option<(u16, u16)>),
    (opened, pending): (&mut bool, &mut String),
    (is_del, in_main_story): (bool, bool),
) {
    if in_main_story && !is_del {
        emit_note_ref(xml, doc, cp, true, (opened, pending), run, false);
    }
    if let Some((ftc, ch_code)) = symbol {
        open_run(xml, run, opened);
        flush_text(xml, pending, is_del);
        let font = doc.fonts.name(ftc).unwrap_or("Symbol");
        let _ = write!(
            xml,
            "<w:sym w:font=\"{}\" w:char=\"{ch_code:04X}\"/>",
            escaped(font)
        );
    }
}

fn emit_story_note_ref(
    xml: &mut String,
    tag: Option<&str>,
    run: RunMarkup<'_>,
    (opened, pending): (&mut bool, &mut String),
    is_del: bool,
) {
    if let Some(el) = tag {
        open_run(xml, run, opened);
        flush_text(xml, pending, is_del);
        xml.push_str(el);
    }
}

fn open_run(xml: &mut String, run: RunMarkup<'_>, opened: &mut bool) {
    if !*opened {
        xml.push_str(run.start);
        xml.push_str(run.rpr);
        *opened = true;
    }
}

fn close_open_run(xml: &mut String, opened: &mut bool, pending: &mut String) {
    if *opened {
        flush_text(xml, pending, false);
        xml.push_str("</w:r>");
        *opened = false;
    } else if !pending.is_empty() {
        xml.push_str("<w:r>");
        flush_text(xml, pending, false);
        xml.push_str("</w:r>");
    }
}

fn emit_control_elem(xml: &mut String, ch: char) {
    match ch {
        '\t' => xml.push_str("<w:tab/>"),
        '\x0B' => xml.push_str("<w:br/>"),
        '\x0C' => xml.push_str("<w:br w:type=\"page\"/>"),
        '\x0E' => xml.push_str("<w:br w:type=\"column\"/>"),
        '\x1E' => xml.push_str("<w:noBreakHyphen/>"),
        '\x1F' => xml.push_str("<w:softHyphen/>"),
        _ => {}
    }
}

fn emit_inline_pic_at(
    xml: &mut String,
    doc: &DocModel,
    (rpr, props): (&str, &CharProps),
    (opened, pending): (&mut bool, &mut String),
    state: &mut EmitState,
) {
    let Some(loc) = props.pic_location else {
        return;
    };
    if let Some(pic) = parse_inline_picture(&doc.data_stream, &doc.word_doc, loc) {
        close_open_run(xml, opened, pending);
        emit_inline_picture(xml, &pic, rpr, state);
    } else if let Some(rule) = parse_inline_rule(&doc.data_stream, loc) {
        close_open_run(xml, opened, pending);
        emit_inline_rule(xml, &rule, rpr);
    }
}

fn emit_float_at(
    xml: &mut String,
    doc: &DocModel,
    (cp, rpr): (u32, &str),
    (opened, pending): (&mut bool, &mut String),
    state: &mut EmitState,
    in_main_story: bool,
) {
    let anchor = if in_main_story {
        doc.main_anchors.iter().find(|a| a.cp == cp)
    } else {
        cp.checked_sub(doc.hdd_cp_base)
            .and_then(|rel| doc.hdr_anchors.iter().find(|a| a.cp == rel))
    };
    if let Some(a) = anchor {
        close_open_run(xml, opened, pending);
        emit_floating_anchor(xml, doc, a, rpr, state, in_main_story);
    }
}

fn emit_note_ref(
    xml: &mut String,
    doc: &DocModel,
    cp: u32,
    custom_mark: bool,
    (opened, pending): (&mut bool, &mut String),
    run: RunMarkup<'_>,
    is_del: bool,
) {
    let custom = if custom_mark {
        " w:customMarkFollows=\"1\""
    } else {
        ""
    };
    let tag = if let Some(f) = doc.footnotes.iter().find(|n| n.ref_cp == cp) {
        Some(format!("<w:footnoteReference{custom} w:id=\"{}\"/>", f.id))
    } else {
        doc.endnotes
            .iter()
            .find(|n| n.ref_cp == cp)
            .map(|e| format!("<w:endnoteReference{custom} w:id=\"{}\"/>", e.id))
    };
    if let Some(el) = tag {
        open_run(xml, run, opened);
        flush_text(xml, pending, is_del);
        xml.push_str(&el);
    }
}

fn emit_comment_ref(
    xml: &mut String,
    doc: &DocModel,
    cp: u32,
    opened: &mut bool,
    pending: &mut String,
    _rpr: &str,
    is_del: bool,
) {
    if let Some(c) = doc.comments.iter().find(|c| c.ref_cp == cp) {
        if *opened {
            flush_text(xml, pending, is_del);
            xml.push_str("</w:r>");
            *opened = false;
        }
        let _ = write!(xml, "<w:r><w:commentReference w:id=\"{}\"/></w:r>", c.id);
    }
}

fn flush_text(xml: &mut String, pending: &mut String, is_del: bool) {
    if pending.is_empty() {
        return;
    }
    let tag = if is_del { "w:delText" } else { "w:t" };
    let _ = write!(
        xml,
        "<{tag} xml:space=\"preserve\">{}</{tag}>",
        escaped(pending)
    );
    pending.clear();
}

/// XML 1.0 valid printable characters.
pub(crate) fn is_valid_xml_text_char(c: char) -> bool {
    let cp = u32::from(c);
    (0x20..=0xD7FF).contains(&cp) || (0xE000..=0xFFFD).contains(&cp) || cp >= 0x10000
}

/// Emits `<w:rPr>` for `props` into `xml`, resolving `[MS-DOC]` `ToggleOperand` (`0x81` invert)
/// against `inherited` from the style chain.
pub(crate) fn emit_rpr(
    xml: &mut String,
    props: &CharProps,
    fonts: &FontTable,
    styles: &StyleSheet,
    inherited: InheritedToggles,
) {
    let mut inner = String::new();
    if let Some(istd) = props.istd
        && let Some(id) = styles.style_id_of_kind(istd, crate::styles::StyleKind::Character)
    {
        let _ = write!(inner, "<w:rStyle w:val=\"{}\"/>", escaped(&id));
    }
    emit_rfonts(&mut inner, props, fonts);
    emit_rpr_toggles(&mut inner, props, inherited);
    emit_rpr_values(&mut inner, props, inherited);
    if !inner.is_empty() {
        xml.push_str("<w:rPr>");
        xml.push_str(&inner);
        xml.push_str("</w:rPr>");
    }
}

fn emit_rpr_toggles(inner: &mut String, props: &CharProps, base: InheritedToggles) {
    emit_toggle_tag(inner, "w:b", props.bold, base.has(InheritedToggles::BOLD));
    emit_toggle_tag(
        inner,
        "w:bCs",
        props.bold_bi,
        base.has(InheritedToggles::BOLD_BI),
    );
    emit_toggle_tag(
        inner,
        "w:i",
        props.italic,
        base.has(InheritedToggles::ITALIC),
    );
    emit_toggle_tag(
        inner,
        "w:iCs",
        props.italic_bi,
        base.has(InheritedToggles::ITALIC_BI),
    );
    emit_toggle_tag(
        inner,
        "w:caps",
        props.caps,
        base.has(InheritedToggles::CAPS),
    );
    emit_toggle_tag(
        inner,
        "w:smallCaps",
        props.small_caps,
        base.has(InheritedToggles::SMALL_CAPS),
    );
    emit_toggle_tag(
        inner,
        "w:strike",
        props.strike,
        base.has(InheritedToggles::STRIKE),
    );
    emit_toggle_tag(
        inner,
        "w:dstrike",
        props.dstrike,
        base.has(InheritedToggles::DSTRIKE),
    );
    emit_toggle_tag(
        inner,
        "w:vanish",
        props.vanish,
        base.has(InheritedToggles::VANISH),
    );
}

fn emit_rpr_values(inner: &mut String, props: &CharProps, base: InheritedToggles) {
    if let Some(ref color) = props.color {
        let _ = write!(inner, "<w:color w:val=\"{}\"/>", color.ooxml_value());
    }
    emit_rpr_metrics(inner, props);
    emit_rpr_decor(inner, props, base);
}

fn emit_rpr_decor(inner: &mut String, props: &CharProps, base: InheritedToggles) {
    if let Some(hl) = props.highlight {
        let _ = write!(inner, "<w:highlight w:val=\"{hl}\"/>");
    }
    if let Some(u) = props.kul.and_then(ooxml_underline) {
        let _ = write!(inner, "<w:u w:val=\"{u}\"/>");
    }
    if let Some(ref b) = props.border {
        let _ = write!(
            inner,
            "<w:bdr w:val=\"{}\" w:sz=\"{}\" w:space=\"{}\" w:color=\"{}\"/>",
            b.val, b.sz, b.space, b.color
        );
    }
    if let Some(ref shd) = props.shading {
        shd.emit_xml(inner);
    }
    emit_vert_align(inner, props.iss);
    emit_toggle_tag(inner, "w:rtl", props.rtl, base.has(InheritedToggles::RTL));
    emit_toggle_tag(inner, "w:cs", props.cs, base.has(InheritedToggles::CS));
    emit_rpr_lang(inner, props);
}

fn emit_rpr_lang(inner: &mut String, props: &CharProps) {
    let val = props.lid.and_then(lcid_to_bcp47);
    let east_asia = props.lid_fe.and_then(lcid_to_bcp47);
    let bidi = props.lid_bi.and_then(lcid_to_bcp47);
    if val.is_none() && east_asia.is_none() && bidi.is_none() {
        return;
    }
    inner.push_str("<w:lang");
    if let Some(tag) = val {
        let _ = write!(inner, " w:val=\"{tag}\"");
    }
    if let Some(tag) = east_asia {
        let _ = write!(inner, " w:eastAsia=\"{tag}\"");
    }
    if let Some(tag) = bidi {
        let _ = write!(inner, " w:bidi=\"{tag}\"");
    }
    inner.push_str("/>");
}

fn emit_rpr_metrics(inner: &mut String, props: &CharProps) {
    if let Some(sp) = props.dxa_space {
        let _ = write!(inner, "<w:spacing w:val=\"{sp}\"/>");
    }
    if let Some(w) = props.char_scale
        && w != 100
    {
        let _ = write!(inner, "<w:w w:val=\"{w}\"/>");
    }
    if let Some(kern) = props.kern {
        let _ = write!(inner, "<w:kern w:val=\"{kern}\"/>");
    }
    if let Some(pos) = props.pos_hps {
        let _ = write!(inner, "<w:position w:val=\"{pos}\"/>");
    }
    if let Some(hps) = props.hps {
        let _ = write!(inner, "<w:sz w:val=\"{hps}\"/>");
    }
    if let Some(hps_bi) = props.hps_bi {
        let _ = write!(inner, "<w:szCs w:val=\"{hps_bi}\"/>");
    }
}

fn emit_toggle_tag(xml: &mut String, tag: &str, value: Option<ToggleVal>, inherited: bool) {
    if let Some(v) = value {
        if v.resolve(inherited) {
            let _ = write!(xml, "<{tag}/>");
        } else {
            let _ = write!(xml, "<{tag} w:val=\"0\"/>");
        }
    }
}

fn emit_vert_align(inner: &mut String, iss: Option<u8>) {
    let val = match iss {
        Some(1) => "superscript",
        Some(2) => "subscript",
        _ => return,
    };
    let _ = write!(inner, "<w:vertAlign w:val=\"{val}\"/>");
}

fn emit_rfonts(xml: &mut String, props: &CharProps, fonts: &FontTable) {
    let ascii = props.ftc_ascii.and_then(|i| fonts.name(i));
    let east_asia = props.ftc_fe.and_then(|i| fonts.name(i));
    let h_ansi = props.ftc_other.and_then(|i| fonts.name(i));
    let cs = props.ftc_bi.and_then(|i| fonts.name(i));
    let hint = props.font_hint.and_then(ooxml_font_hint);
    if ascii.is_none() && east_asia.is_none() && h_ansi.is_none() && cs.is_none() && hint.is_none()
    {
        return;
    }
    xml.push_str("<w:rFonts");
    if let Some(h) = hint {
        let _ = write!(xml, " w:hint=\"{h}\"");
    }
    if let Some(name) = ascii {
        let _ = write!(xml, " w:ascii=\"{}\"", escaped(name));
    }
    if let Some(name) = h_ansi {
        let _ = write!(xml, " w:hAnsi=\"{}\"", escaped(name));
    }
    if let Some(name) = east_asia {
        let _ = write!(xml, " w:eastAsia=\"{}\"", escaped(name));
    }
    if let Some(name) = cs {
        let _ = write!(xml, " w:cs=\"{}\"", escaped(name));
    }
    xml.push_str("/>");
}
