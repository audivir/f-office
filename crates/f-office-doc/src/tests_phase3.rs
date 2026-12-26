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
fn wraps_wmf_blip_with_placeable_header_from_pt_size_and_clamps_to_i16_max() -> Result<(), String> {
    let build_wmf_with_pt = |raw: &[u8], pt_w: i32, pt_h: i32| {
        let mut payload = vec![0u8; 16 + 34];
        payload[16..20].copy_from_slice(&u32::try_from(raw.len()).unwrap_or(0).to_le_bytes());
        payload[16 + 20..16 + 24].copy_from_slice(&pt_w.to_le_bytes());
        payload[16 + 24..16 + 28].copy_from_slice(&pt_h.to_le_bytes());
        payload[16 + 32] = 254; // uncompressed
        payload.extend_from_slice(raw);
        let blip = odraw_record(0, 0x0216, 0xF01B, &payload);
        build_picf(800, 400, &blip)
    };
    let raw_wmf = b"\x01\x00\x09\x00\x00\x03WMF_BODY";
    // Already-placeable WMF (starts with 0x9AC6CDD7).
    let mut already_placeable = 0x9AC6_CDD7_u32.to_le_bytes().to_vec();
    already_placeable.extend_from_slice(&[0u8; 18]);
    already_placeable.extend_from_slice(raw_wmf);

    let pics = [
        // Normal 2" x 1" (1_828_800 x 914_400 EMU -> 5_080 x 2_540 hundredths mm).
        build_wmf_with_pt(raw_wmf, 1_828_800, 914_400),
        // Oversized (107_766_000 x 152_409_600 EMU -> clamped to 32_767 x 32_767).
        build_wmf_with_pt(raw_wmf, 107_766_000, 152_409_600),
        // Already placeable: passed through untouched.
        build_wmf_with_pt(&already_placeable, 1_828_800, 914_400),
    ];
    let mut data_stream = Vec::new();
    let mut offsets = Vec::new();
    for pic in &pics {
        offsets.push(u32::try_from(data_stream.len()).unwrap_or(0));
        data_stream.extend_from_slice(pic);
    }
    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(b"\x01\x01\x01\r".to_vec()),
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
        cp_end: 4,
        grpprl: Vec::new(),
    }];
    b.extra = ExtraStories {
        data_stream,
        ..Default::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let parse_hdr = |bytes: &[u8]| -> (u32, i16, i16, u16, u16) {
        let key = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let right = i16::from_le_bytes([bytes[10], bytes[11]]);
        let bottom = i16::from_le_bytes([bytes[12], bytes[13]]);
        let inch = u16::from_le_bytes([bytes[14], bytes[15]]);
        let xor = (0..11).fold(0u16, |acc, idx| {
            acc ^ u16::from_le_bytes([bytes[idx * 2], bytes[idx * 2 + 1]])
        });
        (key, right, bottom, inch, xor)
    };

    let wmf1 = read_part_bytes(&docx, "word/media/image1.wmf")?;
    assert_eq!(parse_hdr(&wmf1), (0x9AC6_CDD7, 5_080, 2_540, 2_540, 0));
    assert_eq!(&wmf1[22..], raw_wmf);

    let wmf2 = read_part_bytes(&docx, "word/media/image2.wmf")?;
    assert_eq!(parse_hdr(&wmf2), (0x9AC6_CDD7, 32_767, 32_767, 2_540, 0));
    assert_eq!(&wmf2[22..], raw_wmf);

    let wmf3 = read_part_bytes(&docx, "word/media/image3.wmf")?;
    assert_eq!(wmf3, already_placeable);
    Ok(())
}

#[test]
fn emits_floating_wmf_picture_as_vml_pict_with_crop_and_wrap() -> Result<(), String> {
    let raw_wmf = b"\x01\x00\x09\x00\x00\x03WMF_FLOAT";
    let mut blip_payload = vec![0u8; 16 + 34];
    blip_payload[16..20].copy_from_slice(&u32::try_from(raw_wmf.len()).unwrap_or(0).to_le_bytes());
    blip_payload[16 + 20..16 + 24].copy_from_slice(&1_828_800_i32.to_le_bytes());
    blip_payload[16 + 24..16 + 28].copy_from_slice(&914_400_i32.to_le_bytes());
    blip_payload[16 + 32] = 254;
    blip_payload.extend_from_slice(raw_wmf);
    let blip_rec = odraw_record(0, 0x0216, 0xF01B, &blip_payload);
    let bstore = odraw_record(0x0F, 1, 0xF001, &build_fbse(&blip_rec));
    let dgg = odraw_record(0x0F, 0, 0xF000, &bstore);

    // Floating picture shape (spid=1025, pib=1, cropLeft=10% = 6554/65536).
    let sp = build_sp_container(
        1025,
        75,
        &[
            (0x0104, 1),
            (0x0102, 6_554),
            (0x0204, 0x8000),
            (0x0205, (-76_200_i32).cast_unsigned()),
            (0x023F, 0x0002_0002),
        ],
    );
    let spgr = odraw_record(0x0F, 0, 0xF003, &sp);
    let dg = odraw_record(0x0F, 0, 0xF002, &spgr);
    let mut dgg_info = dgg;
    dgg_info.push(0x00);
    dgg_info.extend_from_slice(&dg);

    // FSPA: bx=0 (margin), by=0 (margin), wr=2 (square), behind=0x4000.
    let fspa = build_fspa(1025, (720, 360, 2880, 1800), (2 << 5) | 0x4000);
    let plc_spa = build_plc(&[0, 2], &[fspa]);

    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(b"\x08\r".to_vec()),
        prc_grpprl: None,
    });
    b.sections = vec![SectionSpec {
        cp_end: 2,
        grpprl: Vec::new(),
    }];
    b.extra = ExtraStories {
        raw_tables: vec![(40, plc_spa), (50, dgg_info)],
        ..Default::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    for needle in [
        "<w:pict><v:shape ",
        "mso-position-horizontal-relative:margin",
        "mso-position-vertical-relative:margin",
        "z-index:-1\"",
        "<v:shadow on=\"t\" color=\"#808080\" offset=\"-6.0000pt,2.0000pt\" \
         opacity=\"32768f\"/><v:imagedata r:id=\"rId4\" cropleft=\"6554f\"/>",
        "<w10:wrap type=\"square\" side=\"both\"/>",
    ] {
        assert!(doc_xml.contains(needle), "missing {needle} in {doc_xml}");
    }
    let wmf = read_part_bytes(&docx, "word/media/image1.wmf")?;
    assert_eq!(&wmf[0..4], &0x9AC6_CDD7_u32.to_le_bytes());
    assert_eq!(&wmf[22..], raw_wmf);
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
    // Dop95: copts80 (offset 84) += fPrintMet (bit 31) + modern defaults for negative-sense
    // bits 12..15 & 20 so only the requested legacy flags emit.
    let copts80: u32 = u32::from(copts60) | 0x0010_F000 | (1u32 << 31);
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
fn dop_copts80_maps_top_spacing_and_exact_line_bits_correctly() -> Result<(), String> {
    let settings_for = |bit: u32| -> Result<String, String> {
        let mut dop = vec![0u8; 88];
        let copts80: u32 = (0xF << 12) | (1 << 20) | (1 << bit);
        dop[84..88].copy_from_slice(&copts80.to_le_bytes());
        let mut b = DocBuilder::default();
        b.pieces.push(PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"x\r".to_vec()),
            prc_grpprl: None,
        });
        b.extra = ExtraStories {
            raw_tables: vec![(31, dop)],
            ..Default::default()
        };
        let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
        read_part(&docx, "word/settings.xml")
    };

    for (bit, expected, absent_a, absent_b) in [
        (
            16,
            "<w:suppressSpacingAtTopOfPage/>",
            "<w:suppressTopSpacingWP/>",
            "<w:noExtraLineSpacing/>",
        ),
        (
            22,
            "<w:suppressTopSpacingWP/>",
            "<w:noExtraLineSpacing/>",
            "<w:suppressSpacingAtTopOfPage/>",
        ),
        (
            27,
            "<w:noExtraLineSpacing/>",
            "<w:suppressSpacingAtTopOfPage/>",
            "<w:suppressTopSpacingWP/>",
        ),
    ] {
        let xml = settings_for(bit)?;
        assert!(
            xml.contains(expected),
            "bit {bit} missing {expected}: {xml}"
        );
        assert!(!xml.contains(absent_a), "bit {bit} unexpected {absent_a}");
        assert!(!xml.contains(absent_b), "bit {bit} unexpected {absent_b}");
    }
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
        xml.contains(
            "<w:ffData><w:ddList><w:default w:val=\"0\"/>\
             <w:listEntry w:val=\"Don\"/><w:listEntry w:val=\"Dona\"/></w:ddList></w:ffData>"
        ),
        "FORMDROPDOWN must emit w:ffData/w:ddList with default and list entries: {xml}"
    );
    assert!(
        !xml.contains(">Don</w:t>"),
        "FORMDROPDOWN must not synthesize plain text result outside w:ddList: {xml}"
    );
    assert_formdropdown_explicit_result(&mut b)
}

fn assert_formdropdown_explicit_result(b: &mut DocBuilder) -> Result<(), String> {
    // Explicit iRes=1 must emit <w:result w:val="1"/> alongside <w:default w:val="0"/>.
    let explicit_bits: u16 = 0x8000 | (1 << 2) | 2;
    if let Some(slot) = b.extra.data_stream.get_mut(72..74) {
        slot.copy_from_slice(&explicit_bits.to_le_bytes());
    }
    let docx_res = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let xml_res = read_part(&docx_res, "word/document.xml")?;
    assert!(
        xml_res.contains(
            "<w:ffData><w:ddList><w:result w:val=\"1\"/><w:default w:val=\"0\"/>\
             <w:listEntry w:val=\"Don\"/><w:listEntry w:val=\"Dona\"/></w:ddList></w:ffData>"
        ),
        "FORMDROPDOWN with iRes=1 must emit w:result and w:default: {xml_res}"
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

/// A drawing whose group holds one child of `shape_type` with the child anchor `child_box`.
fn build_grouped_shape_dgg(shape_type: u16, child_box: [i32; 4]) -> Vec<u8> {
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
    for v in child_box {
        child_anchor.extend_from_slice(&v.to_le_bytes());
    }
    let mut child_body = odraw_record(0x02, shape_type, 0xF00A, &child_hdr);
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
                (50, build_grouped_shape_dgg(202, [150, 250, 950, 650])),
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

/// The main part of the DOCX file of a document whose one floating drawing, the shape or group
/// `spid` of `dgg_info`, has the anchor box `box_twips` in twips.
fn floating_drawing_docx(
    spid: u32,
    box_twips: (i32, i32, i32, i32),
    dgg_info: Vec<u8>,
) -> Result<String, String> {
    let b = DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"\x08\r".to_vec()),
            prc_grpprl: None,
        }],
        extra: ExtraStories {
            raw_tables: vec![
                (
                    40,
                    build_plc(&[0, 2], &[build_fspa(spid, box_twips, 3 << 5)]),
                ),
                (50, dgg_info),
            ],
            ..Default::default()
        },
        ..DocBuilder::default()
    };
    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    read_part(&docx, "word/document.xml")
}

#[test]
fn stacks_floating_drawings_in_the_order_of_their_records() -> Result<(), String> {
    // The patriarch, then rectangle 1026, then rectangle 1025: the later record lies above,
    // though its anchor comes first in the text.
    let mut patriarch_fsp = 1024_u32.to_le_bytes().to_vec();
    patriarch_fsp.extend_from_slice(&0x0000_0005_u32.to_le_bytes());
    let mut shapes = odraw_record(0x0F, 0, 0xF004, &odraw_record(2, 0, 0xF00A, &patriarch_fsp));
    shapes.extend_from_slice(&build_sp_container(1026, 1, &[]));
    shapes.extend_from_slice(&build_sp_container(1025, 1, &[]));
    let mut dgg_info = odraw_record(0x0F, 0, 0xF000, &[]);
    dgg_info.push(0x00);
    dgg_info.extend_from_slice(&odraw_record(
        0x0F,
        0,
        0xF002,
        &odraw_record(0x0F, 0, 0xF003, &shapes),
    ));
    let b = DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"\x08\x08\r".to_vec()),
            prc_grpprl: None,
        }],
        extra: ExtraStories {
            raw_tables: vec![
                (
                    40,
                    build_plc(
                        &[0, 1, 3],
                        &[
                            build_fspa(1025, (0, 0, 1440, 1440), 3 << 5),
                            build_fspa(1026, (720, 720, 2160, 2160), 3 << 5),
                        ],
                    ),
                ),
                (50, dgg_info),
            ],
            ..Default::default()
        },
        ..DocBuilder::default()
    };
    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let xml = read_part(&docx, "word/document.xml")?;
    let heights: Vec<&str> = xml
        .split("relativeHeight=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect();
    assert_eq!(heights, ["2", "1"], "{xml}");
    Ok(())
}

#[test]
fn keeps_the_zero_height_of_a_flat_line_and_of_a_flat_child_line() -> Result<(), String> {
    let line = build_sp_container(1025, 20, &[]);
    let spgr = odraw_record(0x0F, 0, 0xF003, &line);
    let mut dgg_info = odraw_record(0x0F, 0, 0xF000, &[]);
    dgg_info.push(0x00);
    dgg_info.extend_from_slice(&odraw_record(0x0F, 0, 0xF002, &spgr));
    let xml = floating_drawing_docx(1025, (1440, 1000, 9000, 1000), dgg_info)?;
    let extent = format!("<wp:extent cx=\"{}\" cy=\"0\"/>", 7560 * 635);
    assert!(xml.contains(&extent), "missing {extent} in {xml}");

    let group = build_grouped_shape_dgg(20, [150, 250, 950, 250]);
    let xml = floating_drawing_docx(1027, (0, 0, 1440, 720), group)?;
    let child = "<a:off x=\"150\" y=\"250\"/><a:ext cx=\"800\" cy=\"0\"/>";
    assert!(xml.contains(child), "missing {child} in {xml}");
    Ok(())
}

/// The main part of the DOCX file of a document whose one floating line has the properties
/// `props`.
fn floating_line_docx(props: &[(u16, u32)]) -> Result<String, String> {
    let line = build_sp_container(1025, 20, props);
    let spgr = odraw_record(0x0F, 0, 0xF003, &line);
    let mut dgg_info = odraw_record(0x0F, 0, 0xF000, &[]);
    dgg_info.push(0x00);
    dgg_info.extend_from_slice(&odraw_record(0x0F, 0, 0xF002, &spgr));
    floating_drawing_docx(1025, (1440, 1000, 9000, 1000), dgg_info)
}

#[test]
fn takes_the_dash_of_a_line_from_its_dashing_and_not_from_its_join_style() -> Result<(), String> {
    let dotted = floating_line_docx(&[(0x01CE, 2)])?;
    let dot = "<a:prstDash val=\"sysDot\"/>";
    assert!(dotted.contains(dot), "missing {dot} in {dotted}");

    let mitered = floating_line_docx(&[(0x01D6, 1)])?;
    assert!(
        !mitered.contains("<a:prstDash"),
        "a join style gave a dash in {mitered}"
    );
    Ok(())
}

#[test]
fn gives_a_line_the_ends_of_its_cap_style() -> Result<(), String> {
    for (style, cap) in [(0, "rnd"), (1, "sq"), (2, "flat")] {
        let xml = floating_line_docx(&[(0x01CE, 2), (0x01D7, style)])?;
        let line = format!("<a:ln w=\"9525\" cap=\"{cap}\">");
        assert!(xml.contains(&line), "missing {line} in {xml}");
    }
    let plain = floating_line_docx(&[])?;
    assert!(
        plain.contains("<a:ln w=\"9525\">"),
        "a line without a cap style gave a cap in {plain}"
    );
    Ok(())
}

/// The main part of the DOCX file of a document whose one floating rectangle has the
/// properties `props`.
fn floating_rectangle_docx(props: &[(u16, u32)]) -> Result<String, String> {
    let rectangle = build_sp_container(1025, 1, props);
    let spgr = odraw_record(0x0F, 0, 0xF003, &rectangle);
    let mut dgg_info = odraw_record(0x0F, 0, 0xF000, &[]);
    dgg_info.push(0x00);
    dgg_info.extend_from_slice(&odraw_record(0x0F, 0, 0xF002, &spgr));
    floating_drawing_docx(1025, (1440, 1440, 4320, 2880), dgg_info)
}

