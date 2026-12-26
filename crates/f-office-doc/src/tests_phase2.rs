//! Unit tests for Phase 2 `[MS-DOC]` structures: tables (including nested tables),
//! lists, headers/footers, footnotes/endnotes, fields/hyperlinks, tracked changes, and comments.

use f_office_opc::{Limits, Package};

use crate::builder::{
    ChpxSpec, DocBuilder, ExtraStories, PapxSpec, PieceEncoding, PieceSpec, SectionSpec,
};
use crate::{to_docx, to_docx_for_layout};

fn read_part(docx: &[u8], name: &str) -> Result<String, String> {
    let pkg = Package::open(docx, &Limits::default()).map_err(|e| e.to_string())?;
    let bytes = pkg
        .read_part(name)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("missing part {name}"))?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

fn sprm_u8(opcode: u16, val: u8) -> Vec<u8> {
    let [lo, hi] = opcode.to_le_bytes();
    vec![lo, hi, val]
}

fn sprm_u16(opcode: u16, val: u16) -> Vec<u8> {
    let [o0, o1] = opcode.to_le_bytes();
    let [v0, v1] = val.to_le_bytes();
    vec![o0, o1, v0, v1]
}

fn sprm_i16(opcode: u16, val: i16) -> Vec<u8> {
    sprm_u16(opcode, val.cast_unsigned())
}

fn sprm_u32(opcode: u16, val: u32) -> Vec<u8> {
    let mut out = opcode.to_le_bytes().to_vec();
    out.extend_from_slice(&val.to_le_bytes());
    out
}

fn sprm_var(opcode: u16, operand: &[u8]) -> Vec<u8> {
    let mut out = opcode.to_le_bytes().to_vec();
    out.push(u8::try_from(operand.len()).unwrap_or(0));
    out.extend_from_slice(operand);
    out
}

fn sprm_tdef_table(widths: &[i16], tc_grfs: &[u16]) -> Vec<u8> {
    let cols = widths.len();
    let mut op = Vec::new();
    op.push(u8::try_from(cols).unwrap_or(0));
    let mut pos: i16 = 0;
    op.extend_from_slice(&pos.to_le_bytes());
    for &w in widths {
        pos = pos.saturating_add(w);
        op.extend_from_slice(&pos.to_le_bytes());
    }
    for i in 0..cols {
        let grf = tc_grfs.get(i).copied().unwrap_or(0);
        op.extend_from_slice(&grf.to_le_bytes());
        op.extend_from_slice(&0u16.to_le_bytes());
        op.extend_from_slice(&[0u8; 16]);
    }
    let mut out = 0xD608u16.to_le_bytes().to_vec();
    let cb = u16::try_from(op.len() + 1).unwrap_or(1);
    out.extend_from_slice(&cb.to_le_bytes());
    out.extend_from_slice(&op);
    out
}

fn sprm_table_borders_80() -> Vec<u8> {
    // 6 Brc80 records (top, left, bottom, right, insideH, insideV): sz=4, single=1, black=1.
    let brc: u32 = 4 | (1 << 8) | (1 << 16);
    let mut op = Vec::with_capacity(24);
    for _ in 0..6 {
        op.extend_from_slice(&brc.to_le_bytes());
    }
    sprm_var(0xD605, &op)
}

fn sprm_shd_24bit(colors_rgb: &[(u8, u8, u8)]) -> Vec<u8> {
    let mut op = Vec::with_capacity(colors_rgb.len() * 10);
    for &(r, g, b) in colors_rgb {
        op.extend_from_slice(&0xFF00_0000u32.to_le_bytes()); // cvFore = auto
        let cv_back = u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16);
        op.extend_from_slice(&cv_back.to_le_bytes());
        op.extend_from_slice(&0u16.to_le_bytes()); // ipat = clear
    }
    sprm_var(0xD612, &op)
}

fn encode_dttm(year: u32, month: u32, day: u32, hour: u32, min: u32) -> u32 {
    let yr = year.saturating_sub(1900);
    (min & 0x3F)
        | ((hour & 0x1F) << 6)
        | ((day & 0x1F) << 11)
        | ((month & 0x0F) << 16)
        | ((yr & 0x1FF) << 20)
}

