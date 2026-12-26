//! Emits a valid in-memory OOXML `.docx` ZIP package from parsed `[MS-DOC]` structures.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use f_office_xml::escaped;
use zip::CompressionMethod;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::Error;
use crate::dop::DocProps;
use crate::emit_drawing::emit_inline_drawing;
use crate::emit_inline::{emit_inline_body, emit_rpr};
use crate::emit_table::{emit_border, emit_style_tbl_pr, emit_table_at_depth};
use crate::fkp::{ChpxTable, PapxTable, SectionRange};
use crate::fonts::{FontTable, ooxml_family, ooxml_pitch};
use crate::lists::{AbstractList, ListLevel, NumberingTable, ooxml_list_suff, ooxml_num_fmt};
use crate::odraw::{
    BlipData, DrawingStore, FloatAnchor, InlinePicture, TextboxStory, parse_inline_picture,
};
use crate::piece::{PieceChar, PieceTable};
use crate::sprm::{
    CharProps, FrameProps, LineSpacing, ParaBorders, ParaProps, PosCoord, SectProps, TabStop,
    decode_abs_pos, ooxml_doc_grid_type, ooxml_jc, ooxml_pgn_fmt, ooxml_sect_type, ooxml_sect_vjc,
    ooxml_text_alignment,
};
use crate::stories::{BookmarkEntry, CommentEntry, HeaderFooterKind, HeaderFooterStory, NoteEntry};
use crate::styles::{InheritedToggles, StyleDef, StyleKind, StyleSheet, make_style_id};
use crate::table::CellBorders;
use crate::text_objects::TextObjects;

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL_BASE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
/// The declaration of the namespace of the mark `to:start="1"` that a conversion whose runs keep
/// Word's text objects leaves on each run that starts one. It is F-Office's own, so the root
/// also names it ignorable: a consumer that saves the part and gives it to Word, which does not
/// know it, keeps a part that Word opens.
const TEXT_OBJECT_NAMESPACE: &str = concat!(
    " xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\"",
    " xmlns:to=\"urn:f-office:text-object\" mc:Ignorable=\"to\""
);

const ROOT_RELS_XML: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
    "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>",
    "</Relationships>"
);

/// Parsed `[MS-DOC]` model ready to emit as an OOXML `.docx` archive.
pub(crate) struct DocModel {
    pub(crate) fib_version: u16,
    pub(crate) word_doc: Vec<u8>,
    pub(crate) data_stream: Vec<u8>,
    pub(crate) chars: Vec<PieceChar>,
    pub(crate) pieces: PieceTable,
    pub(crate) fonts: FontTable,
    pub(crate) styles: StyleSheet,
    pub(crate) chpx: ChpxTable,
    pub(crate) papx: PapxTable,
    pub(crate) sections: Vec<SectionRange>,
    pub(crate) numbering: NumberingTable,
    pub(crate) headers_footers: Vec<HeaderFooterStory>,
    pub(crate) footnotes: Vec<NoteEntry>,
    pub(crate) endnotes: Vec<NoteEntry>,
    pub(crate) comments: Vec<CommentEntry>,
    pub(crate) bookmarks: Vec<BookmarkEntry>,
    pub(crate) bookmark_cps: Vec<u32>,
    pub(crate) field_types: Vec<(u32, u8)>,
    pub(crate) rmark_authors: Vec<String>,
    pub(crate) dop: DocProps,
    pub(crate) drawings: DrawingStore,
    pub(crate) main_anchors: Vec<FloatAnchor>,
    pub(crate) hdr_anchors: Vec<FloatAnchor>,
    pub(crate) hdd_cp_base: u32,
    pub(crate) textboxes: Vec<TextboxStory>,
    pub(crate) hdr_textboxes: Vec<TextboxStory>,
    /// Where Word starts text objects in the text when it lays the file out, for a conversion
    /// whose runs keep them (`crate::to_docx_for_layout`); none for a plain conversion.
    pub(crate) text_objects: Option<TextObjects>,
}

impl DocModel {
    /// Whether Word starts a text object at the character `at` when it lays the file out, on a
    /// conversion whose runs keep the text objects.
    pub(crate) fn starts_text_object(&self, at: PieceChar) -> bool {
        self.text_objects
            .as_ref()
            .is_some_and(|objects| objects.starts_at(&self.chpx, at))
    }

    /// The namespace declaration that a part's root element carries on a conversion whose runs
    /// keep the text objects, for the mark of each run that starts one.
    pub(crate) const fn text_object_namespace(&self) -> &'static str {
        if self.text_objects.is_some() {
            TEXT_OBJECT_NAMESPACE
        } else {
            ""
        }
    }
    /// Looks up the `[MS-DOC]` numeric field type (`flt`) for a `0x13` field-begin `CP`.
    pub(crate) fn field_type_at(&self, cp: u32) -> Option<u8> {
        self.field_types
            .binary_search_by_key(&cp, |&(c, _)| c)
            .ok()
            .and_then(|idx| self.field_types.get(idx).map(|&(_, flt)| flt))
    }
}

/// One paragraph slice within a story, together with resolved `ParaProps` and raw `grpprl`.
pub(crate) struct ParaEntry<'a> {
    pub(crate) body: &'a [PieceChar],
    pub(crate) end_cp: Option<u32>,
    pub(crate) mark_rpr: Option<CharProps>,
    pub(crate) props: ParaProps,
    pub(crate) raw_grpprl: Vec<u8>,
    pub(crate) is_cell_mark: bool,
    pub(crate) ends_section: Option<(usize, &'a SectProps)>,
}

/// Mutable state shared across part emission (relationship IDs, media, revision/drawing IDs).
pub(crate) struct EmitState {
    next_rid: usize,
    next_rev_id: usize,
    next_doc_pr: usize,
    next_media_id: usize,
    doc_rels: Vec<DocRel>,
    part_rels: Option<Vec<DocRel>>,
    media_files: Vec<(String, Vec<u8>)>,
    media_defaults: Vec<(&'static str, &'static str)>,
    content_overrides: Vec<(String, &'static str)>,
    sect_hf_refs: Vec<SectionHfRef>,
    /// Active cross-paragraph field nesting stack: `(in_result, pending_begin_cp_for_keyword)`.
    pub(crate) field_stack: Vec<(bool, Option<u32>)>,
    /// Active note-story reference mark (`<w:footnoteRef/>` or `<w:endnoteRef/>`) for `\x02`.
    pub(crate) note_ref_tag: Option<&'static str>,
    /// Suppresses duplicated paragraph `<w:framePr>` inside a floating table (`<w:tblpPr>`).
    pub(crate) suppress_frame_pr: bool,
    /// The VML shape types written in the part being built, by their numbers.
    shape_types: Vec<u16>,
}

struct DocRel {
    id: String,
    rel_type: String,
    target: String,
    external: bool,
}

struct SectionHfRef {
    section_idx: usize,
    kind: HeaderFooterKind,
    rid: String,
}

impl EmitState {
    fn new() -> Self {
        let mut s = Self {
            next_rid: 1,
            next_rev_id: 0,
            next_doc_pr: 1,
            next_media_id: 1,
            doc_rels: Vec::new(),
            part_rels: None,
            media_files: Vec::new(),
            media_defaults: Vec::new(),
            content_overrides: vec![
                (
                    "/word/document.xml".to_owned(),
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
                ),
                (
                    "/word/styles.xml".to_owned(),
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml",
                ),
                (
                    "/word/fontTable.xml".to_owned(),
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml",
                ),
                (
                    "/word/settings.xml".to_owned(),
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml",
                ),
            ],
            sect_hf_refs: Vec::new(),
            field_stack: Vec::new(),
            note_ref_tag: None,
            suppress_frame_pr: false,
            shape_types: Vec::new(),
        };
        s.add_internal_rel("styles", "styles.xml");
        s.add_internal_rel("fontTable", "fontTable.xml");
        s.add_internal_rel("settings", "settings.xml");
        s
    }