/// The `document.xml` of a document whose one paragraph holds an inline shape of the
/// properties `props` that holds no picture, behind a `PICF` of 468 by 12 pt.
fn inline_shape_docx(props: &[(u16, u32)]) -> Result<String, String> {
    let mut picf = build_picf(9360, 240, &[]);
    picf.truncate(68);
    picf.extend_from_slice(&build_sp_container(1025, 1, props));
    let total = i32::try_from(picf.len()).map_err(|e| e.to_string())?;
    picf[0..4].copy_from_slice(&total.to_le_bytes());
    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(b"\x01\r".to_vec()),
        prc_grpprl: None,
    });
    b.chpx_runs = vec![ChpxSpec {
        rel_start: 0,
        rel_end: 1,
        grpprl: chpx_inline_pic(0),
    }];
    b.sections = vec![SectionSpec {
        cp_end: 2,
        grpprl: Vec::new(),
    }];
    b.extra = ExtraStories {
        data_stream: picf,
        ..Default::default()
    };
    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    read_part(&docx, "word/document.xml")
}

#[test]
fn writes_an_inline_rule_as_a_vml_rule_of_the_size_of_its_own_properties() -> Result<(), String> {
    // Word's own gray rule: centered and standard, 1.5 pt high, the fill on and the line off.
    let gray = inline_shape_docx(&[
        (0x0181, 0x00A0_A0A0),
        (0x01BF, 0x0010_0010),
        (0x01FF, 0x0008_0000),
        (0x0394, 1),
        (0x0395, 30),
        (0x03BF, 0x2800_2800),
    ])?;
    let want = "style=\"width:0.0000pt;height:1.5000pt\" o:hralign=\"center\" o:hrstd=\"t\" \
                o:hr=\"t\" fillcolor=\"#A0A0A0\" stroked=\"f\"/></w:pict>";
    assert!(gray.contains(want), "missing {want} in {gray}");

    // With `pctHR` 0 the width of `dxWidthHR`, and without `dxHeightHR` a height of 0.
    let written = inline_shape_docx(&[(0x0393, 0), (0x0396, 4000), (0x03BF, 0x1800_1800)])?;
    let want = "style=\"width:200.0000pt;height:0.0000pt\" o:hrpct=\"0\" o:hrnoshade=\"t\" \
                o:hr=\"t\"/></w:pict>";
    assert!(written.contains(want), "missing {want} in {written}");

    // A shape whose fUse bit sets `fHorizRule` off is no rule.
    let plain = inline_shape_docx(&[(0x0395, 30), (0x03BF, 0x0800_0000)])?;
    assert!(!plain.contains("o:hr="), "a rule in {plain}");
    Ok(())
}

#[test]
fn casts_the_shadow_of_a_shape_at_its_offsets_in_its_color() -> Result<(), String> {
    let on = (0x023F, 0x0002_0002);
    let plain = floating_rectangle_docx(&[on])?;
    let gray = "<a:effectLst><a:outerShdw blurRad=\"0\" dist=\"35921\" dir=\"2700000\" \
                rotWithShape=\"0\"><a:srgbClr val=\"808080\"/></a:outerShdw></a:effectLst>\
                </wps:spPr>";
    assert!(plain.contains(gray), "missing {gray} in {plain}");

    let moved = floating_rectangle_docx(&[
        (0x0201, 0x0000_00FF),
        (0x0204, 0x8000),
        (0x0205, (-76_200_i32).cast_unsigned()),
        (0x0206, (-76_200_i32).cast_unsigned()),
        on,
    ])?;
    let red = "<a:outerShdw blurRad=\"0\" dist=\"107763\" dir=\"13500000\" rotWithShape=\"0\">\
               <a:srgbClr val=\"FF0000\"><a:alpha val=\"50000\"/></a:srgbClr></a:outerShdw>";
    assert!(moved.contains(red), "missing {red} in {moved}");

    // Colors of the shape itself: its line color lightened and its fill color darkened.
    for (color, rgb) in [(0x1060_02F2, "FF9F9F"), (0x1060_01F0, "000060")] {
        let xml = floating_rectangle_docx(&[
            (0x0181, 0x00FF_0000),
            (0x01C0, 0x0000_00FF),
            (0x0201, color),
            on,
        ])?;
        let shadow = format!("rotWithShape=\"0\"><a:srgbClr val=\"{rgb}\"/>");
        assert!(xml.contains(&shadow), "missing {shadow} in {xml}");
    }

    for props in [
        &[(0x023F, 0x0002_0000)][..],
        &[(0x023F, 0x0000_0002)][..],
        &[(0x0200, 2), on][..],
        &[][..],
    ] {
        let xml = floating_rectangle_docx(props)?;
        assert!(
            !xml.contains("<a:effectLst>"),
            "a shadow for {props:?} in {xml}"
        );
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

fn build_checkbox_ffdata(checked: u16, hps: u16) -> Vec<u8> {
    // 68-byte PICF header + FFData (version=0xFFFFFFFF, bits=iType 1 | iRes=checked<<2, hps)
    let mut data = vec![0u8; 68];
    data.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    let bits: u16 = 0x0001 | ((checked & 0x1F) << 2);
    data.extend_from_slice(&bits.to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes()); // cch
    data.extend_from_slice(&hps.to_le_bytes()); // hps
    // xstzName: cch=3 ("Chk") + null
    data.extend_from_slice(&3u16.to_le_bytes());
    for u in "Chk".encode_utf16().chain(std::iter::once(0)) {
        data.extend_from_slice(&u.to_le_bytes());
    }
    // wDef (u16) + xstzFormat.. (empty)
    data.extend_from_slice(&checked.to_le_bytes());
    data
}

fn build_colored_shaded_row_papx() -> Vec<u8> {
    let mut tdef = vec![1u8];
    tdef.extend_from_slice(&0i16.to_le_bytes());
    tdef.extend_from_slice(&3000i16.to_le_bytes());
    tdef.resize(tdef.len() + 20, 0);
    // Set TC80.tcgrf bit 12 (0x1000 = fFitText) on cell 0
    tdef[5..7].copy_from_slice(&0x1000u16.to_le_bytes());
    for side in 0..4usize {
        let off = 5 + 4 + side * 4;
        if let Some(slot) = tdef.get_mut(off..off + 4) {
            slot.copy_from_slice(&[6, 1, 0, 0]);
        }
    }
    let mut row_papx = vec![0x16, 0x24, 1, 0x17, 0x24, 1];
    row_papx.extend_from_slice(&0xD608u16.to_le_bytes());
    row_papx.extend_from_slice(&u16::try_from(tdef.len() + 1).unwrap_or(0).to_le_bytes());
    row_papx.extend_from_slice(&tdef);
    row_papx.extend_from_slice(&[0x1A, 0xD6, 4, 0x33, 0x22, 0x11, 0x00]); // sprmTCellTopColor
    row_papx.extend_from_slice(&[0x70, 0xD6, 10, 0, 0, 0, 0xFF, 0xEE, 0xFF, 0xEE, 0, 0, 0]); // sprmTDefTableShdRaw
    row_papx.extend_from_slice(&[0x60, 0xD6, 10, 0, 0, 0, 0xFF, 0xDD, 0xEE, 0xFF, 0, 0, 0]); // sprmTSetShdTable
    row_papx.extend_from_slice(&[0x35, 0xD6, 5, 0, 1, 3, 0x60, 0x09]); // sprmTCellWidth
    row_papx.extend_from_slice(&[0x42, 0xD6, 3, 0, 1, 1]); // sprmTCellFitText
    row_papx
}

#[test]
fn emits_formcheckbox_field_rpr_spec_free_sym_and_table_border_shading_sprms() -> Result<(), String>
{
    let mut text = b"\x13 FORMCHECKBOX \x01\x15(".to_vec();
    text.push(b'\r');
    text.extend_from_slice(b"A\x07\x07");

    let pgb_prop: u16 = (1 << 0) | (1 << 3) | (1 << 5);
    let mut sepx = vec![0x2B, 0x70, 0x08, 0x01, 0x00, 0x00];
    sepx.extend_from_slice(&0x522Fu16.to_le_bytes());
    sepx.extend_from_slice(&pgb_prop.to_le_bytes());

    let b = DocBuilder {
        fonts: vec!["Times New Roman".to_owned(), "Wingdings".to_owned()],
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(text),
            prc_grpprl: None,
        }],
        papx_runs: vec![
            crate::builder::PapxSpec {
                rel_start: 0,
                rel_end: 19,
                istd: 0,
                grpprl: vec![0x47, 0x24, 0, 0x70, 0x24, 1],
            },
            crate::builder::PapxSpec {
                rel_start: 19,
                rel_end: 21,
                istd: 0,
                grpprl: vec![0x16, 0x24, 1],
            },
            crate::builder::PapxSpec {
                rel_start: 21,
                rel_end: 22,
                istd: 0,
                grpprl: build_colored_shaded_row_papx(),
            },
        ],
        chpx_runs: vec![
            ChpxSpec {
                rel_start: 0,
                rel_end: 15,
                grpprl: vec![0x43, 0x4A, 16, 0],
            },
            ChpxSpec {
                rel_start: 15,
                rel_end: 16,
                grpprl: vec![0x55, 0x08, 1, 0x03, 0x6A, 0, 0, 0, 0],
            },
            ChpxSpec {
                rel_start: 16,
                rel_end: 17,
                grpprl: vec![0x43, 0x4A, 16, 0],
            },
            ChpxSpec {
                rel_start: 17,
                rel_end: 18,
                grpprl: vec![0x09, 0x6A, 1, 0, 0xFE, 0x00],
            },
            ChpxSpec {
                rel_start: 18,
                rel_end: 22,
                grpprl: Vec::new(),
            },
        ],
        sections: vec![SectionSpec {
            cp_end: 22,
            grpprl: sepx,
        }],
        extra: ExtraStories {
            data_stream: build_checkbox_ffdata(1, 20),
            ..Default::default()
        },
        ..DocBuilder::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let xml = read_part(&docx, "word/document.xml")?;
    for needle in [
        "<w:snapToGrid w:val=\"0\"/>",
        "<w:mirrorIndents/>",
        "<w:r><w:rPr><w:sz w:val=\"16\"/></w:rPr><w:fldChar w:fldCharType=\"begin\"><w:ffData><w:checkBox><w:sizeAuto/><w:default w:val=\"1\"/><w:checked w:val=\"1\"/></w:checkBox></w:ffData></w:fldChar></w:r>",
        "<w:r><w:rPr><w:sz w:val=\"16\"/></w:rPr><w:fldChar w:fldCharType=\"end\"/></w:r>",
        "<w:sym w:font=\"Wingdings\" w:char=\"00FE\"/>",
        "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"DDEEFF\"/>",
        "<w:tcW w:w=\"2400\" w:type=\"dxa\"/>",
        "<w:top w:val=\"single\" w:sz=\"6\" w:space=\"0\" w:color=\"332211\"/>",
        "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"EEFFEE\"/>",
        "<w:tcFitText/>",
        "<w:hideMark/>",
        "<w:pgBorders w:zOrder=\"back\" w:display=\"firstPage\" w:offsetFrom=\"page\">",
    ] {
        assert!(xml.contains(needle), "missing {needle} in {xml}");
    }
    Ok(())
}

#[test]
fn emits_list_pstyle_is_lgl_restart_legacy_and_extended_msonfc_formats() -> Result<(), String> {
    // PlfLst with 1 multi-level LSTF: rgistdPara[0]=1 (Heading1), LVL 0 nfc=39 (chineseCounting) + fLegal + fWord6 + fNoRestart
    let mut plf_lst = Vec::new();
    plf_lst.extend_from_slice(&1u16.to_le_bytes()); // cLst = 1
    let mut lstf = vec![0u8; 28];
    lstf[0..4].copy_from_slice(&42u32.to_le_bytes()); // lsid
    lstf[8..10].copy_from_slice(&1u16.to_le_bytes()); // rgistdPara[0] = 1
    for i in 1..9usize {
        let off = 8 + i * 2;
        lstf[off..off + 2].copy_from_slice(&0x0FFFu16.to_le_bytes());
    }
    lstf[26] = 0x00; // fSimpleList = 0 (9 levels)
    plf_lst.extend_from_slice(&lstf);

    let nfcs = [37u8, 53, 58, 0, 0, 0, 0, 0, 0]; // chineseCounting, thaiLetters, russianLower
    for (lvl_idx, &nfc) in nfcs.iter().enumerate() {
        let mut lvlf = vec![0u8; 28];
        lvlf[0..4].copy_from_slice(&1u32.to_le_bytes()); // iStartAt = 1
        lvlf[4] = nfc;
        if lvl_idx == 0 {
            // jc=0 | fLegal(0x04) | fWord6(0x40)
            lvlf[5] = 0x04 | 0x40;
            lvlf[16..20].copy_from_slice(&360i32.to_le_bytes()); // dxaSpace
            lvlf[20..24].copy_from_slice(&720i32.to_le_bytes()); // dxaIndent
            lvlf[26] = 1; // ilvlRestartLim = 1 (explicit restart)
        }
        plf_lst.extend_from_slice(&lvlf);
        plf_lst.extend_from_slice(&0u16.to_le_bytes()); // empty xst
    }

    // PlfLfo with 1 LFO referencing lsid=42
    let mut plf_lfo = Vec::new();
    plf_lfo.extend_from_slice(&1u32.to_le_bytes());
    let mut lfo = vec![0u8; 16];
    lfo[0..4].copy_from_slice(&42u32.to_le_bytes());
    plf_lfo.extend_from_slice(&lfo);
    plf_lfo.extend_from_slice(&0u32.to_le_bytes()); // LFOData.cp

    let b = DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"Item\r".to_vec()),
            prc_grpprl: None,
        }],
        styles: vec![
            crate::builder::StyleSpec {
                name: "Normal".to_owned(),
                is_paragraph: true,
                based_on: None,
                next: Some(0),
                papx: Vec::new(),
                chpx: Vec::new(),
            },
            crate::builder::StyleSpec {
                name: "Heading 1".to_owned(),
                is_paragraph: true,
                based_on: Some(0),
                next: Some(0),
                papx: Vec::new(),
                chpx: Vec::new(),
            },
        ],
        extra: ExtraStories {
            raw_tables: vec![(73, plf_lst), (74, plf_lfo)],
            ..Default::default()
        },
        ..DocBuilder::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let num_xml = read_part(&docx, "word/numbering.xml")?;
    for needle in [
        "<w:numFmt w:val=\"chineseCounting\"/>",
        "<w:numFmt w:val=\"thaiLetters\"/>",
        "<w:numFmt w:val=\"russianLower\"/>",
        "<w:pStyle w:val=\"Heading1\"/>",
        "<w:isLgl/>",
        "<w:lvlRestart w:val=\"1\"/>",
        "<w:legacy w:legacy=\"1\" w:legacySpace=\"360\" w:legacyIndent=\"720\"/>",
    ] {
        assert!(num_xml.contains(needle), "missing {needle} in {num_xml}");
    }
    Ok(())
}

fn append_std_record(dst: &mut Vec<u8>, istd: u16, stk: u16, name: &str, upxs: &[&[u8]]) {
    let mut s = vec![0u8; 10];
    s[0..2].copy_from_slice(&istd.to_le_bytes());
    s[2..4].copy_from_slice(&(stk | (0x0FFFu16 << 4)).to_le_bytes());
    let cupx = u16::try_from(upxs.len()).unwrap_or(0);
    s[4..6].copy_from_slice(&(cupx | (istd << 4)).to_le_bytes());
    let units: Vec<u16> = name.encode_utf16().collect();
    s.extend_from_slice(&u16::try_from(units.len()).unwrap_or(0).to_le_bytes());
    for u in units {
        s.extend_from_slice(&u.to_le_bytes());
    }
    s.extend_from_slice(&0u16.to_le_bytes());
    for upx in upxs {
        s.extend_from_slice(&u16::try_from(upx.len()).unwrap_or(0).to_le_bytes());
        s.extend_from_slice(upx);
        if !upx.len().is_multiple_of(2) {
            s.push(0);
        }
    }
    dst.extend_from_slice(&u16::try_from(s.len()).unwrap_or(0).to_le_bytes());
    dst.extend_from_slice(&s);
}