fn build_sttbf(entries: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&u16::try_from(entries.len()).unwrap_or(0).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    for s in entries {
        let units: Vec<u16> = s.encode_utf16().collect();
        out.extend_from_slice(&u16::try_from(units.len()).unwrap_or(0).to_le_bytes());
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
    }
    out
}

fn build_plc_u32(cps: &[u32], payloads: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for &cp in cps {
        out.extend_from_slice(&cp.to_le_bytes());
    }
    for p in payloads {
        out.extend_from_slice(p);
    }
    out
}

fn build_plf_lst_and_lfo() -> (Vec<u8>, Vec<u8>) {
    let mut plf_lst = Vec::new();
    plf_lst.extend_from_slice(&1u16.to_le_bytes()); // 1 list
    // LSTF (28 bytes): lsid=42, tplc=0, rgistdPara[9]=0xFFF, grfhic=0 (multi-level: bit 0 = 0)
    plf_lst.extend_from_slice(&42i32.to_le_bytes());
    plf_lst.extend_from_slice(&0i32.to_le_bytes());
    for _ in 0..9 {
        plf_lst.extend_from_slice(&0x0FFFu16.to_le_bytes());
    }
    plf_lst.push(0); // flags: multi-level (9 levels)
    plf_lst.push(0);

    // 9 LVL records: level 0 decimal "%1.", level 1 bullet "\u{2022}", levels 2..9 decimal.
    for lvl in 0..9u8 {
        let mut lvlf = [0u8; 28];
        lvlf[0..4].copy_from_slice(&1i32.to_le_bytes()); // iStartAt = 1
        lvlf[4] = if lvl == 1 { 23 } else { 0 }; // nfc: 23=bullet, 0=decimal
        lvlf[5] = 0; // jc = left
        lvlf[15] = u8::from(lvl == 1); // ixchFollow: 1=space, 0=tab
        plf_lst.extend_from_slice(&lvlf);
        // xst: length + UTF-16LE chars
        if lvl == 1 {
            plf_lst.extend_from_slice(&1u16.to_le_bytes());
            plf_lst.extend_from_slice(&0x2022u16.to_le_bytes());
        } else {
            plf_lst.extend_from_slice(&2u16.to_le_bytes());
            plf_lst.extend_from_slice(&u16::from(lvl).to_le_bytes());
            plf_lst.extend_from_slice(&u16::from(b'.').to_le_bytes());
        }
    }

    let mut plf_lfo = Vec::new();
    plf_lfo.extend_from_slice(&1i32.to_le_bytes()); // lfoMac = 1
    let mut lfo = [0u8; 16];
    lfo[0..4].copy_from_slice(&42i32.to_le_bytes()); // lsid = 42
    plf_lfo.extend_from_slice(&lfo);

    (plf_lst, plf_lfo)
}

