//! Pure-Rust legacy Word 97-2003 (`.doc`) reader and converter to OOXML (`.docx`).
//!
//! Implemented strictly from the Microsoft public Open Specifications (`[MS-CFB]` and `[MS-DOC]`).
//! Translates OLE2 Compound File Binary Word documents (`WordDocument` + `0Table`/`1Table`) into
//! an in-memory `.docx` package so downstream F-Office layout, PDF, raster, redline, and editor
//! pipelines operate through one unified OOXML code path.

mod bytes;
mod cfb;
mod dop;
mod emit;
mod emit_drawing;
mod emit_inline;
mod emit_table;
mod fib;
mod fkp;
mod fonts;
mod legacy_shapes;
mod lists;
mod odraw;
mod piece;
mod sprm;
mod stories;
mod styles;
mod table;
#[cfg(test)]
mod tests_phase2;
#[cfg(test)]
mod tests_phase3;
mod text_objects;

#[cfg(any(test, feature = "testing"))]
pub mod testing {
    //! Synthetic `[MS-CFB]` and `[MS-DOC]` binary builders for integration and unit tests.
    pub use crate::builder::{
        CfbVersion, ChpxSpec, DocBuilder, ExtraStories, PapxSpec, PieceEncoding, PieceSpec,
        SectionSpec, StyleSpec, TableStream, build_bitmap_blip, build_cfb, build_fspa, build_picf,
        build_plc, build_sp_container, build_tiny_png, chpx_inline_pic, odraw_record,
    };
}
#[cfg(any(test, feature = "testing"))]
mod builder;

mod error;

pub use cfb::OLE_SIGNATURE;
pub use error::Error;

use cfb::CompoundFile;
use dop::DocProps;
use emit::{DocModel, emit_docx};
use fib::Fib;
use fkp::{ChpxTable, PapxTable, parse_sections};
use fonts::FontTable;
use lists::NumberingTable;
use odraw::{DrawingStore, FloatAnchor, TextboxStory, parse_plc_spa, parse_plc_txbx};
use piece::PieceTable;
use stories::{
    BookmarkEntry, CommentEntry, HeaderFooterStory, NoteEntry, parse_atn_owners, parse_bookmarks,
    parse_comments, parse_notes, parse_plcf_fld, parse_plcf_hdd, parse_sttbf_rmark,
};
use styles::StyleSheet;
use text_objects::TextObjects;

/// Returns `true` when `bytes` begins with the 8-byte OLE2 Compound File Binary signature
/// (`D0 CF 11 E0 A1 B1 1A E1`).
#[must_use]
pub fn is_ole_compound_file(bytes: &[u8]) -> bool {
    bytes.get(..OLE_SIGNATURE.len()) == Some(&OLE_SIGNATURE)
}

/// Converts a legacy Word 97-2003 `.doc` binary into an in-memory OOXML `.docx` ZIP package.
///
/// # Errors
///
/// Returns an [`Error`] when:
/// - `bytes` is not an OLE2 compound file ([`Error::NotCompoundFile`]),
/// - the container is a non-Word OLE2 file such as `.xls` or `.ppt` ([`Error::NotWordDocument`]),
/// - the document is password-encrypted ([`Error::Encrypted`]),
/// - the binary predates Word 97 (`nFib < 0x00C1`, [`Error::UnsupportedVersion`]),
/// - required streams (`0Table`/`1Table`) are missing or malformed ([`Error::MissingStream`],
///   [`Error::Corrupt`]).
pub fn to_docx(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let (model, _) = read_model(bytes)?;
    emit_docx(&model)
}

/// Converts a legacy Word 97-2003 `.doc` binary into an in-memory OOXML `.docx` package for the
/// layout, as [`to_docx`] does, with each run of the package in one text object of Word's
/// layout of the file. Word starts a text object at the first character of each character run
/// of the file, of each piece of a story after its first, and of each page part that starts a
/// text buffer, where a page part is the text of one piece that lies in one 512-byte page of the
/// `WordDocument` stream. `buffer_starts` takes the lengths in characters of the page parts of
/// one story, in their order, and says for each whether it starts a text buffer. The package
/// marks each run that starts a text object with the attribute `start="1"` in the namespace
/// `urn:f-office:text-object`, which its parts name ignorable; a run without it continues the
/// text object of the run before it.
///
/// # Errors
///
/// As [`to_docx`].
pub fn to_docx_for_layout(
    bytes: &[u8],
    buffer_starts: &dyn Fn(&[usize]) -> Vec<bool>,
) -> Result<Vec<u8>, Error> {
    let (mut model, stories) = read_model(bytes)?;
    model.text_objects = Some(TextObjects::find(&model.pieces, stories, buffer_starts));
    emit_docx(&model)
}

