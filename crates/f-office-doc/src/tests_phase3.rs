//! Unit tests for Phase 3 `[MS-ODRAW]` images/shapes/textboxes, `[MS-DOC]` `DOP`
//! compatibility flags, and adversarial ODRAW inputs.

use std::io::Write as _;

use f_office_opc::{Limits, Package};
use flate2::Compression;
use flate2::write::ZlibEncoder;

use crate::builder::{
    ChpxSpec, DocBuilder, ExtraStories, PieceEncoding, PieceSpec, SectionSpec, build_bitmap_blip,
    build_fspa, build_picf, build_plc, build_sp_container, build_tiny_png, chpx_inline_pic,
    odraw_record,
};
use crate::to_docx;

/// Minimal JPEG header/payload bytes for blip extraction tests.
const TINY_JPEG: &[u8] = &[
    0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0xFF, 0xD9,
];

fn read_part(docx: &[u8], name: &str) -> Result<String, String> {
    let pkg = Package::open(docx, &Limits::default()).map_err(|e| e.to_string())?;
    let bytes = pkg
        .read_part(name)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("missing part {name}"))?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

fn read_part_bytes(docx: &[u8], name: &str) -> Result<Vec<u8>, String> {
    let pkg = Package::open(docx, &Limits::default()).map_err(|e| e.to_string())?;
    pkg.read_part(name)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("missing part {name}"))
}

fn build_metafile_blip(rec_type: u16, inst: u16, raw: &[u8], compress: bool) -> Vec<u8> {
    let mut payload = vec![0u8; 16 + 34];
    payload[16..20].copy_from_slice(&u32::try_from(raw.len()).unwrap_or(0).to_le_bytes());
    let body = if compress {
        payload[16 + 32] = 0; // zlib compressed
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        let _ = enc.write_all(raw);
        enc.finish().unwrap_or_default()
    } else {
        payload[16 + 32] = 254; // uncompressed
        raw.to_vec()
    };
    payload.extend_from_slice(&body);
    odraw_record(0, inst, rec_type, &payload)
}

fn build_fbse(blip_rec: &[u8]) -> Vec<u8> {
    let mut payload = vec![0u8; 36];
    payload.extend_from_slice(blip_rec);
    odraw_record(2, 6, 0xF007, &payload)
}

fn build_inline_media_doc(png_raw: &[u8], emf_raw: &[u8], wmf_raw: &[u8]) -> Vec<u8> {
    let png_pic = build_picf(1440, 720, &build_bitmap_blip(0xF01E, 0x06E0, png_raw));
    let jpg_pic = build_picf(720, 720, &build_bitmap_blip(0xF01D, 0x046A, TINY_JPEG));
    let emf_pic = build_picf(
        1000,
        500,
        &build_metafile_blip(0xF01A, 0x03D4, emf_raw, true),
    );
    let wmf_pic = build_picf(
        800,
        400,
        &build_metafile_blip(0xF01B, 0x0216, wmf_raw, false),
    );
    let mut dib = vec![0u8; 44];
    dib[0..4].copy_from_slice(&40u32.to_le_bytes()); // biSize = 40
    dib[4..8].copy_from_slice(&1i32.to_le_bytes()); // biWidth = 1
    dib[8..12].copy_from_slice(&1i32.to_le_bytes()); // biHeight = 1
    dib[12..14].copy_from_slice(&1u16.to_le_bytes()); // biPlanes = 1
    dib[14..16].copy_from_slice(&24u16.to_le_bytes()); // biBitCount = 24
    let dib_pic = build_picf(360, 360, &build_bitmap_blip(0xF01F, 0x07A8, &dib));

    let mut data_stream = Vec::new();
    let mut offsets = Vec::new();
    for pic in [&png_pic, &jpg_pic, &emf_pic, &wmf_pic, &dib_pic] {
        offsets.push(u32::try_from(data_stream.len()).unwrap_or(0));
        data_stream.extend_from_slice(pic);
    }

    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(b"\x01\x01\x01\x01\x01\r".to_vec()),
        prc_grpprl: None,
    });
    b.chpx_runs = offsets
        .iter()
        .enumerate()
        .map(|(i, &off)| ChpxSpec {
            rel_start: u32::try_from(i).unwrap_or(0),
            rel_end: u32::try_from(i + 1).unwrap_or(1),
            grpprl: chpx_inline_pic(off),
        })
        .collect();
    b.sections = vec![SectionSpec {
        cp_end: 6,
        grpprl: Vec::new(),
    }];
    b.extra = ExtraStories {
        data_stream,
        ..Default::default()
    };
    b.build()
}

#[test]
fn converts_inline_png_jpeg_emf_wmf_and_dib_pictures() -> Result<(), String> {
    let png_raw = build_tiny_png([0xC0, 0x20, 0x40]);
    let emf_raw = b"\x01\x00\x00\x00EMF_PAYLOAD_SAMPLE";
    let wmf_raw = b"\x01\x00\x09\x00\x00\x03WMF_SAMPLE";
    let docx =
        to_docx(&build_inline_media_doc(&png_raw, emf_raw, wmf_raw)).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let ct_xml = read_part(&docx, "[Content_Types].xml")?;

    assert_eq!(doc_xml.matches("<wp:inline ").count(), 5);
    assert!(doc_xml.contains("<wp:extent cx=\"914400\" cy=\"457200\"/>"));
    for (part, expected) in [
        ("word/media/image1.png", png_raw.as_slice()),
        ("word/media/image2.jpeg", TINY_JPEG),
        ("word/media/image3.emf", &emf_raw[..]),
        ("word/media/image4.wmf", &wmf_raw[..]),
    ] {
        assert_eq!(read_part_bytes(&docx, part)?, expected);
    }
    assert!(read_part_bytes(&docx, "word/media/image5.bmp")?.starts_with(b"BM"));
    for ext in ["png", "jpeg", "emf", "wmf", "bmp"] {
        assert!(
            ct_xml.contains(&format!("Extension=\"{ext}\"")),
            "missing {ext}"
        );
    }
    Ok(())
}