fn build_nested_table_test_doc() -> Vec<u8> {
    let text = b"Hdr\x07\x07\x07Span\x07N1\rN2\r\rAfter\x07\x07\x07Bot\x07\x07";
    let len = u32::try_from(text.len()).unwrap_or(0);

    let in_tbl = sprm_u8(0x2416, 1);

    let mut r1_ttp = in_tbl.clone();
    r1_ttp.extend_from_slice(&sprm_u8(0x2417, 1));
    r1_ttp.extend_from_slice(&sprm_u8(0x3404, 1));
    r1_ttp.extend_from_slice(&sprm_u8(0x3403, 1));
    r1_ttp.extend_from_slice(&sprm_i16(0x9407, -360));
    r1_ttp.extend_from_slice(&sprm_table_borders_80());
    r1_ttp.extend_from_slice(&sprm_tdef_table(&[2400, 3600], &[1, 2]));

    let mut nested_cell = in_tbl.clone();
    nested_cell.extend_from_slice(&sprm_u32(0x6649, 2));
    nested_cell.extend_from_slice(&sprm_u8(0x244B, 1));

    let mut nested_ttp = in_tbl.clone();
    nested_ttp.extend_from_slice(&sprm_u32(0x6649, 2));
    nested_ttp.extend_from_slice(&sprm_u8(0x244C, 1));
    nested_ttp.extend_from_slice(&sprm_tdef_table(&[1500, 1500], &[0, 0]));

    let mut r2_ttp = in_tbl.clone();
    r2_ttp.extend_from_slice(&sprm_u8(0x2417, 1));
    r2_ttp.extend_from_slice(&sprm_i16(0x9407, 480));
    r2_ttp.extend_from_slice(&sprm_tdef_table(&[2400, 3600], &[3 << 5, 0]));

    let mut r3_ttp = in_tbl.clone();
    r3_ttp.extend_from_slice(&sprm_u8(0x2417, 1));
    r3_ttp.extend_from_slice(&sprm_tdef_table(&[2400, 3600], &[1 << 5, 2 << 7]));
    r3_ttp.extend_from_slice(&sprm_shd_24bit(&[(0xFF, 0xFF, 0xFF), (0xE8, 0xF0, 0xFE)]));

    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(text.to_vec()),
        prc_grpprl: None,
    });
    b.papx_runs = vec![
        PapxSpec {
            rel_start: 0,
            rel_end: 5,
            istd: 0,
            grpprl: in_tbl.clone(),
        },
        PapxSpec {
            rel_start: 5,
            rel_end: 6,
            istd: 0,
            grpprl: r1_ttp,
        },
        PapxSpec {
            rel_start: 6,
            rel_end: 11,
            istd: 0,
            grpprl: in_tbl.clone(),
        },
        PapxSpec {
            rel_start: 11,
            rel_end: 17,
            istd: 0,
            grpprl: nested_cell,
        },
        PapxSpec {
            rel_start: 17,
            rel_end: 18,
            istd: 0,
            grpprl: nested_ttp,
        },
        PapxSpec {
            rel_start: 18,
            rel_end: 24,
            istd: 0,
            grpprl: in_tbl.clone(),
        },
        PapxSpec {
            rel_start: 24,
            rel_end: 25,
            istd: 0,
            grpprl: r2_ttp,
        },
        PapxSpec {
            rel_start: 25,
            rel_end: 30,
            istd: 0,
            grpprl: in_tbl,
        },
        PapxSpec {
            rel_start: 30,
            rel_end: len,
            istd: 0,
            grpprl: r3_ttp,
        },
    ];
    b.sections = vec![SectionSpec {
        cp_end: len,
        grpprl: Vec::new(),
    }];
    b.build()
}

#[test]
fn converts_tables_merges_borders_shading_and_nested_table() -> Result<(), String> {
    let docx = to_docx(&build_nested_table_test_doc()).map_err(|e| e.to_string())?;
    let xml = read_part(&docx, "word/document.xml")?;

    for needle in [
        "<w:tbl>",
        "<w:tblBorders>",
        "<w:gridCol w:w=\"2400\"/><w:gridCol w:w=\"3600\"/>",
        "<w:cantSplit/>",
        "<w:trHeight w:val=\"360\" w:hRule=\"exact\"/>",
        "<w:tblHeader/>",
        "<w:tcW w:w=\"6000\" w:type=\"dxa\"/><w:gridSpan w:val=\"2\"/>",
        "<w:trHeight w:val=\"480\" w:hRule=\"atLeast\"/>",
        "<w:vMerge w:val=\"restart\"/>",
        "<w:gridCol w:w=\"1500\"/><w:gridCol w:w=\"1500\"/>",
        ">N1</w:t>",
        ">N2</w:t>",
        "<w:vMerge/>",
        "w:fill=\"E8F0FE\"",
        "<w:vAlign w:val=\"bottom\"/>",
    ] {
        assert!(xml.contains(needle), "missing {needle} in {xml}");
    }
    assert_eq!(
        xml.matches("<w:tbl>").count(),
        2,
        "expected outer + nested table"
    );
    Ok(())
}

