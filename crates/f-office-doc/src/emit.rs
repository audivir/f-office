//! Emits a valid in-memory OOXML `.docx` ZIP package from parsed `[MS-DOC]` structures.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use f_office_xml::escaped;
use zip::CompressionMethod;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::Error;
use crate::fkp::{ChpxTable, PapxTable, SectionRange};
use crate::fonts::{FontTable, ooxml_family};
use crate::piece::{PieceChar, PieceTable};
use crate::sprm::{
    CharProps, LineSpacing, ParaProps, SectProps, ooxml_jc, ooxml_sect_type, ooxml_underline,
};
use crate::styles::{StyleKind, StyleSheet, make_style_id};

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

const CONTENT_TYPES_XML: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
    "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">",
    "<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>",
    "<Default Extension=\"xml\" ContentType=\"application/xml\"/>",
    "<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>",
    "<Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>",
    "<Override PartName=\"/word/fontTable.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml\"/>",
    "<Override PartName=\"/word/settings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml\"/>",
    "</Types>"
);

const ROOT_RELS_XML: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
    "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>",
    "</Relationships>"
);

const DOC_RELS_XML: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
    "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
    "<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/fontTable\" Target=\"fontTable.xml\"/>",
    "<Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings\" Target=\"settings.xml\"/>",
    "</Relationships>"
);

const SETTINGS_XML: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
    "<w:settings xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
    "<w:defaultTabStop w:val=\"720\"/>",
    "<w:compat>",
    "<w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"11\"/>",
    "</w:compat>",
    "</w:settings>"
);

/// Parsed `[MS-DOC]` model ready to emit as an OOXML `.docx` archive.
pub(crate) struct DocModel {
    pub(crate) chars: Vec<PieceChar>,
    pub(crate) pieces: PieceTable,
    pub(crate) fonts: FontTable,
    pub(crate) styles: StyleSheet,
    pub(crate) chpx: ChpxTable,
    pub(crate) papx: PapxTable,
    pub(crate) sections: Vec<SectionRange>,
}

/// Emits a complete, valid `.docx` ZIP package in memory.
pub(crate) fn emit_docx(doc: &DocModel) -> Result<Vec<u8>, Error> {
    let document_xml = build_document_xml(doc);
    let styles_xml = build_styles_xml(&doc.styles, &doc.fonts);
    let font_table_xml = build_font_table_xml(&doc.fonts);

    let mut buf = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(&mut buf);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    write_part(&mut zip, opts, "[Content_Types].xml", CONTENT_TYPES_XML)?;
    write_part(&mut zip, opts, "_rels/.rels", ROOT_RELS_XML)?;
    write_part(&mut zip, opts, "word/_rels/document.xml.rels", DOC_RELS_XML)?;
    write_part(&mut zip, opts, "word/document.xml", &document_xml)?;
    write_part(&mut zip, opts, "word/styles.xml", &styles_xml)?;
    write_part(&mut zip, opts, "word/fontTable.xml", &font_table_xml)?;
    write_part(&mut zip, opts, "word/settings.xml", SETTINGS_XML)?;

    zip.finish().map_err(|e| Error::Zip(e.to_string()))?;
    Ok(buf.into_inner())
}

fn write_part(
    zip: &mut ZipWriter<&mut Cursor<Vec<u8>>>,
    opts: SimpleFileOptions,
    name: &str,
    xml: &str,
) -> Result<(), Error> {
    zip.start_file(name, opts)
        .map_err(|e| Error::Zip(e.to_string()))?;
    zip.write_all(xml.as_bytes())
        .map_err(|e| Error::Zip(e.to_string()))?;
    Ok(())
}

fn build_document_xml(doc: &DocModel) -> String {
    let mut xml = String::with_capacity(doc.chars.len().saturating_mul(2) + 512);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    let _ = write!(
        xml,
        "<w:document xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\"><w:body>"
    );

    let paras = split_paragraphs(&doc.chars, &doc.sections);
    for para in &paras {
        emit_paragraph(&mut xml, doc, para);
    }
    if paras.is_empty() {
        xml.push_str("<w:p/>");
    }

    let final_sect = doc
        .sections
        .last()
        .map(|s| &s.props)
        .cloned()
        .unwrap_or_default();
    emit_sect_pr(&mut xml, &final_sect, false);
    xml.push_str("</w:body></w:document>");
    xml
}