#[test]
fn converts_floating_picture_shape_and_textbox_story() -> Result<(), String> {
    // Main story (10 bytes): "Hi \x08\x08\x08end\r" (3 floating anchors at cp 3, 4, 5)
    // Textbox story (12 bytes): "Inside box!\r"
    let png_raw = build_tiny_png([0x20, 0x60, 0xC0]);
    let main = b"Hi \x08\x08\x08end\r";
    let txbx = b"Inside box!\r";
    let mut all = Vec::new();
    all.extend_from_slice(main);
    all.extend_from_slice(txbx);

    // DggInfo: DggContainer (with 1 PNG in BStore) + 0x00 + DgContainer (3 shapes)
    let fbse = build_fbse(&build_bitmap_blip(0xF01E, 0x06E0, &png_raw));
    let bstore = odraw_record(0x0F, 1, 0xF001, &fbse);
    let dgg = odraw_record(0x0F, 0, 0xF000, &bstore);

    let sp_pic = build_sp_container(1025, 75, &[(0x0104, 1)]);
    let sp_rect = build_sp_container(
        1026,
        2, // roundRect
        &[
            (0x0181, 0x00FF_8040), // RGB(0x40, 0x80, 0xFF)
            (0x01C0, 0x0000_0080), // RGB(0x80, 0x00, 0x00)
            (0x01CB, 19_050),      // 1.5 pt stroke
        ],
    );
    let sp_txbx = build_sp_container(1027, 202, &[(0x0080, 1 << 16)]);
    let spgr = odraw_record(0x0F, 0, 0xF003, &[sp_pic, sp_rect, sp_txbx].concat());
    let dg = odraw_record(0x0F, 0, 0xF002, &spgr);
    let mut dgg_info = dgg;
    dgg_info.push(0x00);
    dgg_info.extend_from_slice(&dg);

    // PlcSpaMom: 3 anchors at cp 3, 4, 5
    // flags: bx=1(page) -> 1<<1, by=2(paragraph) -> 2<<3, wr=2(square) -> 2<<5
    let f_square = (1 << 1) | (2 << 3) | (2 << 5);
    let f_behind = (1 << 1) | (1 << 3) | (3 << 5) | 0x4000;
    let plc_spa = build_plc(
        &[3, 4, 5, 10],
        &[
            build_fspa(1025, (720, 720, 2160, 1440), f_square),
            build_fspa(1026, (1440, 1440, 2880, 2160), f_behind),
            build_fspa(1027, (2880, 720, 5040, 1440), f_square),
        ],
    );

    // PlcftxbxTxt: 1 textbox (lid=1027) spanning 0..12
    let mut ftxbxs = vec![0u8; 22];
    ftxbxs[14..18].copy_from_slice(&1027u32.to_le_bytes());
    let plc_txbx = build_plc(&[0, 12], &[ftxbxs]);

    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(all),
        prc_grpprl: None,
    });
    b.sections = vec![SectionSpec {
        cp_end: 10,
        grpprl: Vec::new(),
    }];
    b.extra = ExtraStories {
        ccp_text_override: Some(10),
        ccp_txbx: 12,
        raw_tables: vec![(40, plc_spa), (50, dgg_info), (56, plc_txbx)],
        ..Default::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;

    assert_eq!(doc_xml.matches("<wp:anchor ").count(), 3);
    for needle in [
        "behindDoc=\"1\"",
        "<wp:wrapSquare wrapText=\"bothSides\"/>",
        "<wp:wrapNone/>",
        "<pic:pic ",
        "<a:prstGeom prst=\"roundRect\">",
        "<a:solidFill><a:srgbClr val=\"4080FF\"/></a:solidFill>",
        "<a:ln w=\"19050\"><a:solidFill><a:srgbClr val=\"800000\"/></a:solidFill></a:ln>",
        "txBox=\"1\"",
        "<wps:txbx><w:txbxContent><w:p><w:r><w:t xml:space=\"preserve\">Inside box!</w:t></w:r></w:p></w:txbxContent></wps:txbx>",
    ] {
        assert!(doc_xml.contains(needle), "missing {needle} in {doc_xml}");
    }
    assert_eq!(read_part_bytes(&docx, "word/media/image1.png")?, png_raw);
    Ok(())
}

#[test]
fn translates_word2003_dop_compatibility_flags_to_settings_xml() -> Result<(), String> {
    let mut dop = vec![0u8; 544];
    // DopBase: copts60 (offset 8) = fNoTabForInd (0) | fNoSpaceRaiseLower (1) | fSuppressSpbfAfterPgBrk (2) | fWrapTrailSpaces (3)
    let copts60: u16 = 0x000F;
    dop[8..10].copy_from_slice(&copts60.to_le_bytes());
    dop[10..12].copy_from_slice(&1440u16.to_le_bytes()); // dxaTab = 1 inch
    // Dop95: copts80 (offset 84) += fPrintMet (bit 31)
    let copts80: u32 = u32::from(copts60) | (1u32 << 31);
    dop[84..88].copy_from_slice(&copts80.to_le_bytes());
    // Dop2000: offset 506 bit 13 = fMaybeFEL, offset 512 = extended bits
    dop[506..508].copy_from_slice(&(1u16 << 13).to_le_bytes());
    // bit 1=footnoteLayoutLikeWW8, 2=doNotUseHTMLParagraphAutoSpacing, 3=fDontAdjustLineHeightInTable (1 => omit adjustLineHeightInTable),
    // 4=forgetLastTabAlignment, 7=layoutRawTableWidth, 8=layoutTableRowsApart, 9=useWord97LineBreakRules,
    // 10=doNotBreakWrappedTables, 11=doNotSnapToGridInCell, 17=growAutofit
    let ext1: u32 = (1 << 1)
        | (1 << 2)
        | (1 << 3)
        | (1 << 4)
        | (1 << 7)
        | (1 << 8)
        | (1 << 9)
        | (1 << 10)
        | (1 << 11)
        | (1 << 17);
    dop[512..516].copy_from_slice(&ext1.to_le_bytes());

    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(b"Compat test\r".to_vec()),
        prc_grpprl: None,
    });
    b.extra = ExtraStories {
        raw_tables: vec![(31, dop)],
        ..Default::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let settings = read_part(&docx, "word/settings.xml")?;

    for needle in [
        "<w:defaultTabStop w:val=\"1440\"/>",
        "<w:noTabHangInd/>",
        "<w:suppressSpBfAfterPgBrk/>",
        "<w:usePrinterMetrics/>",
        "<w:wrapTrailSpaces/>",
        "<w:footnoteLayoutLikeWW8/>",
        "<w:forgetLastTabAlignment/>",
        "<w:noSpaceRaiseLower/>",
        "<w:doNotUseHTMLParagraphAutoSpacing/>",
        "<w:layoutRawTableWidth/>",
        "<w:layoutTableRowsApart/>",
        "<w:useWord97LineBreakRules/>",
        "<w:doNotBreakWrappedTables/>",
        "<w:doNotSnapToGridInCell/>",
        "<w:growAutofit/>",
        "<w:useFELayout/>",
        "w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"11\"",
    ] {
        assert!(settings.contains(needle), "missing {needle} in {settings}");
    }
    assert!(
        !settings.contains("<w:adjustLineHeightInTable/>"),
        "fDontAdjustLineHeightInTable=1 must suppress adjustLineHeightInTable"
    );
    Ok(())
}