/// The model of the `.doc` binary `bytes` and the lengths of its stories.
fn read_model(bytes: &[u8]) -> Result<(DocModel, fib::StoryCounts), Error> {
    let container = CompoundFile::parse(bytes)?;
    if container.has_stream("EncryptionInfo") && container.has_stream("EncryptedPackage") {
        return Err(Error::Encrypted);
    }
    let Some(word_doc) = container.read_stream("WordDocument")? else {
        return Err(Error::NotWordDocument);
    };
    let fib = Fib::parse(&word_doc)?;
    let Some(table_stm) = container.read_stream(fib.table_stream_name)? else {
        return Err(Error::MissingStream(fib.table_stream_name));
    };
    let data_stream = container.read_stream("Data")?.unwrap_or_default();
    let model = parse_doc_model(word_doc, &table_stm, data_stream, &fib)?;
    Ok((model, fib.stories))
}

fn parse_doc_model(
    word_doc: Vec<u8>,
    table_stm: &[u8],
    data_stream: Vec<u8>,
    fib: &Fib,
) -> Result<DocModel, Error> {
    let pieces = PieceTable::parse(fib.clx.slice(table_stm, "FIB Clx range")?)?;
    let chars = pieces.extract_range(&word_doc, 0, fib.stories.text)?;
    let fonts = FontTable::parse(fib.sttbf_ffn.slice(table_stm, "FIB SttbfFfn range")?)?;
    let styles = StyleSheet::parse(fib.stshf.slice(table_stm, "FIB Stshf range")?)?;
    let (chpx, papx, sections) = parse_formatting(&word_doc, table_stm, fib)?;
    let aux = parse_auxiliary_stories(table_stm, fib)?;
    let media = parse_drawings_and_dop(&word_doc, table_stm, fib)?;
    Ok(DocModel {
        fib_version: fib.version,
        word_doc,
        data_stream,
        chars,
        pieces,
        fonts,
        styles,
        chpx,
        papx,
        sections,
        numbering: aux.numbering,
        headers_footers: aux.headers_footers,
        footnotes: aux.footnotes,
        endnotes: aux.endnotes,
        comments: aux.comments,
        bookmarks: aux.bookmarks,
        bookmark_cps: aux.bookmark_cps,
        field_types: aux.field_types,
        rmark_authors: aux.rmark_authors,
        dop: media.dop,
        drawings: media.drawings,
        main_anchors: media.main_anchors,
        hdr_anchors: media.hdr_anchors,
        hdd_cp_base: fib.stories.hdd_base(),
        textboxes: media.textboxes,
        hdr_textboxes: media.hdr_textboxes,
        text_objects: None,
    })
}

struct ParsedMedia {
    dop: DocProps,
    drawings: DrawingStore,
    main_anchors: Vec<FloatAnchor>,
    hdr_anchors: Vec<FloatAnchor>,
    textboxes: Vec<TextboxStory>,
    hdr_textboxes: Vec<TextboxStory>,
}

fn parse_drawings_and_dop(
    word_doc: &[u8],
    table_stm: &[u8],
    fib: &Fib,
) -> Result<ParsedMedia, Error> {
    let a = fib.aux;
    let dop = DocProps::parse(a.dop.slice(table_stm, "FIB Dop range")?).with_lid_fe(fib.lid_fe);
    let drawings = DrawingStore::parse(a.dgg_info.slice(table_stm, "FIB DggInfo range")?, word_doc);
    let main_anchors = parse_plc_spa(a.plc_spa_mom.slice(table_stm, "FIB PlcSpaMom range")?);
    let hdr_anchors = parse_plc_spa(a.plc_spa_hdr.slice(table_stm, "FIB PlcSpaHdr range")?);
    let textboxes = if fib.stories.txbx > 0 {
        parse_plc_txbx(
            a.plcftxbx_txt.slice(table_stm, "FIB PlcftxbxTxt range")?,
            fib.stories.txbx_base(),
        )
    } else {
        Vec::new()
    };
    let hdr_textboxes = if fib.stories.hdr_txbx > 0 {
        parse_plc_txbx(
            a.plcf_hdrtxbx_txt
                .slice(table_stm, "FIB PlcfHdrtxbxTxt range")?,
            fib.stories.hdr_txbx_base(),
        )
    } else {
        Vec::new()
    };
    Ok(ParsedMedia {
        dop,
        drawings,
        main_anchors,
        hdr_anchors,
        textboxes,
        hdr_textboxes,
    })
}