/// One paragraph slice within `doc.chars`, plus an optional section break owned by its terminator.
struct ParaSlice<'a> {
    body: &'a [PieceChar],
    mark: Option<PieceChar>,
    ends_section: Option<&'a SectProps>,
}

fn split_paragraphs<'a>(
    chars: &'a [PieceChar],
    sections: &'a [SectionRange],
) -> Vec<ParaSlice<'a>> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let total_sections = sections.len();

    for (idx, pc) in chars.iter().enumerate() {
        let is_para_end = pc.ch == '\r';
        let is_sect_break = pc.ch == '\x0C' && section_break_at(sections, pc.cp).is_some();
        if is_para_end || is_sect_break {
            let ends_section = if is_sect_break {
                section_break_at(sections, pc.cp)
                    .filter(|&(si, _)| si + 1 < total_sections)
                    .map(|(_, props)| props)
            } else {
                None
            };
            out.push(ParaSlice {
                body: chars.get(start..idx).unwrap_or(&[]),
                mark: Some(*pc),
                ends_section,
            });
            start = idx + 1;
        }
    }

    if start < chars.len() {
        out.push(ParaSlice {
            body: chars.get(start..).unwrap_or(&[]),
            mark: None,
            ends_section: None,
        });
    }
    out
}

fn section_break_at(sections: &[SectionRange], cp: u32) -> Option<(usize, &SectProps)> {
    sections
        .iter()
        .enumerate()
        .find(|(_, s)| s.cp_end == cp + 1)
        .map(|(i, s)| (i, &s.props))
}

fn emit_paragraph(xml: &mut String, doc: &DocModel, para: &ParaSlice<'_>) {
    let p_props = if let Some(mark) = para.mark {
        let p_grp = doc.pieces.piece_grpprl(mark.piece_idx);
        doc.papx.props_at(mark.fc, p_grp)
    } else {
        ParaProps::default()
    };

    xml.push_str("<w:p>");
    emit_ppr(xml, &p_props, &doc.styles, para.ends_section);
    emit_runs(xml, doc, para.body);
    xml.push_str("</w:p>");
}

fn emit_runs(xml: &mut String, doc: &DocModel, body: &[PieceChar]) {
    if body.is_empty() {
        return;
    }
    let mut cur_props: Option<CharProps> = None;
    let mut run_chars: Vec<char> = Vec::new();

    for &pc in body {
        let p_grp = doc.pieces.piece_grpprl(pc.piece_idx);
        let props = doc.chpx.props_at(pc.fc, p_grp);
        if cur_props.as_ref() != Some(&props) {
            if let Some(prev) = cur_props.take() {
                flush_run(xml, &prev, &run_chars, &doc.fonts, &doc.styles);
                run_chars.clear();
            }
            cur_props = Some(props);
        }
        run_chars.push(pc.ch);
    }
    if let Some(last) = cur_props {
        flush_run(xml, &last, &run_chars, &doc.fonts, &doc.styles);
    }
}

fn flush_run(
    xml: &mut String,
    props: &CharProps,
    chars: &[char],
    fonts: &FontTable,
    styles: &StyleSheet,
) {
    let mut pending = String::new();
    let mut has_output = false;
    let mut rpr_buf = String::new();
    emit_rpr(&mut rpr_buf, props, fonts, styles);

    let start_run = |xml: &mut String, has_out: &mut bool, rpr: &str| {
        if !*has_out {
            xml.push_str("<w:r>");
            xml.push_str(rpr);
            *has_out = true;
        }
    };

    for &ch in chars {
        match ch {
            '\t' => {
                start_run(xml, &mut has_output, &rpr_buf);
                flush_text_segment(xml, &mut pending);
                xml.push_str("<w:tab/>");
            }
            '\x0B' => {
                start_run(xml, &mut has_output, &rpr_buf);
                flush_text_segment(xml, &mut pending);
                xml.push_str("<w:br/>");
            }
            '\x0C' => {
                start_run(xml, &mut has_output, &rpr_buf);
                flush_text_segment(xml, &mut pending);
                xml.push_str("<w:br w:type=\"page\"/>");
            }
            c if is_valid_xml_text_char(c) => {
                pending.push(c);
            }
            _ => {}
        }
    }
    if !pending.is_empty() {
        start_run(xml, &mut has_output, &rpr_buf);
        flush_text_segment(xml, &mut pending);
    }
    if has_output {
        xml.push_str("</w:r>");
    }
}