#[test]
fn handles_corrupt_and_adversarial_odraw_records_without_panicking() -> Result<(), String> {
    // Deeply nested containers + truncated blip + invalid zlib stream + huge recLen.
    let mut bad_odraw = Vec::new();
    for _ in 0..48 {
        bad_odraw.extend_from_slice(&[0x0F, 0x00, 0x03, 0xF0, 0xFF, 0xFF, 0xFF, 0x7F]);
    }
    let bad_zlib = build_metafile_blip(0xF01A, 0x03D4, b"not-valid-zlib", false);
    let mut bad_compressed = bad_zlib;
    if let Some(comp) = bad_compressed.get_mut(8 + 16 + 32) {
        *comp = 0; // claim zlib on garbage bytes
    }
    let bad_picf = build_picf(0, 0, &bad_compressed);

    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(b"\x01\x08Safe\r".to_vec()),
        prc_grpprl: None,
    });
    b.chpx_runs = vec![ChpxSpec {
        rel_start: 0,
        rel_end: 1,
        grpprl: chpx_inline_pic(0),
    }];
    b.extra = ExtraStories {
        data_stream: bad_picf,
        raw_tables: vec![
            (
                40,
                build_plc(&[1, 7], &[build_fspa(9999, (0, 0, -50, -50), 0)]),
            ),
            (50, bad_odraw),
        ],
        ..Default::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let xml = read_part(&docx, "word/document.xml")?;
    assert!(xml.contains("Safe"));
    Ok(())
}

#[test]
fn emits_para_mark_rpr_tabs_frame_auto_spacing_and_section_controls() -> Result<(), String> {
    let mut papx = Vec::new();
    // sprmPChgTabsPapx (0xC60D): 0 del, 1 add at 1440 twips right-aligned with dot leader (jc=2, tlc=1 -> 0x0A)
    papx.extend_from_slice(&0xC60Du16.to_le_bytes());
    papx.push(5); // cb
    papx.push(0); // cDel
    papx.push(1); // cAdd
    papx.extend_from_slice(&1440i16.to_le_bytes());
    papx.push(0x0A);
    // sprmPFBeforeAuto (0x245B), sprmPFAfterAuto (0x245C), sprmPFContextualSpacing (0x246D)
    papx.extend_from_slice(&[0x5B, 0x24, 1, 0x5C, 0x24, 1, 0x6D, 0x24, 1]);
    // Frame: sprmPPc (0x261B = 0x60), sprmPDxaAbs (-4 = center), sprmPDyaAbs (1 -> y=0), sprmPWr (2 = around)
    papx.extend_from_slice(&[
        0x1B, 0x26, 0x60, 0x18, 0x84, 0xFC, 0xFF, 0x19, 0x84, 0x01, 0x00, 0x23, 0x24, 2,
    ]);

    let mut sepx = Vec::new();
    // sprmSFTitlePage (0x300A=1), sprmSFPgnRestart (0x3011=1), sprmSPgnStart97 (0x501C=5),
    // sprmSDyaLinePitch (0x9031=360), sprmSClm (0x5032=2 lines), sprmSDyaTop (0x9023=-1440 exact)
    sepx.extend_from_slice(&[0x0A, 0x30, 1, 0x11, 0x30, 1]);
    sepx.extend_from_slice(&0x501Cu16.to_le_bytes());
    sepx.extend_from_slice(&5u16.to_le_bytes());
    sepx.extend_from_slice(&0x9031u16.to_le_bytes());
    sepx.extend_from_slice(&360u16.to_le_bytes());
    sepx.extend_from_slice(&0x5032u16.to_le_bytes());
    sepx.extend_from_slice(&2u16.to_le_bytes());
    sepx.extend_from_slice(&0x9023u16.to_le_bytes());
    sepx.extend_from_slice(&(-1440i16).to_le_bytes());

    let mut dop = vec![0u8; 16];
    if let Some(b0) = dop.first_mut() {
        *b0 = 0x01; // fFacingPages -> evenAndOddHeaders
    }

    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(b"Hello\r".to_vec()),
        prc_grpprl: None,
    });
    b.papx_runs = vec![crate::builder::PapxSpec {
        rel_start: 0,
        rel_end: 6,
        istd: 0,
        grpprl: papx,
    }];
    // Paragraph mark '\r' at offset 5 gets 18 half-pt (9pt) font size
    b.chpx_runs = vec![ChpxSpec {
        rel_start: 5,
        rel_end: 6,
        grpprl: vec![0x43, 0x4A, 18, 0],
    }];
    b.sections = vec![crate::builder::SectionSpec {
        cp_end: 6,
        grpprl: sepx,
    }];
    b.extra = ExtraStories {
        raw_tables: vec![(31, dop)],
        ..Default::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let xml = read_part(&docx, "word/document.xml")?;
    let settings = read_part(&docx, "word/settings.xml")?;
    for needle in [
        "<w:tab w:val=\"right\" w:leader=\"dot\" w:pos=\"1440\"/>",
        "w:beforeAutospacing=\"1\"",
        "w:afterAutospacing=\"1\"",
        "<w:contextualSpacing/>",
        "w:xAlign=\"center\"",
        "w:y=\"0\"",
        "<w:rPr><w:sz w:val=\"18\"/></w:rPr>",
        "w:top=\"-1440\"",
        "<w:pgNumType w:start=\"5\"/>",
        "<w:titlePg/>",
        "<w:docGrid w:type=\"lines\" w:linePitch=\"360\"/>",
    ] {
        assert!(xml.contains(needle), "missing {needle} in {xml}");
    }
    assert!(settings.contains("<w:evenAndOddHeaders/>"), "{settings}");
    Ok(())
}