fn build_stsh_with_table_style() -> Vec<u8> {
    let mut stsh = Vec::new();
    let mut stshi = vec![0u8; 20];
    stshi[0..2].copy_from_slice(&3u16.to_le_bytes());
    stshi[2..4].copy_from_slice(&10u16.to_le_bytes());
    stshi[18..20].copy_from_slice(&1u16.to_le_bytes());
    stsh.extend_from_slice(&20u16.to_le_bytes());
    stsh.extend_from_slice(&stshi);
    append_std_record(&mut stsh, 0, 1, "Normal", &[&[0, 0], &[]]);
    append_std_record(&mut stsh, 1, 2, "Default Paragraph Font", &[&[]]);
    let tapx = [0x60, 0xD6, 10, 0, 0, 0, 0xFF, 0xFA, 0xFA, 0xFA, 0, 0, 0];
    append_std_record(&mut stsh, 2, 3, "Table Grid", &[&tapx, &[2, 0], &[]]);
    stsh
}

fn build_ffn_with_panose_and_sig() -> Vec<u8> {
    let mut ffn = Vec::new();
    ffn.extend_from_slice(&2u16.to_le_bytes());
    ffn.extend_from_slice(&0u16.to_le_bytes());
    for (idx, name) in ["Times New Roman", "Arial"].iter().enumerate() {
        let mut body = vec![0u8; 39];
        body[0] = if idx == 0 { 0x12 } else { 0x22 };
        if idx == 0 {
            body[5..15].copy_from_slice(&[2, 2, 6, 3, 5, 4, 5, 2, 3, 4]);
            body[15..19].copy_from_slice(&0xE000_2EFFu32.to_le_bytes());
            body[31..35].copy_from_slice(&0x0000_01FFu32.to_le_bytes());
        }
        for u in name.encode_utf16().chain(std::iter::once(0)) {
            body.extend_from_slice(&u.to_le_bytes());
        }
        ffn.push(u8::try_from(body.len()).unwrap_or(0));
        ffn.extend_from_slice(&body);
    }
    ffn
}

#[test]
fn emits_gutter_at_top_line_numbers_stsh_table_style_and_ffn_panose_sig() -> Result<(), String> {
    let mut dop = vec![0u8; 84];
    dop[10..12].copy_from_slice(&720u16.to_le_bytes());
    dop[82..84].copy_from_slice(&0x8000u16.to_le_bytes());

    let mut sepx = Vec::new();
    sepx.extend_from_slice(&0x5015u16.to_le_bytes());
    sepx.extend_from_slice(&5u16.to_le_bytes());
    sepx.extend_from_slice(&0x9016u16.to_le_bytes());
    sepx.extend_from_slice(&360u16.to_le_bytes());
    sepx.extend_from_slice(&[0x13, 0x30, 2]);
    sepx.extend_from_slice(&0x501Bu16.to_le_bytes());
    sepx.extend_from_slice(&9u16.to_le_bytes());

    let mut row_papx = vec![0x16, 0x24, 1, 0x17, 0x24, 1];
    row_papx.extend_from_slice(&0x563Au16.to_le_bytes());
    row_papx.extend_from_slice(&2u16.to_le_bytes());

    let b = DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"NoNum\rC\x07\x07".to_vec()),
            prc_grpprl: None,
        }],
        papx_runs: vec![
            crate::builder::PapxSpec {
                rel_start: 0,
                rel_end: 6,
                istd: 0,
                grpprl: vec![0x0C, 0x24, 1],
            },
            crate::builder::PapxSpec {
                rel_start: 6,
                rel_end: 8,
                istd: 0,
                grpprl: vec![0x16, 0x24, 1],
            },
            crate::builder::PapxSpec {
                rel_start: 8,
                rel_end: 9,
                istd: 0,
                grpprl: row_papx,
            },
        ],
        sections: vec![SectionSpec {
            cp_end: 9,
            grpprl: sepx,
        }],
        extra: ExtraStories {
            raw_tables: vec![
                (1, build_stsh_with_table_style()),
                (15, build_ffn_with_panose_and_sig()),
                (31, dop),
            ],
            ..Default::default()
        },
        ..DocBuilder::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let styles_xml = read_part(&docx, "word/styles.xml")?;
    let settings_xml = read_part(&docx, "word/settings.xml")?;
    let fonts_xml = read_part(&docx, "word/fontTable.xml")?;

    let checks: &[(&str, &str)] = &[
        (&doc_xml, "<w:suppressLineNumbers/>"),
        (&doc_xml, "<w:tblStyle w:val=\"TableGrid\"/>"),
        (
            &doc_xml,
            "<w:lnNumType w:countBy=\"5\" w:start=\"9\" w:distance=\"360\" w:restart=\"continuous\"/>",
        ),
        (&styles_xml, "w:cs=\"Arial\""),
        (
            &styles_xml,
            "<w:style w:type=\"table\" w:styleId=\"TableGrid\">",
        ),
        (
            &styles_xml,
            "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"FAFAFA\"/>",
        ),
        (&settings_xml, "<w:gutterAtTop/>"),
        (&fonts_xml, "<w:panose1 w:val=\"02020603050405020304\"/>"),
        (&fonts_xml, "<w:pitch w:val=\"variable\"/>"),
        (
            &fonts_xml,
            "<w:sig w:usb0=\"E0002EFF\" w:usb1=\"00000000\" w:usb2=\"00000000\" w:usb3=\"00000000\" w:csb0=\"000001FF\" w:csb1=\"00000000\"/>",
        ),
    ];
    for &(haystack, needle) in checks {
        assert!(haystack.contains(needle), "missing {needle} in {haystack}");
    }
    Ok(())
}

fn build_sttbf_bkmk(names: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&u16::try_from(names.len()).unwrap_or(0).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    for name in names {
        let units: Vec<u16> = name.encode_utf16().collect();
        out.extend_from_slice(&u16::try_from(units.len()).unwrap_or(0).to_le_bytes());
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
    }
    out
}

fn build_doc5_test_doc() -> Vec<u8> {
    let mut dop_pre2003 = vec![0u8; 544];
    dop_pre2003[10..12].copy_from_slice(&720u16.to_le_bytes());

    let mut sepx = vec![
        0x0B, 0x50, 1, 0, // sprmSCcolumns = 1 (2 cols)
        0x19, 0x30, 1, // sprmSLBetween = 1 (w:sep="1")
        0x28, 0x32, 1, // sprmSFBiDi = 1 (<w:bidi/>)
        0x2A, 0x32, 1, // sprmSFRTLGutter = 1 (<w:rtlGutter/>)
    ];
    sepx.extend_from_slice(&0x5033u16.to_le_bytes());
    sepx.extend_from_slice(&1u16.to_le_bytes()); // sprmSTextFlow = 1 (tbRl)

    let mut vanished_pic = chpx_inline_pic(0);
    vanished_pic.extend_from_slice(&[0x3C, 0x08, 0x81]); // sprmCFVanish = Toggle(0x81)
    let sym_note = vec![0x09, 0x6A, 1, 0, 0x2A, 0xF0]; // Symbol F02A

    let png_pic = build_picf(
        720,
        720,
        &build_bitmap_blip(0xF01E, 0x06E0, &build_tiny_png([1, 2, 3])),
    );
    DocBuilder {
        fonts: vec!["Times New Roman".to_owned(), "Symbol".to_owned()],
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"Hi(\x01\rA\x07\x07Note\r".to_vec()),
            prc_grpprl: None,
        }],
        papx_runs: vec![
            crate::builder::PapxSpec {
                rel_start: 0,
                rel_end: 5,
                istd: 0,
                grpprl: Vec::new(),
            },
            crate::builder::PapxSpec {
                rel_start: 5,
                rel_end: 7,
                istd: 0,
                grpprl: vec![0x16, 0x24, 1],
            },
            crate::builder::PapxSpec {
                rel_start: 7,
                rel_end: 8,
                istd: 0,
                grpprl: vec![0x16, 0x24, 1, 0x17, 0x24, 1],
            },
        ],
        chpx_runs: vec![
            ChpxSpec {
                rel_start: 0,
                rel_end: 2,
                grpprl: Vec::new(),
            },
            ChpxSpec {
                rel_start: 2,
                rel_end: 3,
                grpprl: sym_note,
            },
            ChpxSpec {
                rel_start: 3,
                rel_end: 4,
                grpprl: vanished_pic,
            },
            ChpxSpec {
                rel_start: 4,
                rel_end: 13,
                grpprl: Vec::new(),
            },
        ],
        sections: vec![SectionSpec {
            cp_end: 8,
            grpprl: sepx,
        }],
        extra: ExtraStories {
            ccp_text_override: Some(8),
            ccp_ftn: 5,
            data_stream: png_pic,
            raw_tables: vec![
                (2, build_plc(&[2, 8], &[vec![0, 0]])),
                (3, build_plc(&[0, 5], &[])),
                (21, build_sttbf_bkmk(&["_Toc1"])),
                (22, build_plc(&[0, 8], &[vec![0, 0, 0, 0]])),
                (23, build_plc(&[2, 8], &[])),
                (31, dop_pre2003),
            ],
            ..Default::default()
        },
        ..DocBuilder::default()
    }
    .build()
}

#[test]
fn emits_fixed_table_default_pre2003_split_pg_break_sect_bidi_bookmarks_and_symbol_note_ref()
-> Result<(), String> {
    let docx = to_docx(&build_doc5_test_doc()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let settings_xml = read_part(&docx, "word/settings.xml")?;

    let checks: &[(&str, &str)] = &[
        (&doc_xml, "<w:bookmarkStart w:id=\"0\" w:name=\"_Toc1\"/>"),
        (&doc_xml, "<w:bookmarkEnd w:id=\"0\"/>"),
        (
            &doc_xml,
            "<w:footnoteReference w:customMarkFollows=\"1\" w:id=\"1\"/><w:sym w:font=\"Symbol\" w:char=\"F02A\"/>",
        ),
        (&doc_xml, "<w:tblLayout w:type=\"fixed\"/>"),
        (
            &doc_xml,
            "<w:cols w:num=\"2\" w:space=\"720\" w:sep=\"1\"/>",
        ),
        (&doc_xml, "<w:textDirection w:val=\"tbRl\"/>"),
        (&doc_xml, "<w:bidi/>"),
        (&doc_xml, "<w:rtlGutter/>"),
        (&settings_xml, "<w:splitPgBreakAndParaMark/>"),
    ];
    for &(haystack, needle) in checks {
        assert!(haystack.contains(needle), "missing {needle} in {haystack}");
    }
    assert!(
        !doc_xml.contains("<w:drawing>"),
        "vanished inline picture must be skipped: {doc_xml}"
    );
    Ok(())
}

fn encode_test_dir_entry(
    name: &str,
    obj: u8,
    links: (u32, u32, u32),
    (start, size): (u32, u32),
) -> [u8; 128] {
    let mut e = [0u8; 128];
    let units: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    for (i, u) in units.iter().enumerate() {
        e[i * 2..i * 2 + 2].copy_from_slice(&u.to_le_bytes());
    }
    e[64..66].copy_from_slice(&u16::try_from(units.len() * 2).unwrap_or(0).to_le_bytes());
    e[66] = obj;
    e[67] = 1;
    e[68..72].copy_from_slice(&links.0.to_le_bytes());
    e[72..76].copy_from_slice(&links.1.to_le_bytes());
    e[76..80].copy_from_slice(&links.2.to_le_bytes());
    e[116..120].copy_from_slice(&start.to_le_bytes());
    e[120..124].copy_from_slice(&size.to_le_bytes());
    e
}

fn build_v3_cfb_header(dir_start: u32, fat_sec_id: u32) -> Vec<u8> {
    let none = 0xFFFF_FFFFu32;
    let mut hdr = vec![0u8; 512];
    hdr[0..8].copy_from_slice(&crate::cfb::OLE_SIGNATURE);
    hdr[0x18..0x1A].copy_from_slice(&0x003Eu16.to_le_bytes());
    hdr[0x1A..0x1C].copy_from_slice(&3u16.to_le_bytes());
    hdr[0x1C..0x1E].copy_from_slice(&0xFFFEu16.to_le_bytes());
    hdr[0x1E..0x20].copy_from_slice(&9u16.to_le_bytes());
    hdr[0x20..0x22].copy_from_slice(&6u16.to_le_bytes());
    hdr[0x2C..0x30].copy_from_slice(&1u32.to_le_bytes());
    hdr[0x30..0x34].copy_from_slice(&dir_start.to_le_bytes());
    hdr[0x38..0x3C].copy_from_slice(&4096u32.to_le_bytes());
    hdr[0x3C..0x40].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes());
    hdr[0x44..0x48].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes());
    for i in 0..109usize {
        let v = if i == 0 { fat_sec_id } else { none };
        hdr[0x4C + i * 4..0x4C + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    hdr
}

fn build_cfb_with_embedded_decoy_table(word_doc: &[u8], real_table: &[u8]) -> Vec<u8> {
    let mut sectors: Vec<Vec<u8>> = Vec::new();
    let mut fat: Vec<u32> = Vec::new();
    let mut alloc = |data: &[u8]| -> u32 {
        let start = u32::try_from(sectors.len()).unwrap_or(0);
        for (i, ch) in data.chunks(512).enumerate() {
            let mut s = vec![0u8; 512];
            s[..ch.len()].copy_from_slice(ch);
            sectors.push(s);
            fat.push(start + u32::try_from(i).unwrap_or(0) + 1);
        }
        if let Some(last) = fat.last_mut() {
            *last = 0xFFFF_FFFE;
        }
        start
    };
    let decoy_start = alloc(&[0xFF; 4096]);
    let wd_start = alloc(word_doc);
    let real_start = alloc(real_table);

    let none = 0xFFFF_FFFFu32;
    let mut dir = Vec::new();
    dir.extend_from_slice(&encode_test_dir_entry(
        "Root Entry",
        5,
        (none, none, 1),
        (0xFFFF_FFFE, 0),
    ));
    dir.extend_from_slice(&encode_test_dir_entry(
        "ObjectPool",
        1,
        (none, 3, 2),
        (0, 0),
    ));
    dir.extend_from_slice(&encode_test_dir_entry(
        "1Table",
        2,
        (none, none, none),
        (decoy_start, 4096),
    ));
    dir.extend_from_slice(&encode_test_dir_entry(
        "WordDocument",
        2,
        (none, 4, none),
        (wd_start, u32::try_from(word_doc.len()).unwrap_or(0)),
    ));
    dir.extend_from_slice(&encode_test_dir_entry(
        "1Table",
        2,
        (none, none, none),
        (real_start, u32::try_from(real_table.len()).unwrap_or(0)),
    ));
    let dir_start = alloc(&dir);
    let fat_sec_id = u32::try_from(sectors.len()).unwrap_or(0);
    fat.push(0xFFFF_FFFD);
    let mut fat_bytes = vec![0xFFu8; 512];
    for (i, &val) in fat.iter().enumerate() {
        fat_bytes[i * 4..i * 4 + 4].copy_from_slice(&val.to_le_bytes());
    }
    sectors.push(fat_bytes);

    let mut out = build_v3_cfb_header(dir_start, fat_sec_id);
    for s in sectors {
        out.extend_from_slice(&s);
    }
    out
}

#[test]
fn reads_only_root_cfb_streams_ignoring_embedded_object_pool_decoys() -> Result<(), String> {
    let base = DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"RootStreamOk\r".to_vec()),
            prc_grpprl: None,
        }],
        extra: ExtraStories {
            raw_tables: vec![(31, vec![0u8; 4200])],
            ..Default::default()
        },
        ..DocBuilder::default()
    }
    .build();
    let cf = crate::cfb::CompoundFile::parse(&base).map_err(|e| e.to_string())?;
    let mut wd = cf
        .read_stream("WordDocument")
        .map_err(|e| e.to_string())?
        .ok_or("missing WordDocument")?;
    let mut tbl = cf
        .read_stream("1Table")
        .map_err(|e| e.to_string())?
        .ok_or("missing 1Table")?;
    if wd.len() < 4096 {
        wd.resize(4096, 0);
    }
    if tbl.len() < 4096 {
        tbl.resize(4096, 0);
    }
    let wrapped = build_cfb_with_embedded_decoy_table(&wd, &tbl);
    let docx = to_docx(&wrapped).map_err(|e| e.to_string())?;
    let xml = read_part(&docx, "word/document.xml")?;
    assert!(xml.contains("RootStreamOk"), "missing root text in {xml}");
    Ok(())
}