#[test]
fn converts_lists_plf_lst_and_plf_lfo() -> Result<(), String> {
    let (plf_lst, plf_lfo) = build_plf_lst_and_lfo();
    let mut p0 = sprm_u16(0x460B, 1); // ilfo = 1
    p0.extend_from_slice(&sprm_u8(0x260A, 0)); // ilvl = 0
    let mut p1 = sprm_u16(0x460B, 1); // ilfo = 1
    p1.extend_from_slice(&sprm_u8(0x260A, 1)); // ilvl = 1

    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(b"First\rSecond\r".to_vec()),
        prc_grpprl: None,
    });
    b.papx_runs = vec![
        PapxSpec {
            rel_start: 0,
            rel_end: 6,
            istd: 0,
            grpprl: p0,
        },
        PapxSpec {
            rel_start: 6,
            rel_end: 13,
            istd: 0,
            grpprl: p1,
        },
    ];
    b.extra = ExtraStories {
        raw_tables: vec![(73, plf_lst), (74, plf_lfo)],
        ..Default::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let num_xml = read_part(&docx, "word/numbering.xml")?;
    let rels_xml = read_part(&docx, "word/_rels/document.xml.rels")?;

    assert!(doc_xml.contains("<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr>"));
    assert!(doc_xml.contains("<w:numPr><w:ilvl w:val=\"1\"/><w:numId w:val=\"1\"/></w:numPr>"));
    assert!(num_xml.contains(
        "<w:numFmt w:val=\"decimal\"/><w:suff w:val=\"tab\"/><w:lvlText w:val=\"%1.\"/>"
    ));
    assert!(num_xml.contains(
        "<w:numFmt w:val=\"bullet\"/><w:suff w:val=\"space\"/><w:lvlText w:val=\"\u{2022}\"/>"
    ));
    assert!(num_xml.contains("<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>"));
    assert!(rels_xml.contains("Target=\"numbering.xml\""));
    Ok(())
}

fn build_stories_test_doc() -> Vec<u8> {
    let main = b"Main\x02End\x02\r";
    let ftn = b"Foot text\r";
    let hdd = b"Hdr\rFtr\r";
    let edn = b"End text\r";
    let mut all = Vec::new();
    all.extend_from_slice(main);
    all.extend_from_slice(ftn);
    all.extend_from_slice(hdd);
    all.extend_from_slice(edn);

    let hdd_cps = [0u32, 0, 0, 0, 0, 0, 0, 0, 4, 4, 8, 8, 8];
    let plcf_hdd = build_plc_u32(&hdd_cps, &[]);

    let foot_refs = build_plc_u32(&[4, 10], &[&[1, 0]]);
    let foot_txts = build_plc_u32(&[0, 10], &[]);
    let end_refs = build_plc_u32(&[8, 10], &[&[1, 0]]);
    let end_txts = build_plc_u32(&[0, 9], &[]);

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
        ccp_ftn: 10,
        ccp_hdd: 8,
        ccp_atn: 0,
        ccp_edn: 9,
        raw_tables: vec![
            (2, foot_refs),
            (3, foot_txts),
            (11, plcf_hdd),
            (46, end_refs),
            (47, end_txts),
        ],
        ..Default::default()
    };
    b.build()
}

#[test]
fn converts_headers_footers_footnotes_and_endnotes() -> Result<(), String> {
    let docx = to_docx(&build_stories_test_doc()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let header_xml = read_part(&docx, "word/header1.xml")?;
    let footer_xml = read_part(&docx, "word/footer1.xml")?;
    let footnote_xml = read_part(&docx, "word/footnotes.xml")?;
    let endnote_xml = read_part(&docx, "word/endnotes.xml")?;

    for needle in [
        "<w:footnoteReference w:id=\"1\"/>",
        "<w:endnoteReference w:id=\"1\"/>",
        "<w:headerReference w:type=\"default\"",
        "<w:footerReference w:type=\"default\"",
    ] {
        assert!(doc_xml.contains(needle), "missing {needle} in {doc_xml}");
    }
    assert!(header_xml.contains(">Hdr</w:t>"));
    assert!(footer_xml.contains(">Ftr</w:t>"));
    assert!(
        footnote_xml.contains("<w:footnote w:id=\"1\">")
            && footnote_xml.contains(">Foot text</w:t>")
    );
    assert!(
        endnote_xml.contains("<w:endnote w:id=\"1\">") && endnote_xml.contains(">End text</w:t>")
    );
    Ok(())
}

#[test]
fn converts_fields_and_hyperlinks() -> Result<(), String> {
    let text = concat!(
        "Page ",
        "\x13 PAGE \x141\x15",
        " of ",
        "\x13 NUMPAGES \x145\x15",
        " ",
        "\x13 HYPERLINK \"https://f-office.org\" \x14Site\x15",
        " ",
        "\x13 HYPERLINK \\l \"sec1\" \x14Jump\x15",
        "\r"
    );
    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(text.as_bytes().to_vec()),
        prc_grpprl: None,
    });

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let rels_xml = read_part(&docx, "word/_rels/document.xml.rels")?;

    for needle in [
        "<w:fldChar w:fldCharType=\"begin\"/>",
        "<w:instrText xml:space=\"preserve\"> PAGE </w:instrText>",
        "<w:instrText xml:space=\"preserve\"> NUMPAGES </w:instrText>",
        "<w:fldChar w:fldCharType=\"separate\"/>",
        "<w:fldChar w:fldCharType=\"end\"/>",
        "<w:hyperlink r:id=\"rId",
        ">Site</w:t></w:r></w:hyperlink>",
        "<w:hyperlink w:anchor=\"sec1\"><w:r><w:t xml:space=\"preserve\">Jump</w:t></w:r></w:hyperlink>",
    ] {
        assert!(doc_xml.contains(needle), "missing {needle} in {doc_xml}");
    }
    assert!(rels_xml.contains("Target=\"https://f-office.org\" TargetMode=\"External\""));
    Ok(())
}