#[test]
fn resolves_toggle_inversion_multi_para_fields_and_form_dropdown() -> Result<(), String> {
    // Style 1 ("CapsStyle") sets caps=On; run applies sprmCFCaps(0x81 = invert) -> <w:caps w:val="0"/>.
    let style_chpx = vec![0x3B, 0x08, 1];
    let run_chpx_invert = vec![0x3B, 0x08, 0x81];

    // Multi-paragraph TOC field spanning paragraph 1 -> paragraph 2, followed by FORMDROPDOWN in para 3.
    let text = b"\x13TOC \\o \"1-3\"\x14Line1\rLine2\x15\r\x13FORMDROPDOWN \x01\x15\r";
    let pic_char_off = text
        .iter()
        .position(|&c| c == 0x01)
        .ok_or("missing pic char")?;

    // Build NilPICFAndBinData (68 bytes) + FFData (iType=2 dropdown, iRes=25 -> wDef=0 -> "Don").
    let mut data_stream = vec![0u8; 68];
    data_stream.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // version
    let bits: u16 = 0x8000 | (25 << 2) | 2; // hasListBox | iRes=25 | iType=2
    data_stream.extend_from_slice(&bits.to_le_bytes());
    data_stream.extend_from_slice(&0u16.to_le_bytes()); // cch
    data_stream.extend_from_slice(&0u16.to_le_bytes()); // hps
    // xstzName = ""
    data_stream.extend_from_slice(&[0, 0, 0, 0]);
    // wDef = 0
    data_stream.extend_from_slice(&0u16.to_le_bytes());
    // 5 empty xstz (format, help, stat, entryMcr, exitMcr)
    for _ in 0..5 {
        data_stream.extend_from_slice(&[0, 0, 0, 0]);
    }
    // hsttbDropList: fExtend=0xFFFF, cData=2, cbExtra=0, ["Don", "Dona"]
    data_stream.extend_from_slice(&[0xFF, 0xFF, 2, 0, 0, 0]);
    data_stream.extend_from_slice(&3u16.to_le_bytes());
    for u in "Don".encode_utf16() {
        data_stream.extend_from_slice(&u.to_le_bytes());
    }
    data_stream.extend_from_slice(&4u16.to_le_bytes());
    for u in "Dona".encode_utf16() {
        data_stream.extend_from_slice(&u.to_le_bytes());
    }

    let mut b = DocBuilder::default();
    b.styles.push(crate::builder::StyleSpec {
        name: "CapsStyle".to_owned(),
        is_paragraph: true,
        based_on: Some(0),
        next: None,
        papx: Vec::new(),
        chpx: style_chpx,
    });
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(text.to_vec()),
        prc_grpprl: None,
    });
    b.papx_runs = vec![crate::builder::PapxSpec {
        rel_start: 0,
        rel_end: u32::try_from(text.len()).unwrap_or(0),
        istd: 1,
        grpprl: Vec::new(),
    }];
    let pic_off_u32 = u32::try_from(pic_char_off).unwrap_or(0);
    b.chpx_runs = vec![
        ChpxSpec {
            rel_start: 14,
            rel_end: 19,
            grpprl: run_chpx_invert,
        },
        ChpxSpec {
            rel_start: pic_off_u32,
            rel_end: pic_off_u32 + 1,
            grpprl: chpx_inline_pic(0),
        },
    ];
    b.extra = ExtraStories {
        data_stream,
        ..Default::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let xml = read_part(&docx, "word/document.xml")?;
    assert!(
        xml.contains("<w:instrText xml:space=\"preserve\">TOC \\o &quot;1-3&quot;</w:instrText>"),
        "TOC instruction must not leak into visible text: {xml}"
    );
    assert!(
        xml.contains("<w:caps w:val=\"0\"/>"),
        "ToggleOperand 0x81 must invert style caps: {xml}"
    );
    assert!(
        xml.contains(">Don</w:t>"),
        "FORMDROPDOWN must emit selected FFData item: {xml}"
    );
    Ok(())
}