fn build_doc6_table_rows() -> (Vec<u8>, Vec<u8>) {
    let mut tdef = vec![1u8];
    tdef.extend_from_slice(&0i16.to_le_bytes());
    tdef.extend_from_slice(&2000i16.to_le_bytes());
    let mut tc = [0u8; 20];
    tc[0..2].copy_from_slice(&(1u16 << 9).to_le_bytes());
    tdef.extend_from_slice(&tc);
    let mut row0 = vec![
        0x16, 0x24, 1, 0x17, 0x24, 1, 0x15, 0x36, 1, 0x14, 0xF6, 1, 0, 0,
    ];
    row0.extend_from_slice(&[0x08, 0xD6]);
    row0.extend_from_slice(&u16::try_from(tdef.len() + 1).unwrap_or(0).to_le_bytes());
    row0.extend_from_slice(&tdef);
    row0.extend_from_slice(&[0x34, 0xD6, 6, 0, 1, 0x0F, 3, 0, 0]);

    let mut row1 = row0.clone();
    row1.extend_from_slice(&[0x34, 0xD6, 6, 0, 1, 0x0A, 3, 108, 0]);
    let mut brc80 = vec![0x05, 0xD6, 24];
    for _ in 0..6 {
        brc80.extend_from_slice(&[6, 3, 1, 0]);
    }
    row1.extend_from_slice(&brc80);
    (row0, row1)
}

fn build_doc6_styles() -> Vec<crate::builder::StyleSpec> {
    let normal_web_papx = vec![
        0x13, 0xA4, 100, 0, 0x14, 0xA4, 100, 0, 0x5B, 0x24, 1, 0x5C, 0x24, 1,
    ];
    vec![
        crate::builder::StyleSpec {
            name: "Normal".to_owned(),
            is_paragraph: true,
            based_on: None,
            next: Some(0),
            papx: Vec::new(),
            chpx: vec![0x43, 0x4A, 24, 0],
        },
        crate::builder::StyleSpec {
            name: "Normal (Web)".to_owned(),
            is_paragraph: true,
            based_on: Some(0),
            next: Some(1),
            papx: normal_web_papx,
            chpx: Vec::new(),
        },
        crate::builder::StyleSpec {
            name: "Hyperlink".to_owned(),
            is_paragraph: false,
            based_on: None,
            next: None,
            papx: Vec::new(),
            chpx: vec![0x3E, 0x2A, 1],
        },
    ]
}

fn build_doc6_test_doc() -> Vec<u8> {
    let (row0, row1) = build_doc6_table_rows();
    let para_override = vec![0x13, 0xA4, 0, 0, 0x14, 0xA4, 0, 0, 0x61, 0x24, 8];
    let chpx_courier = vec![0x4F, 0x4A, 1, 0, 0x51, 0x4A, 1, 0];
    let prc_istd2 = vec![0x30, 0x4A, 2, 0];

    DocBuilder {
        fonts: vec!["Times New Roman".to_owned(), "Courier New".to_owned()],
        styles: build_doc6_styles(),
        pieces: vec![
            PieceSpec {
                encoding: PieceEncoding::CompressedCp1252(b"A\x07\x07B\x07\x07Web\x0c".to_vec()),
                prc_grpprl: None,
            },
            PieceSpec {
                encoding: PieceEncoding::CompressedCp1252(b"End\r".to_vec()),
                prc_grpprl: Some(prc_istd2),
            },
        ],
        papx_runs: vec![
            crate::builder::PapxSpec {
                rel_start: 0,
                rel_end: 2,
                istd: 0,
                grpprl: vec![0x16, 0x24, 1],
            },
            crate::builder::PapxSpec {
                rel_start: 2,
                rel_end: 3,
                istd: 0,
                grpprl: row0,
            },
            crate::builder::PapxSpec {
                rel_start: 3,
                rel_end: 5,
                istd: 0,
                grpprl: vec![0x16, 0x24, 1],
            },
            crate::builder::PapxSpec {
                rel_start: 5,
                rel_end: 6,
                istd: 0,
                grpprl: row1,
            },
            crate::builder::PapxSpec {
                rel_start: 6,
                rel_end: 10,
                istd: 1,
                grpprl: para_override,
            },
            crate::builder::PapxSpec {
                rel_start: 10,
                rel_end: 14,
                istd: 0,
                grpprl: vec![0x61, 0x24, 9],
            },
        ],
        chpx_runs: vec![
            ChpxSpec {
                rel_start: 0,
                rel_end: 10,
                grpprl: Vec::new(),
            },
            ChpxSpec {
                rel_start: 10,
                rel_end: 14,
                grpprl: chpx_courier,
            },
        ],
        sections: vec![
            SectionSpec {
                cp_end: 10,
                grpprl: Vec::new(),
            },
            SectionSpec {
                cp_end: 14,
                grpprl: vec![0x09, 0x30, 0],
            },
        ],
        ..DocBuilder::default()
    }
    .build()
}

#[test]
fn emits_tbl_pr_ex_final_sect_type_auto_clear_istd_reset_tc80_auto_and_kashida_jc()
-> Result<(), String> {
    let docx = to_docx(&build_doc6_test_doc()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let styles_xml = read_part(&docx, "word/styles.xml")?;

    assert!(
        styles_xml.contains("<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts")
            && !styles_xml.contains("<w:sz w:val=\"20\"/></w:rPr></w:rPrDefault>"),
        "docDefaults must emit default fonts without fabricated w:sz: {styles_xml}"
    );
    for needle in [
        "<w:tcW w:w=\"0\" w:type=\"auto\"/>",
        "<w:tblPrEx><w:tblBorders><w:top w:val=\"double\"",
        "<w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"108\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPrEx>",
        "w:before=\"0\" w:after=\"0\" w:beforeAutospacing=\"0\" w:afterAutospacing=\"0\"",
        "<w:jc w:val=\"lowKashida\"/>",
        "<w:jc w:val=\"thaiDistribute\"/>",
        "<w:rStyle w:val=\"Hyperlink\"/></w:rPr><w:t xml:space=\"preserve\">End</w:t>",
        "<w:sectPr><w:type w:val=\"continuous\"/>",
    ] {
        assert!(doc_xml.contains(needle), "missing {needle} in {doc_xml}");
    }
    assert!(
        !doc_xml.contains("Courier New"),
        "sprmCIstd must reset prior Courier New font: {doc_xml}"
    );
    Ok(())
}

#[test]
fn translates_inverted_copts_bits_wp_justification_and_dop_typography() -> Result<(), String> {
    // Modern Dop2003 with all 5 negative-sense bits set (`0x0010_F000`) plus wpJustification
    // (bit 30) & spacingInWholePoints (bit 17), facing pages, and DopTypography
    // (fKerningPunct=1, iJustification=1 compressPunctuation, iLevelOfKinsoku=1 strict).
    let mut modern_dop = vec![0u8; 620];
    modern_dop[0] = 0x01; // fFacingPages -> evenAndOddHeaders
    modern_dop[8..10].copy_from_slice(&0xF000u16.to_le_bytes());
    modern_dop[10..12].copy_from_slice(&720u16.to_le_bytes());
    modern_dop[14..16].copy_from_slice(&360u16.to_le_bytes());
    let c80_modern: u32 = 0x0010_F000 | (1u32 << 30) | (1u32 << 17);
    modern_dop[84..88].copy_from_slice(&c80_modern.to_le_bytes());
    modern_dop[90..92].copy_from_slice(&0x000Bu16.to_le_bytes());
    modern_dop[508..512].copy_from_slice(&c80_modern.to_le_bytes());

    let modern_docx = to_docx(
        &DocBuilder {
            pieces: vec![PieceSpec {
                encoding: PieceEncoding::CompressedCp1252(b"Modern\r".to_vec()),
                prc_grpprl: None,
            }],
            extra: ExtraStories {
                raw_tables: vec![(31, modern_dop)],
                ..Default::default()
            },
            ..DocBuilder::default()
        }
        .build(),
    )
    .map_err(|e| e.to_string())?;
    let modern_xml = read_part(&modern_docx, "word/settings.xml")?;
    for present in [
        "<w:evenAndOddHeaders/>",
        "<w:characterSpacingControl w:val=\"compressPunctuation\"/>",
        "<w:strictFirstAndLastChars/>",
        "<w:wpJustification/>",
        "<w:spacingInWholePoints/>",
    ] {
        assert!(
            modern_xml.contains(present),
            "missing {present} in {modern_xml}"
        );
    }
    for absent in [
        "<w:spaceForUL/>",
        "<w:balanceSingleByteDoubleByteWidth/>",
        "<w:doNotLeaveBackslashAlone/>",
        "<w:ulTrailSpace/>",
        "<w:doNotExpandShiftReturn/>",
        "<w:noPunctuationKerning/>",
    ] {
        assert!(
            !modern_xml.contains(absent),
            "unexpected {absent} in {modern_xml}"
        );
    }
    let hyph_pos = modern_xml
        .find("<w:hyphenationZone")
        .ok_or("missing hyphenationZone")?;
    let even_pos = modern_xml
        .find("<w:evenAndOddHeaders/>")
        .ok_or("missing evenAndOddHeaders")?;
    let csc_pos = modern_xml
        .find("<w:characterSpacingControl")
        .ok_or("missing characterSpacingControl")?;
    assert!(
        hyph_pos < even_pos && even_pos < csc_pos,
        "CT_Settings order violated in {modern_xml}"
    );

    // Legacy Dop97 with all 5 negative-sense bits cleared (`0`) and DopTypography
    // (fKerningPunct=0, iJustification=2 compressPunctuationAndJapaneseKana).
    let mut legacy_dop = vec![0u8; 500];
    legacy_dop[90..92].copy_from_slice(&0x0004u16.to_le_bytes());
    let legacy_docx = to_docx(
        &DocBuilder {
            pieces: vec![PieceSpec {
                encoding: PieceEncoding::CompressedCp1252(b"Legacy\r".to_vec()),
                prc_grpprl: None,
            }],
            extra: ExtraStories {
                raw_tables: vec![(31, legacy_dop)],
                ..Default::default()
            },
            ..DocBuilder::default()
        }
        .build(),
    )
    .map_err(|e| e.to_string())?;
    let legacy_xml = read_part(&legacy_docx, "word/settings.xml")?;
    for present in [
        "<w:noPunctuationKerning/>",
        "<w:characterSpacingControl w:val=\"compressPunctuationAndJapaneseKana\"/>",
        "<w:spaceForUL/>",
        "<w:balanceSingleByteDoubleByteWidth/>",
        "<w:doNotLeaveBackslashAlone/>",
        "<w:ulTrailSpace/>",
        "<w:doNotExpandShiftReturn/>",
    ] {
        assert!(
            legacy_xml.contains(present),
            "missing {present} in {legacy_xml}"
        );
    }
    Ok(())
}

fn build_single_plcflld(begin_cp: u32, sep_cp: u32, end_cp: u32, flt: u8) -> Vec<u8> {
    let mut buf = Vec::with_capacity(4 * 4 + 3 * 2);
    for cp in [begin_cp, sep_cp, end_cp, end_cp + 1] {
        buf.extend_from_slice(&cp.to_le_bytes());
    }
    buf.extend_from_slice(&[0x13, flt, 0x14, 0xFF, 0x15, 0x80]);
    buf
}

fn build_doc7_floating_and_field_doc() -> Vec<u8> {
    // Body:
    //   CP 0..15:  "\x13 SEC Item \x141\x15\x07" (floating table cell 0, dup frame SPRMs)
    //   CP 15..16: "\x07" (row 0 mark with sprmTPc + sprmTDyaAbs)
    //   CP 16..18: "\x08\r" (anchor for default-fill/stroke shape + standalone framePr)
    // Header/Footer (PlcfHdd): default footer (slot 3 => PlcfHdd index 9..10):
    //   "\x13PÁGINA \x1411\x15\r\r" (cp_rel 0..13)
    let main_text = "\x13 SEC Item \x141\x15\x07\x07\x08\r";
    let main_len = u32::try_from(main_text.encode_utf16().count()).unwrap_or(0);
    let ftr_text = "\x13P\u{00C1}GINA \x1411\x15\r\r";
    let ftr_len = u32::try_from(ftr_text.encode_utf16().count()).unwrap_or(0);
    let mut full_text = String::with_capacity(main_text.len() + ftr_text.len());
    full_text.push_str(main_text);
    full_text.push_str(ftr_text);

    // PlcfHdd: 6 separator stories + 6 section-0 stories (slot 3 = DefaultFooter = index 9) + 1 guard
    let mut plcf_hdd = Vec::new();
    for i in 0..=12u32 {
        let cp = if i <= 9 { 0 } else { ftr_len };
        plcf_hdd.extend_from_slice(&cp.to_le_bytes());
    }

    let plcf_fld_mom = build_single_plcflld(0, 11, 13, 12); // flt=12 (SEQ)
    let plcf_fld_hdr = build_single_plcflld(0, 8, 11, 33); // flt=33 (PAGE)

    // Minimal ODRAW shape (spid=1025, msospt=202 textbox, no explicit fill/line FOPT).
    let fsp = odraw_record(0x0002, 202, 0xF00A, &[1, 4, 0, 0, 0, 0x0A, 0, 0]);
    let sp_container = odraw_record(0x000F, 0, 0xF004, &fsp);
    let dg_container = odraw_record(0x000F, 0, 0xF002, &sp_container);
    let mut dgg_info = Vec::new();
    dgg_info.push(0x00); // main drawing group marker
    dgg_info.extend_from_slice(&dg_container);

    // PlcSpaMom: anchor at CP 16 -> spid 1025 (0x0401)
    let mut plc_spa = Vec::new();
    plc_spa.extend_from_slice(&16u32.to_le_bytes());
    plc_spa.extend_from_slice(&17u32.to_le_bytes());
    let mut fspa = vec![0u8; 26];
    fspa[0..4].copy_from_slice(&1025i32.to_le_bytes());
    fspa[12..16].copy_from_slice(&1440i32.to_le_bytes());
    fspa[16..20].copy_from_slice(&720i32.to_le_bytes());
    plc_spa.extend_from_slice(&fspa);

    // Cell paragraph: in-table + duplicated frame SPRMs (sprmPPc=0x261B, sprmPDyaAbs=0x8419)
    let mut cell_papx = vec![0x16, 0x24, 1];
    cell_papx.extend_from_slice(&[0x1B, 0x26, 0x40, 0x19, 0x84]);
    cell_papx.extend_from_slice(&2336i16.to_le_bytes());

    // Row mark: in-table + TTP + sprmTPc (0x360D) + sprmTDyaAbs (0x940F) + 1-col TDefTable
    let mut row_papx = vec![0x16, 0x24, 1, 0x17, 0x24, 1];
    row_papx.extend_from_slice(&[0x0D, 0x36, 0x40, 0x0F, 0x94]);
    row_papx.extend_from_slice(&2336i16.to_le_bytes());
    row_papx.extend_from_slice(&[0x08, 0xD6, 0x19, 0x00, 1]);
    row_papx.extend_from_slice(&0i16.to_le_bytes());
    row_papx.extend_from_slice(&2880i16.to_le_bytes());
    row_papx.extend_from_slice(&[0u8; 20]);

    // Standalone framed paragraph at CP 16..18
    let mut frame_papx = vec![0x1B, 0x26, 0x40, 0x19, 0x84];
    frame_papx.extend_from_slice(&500i16.to_le_bytes());

    DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::Utf16(full_text),
            prc_grpprl: None,
        }],
        papx_runs: vec![
            crate::builder::PapxSpec {
                rel_start: 0,
                rel_end: 30,
                istd: 0,
                grpprl: cell_papx,
            },
            crate::builder::PapxSpec {
                rel_start: 30,
                rel_end: 32,
                istd: 0,
                grpprl: row_papx,
            },
            crate::builder::PapxSpec {
                rel_start: 32,
                rel_end: 36,
                istd: 0,
                grpprl: frame_papx,
            },
        ],
        extra: ExtraStories {
            ccp_text_override: Some(main_len),
            ccp_hdd: ftr_len,
            raw_tables: vec![
                (11, plcf_hdd),
                (16, plcf_fld_mom),
                (17, plcf_fld_hdr),
                (40, plc_spa),
                (50, dgg_info),
            ],
            ..Default::default()
        },
        ..DocBuilder::default()
    }
    .build()
}

