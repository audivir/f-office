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