#[test]
fn reads_partial_trailing_cfb_sector_and_huge_papx_table_props() -> Result<(), String> {
    // Build a 1-row 2-cell table whose properties live out-of-line in Data via sprmPHugePapx (0x6646).
    let mut huge = Vec::new();
    // sprmTDefTable (0xD608): 2 cells, centers = [-108, 2000, 4000]
    let mut tdef = Vec::new();
    tdef.push(2);
    for c in [-108i16, 2000, 4000] {
        tdef.extend_from_slice(&c.to_le_bytes());
    }
    tdef.resize(tdef.len() + 40, 0); // 2 x 20-byte TC80
    huge.extend_from_slice(&0xD608u16.to_le_bytes());
    let cb_tdef = u16::try_from(tdef.len() + 1).unwrap_or(0);
    huge.extend_from_slice(&cb_tdef.to_le_bytes());
    huge.extend_from_slice(&tdef);
    // sprmTTableWidth (0xF614, spra=7 -> 3-byte operand): fts=3 (dxa), w=4108
    huge.extend_from_slice(&[0x14, 0xF6, 3]);
    huge.extend_from_slice(&4108u16.to_le_bytes());
    // sprmTFAutofit (0x3615 = 0 fixed)
    huge.extend_from_slice(&[0x15, 0x36, 0]);
    // sprmTCellPaddingDefault (0xD634): itc 0..1, grfbrc=0x0A (left+right), fts=3, w=108
    huge.extend_from_slice(&[0x34, 0xD6, 6, 0, 1, 0x0A, 3]);
    huge.extend_from_slice(&108u16.to_le_bytes());

    let mut data_stream = Vec::new();
    let huge_cb = u16::try_from(huge.len()).unwrap_or(0);
    data_stream.extend_from_slice(&huge_cb.to_le_bytes());
    data_stream.extend_from_slice(&huge);

    let mut row_papx = vec![0x16, 0x24, 1, 0x17, 0x24, 1]; // fInTable + fTtp
    row_papx.extend_from_slice(&0x6646u16.to_le_bytes());
    row_papx.extend_from_slice(&0u32.to_le_bytes()); // offset 0 in Data

    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(b"A\x07B\x07\x07".to_vec()),
        prc_grpprl: None,
    });
    b.papx_runs = vec![
        crate::builder::PapxSpec {
            rel_start: 0,
            rel_end: 4,
            istd: 0,
            grpprl: vec![0x16, 0x24, 1],
        },
        crate::builder::PapxSpec {
            rel_start: 4,
            rel_end: 5,
            istd: 0,
            grpprl: row_papx,
        },
    ];
    b.extra = ExtraStories {
        data_stream,
        ..Default::default()
    };

    let mut doc_bytes = b.build();
    // Trim trailing zero padding inside the final sector to exercise partial-sector tolerance.
    while doc_bytes.len() > 1024
        && doc_bytes.last() == Some(&0)
        && (doc_bytes.len() - 512) % 512 != 128
    {
        doc_bytes.pop();
    }

    let docx = to_docx(&doc_bytes).map_err(|e| e.to_string())?;
    let xml = read_part(&docx, "word/document.xml")?;
    for needle in [
        "<w:tblW w:w=\"4108\" w:type=\"dxa\"/>",
        "<w:tblInd w:w=\"0\" w:type=\"dxa\"/>",
        "<w:tblLayout w:type=\"fixed\"/>",
        "<w:left w:w=\"108\" w:type=\"dxa\"/>",
    ] {
        assert!(xml.contains(needle), "missing {needle} in {xml}");
    }
    Ok(())
}

#[test]
fn decodes_fbse_inline_pic_crop_rpr_footnote_ref_and_mirror_margins() -> Result<(), String> {
    let png_raw = build_tiny_png([0x10, 0x80, 0x40]);
    let sp_dummy = build_sp_container(1025, 75, &[]);
    let fbse = build_fbse(&build_bitmap_blip(0xF01E, 0x06E0, &png_raw));
    let mut pic_payload = Vec::new();
    pic_payload.extend_from_slice(&sp_dummy);
    pic_payload.extend_from_slice(&fbse);
    let mut picf = build_picf(2000, 1000, &pic_payload);
    // Set cropL=200 (10%), cropT=200 (20%) inside PICF header (offsets 36, 38).
    picf[36..38].copy_from_slice(&200i16.to_le_bytes());
    picf[38..40].copy_from_slice(&200i16.to_le_bytes());

    let mut dop = vec![0u8; 16];
    dop[6..8].copy_from_slice(&0x0020u16.to_le_bytes()); // fMirrorMargins

    let mut pic_chpx = chpx_inline_pic(0);
    pic_chpx.extend_from_slice(&[0x43, 0x4A, 28, 0]); // sprmCHps = 28 (14pt)

    let mut b = DocBuilder::default();
    // Main story (4 chars: "\x01A\x02\r") + footnote story (4 chars: "\x02Fn\r")
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(b"\x01A\x02\r\x02Fn\r".to_vec()),
        prc_grpprl: None,
    });
    b.chpx_runs = vec![
        ChpxSpec {
            rel_start: 0,
            rel_end: 1,
            grpprl: pic_chpx,
        },
        ChpxSpec {
            rel_start: 1,
            rel_end: 8,
            grpprl: Vec::new(),
        },
    ];
    b.sections = vec![SectionSpec {
        cp_end: 4,
        grpprl: Vec::new(),
    }];
    b.extra = ExtraStories {
        ccp_text_override: Some(4),
        ccp_ftn: 4,
        data_stream: picf,
        raw_tables: vec![
            (2, build_plc(&[2, 4], &[vec![1, 0]])), // PlcffndRef (2-byte FRD)
            (3, build_plc(&[0, 4], &[])),           // PlcffndTxt
            (31, dop),
        ],
        ..Default::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let ftn_xml = read_part(&docx, "word/footnotes.xml")?;
    let settings = read_part(&docx, "word/settings.xml")?;
    assert!(
        doc_xml.contains("<w:r><w:rPr><w:sz w:val=\"28\"/></w:rPr><w:drawing>"),
        "inline pic must keep run rPr: {doc_xml}"
    );
    assert!(
        doc_xml.contains("<a:srcRect l=\"10000\" t=\"20000\" r=\"0\" b=\"0\"/>"),
        "inline pic must emit crop srcRect: {doc_xml}"
    );
    assert_eq!(read_part_bytes(&docx, "word/media/image1.png")?, png_raw);
    assert!(
        ftn_xml.contains("<w:footnoteRef/>"),
        "footnote story must emit footnoteRef: {ftn_xml}"
    );
    assert!(
        settings.contains("<w:mirrorMargins/>"),
        "settings must emit mirrorMargins: {settings}"
    );
    Ok(())
}