#[test]
fn normalizes_localized_plcflld_keywords_default_odraw_fill_stroke_and_floating_table_frames()
-> Result<(), String> {
    let docx = to_docx(&build_doc7_floating_and_field_doc()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let ftr_xml = read_part(&docx, "word/footer1.xml")?;

    assert!(
        doc_xml.contains("<w:instrText xml:space=\"preserve\"> SEQ Item </w:instrText>"),
        "PlcfFldMom flt=12 must normalize localized SEC -> SEQ: {doc_xml}"
    );
    assert!(
        ftr_xml.contains("<w:instrText xml:space=\"preserve\">PAGE </w:instrText>"),
        "PlcfFldHdr flt=33 must normalize localized PÁGINA -> PAGE: {ftr_xml}"
    );
    assert!(
        doc_xml.contains("<a:solidFill><a:srgbClr val=\"FFFFFF\"/></a:solidFill>")
            && doc_xml.contains(
                "<a:ln w=\"9525\"><a:solidFill><a:srgbClr val=\"000000\"/></a:solidFill></a:ln>"
            ),
        "default ODRAW closed shape must emit white fill and 9525-EMU black stroke: {doc_xml}"
    );
    assert!(
        doc_xml.contains("<w:tblpPr") && doc_xml.contains("w:tblpY=\"2335\""),
        "floating table must emit tblpPr: {doc_xml}"
    );
    assert!(
        !doc_xml.contains("w:y=\"2335\""),
        "floating table must suppress duplicated cell framePr: {doc_xml}"
    );
    assert!(
        doc_xml.contains("<w:framePr") && doc_xml.contains("w:y=\"499\""),
        "non-table framed paragraph must preserve framePr: {doc_xml}"
    );
    Ok(())
}

fn build_fopt_with_complex(simple: &[(u16, u32)], complex: &[(u16, &[u8])]) -> Vec<u8> {
    let total = u16::try_from(simple.len() + complex.len()).unwrap_or(0);
    let mut body = Vec::new();
    for &(pid, val) in simple {
        body.extend_from_slice(&pid.to_le_bytes());
        body.extend_from_slice(&val.to_le_bytes());
    }
    for &(pid, raw) in complex {
        let opid = pid | 0x8000;
        body.extend_from_slice(&opid.to_le_bytes());
        body.extend_from_slice(&u32::try_from(raw.len()).unwrap_or(0).to_le_bytes());
    }
    for &(_, raw) in complex {
        body.extend_from_slice(raw);
    }
    odraw_record(3, total, 0xF00B, &body)
}

fn build_doc8_inline_picf_with_fopt_crop() -> Vec<u8> {
    let png = build_tiny_png([0xC0, 0x20, 0x40]);
    // Minimal OfficeArtBlipPNG (0xF01E, instance 0x6E0): 16B UID + 1B tag + PNG bytes.
    let mut blip_body = vec![0u8; 17];
    blip_body[16] = 0xFF;
    blip_body.extend_from_slice(&png);
    let blip = odraw_record(0, 0x06E0, 0xF01E, &blip_body);

    // Inline SpContainer (0xF004): FSP (msospt=75, flipH=0x40), FOPT (cropT/B/L/R, pib=1, rot=90deg), Blip.
    let mut fsp = Vec::with_capacity(8);
    fsp.extend_from_slice(&1026u32.to_le_bytes());
    fsp.extend_from_slice(&0x0000_0A40u32.to_le_bytes()); // fHaveSpt | fHaveAnchor | fFlipH
    let mut sp_body = odraw_record(2, 75, 0xF00A, &fsp);
    sp_body.extend_from_slice(&build_fopt_with_complex(
        &[
            (0x0004, 90 << 16), // 90 deg rotation (fixed 16.16)
            (0x0100, 0x199A),   // cropFromTop ~= 10%
            (0x0101, 0x3333),   // cropFromBottom ~= 20%
            (0x0102, 0x0CCD),   // cropFromLeft ~= 5%
            (0x0103, 0x2666),   // cropFromRight ~= 15%
            (0x0104, 1),        // pib = 1
        ],
        &[],
    ));
    sp_body.extend_from_slice(&blip);
    let sp_container = odraw_record(0x0F, 0, 0xF004, &sp_body);

    // 68-byte PICF header with mm=0x0064 (MM_SHAPEFILE) and zero legacy header crop bytes.
    let mut picf = vec![0u8; 68];
    let total_len = u32::try_from(68 + sp_container.len()).unwrap_or(68);
    picf[0..4].copy_from_slice(&total_len.to_le_bytes());
    picf[4..6].copy_from_slice(&68u16.to_le_bytes());
    picf[6..8].copy_from_slice(&0x0064u16.to_le_bytes());
    picf[28..30].copy_from_slice(&2000u16.to_le_bytes()); // dxaGoal
    picf[30..32].copy_from_slice(&1000u16.to_le_bytes()); // dyaGoal
    picf[32..34].copy_from_slice(&1000u16.to_le_bytes()); // mx
    picf[34..36].copy_from_slice(&1000u16.to_le_bytes()); // my
    picf.extend_from_slice(&sp_container);
    picf
}

fn build_doc8_dgg_and_spa() -> (Vec<u8>, Vec<u8>) {
    // Shape 1 (spid=1025, msospt=1 rect): 50% fill opacity, thinThick compound line, sysDash.
    let sp1 = build_sp_container(
        1025,
        1,
        &[
            (0x0181, 0x0000_00FF), // red fill
            (0x0182, 0x0000_8000), // 50% fillOpacity
            (0x01C0, 0x00FF_0000), // blue line
            (0x01CB, 38_100),      // 3 pt
            (0x01CD, 3),           // thinThick
            (0x01CE, 1),           // lineDashing: sysDash
        ],
    );
    // Shape 2 (spid=1026, msospt=136 plain WordArt / watermark): "DRAFT" in Arial at 50% opacity.
    let mut fsp2 = Vec::with_capacity(8);
    fsp2.extend_from_slice(&1026u32.to_le_bytes());
    fsp2.extend_from_slice(&0x0000_0A00u32.to_le_bytes());
    let mut sp2_body = odraw_record(2, 136, 0xF00A, &fsp2);
    let draft_u16: Vec<u8> = "DRAFT\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let arial_u16: Vec<u8> = "Arial\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    sp2_body.extend_from_slice(&build_fopt_with_complex(
        &[
            (0x0004, 315 << 16),   // 315 deg
            (0x0181, 0x00C0_C0C0), // silver fill
            (0x0182, 0x0000_8000), // 50% opacity
        ],
        &[(0x00C0, &draft_u16), (0x00C5, &arial_u16)],
    ));
    let sp2 = odraw_record(0x0F, 0, 0xF004, &sp2_body);

    let mut spgr_body = sp1;
    spgr_body.extend_from_slice(&sp2);
    let dg = odraw_record(0x0F, 0, 0xF002, &odraw_record(0x0F, 0, 0xF003, &spgr_body));

    // PlcSpaMom: CP 5 -> spid 1025, CP 6 -> spid 1026.
    let mut plc_spa = Vec::new();
    for cp in [5u32, 6, 8] {
        plc_spa.extend_from_slice(&cp.to_le_bytes());
    }
    for (spid, behind) in [(1025i32, false), (1026, true)] {
        let mut anchor_rec = vec![0u8; 26];
        anchor_rec[0..4].copy_from_slice(&spid.to_le_bytes());
        anchor_rec[12..16].copy_from_slice(&2880i32.to_le_bytes());
        anchor_rec[16..20].copy_from_slice(&1440i32.to_le_bytes());
        if behind {
            anchor_rec[20..22].copy_from_slice(&0x4000u16.to_le_bytes());
        }
        plc_spa.extend_from_slice(&anchor_rec);
    }
    (dg, plc_spa)
}

fn build_doc8_synthetic_repro() -> Vec<u8> {
    // Word 97 DOP (500 bytes < 520) with explicit dxaTab = 0.
    let mut dop_ww8 = vec![0u8; 500];
    dop_ww8[10..12].copy_from_slice(&0u16.to_le_bytes());

    let (dgg_info, plc_spa) = build_doc8_dgg_and_spa();
    let picf_data = build_doc8_inline_picf_with_fopt_crop();

    // Text layout (UTF-16, 2 bytes/char):
    // CP 0..2: "A\r" (Shd pct20 with auto fill)
    // CP 2..4: "B\r" (Shd solid with cvFore=112233, auto fill)
    // CP 4..8: "\x01\x08\x08\r" (inline pic @0, float shape @1025, float WordArt @1026)
    // CP 8..10: "C\r" (Shd80 pct10 with auto fill)
    let text = "A\rB\r\x01\x08\x08\rC\r".to_owned();

    // sprmPShd (0xC64D): 10B Shd = cvFore(auto) + cvBack(auto) + ipat(4 = pct20)
    let mut shd_pct20 = vec![0x4D, 0xC6, 10];
    shd_pct20.extend_from_slice(&0xFF00_0000u32.to_le_bytes());
    shd_pct20.extend_from_slice(&0xFF00_0000u32.to_le_bytes());
    shd_pct20.extend_from_slice(&4u16.to_le_bytes());

    // sprmPShd (0xC64D): cvFore=112233 + cvBack(auto) + ipat(1 = solid)
    let mut shd_solid = vec![0x4D, 0xC6, 10];
    shd_solid.extend_from_slice(&0x0033_2211u32.to_le_bytes());
    shd_solid.extend_from_slice(&0xFF00_0000u32.to_le_bytes());
    shd_solid.extend_from_slice(&1u16.to_le_bytes());

    // sprmPShd80 (0x442D): icoFore=0, icoBack=0, ipat=3 (pct10) -> 3 << 10 = 0x0C00
    let mut shd80_pct10 = vec![0x2D, 0x44];
    shd80_pct10.extend_from_slice(&0x0C00u16.to_le_bytes());

    // CHPX for inline picture at CP 4 (byte 8..10): sprmCFSpec=1 + sprmCPicLocation=0.
    let mut pic_chpx = vec![0x55, 0x08, 1, 0x03, 0x6A];
    pic_chpx.extend_from_slice(&0u32.to_le_bytes());

    DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::Utf16(text),
            prc_grpprl: None,
        }],
        papx_runs: vec![
            crate::builder::PapxSpec {
                rel_start: 0,
                rel_end: 4,
                istd: 0,
                grpprl: shd_pct20,
            },
            crate::builder::PapxSpec {
                rel_start: 4,
                rel_end: 8,
                istd: 0,
                grpprl: shd_solid,
            },
            crate::builder::PapxSpec {
                rel_start: 16,
                rel_end: 20,
                istd: 0,
                grpprl: shd80_pct10,
            },
        ],
        chpx_runs: vec![crate::builder::ChpxSpec {
            rel_start: 8,
            rel_end: 10,
            grpprl: pic_chpx,
        }],
        extra: ExtraStories {
            data_stream: picf_data,
            raw_tables: vec![(31, dop_ww8), (40, plc_spa), (50, dgg_info)],
            ..Default::default()
        },
        ..DocBuilder::default()
    }
    .build()
}

#[test]
fn decodes_shading_patterns_inline_fopt_crop_ww8_dop_zero_tab_and_odraw_style_wordart()
-> Result<(), String> {
    let docx = to_docx(&build_doc8_synthetic_repro()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let settings_xml = read_part(&docx, "word/settings.xml")?;

    for (needle, msg) in [
        (
            "<w:defaultTabStop w:val=\"0\"/>",
            "explicit dxaTab=0 must be preserved",
        ),
        (
            "<w:doNotUseHTMLParagraphAutoSpacing/>",
            "pre-Word-2000 Dop (<520B) must emit doNotUseHTMLParagraphAutoSpacing",
        ),
        (
            "<w:shapeLayoutLikeWW8/>",
            "pre-Word-2000 Dop (<520B) must emit shapeLayoutLikeWW8",
        ),
        (
            "<w:useWord97LineBreakRules/>",
            "pre-Word-2000 Dop (<520B) must emit useWord97LineBreakRules",
        ),
    ] {
        assert!(settings_xml.contains(needle), "{msg}: {settings_xml}");
    }
    for (needle, msg) in [
        (
            "<w:shd w:val=\"pct20\" w:color=\"auto\" w:fill=\"auto\"/>",
            "Shd ipat=4 with auto fill must emit pct20",
        ),
        (
            "<w:shd w:val=\"solid\" w:color=\"112233\" w:fill=\"auto\"/>",
            "Shd ipat=1 solid must preserve cvFore",
        ),
        (
            "<w:shd w:val=\"pct10\" w:color=\"auto\" w:fill=\"auto\"/>",
            "Shd80 ipat=3 with auto fill must emit pct10",
        ),
        (
            "<a:srcRect l=\"5000\" t=\"10000\" r=\"14999\" b=\"19999\"/>",
            "inline PICF FOPT crop must be emitted",
        ),
        (
            "rot=\"5400000\" flipH=\"1\"",
            "inline PICF FOPT rotation and flip must be emitted",
        ),
        (
            "<a:srgbClr val=\"FF0000\"><a:alpha val=\"50000\"/></a:srgbClr>",
            "ODRAW fillOpacity must emit a:alpha",
        ),
        (
            "<a:ln w=\"38100\" cmpd=\"thinThick\">",
            "ODRAW lineStyle must emit cmpd",
        ),
        (
            "<a:prstDash val=\"sysDash\"/>",
            "ODRAW lineDashing must emit prstDash",
        ),
        (
            "type=\"#_x0000_t136\"",
            "msospt=136 WordArt must emit VML t136 shape",
        ),
        ("fillcolor=\"#C0C0C0\"", "VML WordArt must emit fillcolor"),
        (
            "<v:fill opacity=\"0.5000\"/>",
            "VML WordArt must emit v:fill opacity",
        ),
        (
            "font-family:&quot;Arial&quot;",
            "VML WordArt must emit gtextFont",
        ),
        ("string=\"DRAFT\"", "VML WordArt must emit gtextUNICODE"),
    ] {
        assert!(doc_xml.contains(needle), "{msg}: {doc_xml}");
    }
    Ok(())
}

#[test]
fn emits_non_136_wordart_msospt_as_vml_textpath_with_escaped_newlines() -> Result<(), String> {
    let mut fsp = [0u8; 8];
    fsp[0..4].copy_from_slice(&1026u32.to_le_bytes());
    fsp[4..8].copy_from_slice(&0x0000_0A00u32.to_le_bytes());
    let mut sp_body = odraw_record(2, 172, 0xF00A, &fsp);
    let text_utf16: Vec<u8> = "Line 1\r\nLine 2\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let font_utf16: Vec<u8> = "Arial Black\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    sp_body.extend_from_slice(&build_fopt_with_complex(
        &[(0x0181, 0x0000_0000)],
        &[(0x00C0, &text_utf16), (0x00C5, &font_utf16)],
    ));
    let sp = odraw_record(0x0F, 0, 0xF004, &sp_body);
    let dg = odraw_record(0x0F, 0, 0xF002, &odraw_record(0x0F, 0, 0xF003, &sp));

    let mut plcf_spa = Vec::new();
    for cp in [0u32, 2] {
        plcf_spa.extend_from_slice(&cp.to_le_bytes());
    }
    let mut fspa = [0u8; 26];
    fspa[0..4].copy_from_slice(&1026u32.to_le_bytes());
    fspa[4..8].copy_from_slice(&100i32.to_le_bytes());
    fspa[8..12].copy_from_slice(&200i32.to_le_bytes());
    fspa[12..16].copy_from_slice(&2100i32.to_le_bytes());
    fspa[16..20].copy_from_slice(&1200i32.to_le_bytes());
    fspa[20..22].copy_from_slice(&((2u16 << 1) | (2u16 << 3) | (3u16 << 5)).to_le_bytes());
    plcf_spa.extend_from_slice(&fspa);

    let b = DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"\x08\r".to_vec()),
            prc_grpprl: None,
        }],
        extra: ExtraStories {
            raw_tables: vec![(40, plcf_spa), (50, dg)],
            ..Default::default()
        },
        ..DocBuilder::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;

    for (needle, msg) in [
        (
            "type=\"#_x0000_t172\"",
            "msospt=172 must emit VML t172 shape",
        ),
        ("font-family:&quot;Arial Black&quot;", "must emit gtextFont"),
        (
            "string=\"Line 1&#xA;Line 2\"",
            "must escape newlines in string attr",
        ),
    ] {
        assert!(doc_xml.contains(needle), "{msg}: {doc_xml}");
    }
    assert!(
        !doc_xml.contains("prst=\"rect\""),
        "WordArt must not fall back to a DrawingML rect: {doc_xml}"
    );
    Ok(())
}