    fn alloc_rid(&mut self) -> String {
        let id = format!("rId{}", self.next_rid);
        self.next_rid += 1;
        id
    }

    fn push_active_rel(&mut self, rel: DocRel) {
        if let Some(ref mut part) = self.part_rels {
            part.push(rel);
        } else {
            self.doc_rels.push(rel);
        }
    }

    fn add_internal_rel(&mut self, rel_kind: &str, target: &str) -> String {
        let id = self.alloc_rid();
        self.doc_rels.push(DocRel {
            id: id.clone(),
            rel_type: format!("{REL_BASE}/{rel_kind}"),
            target: target.to_owned(),
            external: false,
        });
        id
    }

    /// Registers an image payload in `word/media/imageN.<ext>` and returns its relationship ID.
    pub(crate) fn add_media(&mut self, blip: &BlipData) -> String {
        let ext = blip.kind.ext();
        let ct = blip.kind.content_type();
        if !self.media_defaults.iter().any(|&(e, _)| e == ext) {
            self.media_defaults.push((ext, ct));
        }
        let num = self.next_media_id;
        self.next_media_id += 1;
        let rel_target = format!("media/image{num}.{ext}");
        self.media_files
            .push((format!("word/{rel_target}"), blip.bytes.clone()));
        let id = self.alloc_rid();
        self.push_active_rel(DocRel {
            id: id.clone(),
            rel_type: format!("{REL_BASE}/image"),
            target: rel_target,
            external: false,
        });
        id
    }

    /// Allocates the next unique positive `wp:docPr/@id`.
    pub(crate) fn next_doc_pr_id(&mut self) -> usize {
        let id = self.next_doc_pr;
        self.next_doc_pr += 1;
        id
    }

    /// Registers an external hyperlink relationship in `word/_rels/document.xml.rels`.
    pub(crate) fn add_hyperlink(&mut self, url: &str) -> String {
        let id = self.alloc_rid();
        self.push_active_rel(DocRel {
            id: id.clone(),
            rel_type: format!("{REL_BASE}/hyperlink"),
            target: url.to_owned(),
            external: true,
        });
        id
    }

    /// Starts a new part, in which no VML shape type is written yet.
    fn begin_part(&mut self) {
        self.shape_types.clear();
    }

    /// Whether the VML shape type `spt` is not yet written in the part being built; it counts as
    /// written from then on.
    pub(crate) fn first_shape_type_in_part(&mut self, spt: u16) -> bool {
        if self.shape_types.contains(&spt) {
            return false;
        }
        self.shape_types.push(spt);
        true
    }