#[test]
fn unifies_staggered_table_grid_with_tbl_ind_tc_mar_tblp_and_bidi() -> Result<(), String> {
    fn tdef_sprm(centers: &[i16]) -> Vec<u8> {
        let count = centers.len() - 1;
        let mut op = Vec::new();
        op.push(u8::try_from(count).unwrap_or(0));
        for &c in centers {
            op.extend_from_slice(&c.to_le_bytes());
        }
        op.resize(op.len() + count * 20, 0);
        let mut out = Vec::new();
        out.extend_from_slice(&0xD608u16.to_le_bytes());
        out.extend_from_slice(&u16::try_from(op.len() + 1).unwrap_or(0).to_le_bytes());
        out.extend_from_slice(&op);
        out
    }

    // Row 0: 1 cell [-108, 4000], tblInd=0, tcMar left/right=144, bidiVisual, floating center/0
    let mut row0 = vec![0x16, 0x24, 1, 0x17, 0x24, 1];
    row0.extend_from_slice(&tdef_sprm(&[-108, 4000]));
    row0.extend_from_slice(&[0x61, 0xF6, 3, 0, 0]); // sprmTTableIndent = dxa 0
    row0.extend_from_slice(&[0x32, 0xD6, 6, 0, 1, 0x0A, 3, 144, 0]); // sprmTCellPadding
    row0.extend_from_slice(&[0x0B, 0x56, 1, 0]); // sprmTFBiDi = 1
    row0.extend_from_slice(&[0x0D, 0x36, 0x50]); // sprmTPc (h=margin, v=page)
    row0.extend_from_slice(&0x940Eu16.to_le_bytes());
    row0.extend_from_slice(&(-4i16).to_le_bytes()); // center
    row0.extend_from_slice(&0x940Fu16.to_le_bytes());
    row0.extend_from_slice(&1i16.to_le_bytes()); // y = 0

    // Row 1: 2 cells [1000, 2500, 4000] -> gridBefore=1 (wBefore=1108)
    let mut row1 = vec![0x16, 0x24, 1, 0x17, 0x24, 1];
    row1.extend_from_slice(&tdef_sprm(&[1000, 2500, 4000]));

    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(b"R0\x07\x07B1\x07B2\x07\x07".to_vec()),
        prc_grpprl: None,
    });
    b.papx_runs = vec![
        crate::builder::PapxSpec {
            rel_start: 0,
            rel_end: 3,
            istd: 0,
            grpprl: vec![0x16, 0x24, 1],
        },
        crate::builder::PapxSpec {
            rel_start: 3,
            rel_end: 4,
            istd: 0,
            grpprl: row0,
        },
        crate::builder::PapxSpec {
            rel_start: 4,
            rel_end: 10,
            istd: 0,
            grpprl: vec![0x16, 0x24, 1],
        },
        crate::builder::PapxSpec {
            rel_start: 10,
            rel_end: 11,
            istd: 0,
            grpprl: row1,
        },
    ];

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let xml = read_part(&docx, "word/document.xml")?;
    for needle in [
        "<w:tblGrid><w:gridCol w:w=\"1108\"/><w:gridCol w:w=\"1500\"/><w:gridCol w:w=\"1500\"/></w:tblGrid>",
        "<w:gridSpan w:val=\"3\"/>",
        "<w:gridBefore w:val=\"1\"/><w:wBefore w:w=\"1108\" w:type=\"dxa\"/>",
        "<w:tblInd w:w=\"0\" w:type=\"dxa\"/>",
        "<w:tcMar><w:left w:w=\"144\" w:type=\"dxa\"/><w:right w:w=\"144\" w:type=\"dxa\"/></w:tcMar>",
        "<w:bidiVisual/>",
        "w:vertAnchor=\"page\" w:horzAnchor=\"margin\" w:tblpXSpec=\"center\" w:tblpY=\"0\"",
    ] {
        assert!(xml.contains(needle), "missing {needle} in {xml}");
    }
    Ok(())
}

fn build_odraw_sprm_test_doc() -> Vec<u8> {
    // Floating textbox shape spid=2000 with custom insets, anchor=ctr, spAutoFit, center align, 90deg rot.
    let sp = build_sp_container(
        2000,
        202,
        &[
            (0x0004, 90u32 << 16), // rotation = 90 deg
            (0x0080, 1u32 << 16),  // lTxid -> textbox 1
            (0x0081, 270_000),     // lIns
            (0x0082, 180_000),     // tIns
            (0x0087, 1),           // anchor = ctr
            (0x00BF, 0x0002_0002), // fFitShapeToText = true
            (0x038F, 2),           // posh = center
            (0x0390, 1),           // posrelh = page
        ],
    );
    let dg = odraw_record(0x0F, 0, 0xF002, &sp);
    let fspa = build_fspa(2000, (0, 0, 1440, 720), 0x0060);
    let mut ftxbxs = vec![0u8; 22];
    ftxbxs[14..18].copy_from_slice(&2000u32.to_le_bytes());

    let papx = vec![
        // sprmPShd (0xC64D, 10B): cvFore=auto, cvBack=AABBCC, ipat=0
        0x4D, 0xC6, 10, 0, 0, 0, 0xFF, 0xAA, 0xBB, 0xCC, 0, 0, 0,
        // sprmPBrcBottom (0xC650, 8B): cv=112233, sz=8, single=1, space=4
        0x50, 0xC6, 8, 0x11, 0x22, 0x33, 0, 8, 1, 4, 0,
        // autoSpaceDE=0, suppressAutoHyphens=1, dxcLeft=200, dylBefore=100
        0x37, 0x24, 0, 0x2A, 0x24, 1, 0x56, 0x44, 200, 0, 0x58, 0x44, 100, 0,
    ];
    let chpx_sym = vec![
        0x55, 0x08, 1, 0x09, 0x6A, 1, 0, 0xB7, 0x00, // fSpec=1, Symbol(ftc=1, 0x00B7)
        0x52, 0x48, 120, 0, // sprmCCharScale = 120
    ];
    let sepx = vec![
        0x0B, 0x50, 1, 0, 0x05, 0x30, 0, // 2 uneven columns
        0x03, 0xF2, 0, 0xA0, 0x0F, 0x04, 0xF2, 0, 0xD0, 0x02, // col 0 w=4000 space=720
        0x03, 0xF2, 1, 0xB8, 0x0B, // col 1 w=3000
        0x0E, 0x30, 2, 0x1A, 0x30, 1, // lowerRoman, vAlign=center
        0x30, 0x70, 0x00, 0x10, 0x00, 0x00, // charSpace=4096
    ];

    let b = DocBuilder {
        fonts: vec!["Times New Roman".to_owned(), "Symbol".to_owned()],
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"\x08(\rBox\r".to_vec()),
            prc_grpprl: None,
        }],
        papx_runs: vec![crate::builder::PapxSpec {
            rel_start: 0,
            rel_end: 3,
            istd: 0,
            grpprl: papx,
        }],
        chpx_runs: vec![
            ChpxSpec {
                rel_start: 0,
                rel_end: 1,
                grpprl: Vec::new(),
            },
            ChpxSpec {
                rel_start: 1,
                rel_end: 2,
                grpprl: chpx_sym,
            },
            ChpxSpec {
                rel_start: 2,
                rel_end: 7,
                grpprl: Vec::new(),
            },
        ],
        sections: vec![SectionSpec {
            cp_end: 3,
            grpprl: sepx,
        }],
        extra: ExtraStories {
            ccp_text_override: Some(3),
            ccp_txbx: 4,
            raw_tables: vec![
                (40, build_plc(&[0, 3], &[fspa])),
                (50, dg),
                (56, build_plc(&[0, 4], &[ftxbxs])),
            ],
            ..Default::default()
        },
        ..DocBuilder::default()
    };
    b.build()
}