#[test]
fn converts_nested_hyperlinks_inside_cross_paragraph_toc_results() -> Result<(), String> {
    let text = concat!(
        "\x13 TOC \\o \"1-3\" \\h \x14",
        "\x13 HYPERLINK \\l \"_Toc1\" \x14Heading One\t\x13 PAGEREF _Toc1 \\h \x144\x15\x15\r",
        "\x13 HYPERLINK \\l \"_Toc2\" \x14Heading Two\t\x13 PAGEREF _Toc2 \\h \x147\x15\x15\x15\r"
    );
    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(text.as_bytes().to_vec()),
        prc_grpprl: None,
    });

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;

    for needle in [
        "<w:instrText xml:space=\"preserve\"> TOC \\o &quot;1-3&quot; \\h </w:instrText>",
        "<w:hyperlink w:anchor=\"_Toc1\"><w:r><w:t xml:space=\"preserve\">Heading One</w:t><w:tab/></w:r>",
        "<w:hyperlink w:anchor=\"_Toc2\"><w:r><w:t xml:space=\"preserve\">Heading Two</w:t><w:tab/></w:r>",
        "<w:instrText xml:space=\"preserve\"> PAGEREF _Toc1 \\h </w:instrText>",
        "<w:instrText xml:space=\"preserve\"> PAGEREF _Toc2 \\h </w:instrText>",
    ] {
        assert!(doc_xml.contains(needle), "missing {needle} in {doc_xml}");
    }
    assert!(
        !doc_xml.contains("HYPERLINK"),
        "nested TOC hyperlinks should emit w:hyperlink, not raw fldChar: {doc_xml}"
    );
    Ok(())
}