/// The `document.xml` of a document whose text holds one floating shape for each of `shapes`,
/// each a `WordArt` shape of its type with its simple properties, the text "Up" and the face
/// Arial Black.
fn wordart_document(shapes: &[(u16, &[(u16, u32)])]) -> Result<String, String> {
    let text_utf16: Vec<u8> = "Up\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let font_utf16: Vec<u8> = "Arial Black\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut spgr = Vec::new();
    let mut plcf_spa = Vec::new();
    for cp in 0..=u32::try_from(shapes.len()).unwrap_or(0) {
        plcf_spa.extend_from_slice(&cp.to_le_bytes());
    }
    for (index, (spt, simple)) in (0u32..).zip(shapes) {
        let spid = 1026 + index;
        let mut fsp = [0u8; 8];
        fsp[0..4].copy_from_slice(&spid.to_le_bytes());
        fsp[4..8].copy_from_slice(&0x0000_0A00u32.to_le_bytes());
        let mut sp_body = odraw_record(2, *spt, 0xF00A, &fsp);
        sp_body.extend_from_slice(&build_fopt_with_complex(
            simple,
            &[(0x00C0, &text_utf16), (0x00C5, &font_utf16)],
        ));
        spgr.extend_from_slice(&odraw_record(0x0F, 0, 0xF004, &sp_body));
        let mut fspa = [0u8; 26];
        fspa[0..4].copy_from_slice(&spid.to_le_bytes());
        fspa[12..16].copy_from_slice(&2100i32.to_le_bytes());
        fspa[16..20].copy_from_slice(&1200i32.to_le_bytes());
        plcf_spa.extend_from_slice(&fspa);
    }
    let dg = odraw_record(0x0F, 0, 0xF002, &odraw_record(0x0F, 0, 0xF003, &spgr));
    let mut text = vec![0x08; shapes.len()];
    text.push(b'\r');
    let b = DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(text),
            prc_grpprl: None,
        }],
        extra: ExtraStories {
            raw_tables: vec![(40, plcf_spa), (50, dg)],
            ..Default::default()
        },
        ..DocBuilder::default()
    };
    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    read_part(&docx, "word/document.xml")
}

#[test]
fn writes_the_shape_type_rails_and_text_looks_of_wordart() -> Result<(), String> {
    let doc_xml = wordart_document(&[(
        172,
        &[
            (0x0147, 20_000),      // adjustValue
            (0x00C2, 4),           // gtextAlign: letter justify
            (0x00C3, 0x0020_8000), // gtextSize: 32.5 pt
            (0x00FF, 0xFFFF_5730), // on, kern, stretch, shrink, best fit, bold, italic
            (0x01BF, 0x0010_0000), // fFilled off
            (0x01C0, 0x0000_00FF), // red line
            (0x01CB, 12_700),      // 1 pt
        ],
    )])?;
    for needle in [
        r#"<v:shapetype xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" id="_x0000_t172" coordsize="21600,21600" o:spt="172" adj="12000" path="m0@0l21600,m,21600l21600@1e">"#,
        r#"<v:h position="topLeft,#0" yrange="0,15429"/>"#,
        r##"type="#_x0000_t172""##,
        r##" adj="20000" fillcolor="#FFFFFF" filled="f" strokecolor="#FF0000" strokeweight="1.0000pt">"##,
        r#"<v:textpath style="font-family:&quot;Arial Black&quot;;font-size:32.5pt;font-weight:bold;font-style:italic;v-text-kern:t;v-text-align:letter-justify" on="t" fitshape="t" trim="t" fitpath="t" string="Up"/>"#,
    ] {
        assert!(doc_xml.contains(needle), "{needle}: {doc_xml}");
    }
    Ok(())
}

#[test]
fn writes_each_wordart_shape_type_once_in_a_part() -> Result<(), String> {
    let doc_xml = wordart_document(&[
        (136, &[(0x01FF, 0x0008_0000)]),
        (136, &[]),
        (173, &[]),
        (150, &[]),
    ])?;
    let count = |needle: &str| doc_xml.matches(needle).count();
    assert_eq!(
        [
            count("<v:shapetype "),
            count(r#"id="_x0000_t136""#),
            count(r#"id="_x0000_t173""#),
            count(r#"stroked="f""#),
            count("font-size:36pt"),
        ],
        [2, 1, 1, 1, 4],
        "{doc_xml}"
    );
    // The shape type of plain text is Word's own.
    assert!(
        doc_xml.contains(
            r##"<v:handles><v:h position="#0,bottomRight" xrange="6629,14971"/></v:handles>"##
        ),
        "{doc_xml}"
    );
    Ok(())
}

fn build_list_with_num_tab(pos: i16) -> (Vec<u8>, Vec<u8>) {
    let mut plf_lst = Vec::new();
    plf_lst.extend_from_slice(&1u16.to_le_bytes()); // cLst = 1
    let mut lstf = [0u8; 28];
    lstf[0..4].copy_from_slice(&42i32.to_le_bytes());
    for k in 0..9 {
        lstf[8 + k * 2..10 + k * 2].copy_from_slice(&0x0FFFu16.to_le_bytes());
    }
    lstf[26] = 0x01; // fSimpleList = 1 (1 level)
    plf_lst.extend_from_slice(&lstf);

    // LVL grpprlPapx: sprmPChgTabsPapx (0xC60D) adding num tab (jc=6) at `pos`
    let mut lvl_papx = vec![0x0D, 0xC6, 5, 0, 1];
    lvl_papx.extend_from_slice(&pos.to_le_bytes());
    lvl_papx.push(0x06);

    let mut lvlf = [0u8; 28];
    lvlf[0..4].copy_from_slice(&1i32.to_le_bytes());
    lvlf[4] = 23; // bullet
    lvlf[15] = 0; // tab follow
    lvlf[25] = u8::try_from(lvl_papx.len()).unwrap_or(0);
    plf_lst.extend_from_slice(&lvlf);
    plf_lst.extend_from_slice(&lvl_papx);
    plf_lst.extend_from_slice(&1u16.to_le_bytes());
    plf_lst.extend_from_slice(&u16::from(b'-').to_le_bytes());

    let mut plf_lfo = Vec::new();
    plf_lfo.extend_from_slice(&1u32.to_le_bytes());
    let mut lfo = [0u8; 16];
    lfo[0..4].copy_from_slice(&42i32.to_le_bytes());
    plf_lfo.extend_from_slice(&lfo);
    (plf_lst, plf_lfo)
}

fn build_control_and_script_ffn() -> Vec<u8> {
    let mut ffn = Vec::new();
    ffn.extend_from_slice(&2u16.to_le_bytes()); // cData = 2
    ffn.extend_from_slice(&0u16.to_le_bytes()); // cbExtra = 0

    // Entry 0: raw control-only primary name "\x0B\x0C" with altName "Times New Roman"
    let mut b0 = vec![0u8; 39];
    b0[4] = 3; // ixchSzAlt = 3 UTF-16 code units (past 0x000B, 0x000C, 0x0000)
    for u in [0x000Bu16, 0x000C, 0x0000] {
        b0.extend_from_slice(&u.to_le_bytes());
    }
    for u in "Times New Roman".encode_utf16().chain(std::iter::once(0)) {
        b0.extend_from_slice(&u.to_le_bytes());
    }
    ffn.push(u8::try_from(b0.len()).unwrap_or(0));
    ffn.extend_from_slice(&b0);

    // Entry 1: legacy Windows GDI alias "Arial CYR" with no xszAlt
    let mut b1 = vec![0u8; 39];
    b1[3] = 0xCC; // RUSSIAN_CHARSET
    for u in "Arial CYR".encode_utf16().chain(std::iter::once(0)) {
        b1.extend_from_slice(&u.to_le_bytes());
    }
    ffn.push(u8::try_from(b1.len()).unwrap_or(0));
    ffn.extend_from_slice(&b1);
    ffn
}

fn build_iter9_doc() -> Vec<u8> {
    let mut text = Vec::new();
    let p0_start = text.len();
    text.extend_from_slice(b"KeepNum\r");
    let p1_start = text.len();
    text.extend_from_slice(b"SwapNum\r");
    let p2_start = text.len();
    text.extend_from_slice(b"\x13 MACROBUTTON nomacro  ");
    let mb_disp_start = text.len();
    text.extend_from_slice(b"ClickHere");
    let mb_disp_end = text.len();
    text.extend_from_slice(b"\x14\x15 \x13 GOTOBUTTON Dest1 GoNow\x15\r");
    let p3_start = text.len();
    text.extend_from_slice(b"CharStylePara\r");
    let total = u32::try_from(text.len()).unwrap_or(0);

    let mut papx0 = vec![0x0A, 0x26, 0, 0x0B, 0x46, 1, 0, 0x0D, 0xC6, 4, 1];
    papx0.extend_from_slice(&1440i16.to_le_bytes());
    papx0.extend_from_slice(&[0, 0x0D, 0xC6, 5, 0, 1, 0, 0, 0]);

    let mut papx1 = vec![0x0A, 0x26, 0, 0x0B, 0x46, 1, 0, 0x0D, 0xC6, 7, 1];
    papx1.extend_from_slice(&1440i16.to_le_bytes());
    papx1.push(1);
    papx1.extend_from_slice(&720i16.to_le_bytes());
    papx1.push(0x06);

    let (plf_lst, plf_lfo) = build_list_with_num_tab(1440);
    let red_bold = vec![0x35, 0x08, 1, 0x70, 0x68, 0xFF, 0x00, 0x00, 0x00];

    let b = DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(text),
            prc_grpprl: None,
        }],
        styles: vec![
            crate::builder::StyleSpec {
                name: "Normal".to_owned(),
                is_paragraph: true,
                based_on: None,
                next: None,
                papx: Vec::new(),
                chpx: Vec::new(),
            },
            crate::builder::StyleSpec {
                name: "Default Paragraph Font".to_owned(),
                is_paragraph: false,
                based_on: None,
                next: None,
                papx: Vec::new(),
                chpx: Vec::new(),
            },
        ],
        papx_runs: vec![
            crate::builder::PapxSpec {
                rel_start: u32::try_from(p0_start).unwrap_or(0),
                rel_end: u32::try_from(p1_start).unwrap_or(0),
                istd: 0,
                grpprl: papx0,
            },
            crate::builder::PapxSpec {
                rel_start: u32::try_from(p1_start).unwrap_or(0),
                rel_end: u32::try_from(p2_start).unwrap_or(0),
                istd: 0,
                grpprl: papx1,
            },
            crate::builder::PapxSpec {
                rel_start: u32::try_from(p2_start).unwrap_or(0),
                rel_end: u32::try_from(p3_start).unwrap_or(0),
                istd: 0,
                grpprl: Vec::new(),
            },
            crate::builder::PapxSpec {
                rel_start: u32::try_from(p3_start).unwrap_or(0),
                rel_end: total,
                istd: 1,
                grpprl: Vec::new(),
            },
        ],
        chpx_runs: vec![ChpxSpec {
            rel_start: u32::try_from(mb_disp_start).unwrap_or(0),
            rel_end: u32::try_from(mb_disp_end).unwrap_or(0),
            grpprl: red_bold,
        }],
        sections: vec![SectionSpec {
            cp_end: total,
            grpprl: Vec::new(),
        }],
        extra: ExtraStories {
            raw_tables: vec![
                (15, build_control_and_script_ffn()),
                (73, plf_lst),
                (74, plf_lfo),
            ],
            ..Default::default()
        },
        ..DocBuilder::default()
    };
    b.build()
}

#[test]
fn preserves_lvl_num_tab_materializes_button_fields_sanitizes_fonts_and_guards_style_kind()
-> Result<(), String> {
    let docx = to_docx(&build_iter9_doc()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let font_xml = read_part(&docx, "word/fontTable.xml")?;

    for (needle, msg) in [
        (
            "<w:tabs><w:tab w:val=\"left\" w:pos=\"0\"/></w:tabs></w:pPr><w:r><w:t xml:space=\"preserve\">KeepNum</w:t>",
            "KeepNum must omit clear 1440 when preserving LVL num tab",
        ),
        (
            "<w:tabs><w:tab w:val=\"clear\" w:pos=\"1440\"/><w:tab w:val=\"num\" w:pos=\"720\"/></w:tabs></w:pPr><w:r><w:t xml:space=\"preserve\">SwapNum</w:t>",
            "SwapNum must keep clear 1440 when replacing LVL num tab",
        ),
        (
            "<w:r><w:instrText xml:space=\"preserve\"> MACROBUTTON nomacro  </w:instrText></w:r>\
             <w:r><w:rPr><w:b/><w:color w:val=\"FF0000\"/></w:rPr>\
             <w:instrText xml:space=\"preserve\">ClickHere</w:instrText></w:r>\
             <w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>\
             <w:r><w:fldChar w:fldCharType=\"end\"/>",
            "MACROBUTTON must preserve per-run CHPX formatting in instrText without synthesizing a result",
        ),
        (
            "<w:r><w:instrText xml:space=\"preserve\"> GOTOBUTTON Dest1 GoNow</w:instrText></w:r>\
             <w:r><w:fldChar w:fldCharType=\"end\"/>",
            "GOTOBUTTON must emit instrText without synthesizing a separate/result",
        ),
    ] {
        assert!(doc_xml.contains(needle), "{msg}: {doc_xml}");
    }
    assert!(
        !doc_xml.contains("DefaultParagraphFont"),
        "character style must not appear in <w:pStyle>: {doc_xml}"
    );
    assert!(
        !font_xml.contains('\x0b') && !font_xml.contains('\x0c'),
        "control characters must be stripped from font names: {font_xml}"
    );
    assert!(
        font_xml.contains("<w:font w:name=\"Times New Roman\">"),
        "control-only FFN name must fall back to altName: {font_xml}"
    );
    Ok(())
}

fn build_tc80_nil_border_rows() -> Vec<Vec<u8>> {
    let brc80_single = 0x0001_0104u32; // sz=4, single=1, black=1
    let brc80_nil = 0xFFFF_FFFFu32;
    let brc80_none_nonzero = 0x0001_0004u32; // sz=4, brcType=0, black=1
    let brc_new_nil = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x1F, 0x00];
    let brc_new_empty = [0x00, 0x00, 0x00, 0xFF, 0, 0, 0, 0];

    let make_tdef = |t: u32, l: u32, b: u32, r: u32| {
        let mut body = vec![1u8];
        body.extend_from_slice(&0i16.to_le_bytes());
        body.extend_from_slice(&4320i16.to_le_bytes());
        body.extend_from_slice(&0u32.to_le_bytes());
        for brc in [t, l, b, r] {
            body.extend_from_slice(&brc.to_le_bytes());
        }
        let mut out = Vec::new();
        out.extend_from_slice(&0xD608u16.to_le_bytes());
        out.extend_from_slice(&u16::try_from(body.len() + 1).unwrap_or(0).to_le_bytes());
        out.extend_from_slice(&body);
        out
    };
    let push_setbrc_new = |dst: &mut Vec<u8>, mask: u8, brc: &[u8; 8]| {
        dst.extend_from_slice(&0xD62Fu16.to_le_bytes());
        dst.push(11);
        dst.extend_from_slice(&[0, 1, mask]);
        dst.extend_from_slice(brc);
    };
    let push_setbrc_80 = |dst: &mut Vec<u8>, mask: u8, brc: u32| {
        dst.extend_from_slice(&0xD620u16.to_le_bytes());
        dst.push(7);
        dst.extend_from_slice(&[0, 1, mask]);
        dst.extend_from_slice(&brc.to_le_bytes());
    };

    // Row 0: TC80 all 0xFFFF_FFFF + sprmTCellTopColor red -> all 4 sides emit w:val="nil"
    let mut r0 = make_tdef(brc80_nil, brc80_nil, brc80_nil, brc80_nil);
    r0.extend_from_slice(&0xD61Au16.to_le_bytes());
    r0.push(4);
    r0.extend_from_slice(&0x0000_00FFu32.to_le_bytes());

    // Row 1: TC80 [nil, none_nonzero, 0, 0] -> top=nil, left=none, bottom/right omitted (inherit)
    let r1 = make_tdef(brc80_nil, brc80_none_nonzero, 0, 0);

    // Row 2: TC80 all single 4, then 0xD62F top/left BrcNil and bottom/right empty Brc (clear -> inherit)
    let mut r2 = make_tdef(brc80_single, brc80_single, brc80_single, brc80_single);
    push_setbrc_new(&mut r2, 0x03, &brc_new_nil);
    push_setbrc_new(&mut r2, 0x0C, &brc_new_empty);

    // Row 3: TC80 all single 4, then 0xD620 top/left Brc80Nil and bottom/right 0 (clear -> inherit)
    let mut r3 = make_tdef(brc80_single, brc80_single, brc80_single, brc80_single);
    push_setbrc_80(&mut r3, 0x03, brc80_nil);
    push_setbrc_80(&mut r3, 0x0C, 0);

    // Row 4: TC80 all nil, then 0xD62F top/left empty Brc clears nil back to inherit
    let mut r4 = make_tdef(brc80_nil, brc80_nil, brc80_nil, brc80_nil);
    push_setbrc_new(&mut r4, 0x03, &brc_new_empty);

    vec![r0, r1, r2, r3, r4]
}