struct ParsedAux {
    numbering: NumberingTable,
    headers_footers: Vec<HeaderFooterStory>,
    footnotes: Vec<NoteEntry>,
    endnotes: Vec<NoteEntry>,
    comments: Vec<CommentEntry>,
    bookmarks: Vec<BookmarkEntry>,
    bookmark_cps: Vec<u32>,
    field_types: Vec<(u32, u8)>,
    rmark_authors: Vec<String>,
}

fn parse_auxiliary_stories(table_stm: &[u8], fib: &Fib) -> Result<ParsedAux, Error> {
    let a = fib.aux;
    let numbering = NumberingTable::parse(
        a.plf_lst.slice_to_end(table_stm, "FIB PlfLst range")?,
        a.plf_lfo.slice(table_stm, "FIB PlfLfo range")?,
    )?;
    let headers_footers = if fib.stories.hdd > 0 {
        parse_plcf_hdd(
            a.plcf_hdd.slice(table_stm, "FIB PlcfHdd range")?,
            fib.stories.hdd_base(),
        )?
    } else {
        Vec::new()
    };
    let footnotes = if fib.stories.ftn > 0 {
        parse_notes(
            a.plcffnd_ref.slice(table_stm, "FIB PlcffndRef range")?,
            a.plcffnd_txt.slice(table_stm, "FIB PlcffndTxt range")?,
            2,
            fib.stories.ftn_base(),
        )?
    } else {
        Vec::new()
    };
    let endnotes = if fib.stories.edn > 0 {
        parse_notes(
            a.plcfend_ref.slice(table_stm, "FIB PlcfendRef range")?,
            a.plcfend_txt.slice(table_stm, "FIB PlcfendTxt range")?,
            2,
            fib.stories.edn_base(),
        )?
    } else {
        Vec::new()
    };
    let comments = if fib.stories.atn > 0 {
        parse_aux_comments(table_stm, fib)?
    } else {
        Vec::new()
    };
    let bookmarks = parse_bookmarks(
        a.sttbf_bkmk.slice(table_stm, "FIB SttbfBkmk range")?,
        a.plcf_bkf.slice(table_stm, "FIB PlcfBkf range")?,
        a.plcf_bkl.slice(table_stm, "FIB PlcfBkl range")?,
    )?;
    let mut bookmark_cps = Vec::with_capacity(bookmarks.len() * 2);
    for b in &bookmarks {
        bookmark_cps.push(b.start_cp);
        bookmark_cps.push(b.end_cp);
    }
    bookmark_cps.sort_unstable();
    bookmark_cps.dedup();
    let field_types = parse_all_field_tables(table_stm, fib);
    let rmark_authors = parse_sttbf_rmark(a.sttbf_rmark.slice(table_stm, "FIB SttbfRMark range")?)?;
    Ok(ParsedAux {
        numbering,
        headers_footers,
        footnotes,
        endnotes,
        comments,
        bookmarks,
        bookmark_cps,
        field_types,
        rmark_authors,
    })
}

fn parse_all_field_tables(table_stm: &[u8], fib: &Fib) -> Vec<(u32, u8)> {
    let a = fib.aux;
    let s = fib.stories;
    let mut out = Vec::new();
    let sources = [
        (a.plcf_fld_mom, 0u32, "FIB PlcfFldMom range"),
        (a.plcf_fld_ftn, s.ftn_base(), "FIB PlcfFldFtn range"),
        (a.plcf_fld_hdr, s.hdd_base(), "FIB PlcfFldHdr range"),
        (a.plcf_fld_atn, s.atn_base(), "FIB PlcfFldAtn range"),
        (a.plcf_fld_edn, s.edn_base(), "FIB PlcfFldEdn range"),
        (a.plcf_fld_txbx, s.txbx_base(), "FIB PlcfFldTxbx range"),
        (
            a.plcf_fld_hdr_txbx,
            s.hdr_txbx_base(),
            "FIB PlcfFldHdrTxbx range",
        ),
    ];
    for (pair, base, ctx) in sources {
        if let Ok(bytes) = pair.slice(table_stm, ctx) {
            parse_plcf_fld(bytes, base, &mut out);
        }
    }
    out.sort_unstable_by_key(|&(cp, _)| cp);
    out.dedup_by_key(|e| e.0);
    out
}