fn flush_text_segment(xml: &mut String, pending: &mut String) {
    if pending.is_empty() {
        return;
    }
    xml.push_str("<w:t xml:space=\"preserve\">");
    xml.push_str(&escaped(pending));
    xml.push_str("</w:t>");
    pending.clear();
}

/// XML 1.0 valid printable characters (excludes legacy Word control markers like 0x07/0x13/0x14/0x15).
fn is_valid_xml_text_char(c: char) -> bool {
    let cp = u32::from(c);
    (0x20..=0xD7FF).contains(&cp) || (0xE000..=0xFFFD).contains(&cp) || cp >= 0x10000
}

fn emit_ppr(
    xml: &mut String,
    props: &ParaProps,
    styles: &StyleSheet,
    sect_break: Option<&SectProps>,
) {
    let mut inner = String::new();
    if props.istd != 0
        && let Some(id) = styles.style_id(props.istd)
    {
        let _ = write!(inner, "<w:pStyle w:val=\"{}\"/>", escaped(&id));
    }
    emit_ppr_flags(&mut inner, props);
    emit_spacing(
        &mut inner,
        props.dya_before,
        props.dya_after,
        props.line_spacing,
    );
    emit_indent(&mut inner, props.dxa_left, props.dxa_right, props.dxa_left1);
    if let Some(jc) = props.jc.and_then(ooxml_jc) {
        let _ = write!(inner, "<w:jc w:val=\"{jc}\"/>");
    }
    if let Some(lvl) = props.outline_lvl
        && lvl < 9
    {
        let _ = write!(inner, "<w:outlineLvl w:val=\"{lvl}\"/>");
    }
    if let Some(sect) = sect_break {
        emit_sect_pr(&mut inner, sect, true);
    }
    if !inner.is_empty() {
        xml.push_str("<w:pPr>");
        xml.push_str(&inner);
        xml.push_str("</w:pPr>");
    }
}

fn emit_ppr_flags(inner: &mut String, props: &ParaProps) {
    if props.keep_next == Some(true) {
        inner.push_str("<w:keepNext/>");
    }
    if props.keep_lines == Some(true) {
        inner.push_str("<w:keepLines/>");
    }
    if props.page_break_before == Some(true) {
        inner.push_str("<w:pageBreakBefore/>");
    }
    if let Some(wc) = props.widow_control {
        let _ = write!(inner, "<w:widowControl w:val=\"{}\"/>", u8::from(wc));
    }
    if props.bidi == Some(true) {
        inner.push_str("<w:bidi/>");
    }
}

fn emit_spacing(
    xml: &mut String,
    before: Option<u16>,
    after: Option<u16>,
    line: Option<LineSpacing>,
) {
    if before.is_none() && after.is_none() && line.is_none() {
        return;
    }
    xml.push_str("<w:spacing");
    if let Some(b) = before {
        let _ = write!(xml, " w:before=\"{b}\"");
    }
    if let Some(a) = after {
        let _ = write!(xml, " w:after=\"{a}\"");
    }
    if let Some(ls) = line {
        if ls.mult_linespace {
            let val = ls.dya_line.max(0);
            let _ = write!(xml, " w:line=\"{val}\" w:lineRule=\"auto\"");
        } else if ls.dya_line < 0 {
            let val = ls.dya_line.unsigned_abs();
            let _ = write!(xml, " w:line=\"{val}\" w:lineRule=\"exact\"");
        } else {
            let _ = write!(xml, " w:line=\"{}\" w:lineRule=\"atLeast\"", ls.dya_line);
        }
    }
    xml.push_str("/>");
}

fn emit_indent(xml: &mut String, left: Option<i16>, right: Option<i16>, left1: Option<i16>) {
    if left.is_none() && right.is_none() && left1.is_none() {
        return;
    }
    xml.push_str("<w:ind");
    if let Some(l) = left {
        let _ = write!(xml, " w:left=\"{l}\"");
    }
    if let Some(r) = right {
        let _ = write!(xml, " w:right=\"{r}\"");
    }
    if let Some(f) = left1 {
        if f < 0 {
            let _ = write!(xml, " w:hanging=\"{}\"", f.unsigned_abs());
        } else {
            let _ = write!(xml, " w:firstLine=\"{f}\"");
        }
    }
    xml.push_str("/>");
}