#[test]
fn decodes_tc80_and_tsetbrc_nil_versus_inherit_cell_borders() -> Result<(), String> {
    use crate::builder::{DocBuilder, PapxSpec, PieceEncoding, PieceSpec, SectionSpec};

    let brc_new_single = [0x00, 0x00, 0x00, 0x00, 4, 1, 0, 0];
    let rows = build_tc80_nil_border_rows();
    let mut text = Vec::new();
    let mut papx_runs = Vec::new();
    for (idx, row_extra) in rows.iter().enumerate() {
        let s = u32::try_from(text.len()).unwrap_or(0);
        text.extend_from_slice(format!("R{idx}\x07").as_bytes());
        let e = u32::try_from(text.len()).unwrap_or(0);
        papx_runs.push(PapxSpec {
            rel_start: s,
            rel_end: e,
            istd: 0,
            grpprl: vec![0x16, 0x24, 1],
        });
        text.push(0x07);
        let e2 = u32::try_from(text.len()).unwrap_or(0);
        let mut ttp = vec![0x16, 0x24, 1, 0x17, 0x24, 1];
        if idx == 0 {
            ttp.extend_from_slice(&0xD613u16.to_le_bytes());
            ttp.push(48);
            for _ in 0..6 {
                ttp.extend_from_slice(&brc_new_single);
            }
        }
        ttp.extend_from_slice(row_extra);
        papx_runs.push(PapxSpec {
            rel_start: e,
            rel_end: e2,
            istd: 0,
            grpprl: ttp,
        });
    }
    let end_start = u32::try_from(text.len()).unwrap_or(0);
    text.push(0x0D);
    let total = u32::try_from(text.len()).unwrap_or(0);
    papx_runs.push(PapxSpec {
        rel_start: end_start,
        rel_end: total,
        istd: 0,
        grpprl: Vec::new(),
    });

    let doc = DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(text),
            prc_grpprl: None,
        }],
        papx_runs,
        sections: vec![SectionSpec {
            cp_end: total,
            grpprl: Vec::new(),
        }],
        ..DocBuilder::default()
    }
    .build();

    let docx = to_docx(&doc).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let borders: Vec<&str> = doc_xml
        .split("<w:tcBorders>")
        .skip(1)
        .filter_map(|s| s.split("</w:tcBorders>").next())
        .collect();
    assert_eq!(
        borders,
        vec![
            "<w:top w:val=\"nil\"/><w:left w:val=\"nil\"/><w:bottom w:val=\"nil\"/><w:right w:val=\"nil\"/>",
            "<w:top w:val=\"nil\"/><w:left w:val=\"none\" w:sz=\"4\" w:space=\"0\" w:color=\"000000\"/>",
            "<w:top w:val=\"nil\"/><w:left w:val=\"nil\"/>",
            "<w:top w:val=\"nil\"/><w:left w:val=\"nil\"/>",
            "<w:bottom w:val=\"nil\"/><w:right w:val=\"nil\"/>",
        ],
        "unexpected tcBorders sequence: {doc_xml}"
    );
    Ok(())
}

/// A `.doc` file of `n_fib` with one table row of one cell, whose row mark holds `extra_sprms`
/// after its cell edges.
fn one_row_table_doc(n_fib: u16, extra_sprms: &[u8]) -> Vec<u8> {
    use crate::builder::{DocBuilder, PapxSpec, PieceEncoding, PieceSpec, SectionSpec};

    let mut ttp = vec![0x16, 0x24, 1, 0x17, 0x24, 1];
    ttp.extend_from_slice(&0xD608u16.to_le_bytes());
    let mut body = vec![1u8];
    body.extend_from_slice(&0i16.to_le_bytes());
    body.extend_from_slice(&4320i16.to_le_bytes());
    body.extend_from_slice(&[0u8; 20]);
    ttp.extend_from_slice(&u16::try_from(body.len() + 1).unwrap_or(0).to_le_bytes());
    ttp.extend_from_slice(&body);
    ttp.extend_from_slice(extra_sprms);

    DocBuilder {
        n_fib,
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"A\x07\x07\r".to_vec()),
            prc_grpprl: None,
        }],
        papx_runs: vec![
            PapxSpec {
                rel_start: 0,
                rel_end: 2,
                istd: 0,
                grpprl: vec![0x16, 0x24, 1],
            },
            PapxSpec {
                rel_start: 2,
                rel_end: 3,
                istd: 0,
                grpprl: ttp,
            },
            PapxSpec {
                rel_start: 3,
                rel_end: 4,
                istd: 0,
                grpprl: Vec::new(),
            },
        ],
        sections: vec![SectionSpec {
            cp_end: 4,
            grpprl: Vec::new(),
        }],
        ..DocBuilder::default()
    }
    .build()
}

#[test]
fn honors_cantsplit90_only_through_word_2000_nfib() -> Result<(), String> {
    let only_90 = [0x03, 0x34, 1];
    let modern_1_then_90_0 = [0x66, 0x34, 1, 0x03, 0x34, 0];
    let modern_1_then_modern_0 = [0x66, 0x34, 1, 0x66, 0x34, 0];
    let modern_only = [0x66, 0x34, 1];

    for (n_fib, sprms, expect_cant_split, label) in [
        (0x00C1, &only_90[..], true, "Word 97 honors 0x3403"),
        (0x00D9, &only_90[..], true, "Word 2000 (9.0) honors 0x3403"),
        (0x0101, &only_90[..], false, "Word 2002 ignores 0x3403"),
        (0x0112, &only_90[..], false, "Word 2007+ ignores 0x3403"),
        (0x0101, &modern_only[..], true, "Word 2002 honors 0x3466=1"),
        (
            0x0101,
            &modern_1_then_90_0[..],
            true,
            "Word 2002 ignores 0x3403=0 after 0x3466=1",
        ),
        (
            0x0101,
            &modern_1_then_modern_0[..],
            false,
            "Word 2002 lets 0x3466=0 clear 0x3466=1",
        ),
    ] {
        let docx = to_docx(&one_row_table_doc(n_fib, sprms)).map_err(|e| e.to_string())?;
        let xml = read_part(&docx, "word/document.xml")?;
        assert_eq!(
            xml.contains("<w:cantSplit/>"),
            expect_cant_split,
            "{label}: {xml}"
        );
    }
    Ok(())
}

#[test]
fn reads_table_jc_by_file_version() -> Result<(), String> {
    let jc90 = |v: u8| [0x00, 0x54, v, 0];
    let jc = |v: u8| [0x8A, 0x54, v, 0];
    let bidi = [0x0B, 0x56, 1, 0];
    let join = |parts: &[&[u8]]| parts.concat();

    for (n_fib, sprms, expect_jc, label) in [
        (
            0x00C1,
            join(&[&jc90(2)]),
            Some("right"),
            "Word 97 reads 0x5400",
        ),
        (
            0x00D9,
            join(&[&jc90(2), &bidi]),
            Some("left"),
            "Word 2000 reads 0x5400=2 as the right of the page",
        ),
        (
            0x00D9,
            join(&[&jc90(0), &bidi]),
            Some("right"),
            "Word 2000 reads 0x5400=0 as the left of the page",
        ),
        (
            0x00C1,
            join(&[&jc(2), &bidi]),
            Some("left"),
            "Word 97 reads 0x548A as a side of the page",
        ),
        (
            0x00C1,
            join(&[&jc90(2), &jc(0)]),
            Some("left"),
            "Word 97 takes the last of 0x5400 and 0x548A",
        ),
        (0x0101, join(&[&jc90(2)]), None, "Word 2002 ignores 0x5400"),
        (
            0x010C,
            join(&[&jc90(2), &bidi]),
            None,
            "Word 2003 ignores 0x5400 in a right-to-left table",
        ),
        (
            0x010C,
            join(&[&jc(2), &bidi]),
            Some("right"),
            "Word 2003 counts 0x548A from the leading edge",
        ),
        (
            0x0101,
            join(&[&jc(0), &jc90(2)]),
            Some("left"),
            "Word 2002 ignores 0x5400 after 0x548A",
        ),
    ] {
        let docx = to_docx(&one_row_table_doc(n_fib, &sprms)).map_err(|e| e.to_string())?;
        let xml = read_part(&docx, "word/document.xml")?;
        let start = xml
            .find("<w:tblPr>")
            .ok_or_else(|| format!("{label}: no tblPr"))?;
        let end = xml[start..]
            .find("</w:tblPr>")
            .ok_or_else(|| format!("{label}: open tblPr"))?;
        let tbl_pr = &xml[start..start + end];
        let found = ["left", "center", "right"]
            .into_iter()
            .find(|v| tbl_pr.contains(&format!("<w:jc w:val=\"{v}\"/>")));
        assert_eq!(found, expect_jc, "{label}: {tbl_pr}");
    }
    Ok(())
}

#[test]
fn always_emits_split_pg_break_and_para_mark_across_dop_versions_and_copts_bits() {
    for (lcb_dop, c1, c2, label) in [
        (594usize, 0x0000_0008u32, 0u32, "Dop2002 b27=0"),
        (616, 0x0000_0008, 0, "Dop2003 b27=0"),
        (616, 0x0800_0008, 0, "Dop2003 b27=1"),
        (616, 0xF5FC_0008, 1, "Dop2003 Word-2003 bits with b27=0"),
        (674, 0x0000_0008, 0, "Dop2007 b27=0"),
        (674, 0xF5FC_0008, 1, "Dop2007 Word-2007 bits with b27=0"),
        (694, 0x0000_0000, 0, "Dop2013 all-zero copts"),
        (694, 0xFFFF_FFFF, 0xFFFF_FFFF, "Dop2013 all-one copts"),
    ] {
        let mut dop = vec![0u8; lcb_dop];
        dop[512..516].copy_from_slice(&c1.to_le_bytes());
        dop[516..520].copy_from_slice(&c2.to_le_bytes());
        let settings = crate::dop::DocProps::parse(&dop).emit_settings_xml();
        assert!(
            settings.contains("<w:splitPgBreakAndParaMark/>"),
            "{label}: missing splitPgBreakAndParaMark in {settings}"
        );
    }
}

#[test]
fn emits_wrap_tight_and_through_with_default_and_custom_odraw_wrap_polygon() -> Result<(), String> {
    let build_wrap_doc = |wr: u16, poly_raw: Option<&[u8]>| -> Vec<u8> {
        let mut fopt_body = Vec::new();
        let mut count = 1u16;
        // Simple shape with fill color so it takes the DrawingML anchor path.
        fopt_body.extend_from_slice(&0x0181u16.to_le_bytes());
        fopt_body.extend_from_slice(&0x00EE_EEEEu32.to_le_bytes());
        if let Some(raw) = poly_raw {
            count += 1;
            let opid = 0x8000u16 | 0x0383u16;
            fopt_body.extend_from_slice(&opid.to_le_bytes());
            fopt_body.extend_from_slice(&u32::try_from(raw.len()).unwrap_or(0).to_le_bytes());
            fopt_body.extend_from_slice(raw);
        }
        let mut sp_body = Vec::new();
        let mut fsp = Vec::new();
        fsp.extend_from_slice(&1025u32.to_le_bytes());
        fsp.extend_from_slice(&0x0A00u32.to_le_bytes());
        sp_body.extend_from_slice(&odraw_record(2, 1, 0xF00A, &fsp));
        sp_body.extend_from_slice(&odraw_record(3, count, 0xF00B, &fopt_body));
        let sp = odraw_record(0x0F, 0, 0xF004, &sp_body);
        let spgr = odraw_record(0x0F, 0, 0xF003, &sp);
        let dg = odraw_record(0x0F, 0, 0xF002, &spgr);
        let mut dgg_info = vec![0x00u8];
        dgg_info.extend_from_slice(&dg);

        let fspa = build_fspa(1025, (360, 0, 2880, 1800), wr << 5);
        let plc_spa = build_plc(&[0, 2], &[fspa]);
        let mut b = DocBuilder::default();
        b.pieces.push(PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"\x08\r".to_vec()),
            prc_grpprl: None,
        });
        b.sections = vec![SectionSpec {
            cp_end: 2,
            grpprl: Vec::new(),
        }];
        b.extra = ExtraStories {
            raw_tables: vec![(40, plc_spa), (50, dgg_info)],
            ..Default::default()
        };
        b.build()
    };

    // wr=4 without pWrapPolygonVertices -> default 0..21600 wrapTight polygon.
    let docx_tight = to_docx(&build_wrap_doc(4, None)).map_err(|e| e.to_string())?;
    let xml_tight = read_part(&docx_tight, "word/document.xml")?;
    assert!(
        xml_tight.contains(
            "<wp:wrapTight wrapText=\"bothSides\"><wp:wrapPolygon edited=\"0\">\
             <wp:start x=\"0\" y=\"0\"/><wp:lineTo x=\"0\" y=\"21600\"/>\
             <wp:lineTo x=\"21600\" y=\"21600\"/><wp:lineTo x=\"21600\" y=\"0\"/>\
             <wp:lineTo x=\"0\" y=\"0\"/></wp:wrapPolygon></wp:wrapTight>"
        ),
        "missing default wrapTight polygon in {xml_tight}"
    );

    // wr=5 with custom 8-byte (i32, i32) pWrapPolygonVertices -> wrapThrough with closed vertices.
    let mut poly8 = Vec::new();
    poly8.extend_from_slice(&3u16.to_le_bytes());
    poly8.extend_from_slice(&3u16.to_le_bytes());
    poly8.extend_from_slice(&8u16.to_le_bytes());
    for (x, y) in [(100i32, 200i32), (21500, 200), (10800, 21400)] {
        poly8.extend_from_slice(&x.to_le_bytes());
        poly8.extend_from_slice(&y.to_le_bytes());
    }
    let docx_through = to_docx(&build_wrap_doc(5, Some(&poly8))).map_err(|e| e.to_string())?;
    let xml_through = read_part(&docx_through, "word/document.xml")?;
    assert!(
        xml_through.contains(
            "<wp:wrapThrough wrapText=\"bothSides\"><wp:wrapPolygon edited=\"0\">\
             <wp:start x=\"100\" y=\"200\"/><wp:lineTo x=\"21500\" y=\"200\"/>\
             <wp:lineTo x=\"10800\" y=\"21400\"/><wp:lineTo x=\"100\" y=\"200\"/>\
             </wp:wrapPolygon></wp:wrapThrough>"
        ),
        "missing custom wrapThrough polygon in {xml_through}"
    );
    Ok(())
}