    /// Allocates the next monotonically increasing `w:id` for `w:ins` / `w:del`.
    pub(crate) fn next_revision_id(&mut self) -> usize {
        let id = self.next_rev_id;
        self.next_rev_id += 1;
        id
    }
}

/// Emits a complete, valid `.docx` ZIP package in memory.
pub(crate) fn emit_docx(doc: &DocModel) -> Result<Vec<u8>, Error> {
    let mut state = EmitState::new();
    let mut extra_parts: Vec<(String, String)> = Vec::new();

    if !doc.numbering.is_empty() {
        state.add_internal_rel("numbering", "numbering.xml");
        state.content_overrides.push((
            "/word/numbering.xml".to_owned(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml",
        ));
        state.part_rels = Some(Vec::new());
        state.begin_part();
        let num_xml = build_numbering_xml(doc, &mut state);
        if let Some(rels) = state.part_rels.take()
            && !rels.is_empty()
        {
            extra_parts.push((
                "word/_rels/numbering.xml.rels".to_owned(),
                build_rels_xml(&rels),
            ));
        }
        extra_parts.push(("word/numbering.xml".to_owned(), num_xml));
    }

    emit_header_footer_parts(doc, &mut state, &mut extra_parts)?;
    emit_note_parts(doc, &mut state, &mut extra_parts)?;
    emit_comment_part(doc, &mut state, &mut extra_parts)?;

    state.begin_part();
    let document_xml = build_document_xml(doc, &mut state);
    let styles_xml = build_styles_xml(&doc.styles, &doc.fonts, &doc.numbering);
    let font_table_xml = build_font_table_xml(&doc.fonts);
    let settings_xml = doc.dop.emit_settings_xml();
    let content_types_xml = build_content_types_xml(&state);
    let doc_rels_xml = build_rels_xml(&state.doc_rels);

    let mut buf = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(&mut buf);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    write_part(&mut zip, opts, "[Content_Types].xml", &content_types_xml)?;
    write_part(&mut zip, opts, "_rels/.rels", ROOT_RELS_XML)?;
    write_part(
        &mut zip,
        opts,
        "word/_rels/document.xml.rels",
        &doc_rels_xml,
    )?;
    write_part(&mut zip, opts, "word/document.xml", &document_xml)?;
    write_part(&mut zip, opts, "word/styles.xml", &styles_xml)?;
    write_part(&mut zip, opts, "word/fontTable.xml", &font_table_xml)?;
    write_part(&mut zip, opts, "word/settings.xml", &settings_xml)?;
    for (name, xml) in &extra_parts {
        write_part(&mut zip, opts, name, xml)?;
    }
    for (name, bytes) in &state.media_files {
        write_binary_part(&mut zip, opts, name, bytes)?;
    }

    zip.finish().map_err(|e| Error::Zip(e.to_string()))?;
    Ok(buf.into_inner())
}

fn emit_header_footer_parts(
    doc: &DocModel,
    state: &mut EmitState,
    extra_parts: &mut Vec<(String, String)>,
) -> Result<(), Error> {
    let mut hdr_n = 0usize;
    let mut ftr_n = 0usize;
    for story in &doc.headers_footers {
        let mut chars = doc
            .pieces
            .extract_range(&doc.word_doc, story.cp_start, story.cp_end)?;
        // Per [MS-DOC] section 2.4.3, each non-empty `PlcfHdd` story ends with an extra `\r`
        // story terminator after the final paragraph mark; strip it so no bogus blank paragraph
        // is added to the header or footer.
        if chars.len() >= 2
            && chars.last().is_some_and(|pc| pc.ch == '\r')
            && chars.get(chars.len() - 2).is_some_and(|pc| pc.ch == '\r')
        {
            chars.pop();
        }
        let (part, rel_kind, ct, root_tag) = if story.kind.is_header() {
            hdr_n += 1;
            (
                format!("header{hdr_n}.xml"),
                "header",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml",
                "w:hdr",
            )
        } else {
            ftr_n += 1;
            (
                format!("footer{ftr_n}.xml"),
                "footer",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml",
                "w:ftr",
            )
        };
        let rid = state.add_internal_rel(rel_kind, &part);
        state.content_overrides.push((format!("/word/{part}"), ct));
        state.sect_hf_refs.push(SectionHfRef {
            section_idx: story.section_idx,
            kind: story.kind,
            rid,
        });
        state.part_rels = Some(Vec::new());
        state.begin_part();
        let xml = build_story_part_xml(doc, &chars, root_tag, state);
        if let Some(rels) = state.part_rels.take()
            && !rels.is_empty()
        {
            extra_parts.push((format!("word/_rels/{part}.rels"), build_rels_xml(&rels)));
        }
        extra_parts.push((format!("word/{part}"), xml));
    }
    Ok(())
}

fn emit_note_parts(
    doc: &DocModel,
    state: &mut EmitState,
    extra_parts: &mut Vec<(String, String)>,
) -> Result<(), Error> {
    if !doc.footnotes.is_empty() {
        state.add_internal_rel("footnotes", "footnotes.xml");
        state.content_overrides.push((
            "/word/footnotes.xml".to_owned(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml",
        ));
        state.begin_part();
        let xml = build_notes_xml(doc, &doc.footnotes, ("w:footnotes", "w:footnote"), state)?;
        extra_parts.push(("word/footnotes.xml".to_owned(), xml));
    }
    if !doc.endnotes.is_empty() {
        state.add_internal_rel("endnotes", "endnotes.xml");
        state.content_overrides.push((
            "/word/endnotes.xml".to_owned(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml",
        ));
        state.begin_part();
        let xml = build_notes_xml(doc, &doc.endnotes, ("w:endnotes", "w:endnote"), state)?;
        extra_parts.push(("word/endnotes.xml".to_owned(), xml));
    }
    Ok(())
}

fn emit_comment_part(
    doc: &DocModel,
    state: &mut EmitState,
    extra_parts: &mut Vec<(String, String)>,
) -> Result<(), Error> {
    if doc.comments.is_empty() {
        return Ok(());
    }
    state.add_internal_rel("comments", "comments.xml");
    state.content_overrides.push((
        "/word/comments.xml".to_owned(),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml",
    ));
    state.begin_part();
    let xml = build_comments_xml(doc, &doc.comments, state)?;
    extra_parts.push(("word/comments.xml".to_owned(), xml));
    Ok(())
}

fn write_part(
    zip: &mut ZipWriter<&mut Cursor<Vec<u8>>>,
    opts: SimpleFileOptions,
    name: &str,
    xml: &str,
) -> Result<(), Error> {
    write_binary_part(zip, opts, name, xml.as_bytes())
}

fn write_binary_part(
    zip: &mut ZipWriter<&mut Cursor<Vec<u8>>>,
    opts: SimpleFileOptions,
    name: &str,
    bytes: &[u8],
) -> Result<(), Error> {
    zip.start_file(name, opts)
        .map_err(|e| Error::Zip(e.to_string()))?;
    zip.write_all(bytes)
        .map_err(|e| Error::Zip(e.to_string()))?;
    Ok(())
}

fn build_content_types_xml(state: &EmitState) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>",
    );
    for &(ext, ct) in &state.media_defaults {
        let _ = write!(xml, "<Default Extension=\"{ext}\" ContentType=\"{ct}\"/>");
    }
    for (part, ct) in &state.content_overrides {
        let _ = write!(xml, "<Override PartName=\"{part}\" ContentType=\"{ct}\"/>");
    }
    xml.push_str("</Types>");
    xml
}

fn build_rels_xml(rels: &[DocRel]) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    for rel in rels {
        let mode = if rel.external {
            " TargetMode=\"External\""
        } else {
            ""
        };
        let _ = write!(
            xml,
            "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"{mode}/>",
            rel.id,
            rel.rel_type,
            escaped(&rel.target)
        );
    }
    xml.push_str("</Relationships>");
    xml
}

fn build_document_xml(doc: &DocModel, state: &mut EmitState) -> String {
    let mut xml = String::with_capacity(doc.chars.len().saturating_mul(2) + 512);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    let _ = write!(
        xml,
        "<w:document xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\"{}><w:body>",
        doc.text_object_namespace()
    );

    let paras = split_story_paragraphs(doc, &doc.chars, true);
    state.field_stack.clear();
    emit_block_sequence(&mut xml, doc, &paras, state, true);
    state.field_stack.clear();
    if paras.is_empty() {
        xml.push_str("<w:p/>");
    }

    let final_idx = doc.sections.len().saturating_sub(1);
    let final_sect = doc
        .sections
        .last()
        .map(|s| &s.props)
        .cloned()
        .unwrap_or_default();
    emit_sect_pr(&mut xml, &final_sect, final_idx, state, final_idx > 0);
    xml.push_str("</w:body></w:document>");
    xml
}

fn build_story_part_xml(
    doc: &DocModel,
    chars: &[PieceChar],
    root_tag: &str,
    state: &mut EmitState,
) -> String {
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    let _ = write!(
        xml,
        "<{root_tag} xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\"{}>",
        doc.text_object_namespace()
    );
    let paras = split_story_paragraphs(doc, chars, false);
    state.field_stack.clear();
    emit_block_sequence(&mut xml, doc, &paras, state, false);
    state.field_stack.clear();
    if paras.is_empty() {
        xml.push_str("<w:p/>");
    }
    let _ = write!(xml, "</{root_tag}>");
    xml
}

fn build_notes_xml(
    doc: &DocModel,
    notes: &[NoteEntry],
    (root_tag, item_tag): (&str, &str),
    state: &mut EmitState,
) -> Result<String, Error> {
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    let _ = write!(
        xml,
        "<{root_tag} xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\"{}>",
        doc.text_object_namespace()
    );
    let _ = write!(
        xml,
        "<{item_tag} w:type=\"separator\" w:id=\"-1\"><w:p><w:r><w:separator/></w:r></w:p></{item_tag}>\
         <{item_tag} w:type=\"continuationSeparator\" w:id=\"0\"><w:p><w:r><w:continuationSeparator/></w:r></w:p></{item_tag}>"
    );
    let ref_tag = if item_tag == "w:endnote" {
        "<w:endnoteRef/>"
    } else {
        "<w:footnoteRef/>"
    };
    state.note_ref_tag = Some(ref_tag);
    for note in notes {
        let chars = doc
            .pieces
            .extract_range(&doc.word_doc, note.cp_start, note.cp_end)?;
        let _ = write!(xml, "<{item_tag} w:id=\"{}\">", note.id);
        let paras = split_story_paragraphs(doc, &chars, false);
        state.field_stack.clear();
        emit_block_sequence(&mut xml, doc, &paras, state, false);
        state.field_stack.clear();
        if paras.is_empty() {
            xml.push_str("<w:p/>");
        }
        let _ = write!(xml, "</{item_tag}>");
    }
    state.note_ref_tag = None;
    let _ = write!(xml, "</{root_tag}>");
    Ok(xml)
}

fn build_comments_xml(
    doc: &DocModel,
    comments: &[CommentEntry],
    state: &mut EmitState,
) -> Result<String, Error> {
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    let _ = write!(
        xml,
        "<w:comments xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\"{}>",
        doc.text_object_namespace()
    );
    for c in comments {
        let chars = doc
            .pieces
            .extract_range(&doc.word_doc, c.txt_start_cp, c.txt_end_cp)?;
        let _ = write!(
            xml,
            "<w:comment w:id=\"{}\" w:author=\"{}\" w:initials=\"{}\">",
            c.id,
            escaped(&c.author),
            escaped(&c.initials)
        );
        let paras = split_story_paragraphs(doc, &chars, false);
        state.field_stack.clear();
        emit_block_sequence(&mut xml, doc, &paras, state, false);
        state.field_stack.clear();
        if paras.is_empty() {
            xml.push_str("<w:p/>");
        }
        xml.push_str("</w:comment>");
    }
    xml.push_str("</w:comments>");
    Ok(xml)
}

pub(crate) fn emit_block_sequence(
    xml: &mut String,
    doc: &DocModel,
    paras: &[ParaEntry<'_>],
    state: &mut EmitState,
    in_main_story: bool,
) {
    let mut i = 0usize;
    while i < paras.len() {
        let Some(p) = paras.get(i) else {
            break;
        };
        if p.props.table_depth() >= 1 {
            i = emit_table_at_depth(xml, doc, paras, i, 1, state, in_main_story);
        } else {
            emit_paragraph_entry(xml, doc, p, state, in_main_story);
            i += 1;
        }
    }
}

pub(crate) fn split_story_paragraphs<'a>(
    doc: &'a DocModel,
    chars: &'a [PieceChar],
    with_sections: bool,
) -> Vec<ParaEntry<'a>> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let total_sections = doc.sections.len();