#[test]
fn emits_odraw_body_pr_anchor_overrides_and_para_char_sect_sprms() -> Result<(), String> {
    let docx = to_docx(&build_odraw_sprm_test_doc()).map_err(|e| e.to_string())?;
    let xml = read_part(&docx, "word/document.xml")?;
    for needle in [
        "<wp:positionH relativeFrom=\"page\"><wp:align>center</wp:align></wp:positionH>",
        "rot=\"5400000\"",
        "<wps:bodyPr lIns=\"270000\" tIns=\"180000\" anchor=\"ctr\"><a:spAutoFit/></wps:bodyPr>",
        "<w:pBdr><w:bottom w:val=\"single\" w:sz=\"8\" w:space=\"4\" w:color=\"112233\"/></w:pBdr>",
        "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"AABBCC\"/>",
        "<w:suppressAutoHyphens/>",
        "<w:autoSpaceDE w:val=\"0\"/>",
        "w:beforeLines=\"100\"",
        "w:leftChars=\"200\"",
        "<w:w w:val=\"120\"/>",
        "<w:sym w:font=\"Symbol\" w:char=\"00B7\"/>",
        "<w:pgNumType w:fmt=\"lowerRoman\"/>",
        "<w:cols w:num=\"2\" w:space=\"720\" w:equalWidth=\"0\"><w:col w:w=\"4000\" w:space=\"720\"/><w:col w:w=\"3000\" w:space=\"0\"/></w:cols>",
        "<w:vAlign w:val=\"center\"/>",
        "w:charSpace=\"4096\"",
    ] {
        assert!(xml.contains(needle), "missing {needle} in {xml}");
    }
    Ok(())
}

#[test]
fn emits_hyphens_col_break_list_suppress_pseudo_inline_and_dop_hyphenation() -> Result<(), String> {
    let sp = build_sp_container(
        3000,
        202,
        &[
            (0x03BF, 0x8200_8000), // layoutInCell=1, allowOverlap=0
            (0x053F, 0x0001_0001), // fPseudoInline=1
        ],
    );
    let dg = odraw_record(0x0F, 0, 0xF002, &sp);
    let fspa = build_fspa(3000, (0, 0, 2000, 1000), 0x0060);

    let mut dop = vec![0u8; 20];
    dop[4..6].copy_from_slice(&0x1000u16.to_le_bytes()); // fAutoHyphen=1, fHyphCapitals=0
    dop[10..12].copy_from_slice(&720u16.to_le_bytes());
    dop[14..16].copy_from_slice(&425u16.to_le_bytes()); // dxaHotZ
    dop[16..18].copy_from_slice(&2u16.to_le_bytes()); // cConsecHypLim

    let b = DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"a\x1fb\x1ec\x0ed\x08\r".to_vec()),
            prc_grpprl: None,
        }],
        papx_runs: vec![crate::builder::PapxSpec {
            rel_start: 0,
            rel_end: 9,
            istd: 0,
            grpprl: vec![0x0B, 0x46, 0x00, 0x00], // sprmPIlfo = 0
        }],
        extra: ExtraStories {
            raw_tables: vec![(31, dop), (40, build_plc(&[7, 9], &[fspa])), (50, dg)],
            ..Default::default()
        },
        ..DocBuilder::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let settings_xml = read_part(&docx, "word/settings.xml")?;
    for needle in [
        "<w:numPr><w:numId w:val=\"0\"/></w:numPr>",
        "<w:softHyphen/>",
        "<w:noBreakHyphen/>",
        "<w:br w:type=\"column\"/>",
        "<wp:inline ",
        "cx=\"1270000\" cy=\"635000\"",
    ] {
        assert!(doc_xml.contains(needle), "missing {needle} in {doc_xml}");
    }
    for needle in [
        "<w:autoHyphenation/>",
        "<w:consecutiveHyphenLimit w:val=\"2\"/>",
        "<w:hyphenationZone w:val=\"425\"/>",
        "<w:doNotHyphenateCaps/>",
    ] {
        assert!(
            settings_xml.contains(needle),
            "missing {needle} in {settings_xml}"
        );
    }
    Ok(())
}