fn emit_rpr(xml: &mut String, props: &CharProps, fonts: &FontTable, styles: &StyleSheet) {
    let mut inner = String::new();
    if let Some(istd) = props.istd
        && let Some(id) = styles.style_id(istd)
    {
        let _ = write!(inner, "<w:rStyle w:val=\"{}\"/>", escaped(&id));
    }
    emit_rfonts(&mut inner, props, fonts);
    emit_rpr_toggles(&mut inner, props);
    emit_rpr_values(&mut inner, props);
    if !inner.is_empty() {
        xml.push_str("<w:rPr>");
        xml.push_str(&inner);
        xml.push_str("</w:rPr>");
    }
}

fn emit_rpr_toggles(inner: &mut String, props: &CharProps) {
    emit_bool_tag(inner, "w:b", props.bold);
    emit_bool_tag(inner, "w:i", props.italic);
    emit_bool_tag(inner, "w:caps", props.caps);
    emit_bool_tag(inner, "w:smallCaps", props.small_caps);
    emit_bool_tag(inner, "w:strike", props.strike);
    emit_bool_tag(inner, "w:dstrike", props.dstrike);
    emit_bool_tag(inner, "w:vanish", props.vanish);
}

fn emit_rpr_values(inner: &mut String, props: &CharProps) {
    if let Some(ref rgb) = props.color_rgb {
        let _ = write!(inner, "<w:color w:val=\"{rgb}\"/>");
    }
    if let Some(sp) = props.dxa_space {
        let _ = write!(inner, "<w:spacing w:val=\"{sp}\"/>");
    }
    if let Some(hps) = props.hps {
        let _ = write!(inner, "<w:sz w:val=\"{hps}\"/>");
    }
    if let Some(hps_bi) = props.hps_bi {
        let _ = write!(inner, "<w:szCs w:val=\"{hps_bi}\"/>");
    }
    if let Some(hl) = props.highlight {
        let _ = write!(inner, "<w:highlight w:val=\"{hl}\"/>");
    }
    if let Some(u) = props.kul.and_then(ooxml_underline) {
        let _ = write!(inner, "<w:u w:val=\"{u}\"/>");
    }
    emit_vert_align(inner, props.iss);
    if props.rtl == Some(true) {
        inner.push_str("<w:rtl/>");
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
    let h_ansi = props.ftc_other.and_then(|i| fonts.name(i)).or(ascii);
    let cs = props.ftc_bi.and_then(|i| fonts.name(i));
    if ascii.is_none() && east_asia.is_none() && h_ansi.is_none() && cs.is_none() {
        return;
    }
    xml.push_str("<w:rFonts");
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

fn emit_bool_tag(xml: &mut String, tag: &str, value: Option<bool>) {
    match value {
        Some(true) => {
            let _ = write!(xml, "<{tag}/>");
        }
        Some(false) => {
            let _ = write!(xml, "<{tag} w:val=\"0\"/>");
        }
        None => {}
    }
}

fn emit_sect_pr(xml: &mut String, sect: &SectProps, include_break_type: bool) {
    xml.push_str("<w:sectPr>");
    if include_break_type {
        let _ = write!(
            xml,
            "<w:type w:val=\"{}\"/>",
            ooxml_sect_type(sect.break_code)
        );
    }
    if sect.orientation == 2 {
        let _ = write!(
            xml,
            "<w:pgSz w:w=\"{}\" w:h=\"{}\" w:orient=\"landscape\"/>",
            sect.xa_page, sect.ya_page
        );
    } else {
        let _ = write!(
            xml,
            "<w:pgSz w:w=\"{}\" w:h=\"{}\"/>",
            sect.xa_page, sect.ya_page
        );
    }
    let top = sect.dya_top.unsigned_abs();
    let bottom = sect.dya_bottom.unsigned_abs();
    let _ = write!(
        xml,
        "<w:pgMar w:top=\"{top}\" w:right=\"{}\" w:bottom=\"{bottom}\" w:left=\"{}\" w:header=\"{}\" w:footer=\"{}\" w:gutter=\"{}\"/>",
        sect.dxa_right, sect.dxa_left, sect.dya_hdr_top, sect.dya_hdr_bottom, sect.dza_gutter
    );
    if sect.col_count > 1 {
        let _ = write!(
            xml,
            "<w:cols w:num=\"{}\" w:space=\"{}\"/>",
            sect.col_count, sect.col_space
        );
    } else {
        let _ = write!(xml, "<w:cols w:space=\"{}\"/>", sect.col_space);
    }
    xml.push_str("</w:sectPr>");
}

fn build_styles_xml(styles: &StyleSheet, fonts: &FontTable) -> String {
    let mut xml = String::with_capacity(2048);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    let _ = write!(xml, "<w:styles xmlns:w=\"{W_NS}\">");

    let def_ascii = styles
        .default_ftc_ascii
        .and_then(|i| fonts.name(i))
        .unwrap_or("Times New Roman");
    let def_hansi = styles
        .default_ftc_other
        .and_then(|i| fonts.name(i))
        .unwrap_or(def_ascii);
    let def_ea = styles
        .default_ftc_fe
        .and_then(|i| fonts.name(i))
        .unwrap_or(def_ascii);

    let _ = write!(
        xml,
        "<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"{}\" w:hAnsi=\"{}\" w:eastAsia=\"{}\" w:cs=\"{}\"/><w:sz w:val=\"20\"/><w:szCs w:val=\"20\"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults>",
        escaped(def_ascii),
        escaped(def_hansi),
        escaped(def_ea),
        escaped(def_ascii)
    );

    let mut wrote_normal = false;
    for style in styles.iter() {
        if style.istd == 0 && style.kind == StyleKind::Paragraph {
            wrote_normal = true;
        }
        emit_single_style(&mut xml, style, styles, fonts);
    }

    if !wrote_normal {
        xml.push_str(
            "<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/></w:style>",
        );
    }

    xml.push_str("</w:styles>");
    xml
}

fn emit_single_style(
    xml: &mut String,
    style: &crate::styles::StyleDef,
    styles: &StyleSheet,
    fonts: &FontTable,
) {
    let id = make_style_id(style.istd, &style.name);
    let is_default_para = style.istd == 0 && style.kind == StyleKind::Paragraph;
    let kind_str = match style.kind {
        StyleKind::Paragraph => "paragraph",
        StyleKind::Character => "character",
    };
    let default_attr = if is_default_para {
        " w:default=\"1\""
    } else {
        ""
    };
    let _ = write!(
        xml,
        "<w:style w:type=\"{kind_str}\"{default_attr} w:styleId=\"{}\"><w:name w:val=\"{}\"/>",
        escaped(&id),
        escaped(&style.name)
    );
    if let Some(base) = style.based_on
        && let Some(base_id) = styles.style_id(base)
    {
        let _ = write!(xml, "<w:basedOn w:val=\"{}\"/>", escaped(&base_id));
    }
    if let Some(next) = style.next
        && let Some(next_id) = styles.style_id(next)
    {
        let _ = write!(xml, "<w:next w:val=\"{}\"/>", escaped(&next_id));
    }
    if style.kind == StyleKind::Paragraph {
        let mut ppr = style.para.clone();
        ppr.istd = 0;
        emit_ppr(xml, &ppr, styles, None);
    }
    let mut rpr = style.char_props.clone();
    rpr.istd = None;
    emit_rpr(xml, &rpr, fonts, styles);
    xml.push_str("</w:style>");
}

fn build_font_table_xml(fonts: &FontTable) -> String {
    let mut xml = String::with_capacity(512);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    let _ = write!(xml, "<w:fonts xmlns:w=\"{W_NS}\">");
    for entry in fonts.entries() {
        let _ = write!(xml, "<w:font w:name=\"{}\">", escaped(&entry.name));
        if let Some(ref alt) = entry.alt_name {
            let _ = write!(xml, "<w:altName w:val=\"{}\"/>", escaped(alt));
        }
        let _ = write!(xml, "<w:charset w:val=\"{:02X}\"/>", entry.charset);
        let _ = write!(xml, "<w:family w:val=\"{}\"/>", ooxml_family(entry.family));
        xml.push_str("</w:font>");
    }
    xml.push_str("</w:fonts>");
    xml
}