    for (idx, pc) in chars.iter().enumerate() {
        let is_para_end = pc.ch == '\r' || pc.ch == '\x07';
        let sect_hit =
            with_sections && pc.ch == '\x0C' && section_break_at(&doc.sections, pc.cp).is_some();
        if is_para_end || sect_hit {
            let p_grp = doc.pieces.piece_grpprl(pc.piece_idx);
            let (props, raw_grpprl) = doc.papx.lookup_at(pc.fc, p_grp, &doc.data_stream);
            let mark_props = doc.chpx.props_at(pc.fc, p_grp);
            let ends_section = if sect_hit {
                section_break_at(&doc.sections, pc.cp).filter(|&(si, _)| si + 1 < total_sections)
            } else {
                None
            };
            out.push(ParaEntry {
                body: chars.get(start..idx).unwrap_or(&[]),
                end_cp: Some(pc.cp),
                mark_rpr: (mark_props != CharProps::default()).then_some(mark_props),
                props,
                raw_grpprl,
                is_cell_mark: pc.ch == '\x07',
                ends_section,
            });
            start = idx + 1;
        }
    }

    if start < chars.len() {
        out.push(ParaEntry {
            body: chars.get(start..).unwrap_or(&[]),
            end_cp: None,
            mark_rpr: None,
            props: ParaProps::default(),
            raw_grpprl: Vec::new(),
            is_cell_mark: false,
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

/// Emits one `<w:p>` element from a [`ParaEntry`].
pub(crate) fn emit_paragraph_entry(
    xml: &mut String,
    doc: &DocModel,
    para: &ParaEntry<'_>,
    state: &mut EmitState,
    in_main_story: bool,
) {
    xml.push_str("<w:p>");
    let inherited_bidi = doc.styles.inherited_bidi(para.props.istd);
    let inherited_auto = doc.styles.inherited_auto_spacing(para.props.istd);
    emit_ppr(
        xml,
        &para.props,
        para.mark_rpr.as_ref(),
        (&doc.styles, &doc.fonts, &doc.numbering),
        para.ends_section,
        (inherited_bidi, inherited_auto),
        state,
    );
    emit_inline_body(xml, doc, para.body, para.props.istd, state, in_main_story);
    if in_main_story && let Some(end_cp) = para.end_cp {
        crate::emit_inline::emit_annotation_ends_at(xml, doc, end_cp);
    }
    xml.push_str("</w:p>");
}

fn emit_ppr(
    xml: &mut String,
    props: &ParaProps,
    mark_rpr: Option<&CharProps>,
    (styles, fonts, numbering): (&StyleSheet, &FontTable, &NumberingTable),
    sect_break: Option<(usize, &SectProps)>,
    (inherited_bidi, inherited_auto): (bool, (bool, bool)),
    state: &EmitState,
) {
    let mut inner = String::new();
    let is_bidi = props.bidi.unwrap_or(inherited_bidi);
    if props.istd != 0
        && let Some(id) = styles.style_id_of_kind(props.istd, StyleKind::Paragraph)
    {
        let _ = write!(inner, "<w:pStyle w:val=\"{}\"/>", escaped(&id));
    }
    emit_ppr_flags(&mut inner, props, numbering, state.suppress_frame_pr);
    emit_para_borders(&mut inner, &props.borders);
    if let Some(ref shd) = props.shading {
        shd.emit_xml(&mut inner);
    }
    emit_tabs(&mut inner, &props.tabs);
    emit_ppr_text_flags(&mut inner, props);
    emit_spacing(&mut inner, props, inherited_auto);
    emit_indent(&mut inner, props, is_bidi);
    emit_ppr_tail(
        &mut inner,
        props,
        mark_rpr,
        (styles, fonts, is_bidi),
        sect_break,
        state,
    );
    if !inner.is_empty() {
        xml.push_str("<w:pPr>");
        xml.push_str(&inner);
        xml.push_str("</w:pPr>");
    }
}

fn emit_ppr_text_flags(inner: &mut String, props: &ParaProps) {
    for (tag, flag) in [
        ("w:suppressLineNumbers", props.suppress_line_numbers),
        ("w:suppressAutoHyphens", props.suppress_auto_hyphens),
        ("w:kinsoku", props.kinsoku),
        ("w:wordWrap", props.word_wrap),
        ("w:overflowPunct", props.overflow_punct),
        ("w:topLinePunct", props.top_line_punct),
        ("w:autoSpaceDE", props.auto_space_de),
        ("w:autoSpaceDN", props.auto_space_dn),
        ("w:bidi", props.bidi),
        ("w:adjustRightInd", props.adjust_right_ind),
        ("w:snapToGrid", props.snap_to_grid),
        ("w:mirrorIndents", props.mirror_indents),
    ] {
        if let Some(v) = flag {
            if v {
                let _ = write!(inner, "<{tag}/>");
            } else {
                let _ = write!(inner, "<{tag} w:val=\"0\"/>");
            }
        }
    }
}

fn emit_para_borders(inner: &mut String, b: &ParaBorders) {
    if b.is_empty() {
        return;
    }
    inner.push_str("<w:pBdr>");
    emit_border(inner, "w:top", b.top.as_ref());
    emit_border(inner, "w:left", b.left.as_ref());
    emit_border(inner, "w:bottom", b.bottom.as_ref());
    emit_border(inner, "w:right", b.right.as_ref());
    emit_border(inner, "w:between", b.between.as_ref());
    emit_border(inner, "w:bar", b.bar.as_ref());
    inner.push_str("</w:pBdr>");
}

fn emit_ppr_tail(
    inner: &mut String,
    props: &ParaProps,
    mark_rpr: Option<&CharProps>,
    (styles, fonts, is_bidi): (&StyleSheet, &FontTable, bool),
    sect_break: Option<(usize, &SectProps)>,
    state: &EmitState,
) {
    if props.contextual_spacing == Some(true) {
        inner.push_str("<w:contextualSpacing/>");
    }
    if let Some(jc) = props.resolved_jc(is_bidi).and_then(ooxml_jc) {
        let _ = write!(inner, "<w:jc w:val=\"{jc}\"/>");
    }
    if let Some(ta) = props.text_align.and_then(ooxml_text_alignment) {
        let _ = write!(inner, "<w:textAlignment w:val=\"{ta}\"/>");
    }
    if let Some(lvl) = props.outline_lvl
        && lvl < 9
    {
        let _ = write!(inner, "<w:outlineLvl w:val=\"{lvl}\"/>");
    }
    if let Some(rpr) = mark_rpr {
        let base = styles.inherited_toggles(Some(props.istd), rpr.istd);
        emit_rpr(inner, rpr, fonts, styles, base);
    }
    if let Some((sect_idx, sect)) = sect_break {
        emit_sect_pr(inner, sect, sect_idx, state, true);
    }
}

fn emit_tabs(inner: &mut String, tabs: &[TabStop]) {
    if tabs.is_empty() {
        return;
    }
    inner.push_str("<w:tabs>");
    for tab in tabs {
        let _ = write!(inner, "<w:tab w:val=\"{}\"", tab.val);
        if let Some(leader) = tab.leader {
            let _ = write!(inner, " w:leader=\"{leader}\"");
        }
        let _ = write!(inner, " w:pos=\"{}\"/>", tab.pos);
    }
    inner.push_str("</w:tabs>");
}

fn emit_ppr_flags(
    inner: &mut String,
    props: &ParaProps,
    numbering: &NumberingTable,
    suppress_frame_pr: bool,
) {
    if props.keep_next == Some(true) {
        inner.push_str("<w:keepNext/>");
    }
    if props.keep_lines == Some(true) {
        inner.push_str("<w:keepLines/>");
    }
    if props.page_break_before == Some(true) {
        inner.push_str("<w:pageBreakBefore/>");
    }
    if !suppress_frame_pr && props.frame.is_active() {
        emit_frame_pr(inner, &props.frame);
    }
    if let Some(wc) = props.widow_control {
        let _ = write!(inner, "<w:widowControl w:val=\"{}\"/>", u8::from(wc));
    }
    emit_num_pr(inner, props, numbering);
}

fn emit_num_pr(inner: &mut String, props: &ParaProps, numbering: &NumberingTable) {
    let Some(ilfo) = props.ilfo else {
        return;
    };
    if ilfo == 0 {
        inner.push_str("<w:numPr><w:numId w:val=\"0\"/></w:numPr>");
    } else if numbering.has_num_id(ilfo) {
        let ilvl = props.ilvl.unwrap_or(0).min(8);
        let _ = write!(
            inner,
            "<w:numPr><w:ilvl w:val=\"{ilvl}\"/><w:numId w:val=\"{ilfo}\"/></w:numPr>"
        );
    }
}

fn emit_frame_pr(xml: &mut String, f: &FrameProps) {
    xml.push_str("<w:framePr");
    emit_frame_size_wrap(xml, f);
    emit_frame_pos(xml, f);
    xml.push_str("/>");
}

fn emit_frame_size_wrap(xml: &mut String, f: &FrameProps) {
    if let Some(w) = f.dxa_width
        && w > 0
    {
        let _ = write!(xml, " w:w=\"{w}\"");
    }
    if let Some(wh) = f.w_height {
        let h = wh & 0x7FFF;
        if h > 0 {
            let rule = if (wh & 0x8000) != 0 {
                "exact"
            } else {
                "atLeast"
            };
            let _ = write!(xml, " w:h=\"{h}\" w:hRule=\"{rule}\"");
        }
    }
    if let Some(v) = f.dya_from_text {
        let _ = write!(xml, " w:vSpace=\"{v}\"");
    }
    if let Some(h) = f.dxa_from_text {
        let _ = write!(xml, " w:hSpace=\"{h}\"");
    }
    if let Some(wrap) = f.wrap {
        let _ = write!(xml, " w:wrap=\"{}\"", frame_wrap_val(wrap));
    }
}

fn frame_wrap_val(wrap: u8) -> &'static str {
    match wrap {
        1 => "notBeside",
        3 => "none",
        4 => "tight",
        5 => "through",
        _ => "around",
    }
}

fn emit_frame_pos(xml: &mut String, f: &FrameProps) {
    let pos = decode_abs_pos(f.pc, f.dxa_abs, f.dya_abs);
    if let Some(a) = pos.anchors {
        let _ = write!(
            xml,
            " w:hAnchor=\"{}\" w:vAnchor=\"{}\"",
            a.horizontal, a.vertical
        );
    }
    if let Some(x) = pos.x {
        emit_pos_attr(xml, "w:x", "w:xAlign", x);
    }
    if let Some(y) = pos.y {
        emit_pos_attr(xml, "w:y", "w:yAlign", y);
    }
}

pub(crate) fn emit_pos_attr(
    xml: &mut String,
    offset_attr: &str,
    align_attr: &str,
    coord: PosCoord,
) {
    match coord {
        PosCoord::Align(align) => {
            let _ = write!(xml, " {align_attr}=\"{align}\"");
        }
        PosCoord::Offset(offset) => {
            let _ = write!(xml, " {offset_attr}=\"{offset}\"");
        }
    }
}

const fn auto_spacing_attr(val: Option<bool>, inherited: bool) -> Option<u8> {
    match val {
        Some(true) => Some(1),
        Some(false) if inherited => Some(0),
        _ => None,
    }
}

fn emit_spacing(xml: &mut String, props: &ParaProps, inherited_auto: (bool, bool)) {
    let before_auto = auto_spacing_attr(props.before_auto, inherited_auto.0);
    let after_auto = auto_spacing_attr(props.after_auto, inherited_auto.1);
    let any = props.dya_before.is_some()
        || props.dya_after.is_some()
        || props.dyl_before.is_some()
        || props.dyl_after.is_some()
        || before_auto.is_some()
        || after_auto.is_some()
        || props.line_spacing.is_some();
    if !any {
        return;
    }
    xml.push_str("<w:spacing");
    for (attr, val) in [
        ("w:before", props.dya_before),
        ("w:beforeLines", props.dyl_before),
        ("w:after", props.dya_after),
        ("w:afterLines", props.dyl_after),
        ("w:beforeAutospacing", before_auto.map(u16::from)),
        ("w:afterAutospacing", after_auto.map(u16::from)),
    ] {
        if let Some(v) = val {
            let _ = write!(xml, " {attr}=\"{v}\"");
        }
    }
    if let Some(ls) = props.line_spacing {
        emit_line_spacing(xml, ls);
    }
    xml.push_str("/>");
}

fn emit_line_spacing(xml: &mut String, ls: LineSpacing) {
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

fn emit_indent(xml: &mut String, props: &ParaProps, is_bidi: bool) {
    let left = props.resolved_dxa_left(is_bidi);
    let right = props.resolved_dxa_right(is_bidi);
    let any = left.is_some()
        || right.is_some()
        || props.dxa_left1.is_some()
        || props.dxc_left.is_some()
        || props.dxc_right.is_some()
        || props.dxc_left1.is_some();
    if !any {
        return;
    }
    xml.push_str("<w:ind");
    for (attr, val) in [
        ("w:left", left),
        ("w:leftChars", props.dxc_left),
        ("w:right", right),
        ("w:rightChars", props.dxc_right),
    ] {
        if let Some(v) = val {
            let _ = write!(xml, " {attr}=\"{v}\"");
        }
    }
    emit_first_line_indent(xml, props.dxa_left1, "w:firstLine", "w:hanging");
    emit_first_line_indent(xml, props.dxc_left1, "w:firstLineChars", "w:hangingChars");
    xml.push_str("/>");
}

fn emit_first_line_indent(xml: &mut String, val: Option<i16>, pos_attr: &str, neg_attr: &str) {
    if let Some(f) = val {
        if f < 0 {
            let _ = write!(xml, " {neg_attr}=\"{}\"", f.unsigned_abs());
        } else {
            let _ = write!(xml, " {pos_attr}=\"{f}\"");
        }
    }
}

fn emit_sect_pr(
    xml: &mut String,
    sect: &SectProps,
    section_idx: usize,
    state: &EmitState,
    include_break_type: bool,
) {
    xml.push_str("<w:sectPr>");
    emit_sect_hf_refs(xml, section_idx, state);
    crate::dop::emit_note_pr(xml, "footnotePr", sect.footnote_pr, false);
    crate::dop::emit_note_pr(xml, "endnotePr", sect.endnote_pr, true);
    if include_break_type {
        let _ = write!(
            xml,
            "<w:type w:val=\"{}\"/>",
            ooxml_sect_type(sect.break_code)
        );
    }
    emit_sect_page_geom(xml, sect);
    emit_page_borders(xml, &sect.page_borders, sect.pgb_prop);
    emit_sect_ln_num_type(xml, sect);
    emit_sect_pg_num_type(xml, sect);
    emit_sect_cols(xml, sect);
    if let Some(va) = sect.vjc.and_then(ooxml_sect_vjc) {
        let _ = write!(xml, "<w:vAlign w:val=\"{va}\"/>");
    }
    if sect.no_endnote() {
        xml.push_str("<w:noEndnote/>");
    }
    if sect.title_page() {
        xml.push_str("<w:titlePg/>");
    }
    if let Some(dir) = sect.text_flow.and_then(ooxml_sect_text_flow) {
        let _ = write!(xml, "<w:textDirection w:val=\"{dir}\"/>");
    }
    if sect.bidi() {
        xml.push_str("<w:bidi/>");
    }
    if sect.rtl_gutter() {
        xml.push_str("<w:rtlGutter/>");
    }
    emit_doc_grid(xml, sect);
    xml.push_str("</w:sectPr>");
}

const fn ooxml_sect_text_flow(flow: u16) -> Option<&'static str> {
    match flow {
        1 => Some("tbRl"),
        3 => Some("btLr"),
        4 => Some("lrTbV"),
        5 => Some("tbRlV"),
        _ => None,
    }
}

fn emit_sect_page_geom(xml: &mut String, sect: &SectProps) {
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
    let _ = write!(
        xml,
        "<w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"{}\" w:footer=\"{}\" w:gutter=\"{}\"/>",
        sect.dya_top,
        sect.dxa_right,
        sect.dya_bottom,
        sect.dxa_left,
        sect.dya_hdr_top,
        sect.dya_hdr_bottom,
        sect.dza_gutter
    );
}

fn emit_page_borders(xml: &mut String, b: &CellBorders, pgb_prop: Option<u16>) {
    if b.top.is_none() && b.left.is_none() && b.bottom.is_none() && b.right.is_none() {
        return;
    }
    xml.push_str("<w:pgBorders");
    if let Some(prop) = pgb_prop {
        let display = match prop & 0x07 {
            1 => "firstPage",
            2 => "notFirstPage",
            _ => "allPages",
        };
        let z_order = if ((prop >> 3) & 0x03) == 1 {
            "back"
        } else {
            "front"
        };
        let offset_from = if ((prop >> 5) & 0x07) == 1 {
            "page"
        } else {
            "text"
        };
        let _ = write!(
            xml,
            " w:zOrder=\"{z_order}\" w:display=\"{display}\" w:offsetFrom=\"{offset_from}\""
        );
    }
    xml.push('>');
    emit_border(xml, "w:top", b.top.as_ref());
    emit_border(xml, "w:left", b.left.as_ref());
    emit_border(xml, "w:bottom", b.bottom.as_ref());
    emit_border(xml, "w:right", b.right.as_ref());
    xml.push_str("</w:pgBorders>");
}

fn emit_sect_ln_num_type(xml: &mut String, sect: &SectProps) {
    let Some(count_by) = sect.lnn_mod.filter(|&m| m > 0) else {
        return;
    };
    let _ = write!(xml, "<w:lnNumType w:countBy=\"{count_by}\"");
    if let Some(start) = sect.lnn_min {
        let _ = write!(xml, " w:start=\"{start}\"");
    }
    if let Some(dist) = sect.dxa_lnn
        && dist > 0
    {
        let _ = write!(xml, " w:distance=\"{dist}\"");
    }
    if let Some(lnc) = sect.lnc {
        let restart = match lnc {
            1 => "newSection",
            2 => "continuous",
            _ => "newPage",
        };
        let _ = write!(xml, " w:restart=\"{restart}\"");
    }
    xml.push_str("/>");
}

fn emit_sect_pg_num_type(xml: &mut String, sect: &SectProps) {
    let fmt = sect.nfc_pgn.and_then(ooxml_pgn_fmt);
    let start = sect.pgn_restart().then(|| sect.pgn_start.unwrap_or(1));
    if fmt.is_none() && start.is_none() {
        return;
    }
    xml.push_str("<w:pgNumType");
    if let Some(f) = fmt {
        let _ = write!(xml, " w:fmt=\"{f}\"");
    }
    if let Some(s) = start {
        let _ = write!(xml, " w:start=\"{s}\"");
    }
    xml.push_str("/>");
}

fn emit_sect_cols(xml: &mut String, sect: &SectProps) {
    let sep = if sect.line_between() {
        " w:sep=\"1\""
    } else {
        ""
    };
    if sect.col_count > 1 && sect.uneven_cols() && !sect.col_defs.is_empty() {
        let _ = write!(
            xml,
            "<w:cols w:num=\"{}\" w:space=\"{}\"{sep} w:equalWidth=\"0\">",
            sect.col_count, sect.col_space
        );
        let n = usize::from(sect.col_count);
        for i in 0..n {
            let col = sect.col_defs.get(i).copied().unwrap_or_default();
            if col.width > 0 {
                let _ = write!(
                    xml,
                    "<w:col w:w=\"{}\" w:space=\"{}\"/>",
                    col.width, col.space
                );
            }
        }
        xml.push_str("</w:cols>");
    } else if sect.col_count > 1 {
        let _ = write!(
            xml,
            "<w:cols w:num=\"{}\" w:space=\"{}\"{sep}/>",
            sect.col_count, sect.col_space
        );
    } else {
        let _ = write!(xml, "<w:cols w:space=\"{}\"{sep}/>", sect.col_space);
    }
}

fn emit_sect_hf_refs(xml: &mut String, section_idx: usize, state: &EmitState) {
    for hf in &state.sect_hf_refs {
        if hf.section_idx == section_idx {
            let tag = if hf.kind.is_header() {
                "w:headerReference"
            } else {
                "w:footerReference"
            };
            let _ = write!(
                xml,
                "<{tag} w:type=\"{}\" r:id=\"{}\"/>",
                hf.kind.ooxml_type(),
                hf.rid
            );
        }
    }
}

fn emit_doc_grid(xml: &mut String, sect: &SectProps) {
    let grid_type = sect.clm.and_then(ooxml_doc_grid_type);
    if grid_type.is_none() && sect.dya_line_pitch.is_none() && sect.dxt_char_space.is_none() {
        return;
    }
    xml.push_str("<w:docGrid");
    if let Some(kind) = grid_type {
        let _ = write!(xml, " w:type=\"{kind}\"");
    }
    if let Some(pitch) = sect.dya_line_pitch {
        let _ = write!(xml, " w:linePitch=\"{pitch}\"");
    }
    if let Some(cs) = sect.dxt_char_space {
        let _ = write!(xml, " w:charSpace=\"{cs}\"");
    }
    xml.push_str("/>");
}

fn collect_referenced_pic_bullets(numbering: &NumberingTable) -> Vec<usize> {
    let mut ids = Vec::new();
    for abs in &numbering.abstracts {
        for lvl in &abs.levels {
            if let Some(id) = lvl.char_props.pic_bullet_id() {
                ids.push(id);
            }
        }
    }
    for ov in &numbering.overrides {
        for lvl_ov in &ov.level_overrides {
            if let Some(id) = lvl_ov
                .level
                .as_ref()
                .and_then(|l| l.char_props.pic_bullet_id())
            {
                ids.push(id);
            }
        }
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Extracts referenced picture bullet images from the hidden `_PictureBullets` bookmark
/// (`[MS-DOC]` `sprmCPbiIBullet` / `sprmCPbiGrf`).
fn extract_picture_bullets(doc: &DocModel) -> Vec<(usize, InlinePicture)> {
    let wanted = collect_referenced_pic_bullets(&doc.numbering);
    if wanted.is_empty() {
        return Vec::new();
    }
    let Some(bkmk) = doc
        .bookmarks
        .iter()
        .find(|b| b.name.eq_ignore_ascii_case("_PictureBullets"))
    else {
        return Vec::new();
    };
    let Ok(chars) = doc
        .pieces
        .extract_range(&doc.word_doc, bkmk.start_cp, bkmk.end_cp)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for &idx in &wanted {
        let Some(&pc) = chars.get(idx) else {
            continue;
        };
        if pc.ch != '\x01' {
            continue;
        }
        let p_grp = doc.pieces.piece_grpprl(pc.piece_idx);
        let props = doc.chpx.props_at(pc.fc, p_grp);
        if props.spec
            && let Some(loc) = props.pic_location
            && let Some(pic) = parse_inline_picture(&doc.data_stream, &doc.word_doc, loc)
        {
            out.push((idx, pic));
        }
    }
    out
}

fn build_numbering_xml(doc: &DocModel, state: &mut EmitState) -> String {
    let numbering = &doc.numbering;
    let fonts = &doc.fonts;
    let styles = &doc.styles;
    let pic_bullets = extract_picture_bullets(doc);
    let pic_ids: Vec<usize> = pic_bullets.iter().map(|&(id, _)| id).collect();
    let mut xml = String::with_capacity(1024);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    let _ = write!(xml, "<w:numbering xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\">");
    for (id, pic) in &pic_bullets {
        let _ = write!(xml, "<w:numPicBullet w:numPicBulletId=\"{id}\">");
        emit_inline_drawing(&mut xml, pic, state);
        xml.push_str("</w:numPicBullet>");
    }
    for abs in &numbering.abstracts {
        emit_abstract_num(&mut xml, abs, fonts, styles, &pic_ids);
    }
    for ov in &numbering.overrides {
        let _ = write!(
            xml,
            "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{}\"/>",
            ov.num_id, ov.abstract_num_id
        );
        for lvl_ov in &ov.level_overrides {
            let _ = write!(xml, "<w:lvlOverride w:ilvl=\"{}\">", lvl_ov.ilvl);
            if let Some(start) = lvl_ov.start_override {
                let _ = write!(xml, "<w:startOverride w:val=\"{}\"/>", start.max(0));
            }
            if let Some(ref lvl) = lvl_ov.level {
                emit_list_level(&mut xml, lvl, fonts, styles, &pic_ids);
            }
            xml.push_str("</w:lvlOverride>");
        }
        xml.push_str("</w:num>");
    }
    xml.push_str("</w:numbering>");
    xml
}

fn emit_abstract_num(
    xml: &mut String,
    abs: &AbstractList,
    fonts: &FontTable,
    styles: &StyleSheet,
    pic_ids: &[usize],
) {
    let _ = write!(
        xml,
        "<w:abstractNum w:abstractNumId=\"{}\">",
        abs.abstract_num_id
    );
    for lvl in &abs.levels {
        emit_list_level(xml, lvl, fonts, styles, pic_ids);
    }
    xml.push_str("</w:abstractNum>");
}

fn emit_list_level(
    xml: &mut String,
    lvl: &ListLevel,
    fonts: &FontTable,
    styles: &StyleSheet,
    pic_ids: &[usize],
) {
    let _ = write!(xml, "<w:lvl w:ilvl=\"{}\">", lvl.ilvl);
    let _ = write!(xml, "<w:start w:val=\"{}\"/>", lvl.start_at.max(0));
    let _ = write!(xml, "<w:numFmt w:val=\"{}\"/>", ooxml_num_fmt(lvl.nfc));
    if let Some(restart) = lvl.lvl_restart {
        let _ = write!(xml, "<w:lvlRestart w:val=\"{restart}\"/>");
    }
    if let Some(istd) = lvl.p_style_istd
        && let Some(id) = styles.style_id_of_kind(istd, StyleKind::Paragraph)
    {
        let _ = write!(xml, "<w:pStyle w:val=\"{}\"/>", escaped(&id));
    }
    if lvl.is_legal {
        xml.push_str("<w:isLgl/>");
    }
    let _ = write!(xml, "<w:suff w:val=\"{}\"/>", ooxml_list_suff(lvl.follow));
    let _ = write!(xml, "<w:lvlText w:val=\"{}\"/>", escaped(&lvl.lvl_text));
    if let Some(pic_id) = lvl.char_props.pic_bullet_id()
        && pic_ids.contains(&pic_id)
    {
        let _ = write!(xml, "<w:lvlPicBulletId w:val=\"{pic_id}\"/>");
    }
    if let Some((space, indent)) = lvl.legacy {
        let _ = write!(
            xml,
            "<w:legacy w:legacy=\"1\" w:legacySpace=\"{space}\" w:legacyIndent=\"{indent}\"/>"
        );
    }
    let jc = ooxml_jc(lvl.jc).unwrap_or("left");
    let _ = write!(xml, "<w:lvlJc w:val=\"{jc}\"/>");
    let mut ppr = String::new();
    emit_tabs(&mut ppr, &lvl.para.tabs);
    emit_indent(&mut ppr, &lvl.para, lvl.para.bidi.unwrap_or(false));
    if !ppr.is_empty() {
        xml.push_str("<w:pPr>");
        xml.push_str(&ppr);
        xml.push_str("</w:pPr>");
    }
    emit_rpr(
        xml,
        &lvl.char_props,
        fonts,
        styles,
        InheritedToggles::default(),
    );
    xml.push_str("</w:lvl>");
}

fn build_styles_xml(styles: &StyleSheet, fonts: &FontTable, numbering: &NumberingTable) -> String {
    let mut xml = String::with_capacity(2048);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    let _ = write!(xml, "<w:styles xmlns:w=\"{W_NS}\">");

    let def_ascii = styles
        .default_ftc_ascii
        .and_then(|i| fonts.name(i))
        .or_else(|| fonts.name(0))
        .unwrap_or("Times New Roman");
    let def_hansi = styles
        .default_ftc_other
        .and_then(|i| fonts.name(i))
        .unwrap_or(def_ascii);
    let def_ea = styles
        .default_ftc_fe
        .and_then(|i| fonts.name(i))
        .unwrap_or(def_ascii);
    let def_cs = styles
        .default_ftc_bi
        .and_then(|i| fonts.name(i))
        .unwrap_or(def_ascii);

    // [MS-DOC] Stshi only defines the 4 default font slots (`rgftcStandardChpStsh`), not an
    // explicit `docDefaults` font size; omitting `w:sz` preserves the implicit 10 pt fallback
    // without causing mode-11 table-cell mark stripping when Normal sets a larger size.
    let _ = write!(
        xml,
        "<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"{}\" w:hAnsi=\"{}\" w:eastAsia=\"{}\" w:cs=\"{}\"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults>",
        escaped(def_ascii),
        escaped(def_hansi),
        escaped(def_ea),
        escaped(def_cs)
    );

    let empty_state = EmitState::new();
    let mut wrote_normal = false;
    for style in styles.iter() {
        if style.istd == 0 && style.kind == StyleKind::Paragraph {
            wrote_normal = true;
        }
        emit_single_style(&mut xml, style, styles, fonts, numbering, &empty_state);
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
    style: &StyleDef,
    styles: &StyleSheet,
    fonts: &FontTable,
    numbering: &NumberingTable,
    state: &EmitState,
) {
    let id = styles
        .style_id(style.istd)
        .unwrap_or_else(|| make_style_id(style.istd, &style.name));
    let is_default = (style.istd == 0 && style.kind == StyleKind::Paragraph)
        || (style.istd == 11 && style.kind == StyleKind::Table);
    let kind_str = match style.kind {
        StyleKind::Paragraph => "paragraph",
        StyleKind::Character => "character",
        StyleKind::Table => "table",
    };
    let default_attr = if is_default { " w:default=\"1\"" } else { "" };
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
    if matches!(style.kind, StyleKind::Paragraph | StyleKind::Table) {
        let mut ppr = style.para.clone();
        ppr.istd = 0;
        let base_bidi = style.based_on.is_some_and(|b| styles.inherited_bidi(b));
        let base_auto = style
            .based_on
            .map_or((false, false), |b| styles.inherited_auto_spacing(b));
        emit_ppr(
            xml,
            &ppr,
            None,
            (styles, fonts, numbering),
            None,
            (base_bidi, base_auto),
            state,
        );
    }
    let mut rpr = style.char_props.clone();
    rpr.istd = None;
    let base = styles.inherited_toggles(style.based_on, None);
    emit_rpr(xml, &rpr, fonts, styles, base);
    if let Some(ref tbl) = style.table {
        emit_style_tbl_pr(xml, tbl);
    }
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
        if let Some(panose) = entry.panose {
            xml.push_str("<w:panose1 w:val=\"");
            for b in panose {
                let _ = write!(xml, "{b:02X}");
            }
            xml.push_str("\"/>");
        }
        let _ = write!(xml, "<w:charset w:val=\"{:02X}\"/>", entry.charset);
        let _ = write!(xml, "<w:family w:val=\"{}\"/>", ooxml_family(entry.family));
        if let Some(pitch) = ooxml_pitch(entry.pitch) {
            let _ = write!(xml, "<w:pitch w:val=\"{pitch}\"/>");
        }
        if let Some(sig) = entry.sig {
            let _ = write!(
                xml,
                "<w:sig w:usb0=\"{:08X}\" w:usb1=\"{:08X}\" w:usb2=\"{:08X}\" \
                 w:usb3=\"{:08X}\" w:csb0=\"{:08X}\" w:csb1=\"{:08X}\"/>",
                sig.usb[0], sig.usb[1], sig.usb[2], sig.usb[3], sig.csb[0], sig.csb[1],
            );
        }
        xml.push_str("</w:font>");
    }
    xml.push_str("</w:fonts>");
    xml
}