fn build_grouped_shape_dgg() -> Vec<u8> {
    let mut pat_hdr = Vec::new();
    pat_hdr.extend_from_slice(&1024u32.to_le_bytes());
    pat_hdr.extend_from_slice(&0x05u32.to_le_bytes()); // fGroup | fPatriarch
    let pat_sp = odraw_record(0x0F, 0, 0xF004, &odraw_record(0x02, 0, 0xF00A, &pat_hdr));

    let mut spgr_bounds = Vec::new();
    for v in [100i32, 200, 1100, 700] {
        spgr_bounds.extend_from_slice(&v.to_le_bytes());
    }
    let mut grp_hdr = Vec::new();
    grp_hdr.extend_from_slice(&1027u32.to_le_bytes());
    grp_hdr.extend_from_slice(&0x201u32.to_le_bytes()); // fGroup
    let mut grp_head_body = odraw_record(0x01, 0, 0xF009, &spgr_bounds);
    grp_head_body.extend_from_slice(&odraw_record(0x02, 0, 0xF00A, &grp_hdr));
    let grp_head = odraw_record(0x0F, 0, 0xF004, &grp_head_body);

    let mut child_hdr = Vec::new();
    child_hdr.extend_from_slice(&1028u32.to_le_bytes());
    child_hdr.extend_from_slice(&0xA02u32.to_le_bytes());
    let mut child_anchor = Vec::new();
    for v in [150i32, 250, 950, 650] {
        child_anchor.extend_from_slice(&v.to_le_bytes());
    }
    let mut child_body = odraw_record(0x02, 202, 0xF00A, &child_hdr);
    child_body.extend_from_slice(&odraw_record(0x00, 0, 0xF00F, &child_anchor));
    let child_sp = odraw_record(0x0F, 0, 0xF004, &child_body);

    let mut user_grp_body = grp_head;
    user_grp_body.extend_from_slice(&child_sp);
    let user_grp = odraw_record(0x0F, 0, 0xF003, &user_grp_body);

    let mut pat_body = pat_sp;
    pat_body.extend_from_slice(&user_grp);
    let root_spgr = odraw_record(0x0F, 0, 0xF003, &pat_body);
    odraw_record(0x0F, 0, 0xF002, &root_spgr)
}

#[test]
fn emits_odraw_grouped_shapes_and_custom_footnote_mark() -> Result<(), String> {
    let fspa = build_fspa(1027, (0, 0, 1440, 720), 0x0060);
    let mut ftxbxs = vec![0u8; 22];
    ftxbxs[14..18].copy_from_slice(&1028u32.to_le_bytes());

    let b = DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"Hi*\x08\rNote\rGrp\r".to_vec()),
            prc_grpprl: None,
        }],
        extra: ExtraStories {
            ccp_text_override: Some(5),
            ccp_ftn: 5,
            ccp_txbx: 4,
            raw_tables: vec![
                (2, build_plc(&[2, 5], &[vec![0, 0]])), // PlcffndRef: ref_cp=2 ('*'), frd=0
                (3, build_plc(&[0, 5], &[])),           // PlcffndTxt
                (40, build_plc(&[3, 5], &[fspa])),
                (50, build_grouped_shape_dgg()),
                (56, build_plc(&[0, 4], &[ftxbxs])),
            ],
            ..Default::default()
        },
        ..DocBuilder::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let xml = read_part(&docx, "word/document.xml")?;
    for needle in [
        "<w:footnoteReference w:customMarkFollows=\"1\" w:id=\"1\"/><w:t xml:space=\"preserve\">*</w:t>",
        "<wpg:wgp xmlns:wpg=\"http://schemas.microsoft.com/office/word/2010/wordprocessingGroup\">",
        "<a:chOff x=\"100\" y=\"200\"/><a:chExt cx=\"1000\" cy=\"500\"/>",
        "<a:off x=\"150\" y=\"250\"/><a:ext cx=\"800\" cy=\"400\"/>",
        "<w:t xml:space=\"preserve\">Grp</w:t>",
    ] {
        assert!(xml.contains(needle), "missing {needle} in {xml}");
    }
    Ok(())
}

#[test]
fn emits_cs_font_hint_lang_text_align_cjk_flags_and_rtl_logical_jc() -> Result<(), String> {
    let papx = vec![
        0x41, 0x24, 1, // sprmPFBiDi = 1
        0x03, 0x24, 2, // sprmPJc80 = 2 (physical right -> logical left in RTL!)
        0x0F, 0x84, 0xA0,
        0x00, // sprmPDxaLeft80 = 160 (physical left -> logical right in RTL!)
        0x0E, 0x84, 0x50,
        0x00, // sprmPDxaRight80 = 80 (physical right -> logical left in RTL!)
        0x39, 0x44, 1, 0, // sprmPWAlignFont = 1 (center)
        0x33, 0x24, 0, // sprmPFKinsoku = 0
        0x34, 0x24, 1, // sprmPFWordWrap = 1
    ];
    let chpx = vec![
        0x82, 0x08, 1, // sprmCFComplexScripts = 1
        0x5A, 0x08, 0, // sprmCFBiDi = 0 (explicit rtl=0)
        0x6F, 0x28, 1, // sprmCFIdctHint = 1 (eastAsia)
        0x73, 0x48, 0x09, 0x04, // en-US
        0x74, 0x48, 0x04, 0x08, // zh-CN
        0x5F, 0x48, 0x29, 0x04, // fa-IR
    ];
    let b = DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"RTL\r".to_vec()),
            prc_grpprl: None,
        }],
        papx_runs: vec![crate::builder::PapxSpec {
            rel_start: 0,
            rel_end: 4,
            istd: 0,
            grpprl: papx,
        }],
        chpx_runs: vec![ChpxSpec {
            rel_start: 0,
            rel_end: 4,
            grpprl: chpx,
        }],
        ..DocBuilder::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let xml = read_part(&docx, "word/document.xml")?;
    for needle in [
        "<w:bidi/>",
        "<w:kinsoku w:val=\"0\"/>",
        "<w:wordWrap/>",
        "<w:ind w:left=\"80\" w:right=\"160\"/>",
        "<w:jc w:val=\"left\"/>",
        "<w:textAlignment w:val=\"center\"/>",
        "<w:rFonts w:hint=\"eastAsia\"/>",
        "<w:rtl w:val=\"0\"/>",
        "<w:cs/>",
        "<w:lang w:val=\"en-US\" w:eastAsia=\"zh-CN\" w:bidi=\"fa-IR\"/>",
    ] {
        assert!(xml.contains(needle), "missing {needle} in {xml}");
    }
    Ok(())
}