#[test]
fn converts_tracked_changes_and_comments() -> Result<(), String> {
    // Main (23 bytes): "Keep old new note\x05 end\r"
    //   0..5 "Keep "
    //   5..9 "old " (deleted by Alice)
    //   9..13 "new " (inserted by Alice)
    //   13..17 "note" (comment range 13..17, ref \x05 at cp=17)
    //   18..23 " end\r"
    // Annotation story (12 bytes): "Fix wording\r"
    let main = b"Keep old new note\x05 end\r";
    let atn = b"Fix wording\r";
    let mut all = Vec::new();
    all.extend_from_slice(main);
    all.extend_from_slice(atn);

    let dttm = encode_dttm(2026, 6, 15, 14, 30);
    let mut del_chpx = sprm_u8(0x0800, 1);
    del_chpx.extend_from_slice(&sprm_u16(0x4863, 0));
    del_chpx.extend_from_slice(&sprm_u32(0x6864, dttm));

    let mut ins_chpx = sprm_u8(0x0801, 1);
    ins_chpx.extend_from_slice(&sprm_u16(0x4804, 0));
    ins_chpx.extend_from_slice(&sprm_u32(0x6805, dttm));

    let sttbf_rmark = build_sttbf(&["Alice"]);

    // GrpXstAtnOwners: XST array (cch: u16 + UTF-16LE)
    let mut owners = Vec::new();
    owners.extend_from_slice(&3u16.to_le_bytes());
    for u in "Bob".encode_utf16() {
        owners.extend_from_slice(&u.to_le_bytes());
    }

    // ATRDPre10 (30 bytes): xstUsrInitl (cch=2, "BB", padded to 20 bytes), ibst=0 at 20..22
    let mut atrd = [0u8; 30];
    atrd[0..2].copy_from_slice(&2u16.to_le_bytes());
    atrd[2..4].copy_from_slice(&u16::from(b'B').to_le_bytes());
    atrd[4..6].copy_from_slice(&u16::from(b'B').to_le_bytes());
    atrd[20..22].copy_from_slice(&0i16.to_le_bytes());

    let cmt_refs = build_plc_u32(&[17, 23], &[&atrd]);
    let cmt_txts = build_plc_u32(&[0, 12], &[]);
    let bookmark_starts = build_plc_u32(&[13, 23], &[&[0, 0, 0, 0]]);
    let bookmark_ends = build_plc_u32(&[17, 23], &[]);

    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(all),
        prc_grpprl: None,
    });
    b.chpx_runs = vec![
        ChpxSpec {
            rel_start: 0,
            rel_end: 5,
            grpprl: Vec::new(),
        },
        ChpxSpec {
            rel_start: 5,
            rel_end: 9,
            grpprl: del_chpx,
        },
        ChpxSpec {
            rel_start: 9,
            rel_end: 13,
            grpprl: ins_chpx,
        },
        ChpxSpec {
            rel_start: 13,
            rel_end: 23,
            grpprl: Vec::new(),
        },
    ];
    b.sections = vec![SectionSpec {
        cp_end: 23,
        grpprl: Vec::new(),
    }];
    b.extra = ExtraStories {
        ccp_text_override: Some(23),
        ccp_ftn: 0,
        ccp_hdd: 0,
        ccp_atn: 12,
        ccp_edn: 0,
        raw_tables: vec![
            (4, cmt_refs),
            (5, cmt_txts),
            (36, owners),
            (42, bookmark_starts),
            (43, bookmark_ends),
            (51, sttbf_rmark),
        ],
        ..Default::default()
    };

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let cmt_xml = read_part(&docx, "word/comments.xml")?;

    for needle in [
        "<w:del w:id=\"0\" w:author=\"Alice\" w:date=\"2026-06-15T14:30:00Z\"><w:r><w:delText xml:space=\"preserve\">old </w:delText></w:r></w:del>",
        "<w:ins w:id=\"1\" w:author=\"Alice\" w:date=\"2026-06-15T14:30:00Z\"><w:r><w:t xml:space=\"preserve\">new </w:t></w:r></w:ins>",
        "<w:commentRangeStart w:id=\"0\"/><w:r><w:t xml:space=\"preserve\">note</w:t></w:r><w:commentRangeEnd w:id=\"0\"/><w:r><w:commentReference w:id=\"0\"/></w:r>",
    ] {
        assert!(doc_xml.contains(needle), "missing {needle} in {doc_xml}");
    }
    assert!(cmt_xml.contains("<w:comment w:id=\"0\" w:author=\"Bob\" w:initials=\"BB\">"));
    assert!(cmt_xml.contains(">Fix wording</w:t>"));
    Ok(())
}