fn build_picture_bullets_plf_lst() -> Vec<u8> {
    let mut plf_lst = Vec::new();
    plf_lst.extend_from_slice(&1u16.to_le_bytes());
    let mut lstf = vec![0u8; 28];
    lstf[0..4].copy_from_slice(&77u32.to_le_bytes());
    for i in 0..9usize {
        let off = 8 + i * 2;
        lstf[off..off + 2].copy_from_slice(&0x0FFFu16.to_le_bytes());
    }
    plf_lst.extend_from_slice(&lstf);
    for (idx, pbi) in [(0usize, Some((1i32, 1u16))), (1, Some((0, 0)))]
        .into_iter()
        .chain((2..9).map(|i| (i, None)))
    {
        let mut chpx = Vec::new();
        if let Some((bullet_idx, flags)) = pbi {
            chpx.extend_from_slice(&0x6887u16.to_le_bytes());
            chpx.extend_from_slice(&bullet_idx.to_le_bytes());
            chpx.extend_from_slice(&0x4888u16.to_le_bytes());
            chpx.extend_from_slice(&flags.to_le_bytes());
        }
        let mut lvlf = vec![0u8; 28];
        lvlf[0..4].copy_from_slice(&1u32.to_le_bytes());
        lvlf[4] = 23; // bullet
        lvlf[24] = u8::try_from(chpx.len()).unwrap_or(0);
        let _ = idx;
        plf_lst.extend_from_slice(&lvlf);
        plf_lst.extend_from_slice(&chpx);
        plf_lst.extend_from_slice(&1u16.to_le_bytes());
        plf_lst.extend_from_slice(&0xF0B7u16.to_le_bytes());
    }
    plf_lst
}

fn build_picture_bullets_test_doc() -> Vec<u8> {
    let png_sig: &[u8] = b"\x89PNG\r\n\x1A\n\0\0\0\rIHDR";
    let pic0 = build_picf(720, 600, &build_bitmap_blip(0xF01E, 0x06E0, png_sig));
    let pic1 = build_picf(135, 210, &build_bitmap_blip(0xF01E, 0x06E0, png_sig));
    let off1 = u32::try_from(pic0.len()).unwrap_or(0);
    let mut data_stream = Vec::new();
    data_stream.extend_from_slice(&pic0);
    data_stream.extend_from_slice(&pic1);

    let mut plf_lfo = Vec::new();
    plf_lfo.extend_from_slice(&1u32.to_le_bytes());
    let mut lfo = vec![0u8; 16];
    lfo[0..4].copy_from_slice(&77u32.to_le_bytes());
    plf_lfo.extend_from_slice(&lfo);
    plf_lfo.extend_from_slice(&0u32.to_le_bytes());

    let mut chpx0 = chpx_inline_pic(0);
    chpx0.extend_from_slice(&[0x3C, 0x08, 0x01]);
    let mut chpx1 = chpx_inline_pic(off1);
    chpx1.extend_from_slice(&[0x3C, 0x08, 0x01]);

    DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"Hi\x01\x01\r".to_vec()),
            prc_grpprl: None,
        }],
        chpx_runs: vec![
            ChpxSpec {
                rel_start: 2,
                rel_end: 3,
                grpprl: chpx0,
            },
            ChpxSpec {
                rel_start: 3,
                rel_end: 4,
                grpprl: chpx1,
            },
        ],
        sections: vec![SectionSpec {
            cp_end: 5,
            grpprl: Vec::new(),
        }],
        extra: ExtraStories {
            data_stream,
            raw_tables: vec![
                (21, build_sttbf_bkmk(&["_PictureBullets"])),
                (22, build_plc(&[2, 5], &[vec![0, 0, 0, 0]])),
                (23, build_plc(&[4, 5], &[])),
                (73, build_picture_bullets_plf_lst()),
                (74, plf_lfo),
            ],
            ..Default::default()
        },
        ..DocBuilder::default()
    }
    .build()
}

#[test]
fn emits_picture_bullets_from_hidden_bookmark() -> Result<(), String> {
    let docx = to_docx(&build_picture_bullets_test_doc()).map_err(|e| e.to_string())?;
    let num_xml = read_part(&docx, "word/numbering.xml")?;
    let num_rels = read_part(&docx, "word/_rels/numbering.xml.rels")?;
    let ct_xml = read_part(&docx, "[Content_Types].xml")?;
    assert!(
        num_xml.contains("<w:numPicBullet w:numPicBulletId=\"1\"><w:drawing>"),
        "expected referenced numPicBulletId=1 in {num_xml}"
    );
    assert!(
        !num_xml.contains("numPicBulletId=\"0\""),
        "unused picture bullet 0 should not be emitted in {num_xml}"
    );
    assert!(
        num_xml.contains("cx=\"85725\" cy=\"133350\""),
        "expected 135x210 twip extent (85725x133350 EMU) in {num_xml}"
    );
    assert_eq!(
        num_xml.matches("<w:lvlPicBulletId w:val=\"1\"/>").count(),
        1,
        "expected exactly one lvlPicBulletId=1 (ilvl 0 only) in {num_xml}"
    );
    assert!(
        !num_xml.contains("lvlPicBulletId w:val=\"0\""),
        "fPicBullet=0 level must not emit lvlPicBulletId in {num_xml}"
    );
    assert!(
        num_rels.contains("Target=\"media/image1.png\""),
        "expected media/image1.png in numbering.xml.rels: {num_rels}"
    );
    assert!(
        ct_xml.contains("Extension=\"png\""),
        "expected png content type in {ct_xml}"
    );
    Ok(())
}

#[test]
fn emits_ascii_and_hansi_font_slots_independently() -> Result<(), String> {
    let chpx_ascii_only = [0x4F, 0x4A, 0x01, 0x00].to_vec(); // sprmCRgFtc0 = Arial
    let chpx_both = [
        0x4F, 0x4A, 0x01, 0x00, // sprmCRgFtc0 = Arial
        0x51, 0x4A, 0x02, 0x00, // sprmCRgFtc2 = Courier New
    ]
    .to_vec();
    let chpx_default = [0x3D, 0x4A, 0x02, 0x00].to_vec(); // sprmCFtcDefault = Courier New

    let doc = DocBuilder {
        fonts: vec![
            "Times New Roman".to_owned(),
            "Arial".to_owned(),
            "Courier New".to_owned(),
        ],
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::Utf16("a\u{0103}b\u{021B}c\r".to_owned()),
            prc_grpprl: None,
        }],
        chpx_runs: vec![
            ChpxSpec {
                rel_start: 0,
                rel_end: 4,
                grpprl: chpx_ascii_only,
            },
            ChpxSpec {
                rel_start: 4,
                rel_end: 8,
                grpprl: chpx_both,
            },
            ChpxSpec {
                rel_start: 8,
                rel_end: 10,
                grpprl: chpx_default,
            },
        ],
        sections: vec![SectionSpec {
            cp_end: 6,
            grpprl: Vec::new(),
        }],
        ..DocBuilder::default()
    }
    .build();

    let docx = to_docx(&doc).map_err(|e| e.to_string())?;
    let xml = read_part(&docx, "word/document.xml")?;
    assert!(
        xml.contains(
            "<w:rFonts w:ascii=\"Arial\"/></w:rPr><w:t xml:space=\"preserve\">a\u{0103}</w:t>"
        ),
        "sprmCRgFtc0 alone must not emit w:hAnsi so high-ANSI inherits: {xml}"
    );
    assert!(
        xml.contains(
            "<w:rFonts w:ascii=\"Arial\" w:hAnsi=\"Courier New\"/></w:rPr><w:t xml:space=\"preserve\">b\u{021B}</w:t>"
        ),
        "sprmCRgFtc0 + sprmCRgFtc2 must emit independent ascii and hAnsi slots: {xml}"
    );
    assert!(
        xml.contains(
            "<w:rFonts w:ascii=\"Courier New\" w:hAnsi=\"Courier New\" w:eastAsia=\"Courier New\"/></w:rPr><w:t xml:space=\"preserve\">c</w:t>"
        ),
        "sprmCFtcDefault must populate unset ascii/hAnsi/eastAsia slots: {xml}"
    );
    Ok(())
}

#[test]
fn emits_theme_font_lang_east_asia_from_fib_lid_fe() -> Result<(), String> {
    let base_doc = DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::Utf16("Hi\r".to_owned()),
            prc_grpprl: None,
        }],
        sections: vec![SectionSpec {
            cp_end: 3,
            grpprl: Vec::new(),
        }],
        ..DocBuilder::default()
    }
    .build();
    // WordDocument is sector 0 (offset 512) in DocBuilder's default V3 FAT layout.
    assert_eq!(base_doc.get(512..514), Some(&0xA5ECu16.to_le_bytes()[..]));

    // lidFE = 0 must omit w:themeFontLang.
    let docx0 = to_docx(&base_doc).map_err(|e| e.to_string())?;
    let settings0 = read_part(&docx0, "word/settings.xml")?;
    assert!(
        !settings0.contains("w:themeFontLang"),
        "lidFE=0 must omit w:themeFontLang: {settings0}"
    );

    for (lcid, tag) in [
        (0x0411u16, "ja-JP"),
        (0x0804u16, "zh-CN"),
        (0x0404u16, "zh-TW"),
        (0x0412u16, "ko-KR"),
    ] {
        let mut doc = base_doc.clone();
        // FibRgW97.lidFE sits at WordDocument offset 0x22 + 13 * 2 = 0x3C.
        if let Some(slot) = doc.get_mut(512 + 0x3C..512 + 0x3E) {
            slot.copy_from_slice(&lcid.to_le_bytes());
        }
        let docx = to_docx(&doc).map_err(|e| e.to_string())?;
        let settings = read_part(&docx, "word/settings.xml")?;
        let expected = format!("</w:compat><w:themeFontLang w:eastAsia=\"{tag}\"/></w:settings>");
        assert!(
            settings.contains(&expected),
            "expected {expected} for lidFE=0x{lcid:04X}: {settings}"
        );
    }
    Ok(())
}

#[test]
fn emits_odraw_picture_luminance_grayscale_and_bilevel_effects() -> Result<(), String> {
    let png_raw = build_tiny_png([0x20, 0x40, 0x80]);
    let blip = build_bitmap_blip(0xF01E, 0x06E0, &png_raw);
    let fbse = build_fbse(&blip);
    let bstore = odraw_record(0x0F, 1, 0xF001, &fbse);
    let dgg = odraw_record(0x0F, 0, 0xF000, &bstore);

    // Shape 1025: standard Word washout watermark (pictureContrast=19661, pictureBrightness=22938)
    let sp_washout =
        build_sp_container(1025, 75, &[(0x0104, 1), (0x0108, 19_661), (0x0109, 22_938)]);
    // Shape 1026: grayscale + high contrast (2.0 = 131072) + dark brightness (-0.25 = -16384) + bi-level
    let neg_bright = u32::from_ne_bytes((-16_384i32).to_ne_bytes());
    let sp_combo = build_sp_container(
        1026,
        75,
        &[
            (0x0104, 1),
            (0x0108, 131_072),
            (0x0109, neg_bright),
            (0x013F, 0x0003_0003),
        ],
    );
    let mut spgr = Vec::new();
    spgr.extend_from_slice(&sp_washout);
    spgr.extend_from_slice(&sp_combo);
    let dg = odraw_record(0x0F, 0, 0xF002, &odraw_record(0x0F, 0, 0xF003, &spgr));
    let mut dgg_info = dgg;
    dgg_info.push(0x00);
    dgg_info.extend_from_slice(&dg);

    let fspa_1 = build_fspa(1025, (0, 0, 2000, 2000), 0x0074);
    let fspa_2 = build_fspa(1026, (2500, 0, 4500, 2000), 0x0074);
    let plc_spa = build_plc(&[0, 1, 3], &[fspa_1, fspa_2]);

    let doc = DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"\x08\x08\r".to_vec()),
            prc_grpprl: None,
        }],
        sections: vec![SectionSpec {
            cp_end: 3,
            grpprl: Vec::new(),
        }],
        extra: ExtraStories {
            raw_tables: vec![(40, plc_spa), (50, dgg_info)],
            ..Default::default()
        },
        ..DocBuilder::default()
    }
    .build();

    let docx = to_docx(&doc).map_err(|e| e.to_string())?;
    let xml = read_part(&docx, "word/document.xml")?;
    assert!(
        xml.contains(
            "<a:blip r:embed=\"rId4\"><a:lum bright=\"70002\" contrast=\"-70000\"/></a:blip>"
        ),
        "washout picture must emit a:lum bright=70002 contrast=-70000: {xml}"
    );
    assert!(
        xml.contains(
            "<a:blip r:embed=\"rId5\"><a:grayscl/><a:lum bright=\"-50000\" contrast=\"50000\"/><a:biLevel thresh=\"50000\"/></a:blip>"
        ),
        "combined grayscale+lum+bilevel must emit in Word pipeline order: {xml}"
    );
    Ok(())
}

#[test]
fn emits_dop_and_section_footnote_endnote_properties() -> Result<(), String> {
    use crate::builder::{DocBuilder, PieceEncoding, PieceSpec, SectionSpec};

    // DOP: fpc=2 (beneathText), rncFtn=2 (eachPage), nFtn=5, rncEdn=1 (eachSect),
    // nEdn=3, epc=0 (sectEnd), Dop97 nfcFtnRef=4 (lowerLetter), nfcEdnRef=1 (upperRoman).
    let mut dop = vec![0u8; 500];
    dop[0..2].copy_from_slice(&(2u16 << 5).to_le_bytes());
    dop[2..4].copy_from_slice(&((5u16 << 2) | 2).to_le_bytes());
    dop[52..54].copy_from_slice(&((3u16 << 2) | 1).to_le_bytes());
    dop[54..56].copy_from_slice(&0u16.to_le_bytes());
    dop[492..494].copy_from_slice(&4u16.to_le_bytes());
    dop[494..496].copy_from_slice(&1u16.to_le_bytes());

    let parsed = crate::dop::DocProps::parse(&dop);
    let settings = parsed.emit_settings_xml();
    assert_eq!(
        (
            settings.contains(
                "<w:footnotePr><w:pos w:val=\"beneathText\"/><w:numFmt w:val=\"lowerLetter\"/>\
                 <w:numStart w:val=\"5\"/><w:numRestart w:val=\"eachPage\"/></w:footnotePr>"
            ),
            settings.contains(
                "<w:endnotePr><w:pos w:val=\"sectEnd\"/><w:numFmt w:val=\"upperRoman\"/>\
                 <w:numStart w:val=\"3\"/><w:numRestart w:val=\"eachSect\"/></w:endnotePr><w:compat>"
            ),
        ),
        (true, true),
        "unexpected settings.xml note props: {settings}"
    );

    // Section SPRMs: sprmSFEndnote=0 (noEndnote), sprmSRncFtn=2 (eachPage), sprmSNFtn=7,
    // sprmSNfcFtnRef=2 (lowerRoman), sprmSRncEdn=1 (eachSect), sprmSNEdn=4, sprmSNfcEdnRef=3.
    let mut sepx = Vec::new();
    sepx.extend_from_slice(&[0x12, 0x30, 0]);
    sepx.extend_from_slice(&[0x3C, 0x30, 2]);
    sepx.extend_from_slice(&[0x3E, 0x30, 1]);
    sepx.extend_from_slice(&0x503Fu16.to_le_bytes());
    sepx.extend_from_slice(&7u16.to_le_bytes());
    sepx.extend_from_slice(&0x5040u16.to_le_bytes());
    sepx.extend_from_slice(&2u16.to_le_bytes());
    sepx.extend_from_slice(&0x5041u16.to_le_bytes());
    sepx.extend_from_slice(&4u16.to_le_bytes());
    sepx.extend_from_slice(&0x5042u16.to_le_bytes());
    sepx.extend_from_slice(&3u16.to_le_bytes());

    let doc = DocBuilder {
        pieces: vec![PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(b"Hello\r".to_vec()),
            prc_grpprl: None,
        }],
        sections: vec![SectionSpec {
            cp_end: 6,
            grpprl: sepx,
        }],
        ..DocBuilder::default()
    }
    .build();

    let docx = to_docx(&doc).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    assert_eq!(
        (
            doc_xml.contains(
                "<w:sectPr><w:footnotePr><w:numFmt w:val=\"lowerRoman\"/>\
                 <w:numStart w:val=\"7\"/><w:numRestart w:val=\"eachPage\"/></w:footnotePr>"
            ),
            doc_xml.contains(
                "<w:endnotePr><w:numFmt w:val=\"upperLetter\"/>\
                 <w:numStart w:val=\"4\"/><w:numRestart w:val=\"eachSect\"/></w:endnotePr>"
            ),
            doc_xml.contains("<w:noEndnote/>"),
        ),
        (true, true, true),
        "unexpected sectPr note props: {doc_xml}"
    );
    Ok(())
}