fn parse_aux_comments(table_stm: &[u8], fib: &Fib) -> Result<Vec<CommentEntry>, Error> {
    let a = fib.aux;
    let owners = parse_atn_owners(
        a.grp_xst_atn_owners
            .slice(table_stm, "FIB GrpXstAtnOwners range")?,
    )?;
    parse_comments(
        a.plcfand_ref.slice(table_stm, "FIB PlcfandRef range")?,
        a.plcfand_txt.slice(table_stm, "FIB PlcfandTxt range")?,
        a.plcf_atn_bkf.slice(table_stm, "FIB PlcfAtnBkf range")?,
        a.plcf_atn_bkl.slice(table_stm, "FIB PlcfAtnBkl range")?,
        &owners,
        fib.stories.atn_base(),
    )
}

fn parse_formatting(
    word_doc: &[u8],
    table_stm: &[u8],
    fib: &Fib,
) -> Result<(ChpxTable, PapxTable, Vec<fkp::SectionRange>), Error> {
    let bte_chpx = fib.plcf_bte_chpx.slice(table_stm, "FIB PlcBteChpx range")?;
    let bte_papx = fib.plcf_bte_papx.slice(table_stm, "FIB PlcBtePapx range")?;
    let sed_bytes = fib.plcf_sed.slice(table_stm, "FIB PlcfSed range")?;
    let chpx = ChpxTable::parse(word_doc, bte_chpx)?;
    let papx = PapxTable::parse(word_doc, bte_papx)?;
    let sections = parse_sections(word_doc, sed_bytes)?;
    Ok((chpx, papx, sections))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builder::{
        CfbVersion, ChpxSpec, DocBuilder, PapxSpec, PieceEncoding, PieceSpec, SectionSpec,
        StyleSpec, TableStream, build_cfb,
    };
    use f_office_opc::{Limits, Package};

    fn read_part(docx: &[u8], name: &str) -> Result<String, String> {
        let pkg = Package::open(docx, &Limits::default()).map_err(|e| e.to_string())?;
        let bytes = pkg
            .read_part(name)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("missing part {name}"))?;
        String::from_utf8(bytes).map_err(|e| e.to_string())
    }

    fn sprm_u8(op: u16, v: u8) -> Vec<u8> {
        let mut out = op.to_le_bytes().to_vec();
        out.push(v);
        out
    }

    fn sprm_u16(op: u16, v: u16) -> Vec<u8> {
        let mut out = op.to_le_bytes().to_vec();
        out.extend_from_slice(&v.to_le_bytes());
        out
    }

    fn sprm_i16(op: u16, v: i16) -> Vec<u8> {
        sprm_u16(op, v.cast_unsigned())
    }

    fn sprm_u32(op: u16, v: u32) -> Vec<u8> {
        let mut out = op.to_le_bytes().to_vec();
        out.extend_from_slice(&v.to_le_bytes());
        out
    }

    #[test]
    fn rejects_non_ole2_input() {
        assert!(!is_ole_compound_file(b"PK\x03\x04not-ole"));
        assert_eq!(to_docx(b"PK\x03\x04not-ole"), Err(Error::NotCompoundFile));
    }

    #[test]
    fn rejects_non_word_ole2_xls_and_ppt() {
        let xls = build_cfb(&[("Workbook", &[1, 2, 3, 4])], false, true);
        assert!(is_ole_compound_file(&xls));
        assert_eq!(to_docx(&xls), Err(Error::NotWordDocument));

        let ppt = build_cfb(&[("PowerPoint Document", &[0u8; 64])], false, true);
        assert_eq!(to_docx(&ppt), Err(Error::NotWordDocument));
    }

    #[test]
    fn rejects_encrypted_ole2_and_encrypted_word_binary() {
        let enc_ooxml = build_cfb(
            &[("EncryptionInfo", &[1, 2]), ("EncryptedPackage", &[3, 4])],
            false,
            true,
        );
        assert_eq!(to_docx(&enc_ooxml), Err(Error::Encrypted));

        let b = DocBuilder {
            encrypted: true,
            pieces: vec![PieceSpec {
                encoding: PieceEncoding::CompressedCp1252(b"Secret\r".to_vec()),
                prc_grpprl: None,
            }],
            ..Default::default()
        };
        assert_eq!(to_docx(&b.build()), Err(Error::Encrypted));
    }

    #[test]
    fn rejects_pre_word_97_nfib() {
        let b = DocBuilder {
            n_fib: 0x0065,
            pieces: vec![PieceSpec {
                encoding: PieceEncoding::CompressedCp1252(b"Old\r".to_vec()),
                prc_grpprl: None,
            }],
            ..Default::default()
        };
        assert_eq!(
            to_docx(&b.build()),
            Err(Error::UnsupportedVersion { n_fib: 0x0065 })
        );
    }

    #[test]
    fn converts_compressed_cp1252_and_minifat_and_v4() -> Result<(), String> {
        let text = b"Price: \x8050 \x93quoted\x94 \x97 ok\rSecond\x0Bline\r".to_vec();
        let cases = [
            (CfbVersion::V3, true, TableStream::Table1),
            (CfbVersion::V3, false, TableStream::Table0),
            (CfbVersion::V4, false, TableStream::Table1),
        ];
        for (ver, mini, tbl) in cases {
            let b = DocBuilder {
                cfb_version: ver,
                use_mini_fat: mini,
                table_stream: tbl,
                pieces: vec![PieceSpec {
                    encoding: PieceEncoding::CompressedCp1252(text.clone()),
                    prc_grpprl: None,
                }],
                ..Default::default()
            };
            let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
            let doc_xml = read_part(&docx, "word/document.xml")?;
            assert!(doc_xml.contains("Price: \u{20AC}50 \u{201C}quoted\u{201D} \u{2014} ok"));
            assert!(doc_xml.contains("<w:br/>"));
            assert!(doc_xml.contains("Second"));
            assert!(doc_xml.contains("line"));
        }
        Ok(())
    }

    #[test]
    fn converts_utf16_and_multi_piece_fast_save_with_prc() -> Result<(), String> {
        let mut bold_grp = sprm_u8(0x0835, 1);
        bold_grp.extend_from_slice(&sprm_u16(0x4A43, 28));

        let mut b = DocBuilder::default();
        b.pieces.push(PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"Hello ".to_vec()),
            prc_grpprl: None,
        });
        b.pieces.push(PieceSpec {
            encoding: PieceEncoding::Utf16("世界 🌍\r".to_owned()),
            prc_grpprl: Some(bold_grp),
        });

        let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
        let doc_xml = read_part(&docx, "word/document.xml")?;
        assert!(doc_xml.contains("Hello "));
        assert!(doc_xml.contains("世界 🌍"));
        assert!(doc_xml.contains("<w:b/>"));
        assert!(doc_xml.contains("<w:sz w:val=\"28\"/>"));
        Ok(())
    }

    fn build_rich_test_doc() -> Vec<u8> {
        let mut h1_papx = sprm_u8(0x2461, 1);
        h1_papx.extend_from_slice(&sprm_u16(0xA413, 240));
        h1_papx.extend_from_slice(&sprm_u16(0xA414, 120));
        h1_papx.extend_from_slice(&sprm_u8(0x2406, 1));

        let mut h1_chpx = sprm_u8(0x0835, 1);
        h1_chpx.extend_from_slice(&sprm_u16(0x4A43, 32));
        h1_chpx.extend_from_slice(&sprm_u16(0x4A4F, 1));

        let mut run2_chpx = sprm_u8(0x0836, 1);
        run2_chpx.extend_from_slice(&sprm_u8(0x2A3E, 1));
        run2_chpx.extend_from_slice(&sprm_u32(0x6870, 0x00C0_4010));
        run2_chpx.extend_from_slice(&sprm_u8(0x2A48, 1));

        let mut body_papx = sprm_i16(0x845E, 720);
        body_papx.extend_from_slice(&sprm_i16(0x8460, -360));
        body_papx.extend_from_slice(&0x6412u16.to_le_bytes());
        body_papx.extend_from_slice(&360i16.to_le_bytes());
        body_papx.extend_from_slice(&1u16.to_le_bytes());

        let mut sepx = sprm_u16(0xB01F, 15_840);
        sepx.extend_from_slice(&sprm_u16(0xB020, 12_240));
        sepx.extend_from_slice(&sprm_u8(0x301D, 2));
        sepx.extend_from_slice(&sprm_u16(0xB021, 1440));
        sepx.extend_from_slice(&sprm_u16(0xB022, 1440));

        DocBuilder {
            fonts: vec!["Times New Roman".to_owned(), "Arial".to_owned()],
            styles: vec![
                StyleSpec {
                    name: "Normal".to_owned(),
                    is_paragraph: true,
                    based_on: None,
                    next: Some(0),
                    papx: Vec::new(),
                    chpx: Vec::new(),
                },
                StyleSpec {
                    name: "Heading 1".to_owned(),
                    is_paragraph: true,
                    based_on: Some(0),
                    next: Some(0),
                    papx: h1_papx,
                    chpx: h1_chpx,
                },
            ],
            pieces: vec![PieceSpec {
                encoding: PieceEncoding::CompressedCp1252(b"Title\rBody\r".to_vec()),
                prc_grpprl: None,
            }],
            papx_runs: vec![
                PapxSpec {
                    rel_start: 0,
                    rel_end: 6,
                    istd: 1,
                    grpprl: Vec::new(),
                },
                PapxSpec {
                    rel_start: 6,
                    rel_end: 11,
                    istd: 0,
                    grpprl: body_papx,
                },
            ],
            chpx_runs: vec![
                ChpxSpec {
                    rel_start: 0,
                    rel_end: 6,
                    grpprl: Vec::new(),
                },
                ChpxSpec {
                    rel_start: 6,
                    rel_end: 11,
                    grpprl: run2_chpx,
                },
            ],
            sections: vec![SectionSpec {
                cp_end: 11,
                grpprl: sepx,
            }],
            ..Default::default()
        }
        .build()
    }

    #[test]
    fn converts_chpx_papx_stsh_fonts_and_landscape_sections() -> Result<(), String> {
        let docx = to_docx(&build_rich_test_doc()).map_err(|e| e.to_string())?;
        let doc_xml = read_part(&docx, "word/document.xml")?;
        let styles_xml = read_part(&docx, "word/styles.xml")?;
        let fonts_xml = read_part(&docx, "word/fontTable.xml")?;

        for needle in [
            "<w:pStyle w:val=\"Heading1\"/>",
            "<w:ind w:left=\"720\" w:hanging=\"360\"/>",
            "w:line=\"360\" w:lineRule=\"auto\"",
            "<w:i/>",
            "<w:u w:val=\"single\"/>",
            "<w:color w:val=\"1040C0\"/>",
            "<w:vertAlign w:val=\"superscript\"/>",
            "w:w=\"15840\" w:h=\"12240\" w:orient=\"landscape\"",
        ] {
            assert!(doc_xml.contains(needle), "missing {needle} in {doc_xml}");
        }
        assert!(styles_xml.contains("w:styleId=\"Heading1\""));
        assert!(styles_xml.contains("w:ascii=\"Arial\""));
        assert!(fonts_xml.contains("w:name=\"Times New Roman\""));
        assert!(fonts_xml.contains("w:name=\"Arial\""));
        Ok(())
    }

    #[test]
    fn converts_multi_section_page_break_and_tabs() -> Result<(), String> {
        let mut s1 = sprm_u16(0xB01F, 12_240);
        s1.extend_from_slice(&sprm_u16(0xB020, 15_840));
        let mut s2 = sprm_u16(0xB01F, 15_840);
        s2.extend_from_slice(&sprm_u16(0xB020, 12_240));
        s2.extend_from_slice(&sprm_u8(0x301D, 2));

        // "A\tB\x0CC\x0CD\r" where first \x0C (cp=3) ends section 1 (cp_end=4) and second \x0C (cp=5) is a page break!
        let mut b = DocBuilder::default();
        b.pieces.push(PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"A\tB\x0CC\x0CD\r".to_vec()),
            prc_grpprl: None,
        });
        b.sections = vec![
            SectionSpec {
                cp_end: 4,
                grpprl: s1,
            },
            SectionSpec {
                cp_end: 8,
                grpprl: s2,
            },
        ];

        let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
        let doc_xml = read_part(&docx, "word/document.xml")?;
        assert!(doc_xml.contains("<w:tab/>"));
        assert!(doc_xml.contains("<w:pPr><w:sectPr><w:type w:val=\"nextPage\"/>"));
        assert!(doc_xml.contains("<w:br w:type=\"page\"/>"));
        assert!(doc_xml.contains("w:orient=\"landscape\""));
        Ok(())
    }
}