#[test]
fn keeps_revision_save_ids_of_runs_on_their_runs() -> Result<(), String> {
    // "one two three\r": "one " and "two " differ only in sprmCRsidText (0x6816), and "three"
    // adds sprmCRsidProp (0x6815) and sprmCRsidRMDel (0x6817) to the ID of "two ".
    let text = b"one two three\r";
    let (first, second) = (0x00A1_3C52, 0x00B7_E419);
    let mut third = sprm_u32(0x6816, second);
    third.extend_from_slice(&sprm_u32(0x6815, first));
    third.extend_from_slice(&sprm_u32(0x6817, first));

    let mut b = DocBuilder::default();
    b.pieces.push(PieceSpec {
        encoding: PieceEncoding::CompressedCp1252(text.to_vec()),
        prc_grpprl: None,
    });
    b.chpx_runs = vec![
        ChpxSpec {
            rel_start: 0,
            rel_end: 4,
            grpprl: sprm_u32(0x6816, first),
        },
        ChpxSpec {
            rel_start: 4,
            rel_end: 8,
            grpprl: sprm_u32(0x6816, second),
        },
        ChpxSpec {
            rel_start: 8,
            rel_end: 14,
            grpprl: third,
        },
    ];
    b.sections = vec![SectionSpec {
        cp_end: 14,
        grpprl: Vec::new(),
    }];

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let expected = "<w:r w:rsidR=\"00A13C52\"><w:t xml:space=\"preserve\">one </w:t></w:r>\
         <w:r w:rsidR=\"00B7E419\"><w:t xml:space=\"preserve\">two </w:t></w:r>\
         <w:r w:rsidR=\"00B7E419\" w:rsidRPr=\"00A13C52\" w:rsidDel=\"00A13C52\">\
         <w:t xml:space=\"preserve\">three</w:t></w:r>";
    assert!(
        doc_xml.contains(expected),
        "missing {expected} in {doc_xml}"
    );
    Ok(())
}

#[test]
fn keeps_the_auto_color_of_a_run_and_its_rgb_color_over_its_palette_color() -> Result<(), String> {
    // Normal is red in sprmCIco (0x2A42) and sprmCCv (0x6870). "auto " sets auto in both,
    // "plain " sets no color, "green" sets green in sprmCCv and then blue in sprmCIco, and
    // "blue" sets blue in sprmCIco alone. sprmCCv wins in either order.
    let text = b"auto plain green blue\r";
    let mut red = sprm_u8(0x2A42, 6);
    red.extend_from_slice(&sprm_u32(0x6870, 0x0000_00FF));
    let mut auto = sprm_u8(0x2A42, 0);
    auto.extend_from_slice(&sprm_u32(0x6870, 0xFF00_0000));
    let mut green = sprm_u32(0x6870, 0x0000_FF00);
    green.extend_from_slice(&sprm_u8(0x2A42, 2));

    let mut b = plain_runs(&[text], &[(0, 5), (5, 11), (11, 17), (17, 22)]);
    if let Some(normal) = b.styles.first_mut() {
        normal.chpx = red;
    }
    let blue = sprm_u8(0x2A42, 2);
    for (run, grpprl) in b.chpx_runs.iter_mut().zip([auto, Vec::new(), green, blue]) {
        run.grpprl = grpprl;
    }

    let docx = to_docx(&b.build()).map_err(|e| e.to_string())?;
    let doc_xml = read_part(&docx, "word/document.xml")?;
    let styles_xml = read_part(&docx, "word/styles.xml")?;
    for needle in [
        "<w:color w:val=\"auto\"/></w:rPr><w:t xml:space=\"preserve\">auto </w:t>",
        "<w:r><w:t xml:space=\"preserve\">plain </w:t></w:r>",
        "<w:color w:val=\"00FF00\"/></w:rPr><w:t xml:space=\"preserve\">green </w:t>",
        "<w:color w:val=\"0000FF\"/></w:rPr><w:t xml:space=\"preserve\">blue</w:t>",
    ] {
        assert!(doc_xml.contains(needle), "missing {needle} in {doc_xml}");
    }
    assert!(
        styles_xml.contains("<w:color w:val=\"FF0000\"/>"),
        "{styles_xml}"
    );
    Ok(())
}

/// A builder of the text `pieces`, each 8-bit, with the character runs `runs` of no properties,
/// given by their first and end characters.
fn plain_runs(pieces: &[&[u8]], runs: &[(u32, u32)]) -> DocBuilder {
    let mut b = DocBuilder::default();
    for piece in pieces {
        b.pieces.push(PieceSpec {
            encoding: PieceEncoding::CompressedCp1252(piece.to_vec()),
            prc_grpprl: None,
        });
    }
    b.chpx_runs = runs
        .iter()
        .map(|&(rel_start, rel_end)| ChpxSpec {
            rel_start,
            rel_end,
            grpprl: Vec::new(),
        })
        .collect();
    let end = runs.last().map_or(0, |&(_, end)| end);
    b.sections = vec![SectionSpec {
        cp_end: end,
        grpprl: Vec::new(),
    }];
    b
}

/// The texts of the runs of `document` that carry the mark of a text object start.
fn marked_texts(document: &str) -> Vec<&str> {
    document
        .split("<w:r to:start=\"1\">")
        .skip(1)
        .filter_map(|run| {
            let text = run.split("<w:t xml:space=\"preserve\">").nth(1)?;
            text.split("</w:t>").next()
        })
        .collect()
}

#[test]
fn marks_each_run_that_starts_a_text_object_only_for_the_layout() -> Result<(), String> {
    // "abc" and "def\r" are two pieces; the character runs "ab" and "cdef\r" hold the same
    // sprms, sprmCHps (number 0x43) before sprmCFBold (0x35), out of rising order. Word starts a
    // text object at each run and at the second piece.
    let mut builder = plain_runs(&[b"abc", b"def\r"], &[(0, 2), (2, 7)]);
    for run in &mut builder.chpx_runs {
        run.grpprl = vec![0x43, 0x4A, 24, 0, 0x35, 0x08, 1];
    }
    let bytes = builder.build();
    let none = |parts: &[usize]| vec![false; parts.len()];
    let laid = read_part(
        &to_docx_for_layout(&bytes, &none).map_err(|e| e.to_string())?,
        "word/document.xml",
    )?;
    assert_eq!(marked_texts(&laid), ["ab", "c", "def"], "{laid}");
    assert!(
        laid.contains("xmlns:to=\"urn:f-office:text-object\" mc:Ignorable=\"to\""),
        "{laid}"
    );
    // A plain conversion keeps one run and no mark.
    let plain = read_part(
        &to_docx(&bytes).map_err(|e| e.to_string())?,
        "word/document.xml",
    )?;
    assert!(
        plain.contains("<w:t xml:space=\"preserve\">abcdef</w:t></w:r>"),
        "{plain}"
    );
    assert!(!plain.contains("to:"), "{plain}");
    Ok(())
}

#[test]
fn marks_no_run_that_repeats_the_sprms_before_in_rising_order() -> Result<(), String> {
    // The runs of the test above with sprmCFBold before sprmCHps: Word joins "ab" and "c" and
    // starts text objects only at the first run and at the second piece.
    let mut builder = plain_runs(&[b"abc", b"def\r"], &[(0, 2), (2, 7)]);
    for run in &mut builder.chpx_runs {
        run.grpprl = vec![0x35, 0x08, 1, 0x43, 0x4A, 24, 0];
    }
    let none = |parts: &[usize]| vec![false; parts.len()];
    let laid = read_part(
        &to_docx_for_layout(&builder.build(), &none).map_err(|e| e.to_string())?,
        "word/document.xml",
    )?;
    assert_eq!(marked_texts(&laid), ["abc", "def"], "{laid}");
    Ok(())
}

#[test]
fn marks_the_page_parts_that_start_text_buffers() -> Result<(), String> {
    // 600 characters in one run cross a page of the stream: each page part that the rule of
    // the buffers starts takes a text object of its own.
    let text = [vec![b'a'; 600], vec![b'\r']].concat();
    let bytes = plain_runs(&[&text], &[(0, 601)]).build();
    let seen = std::cell::RefCell::new(Vec::new());
    let all = |parts: &[usize]| {
        if !parts.is_empty() {
            seen.borrow_mut().push(parts.to_vec());
        }
        vec![true; parts.len()]
    };
    let laid = read_part(
        &to_docx_for_layout(&bytes, &all).map_err(|e| e.to_string())?,
        "word/document.xml",
    )?;
    let seen = seen.into_inner();
    let [parts] = seen.as_slice() else {
        return Err(format!("one story with text, not {seen:?}"));
    };
    assert_eq!(parts.iter().sum::<usize>(), 601);
    assert!(parts.len() >= 2, "{parts:?}");
    let runs: Vec<usize> = laid
        .split("<w:r to:start=\"1\"><w:t xml:space=\"preserve\">")
        .skip(1)
        .map(|run| run.find('<').unwrap_or(0))
        .collect();
    // The last part ends with the paragraph mark, which is no run.
    let mut expected = parts.clone();
    if let Some(last) = expected.last_mut() {
        *last -= 1;
    }
    expected.retain(|&length| length > 0);
    assert_eq!(runs, expected, "{laid}");
    Ok(())
}
