//! `[MS-ODRAW]` (Office Drawing Binary) and `[MS-DOC]` `PICF`/`FSPA`/`FTXBXS` parsers for
//! embedded inline pictures, floating images, basic shapes, and textboxes.

use std::io::Read as _;

use flate2::read::ZlibDecoder;

use crate::bytes::{read_i16, read_i32, read_u8, read_u16, read_u32};

const EMU_PER_TWIP: u64 = 635;
const MAX_ODRAW_DEPTH: usize = 32;
const MAX_ODRAW_RECORDS: usize = 16_384;
const MAX_BLIP_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SHAPES: usize = 4_096;

const REC_DGG_CONTAINER: u16 = 0xF000;
const REC_BSTORE_CONTAINER: u16 = 0xF001;
const REC_DG_CONTAINER: u16 = 0xF002;
const REC_SPGR_CONTAINER: u16 = 0xF003;
const REC_SP_CONTAINER: u16 = 0xF004;
const REC_FBSE: u16 = 0xF007;
const REC_FSP: u16 = 0xF00A;
const REC_FOPT: u16 = 0xF00B;
const REC_TERTIARY_FOPT: u16 = 0xF122;
const REC_BLIP_EMF: u16 = 0xF01A;
const REC_BLIP_WMF: u16 = 0xF01B;
const REC_BLIP_JPEG_1: u16 = 0xF01D;
const REC_BLIP_PNG: u16 = 0xF01E;
const REC_BLIP_DIB: u16 = 0xF01F;
const REC_BLIP_TIFF: u16 = 0xF029;
const REC_BLIP_JPEG_2: u16 = 0xF02A;

const FSPA_SIZE: usize = 26;
const FTXBXS_SIZE: usize = 22;

/// Image format supported by `[MS-ODRAW]` blips and F-Office's downstream decoders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImageKind {
    Png,
    Jpeg,
    Gif,
    Bmp,
    Emf,
    Wmf,
}

impl ImageKind {
    pub(crate) const fn ext(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Gif => "gif",
            Self::Bmp => "bmp",
            Self::Emf => "emf",
            Self::Wmf => "wmf",
        }
    }

    pub(crate) const fn content_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Bmp => "image/bmp",
            Self::Emf => "image/x-emf",
            Self::Wmf => "image/x-wmf",
        }
    }
}

/// Decoded image payload ready for `word/media/imageN.<ext>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BlipData {
    pub(crate) kind: ImageKind,
    pub(crate) bytes: Vec<u8>,
}

/// OOXML `<a:srcRect>` crop fractions in 1/1000 of a percent (`100_000` = 100%).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CropRect {
    pub(crate) l: i32,
    pub(crate) t: i32,
    pub(crate) r: i32,
    pub(crate) b: i32,
}

/// Decoded inline picture (`PICF` + `OfficeArtInlineSpContainer` in the `Data` stream).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InlinePicture {
    pub(crate) cx_emu: u64,
    pub(crate) cy_emu: u64,
    pub(crate) src_rect: Option<CropRect>,
    pub(crate) blip: BlipData,
}

/// Decoded floating shape properties from `OfficeArtSpContainer`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ShapeProps {
    pub(crate) spid: u32,
    pub(crate) shape_type: u16,
    /// 1-based blip store index (`pib`, `OPID 0x0104`).
    pub(crate) pib: Option<u32>,
    /// Textbox story identifier (`lTxid`, `OPID 0x0080`).
    pub(crate) txid: Option<u32>,
    pub(crate) fill_rgb: Option<String>,
    pub(crate) filled: Option<bool>,
    pub(crate) line_rgb: Option<String>,
    pub(crate) line_width_emu: Option<u32>,
    pub(crate) stroked: Option<bool>,
    /// Blip embedded directly inside this shape container (rare fallback).
    pub(crate) embedded_blip: Option<BlipData>,
}

/// Floating anchor from `PlcSpaMom` or `PlcSpaHdr` (`FSPA`, `[MS-DOC]` section 2.9.103).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FloatAnchor {
    pub(crate) cp: u32,
    pub(crate) spid: u32,
    pub(crate) left_emu: i64,
    pub(crate) top_emu: i64,
    pub(crate) cx_emu: u64,
    pub(crate) cy_emu: u64,
    pub(crate) rel_h: &'static str,
    pub(crate) rel_v: &'static str,
    pub(crate) wrap_mode: u8,
    pub(crate) wrap_side: &'static str,
    pub(crate) behind_doc: bool,
}

/// Textbox story range from `PlcftxbxTxt` or `PlcfHdrtxbxTxt` (`FTXBXS`, section 2.9.104).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TextboxStory {
    pub(crate) index_1based: u32,
    pub(crate) lid: u32,
    pub(crate) cp_start: u32,
    pub(crate) cp_end: u32,
}

/// All parsed `[MS-ODRAW]` blips and shapes from `DggInfo`.
#[derive(Clone, Debug, Default)]
pub(crate) struct DrawingStore {
    pub(crate) blips: Vec<Option<BlipData>>,
    pub(crate) shapes: Vec<ShapeProps>,
}

impl DrawingStore {
    /// Parses `DggInfo` from the table stream (`fcDggInfo`/`lcbDggInfo`), optionally resolving
    /// delayed blip offsets against `word_doc`.
    pub(crate) fn parse(dgg_info: &[u8], word_doc: &[u8]) -> Self {
        let mut store = Self::default();
        if dgg_info.len() < 8 {
            return store;
        }
        let mut budget = MAX_ODRAW_RECORDS;
        let mut pos = 0usize;
        while pos + 8 <= dgg_info.len() && budget > 0 {
            if let Some((hdr, payload, next)) = read_record(dgg_info, pos) {
                match hdr.rec_type {
                    REC_DGG_CONTAINER => {
                        walk_dgg(&mut store, payload, word_doc, 0, &mut budget);
                        pos = next;
                        continue;
                    }
                    REC_DG_CONTAINER | REC_SPGR_CONTAINER | REC_SP_CONTAINER => {
                        walk_shapes(&mut store, payload, 0, &mut budget);
                        pos = next;
                        continue;
                    }
                    _ => {}
                }
            }
            // In Word's DggInfo, a 1-byte layer tag (0x00=main, 0x01=header) precedes each
            // OfficeArtDgContainer after the initial OfficeArtDggContainer.
            pos += 1;
        }
        store
    }

    pub(crate) fn shape_by_spid(&self, spid: u32) -> Option<&ShapeProps> {
        self.shapes.iter().find(|s| s.spid == spid)
    }

    pub(crate) fn blip_by_pib(&self, pib: u32) -> Option<&BlipData> {
        let idx = usize::try_from(pib.checked_sub(1)?).ok()?;
        self.blips.get(idx)?.as_ref()
    }
}

/// Parses an inline `PICF` + `OfficeArtInlineSpContainer` at `pic_loc` in the `Data` stream.
pub(crate) fn parse_inline_picture(
    data_stream: &[u8],
    word_doc: &[u8],
    pic_loc: u32,
) -> Option<InlinePicture> {
    let rec = slice_picf_record(data_stream, pic_loc)?;
    let cb_header = usize::from(read_u16(rec, 4, "PICF cbHeader").ok()?);
    let mm = read_i16(rec, 6, "PICF mm").ok()?;
    let (width_emu, height_emu, src_rect) = compute_picf_extents(rec);
    let payload = picf_payload(rec, cb_header, mm)?;
    let blip = extract_picf_blip(payload, word_doc, mm)?;

    Some(InlinePicture {
        cx_emu: width_emu,
        cy_emu: height_emu,
        src_rect,
        blip,
    })
}

fn slice_picf_record(data_stream: &[u8], pic_loc: u32) -> Option<&[u8]> {
    let start = usize::try_from(pic_loc).ok()?;
    let lcb = usize::try_from(read_i32(data_stream, start, "PICF lcb").ok()?).ok()?;
    if lcb < 68 {
        return None;
    }
    let end = start.checked_add(lcb)?.min(data_stream.len());
    let rec = data_stream.get(start..end)?;
    (rec.len() >= 68).then_some(rec)
}

fn picf_payload(rec: &[u8], cb_header: usize, mm: i16) -> Option<&[u8]> {
    let mut off = cb_header.max(68);
    if mm == 0x0066
        && let Ok(name_len) = read_u8(rec, off, "PICF cchName")
    {
        off = off.saturating_add(1 + usize::from(name_len));
    }
    rec.get(off..)
}

fn extract_picf_blip(payload: &[u8], word_doc: &[u8], mm: i16) -> Option<BlipData> {
    if mm == 0x0008 && payload.len() >= 18 {
        return Some(BlipData {
            kind: ImageKind::Wmf,
            bytes: payload.to_vec(),
        });
    }
    let mut budget = MAX_ODRAW_RECORDS;
    find_first_blip(payload, word_doc, 0, &mut budget)
}

fn compute_picf_extents(rec: &[u8]) -> (u64, u64, Option<CropRect>) {
    let dxa = i64::from(read_u16(rec, 28, "dxaGoal").unwrap_or(1440));
    let dya = i64::from(read_u16(rec, 30, "dyaGoal").unwrap_or(1440));
    let mx = i64::from(read_u16(rec, 32, "mx").unwrap_or(1000)).max(1);
    let my = i64::from(read_u16(rec, 34, "my").unwrap_or(1000)).max(1);
    let crop_l = i64::from(read_i16(rec, 36, "cropL").unwrap_or(0));
    let crop_t = i64::from(read_i16(rec, 38, "cropT").unwrap_or(0));
    let crop_r = i64::from(read_i16(rec, 40, "cropR").unwrap_or(0));
    let crop_b = i64::from(read_i16(rec, 42, "cropB").unwrap_or(0));

    let scaled_w = (dxa * mx) / 1000;
    let scaled_h = (dya * my) / 1000;
    let w_twips = (scaled_w - crop_l - crop_r).max(20);
    let h_twips = (scaled_h - crop_t - crop_b).max(20);
    let cx = u64::try_from(w_twips)
        .unwrap_or(1440)
        .saturating_mul(EMU_PER_TWIP);
    let cy = u64::try_from(h_twips)
        .unwrap_or(1440)
        .saturating_mul(EMU_PER_TWIP);
    let src_rect = if (crop_l | crop_t | crop_r | crop_b) != 0 && scaled_w > 0 && scaled_h > 0 {
        let pct = |c: i64, total: i64| i32::try_from((c * 100_000) / total).unwrap_or(0);
        Some(CropRect {
            l: pct(crop_l, scaled_w),
            t: pct(crop_t, scaled_h),
            r: pct(crop_r, scaled_w),
            b: pct(crop_b, scaled_h),
        })
    } else {
        None
    };
    (cx, cy, src_rect)
}

/// Parses `PlcSpaMom` or `PlcSpaHdr` (`FSPA`, 26 bytes per entry) into [`FloatAnchor`] entries.
pub(crate) fn parse_plc_spa(data: &[u8]) -> Vec<FloatAnchor> {
    let stride = 4 + FSPA_SIZE;
    if data.len() < 4 + stride || !(data.len() - 4).is_multiple_of(stride) {
        return Vec::new();
    }
    let count = ((data.len() - 4) / stride).min(MAX_SHAPES);
    let fspa_base = (count + 1) * 4;
    let mut out = Vec::with_capacity(count);

    for i in 0..count {
        let Ok(cp) = read_u32(data, i * 4, "PlcSpa cp") else {
            break;
        };
        let off = fspa_base + i * FSPA_SIZE;
        let Some(rec) = data.get(off..off + FSPA_SIZE) else {
            break;
        };
        if let Some(anchor) = decode_fspa(cp, rec) {
            out.push(anchor);
        }
    }
    out
}

fn decode_fspa(cp: u32, rec: &[u8]) -> Option<FloatAnchor> {
    let spid = read_u32(rec, 0, "FSPA spid").ok()?;
    let left = i64::from(read_i32(rec, 4, "FSPA xaLeft").ok()?);
    let top = i64::from(read_i32(rec, 8, "FSPA yaTop").ok()?);
    let right = i64::from(read_i32(rec, 12, "FSPA xaRight").ok()?);
    let bottom = i64::from(read_i32(rec, 16, "FSPA yaBottom").ok()?);
    let flags = read_u16(rec, 20, "FSPA flags").ok()?;

    let bx = (flags >> 1) & 0x03;
    let by = (flags >> 3) & 0x03;
    let wr = u8::try_from((flags >> 5) & 0x0F).unwrap_or(3);
    let wrk = (flags >> 9) & 0x0F;
    let behind_doc = (flags & 0x4000) != 0;

    let w_twips = right.saturating_sub(left).max(20);
    let h_twips = bottom.saturating_sub(top).max(20);
    Some(FloatAnchor {
        cp,
        spid,
        left_emu: left.saturating_mul(i64::try_from(EMU_PER_TWIP).unwrap_or(635)),
        top_emu: top.saturating_mul(i64::try_from(EMU_PER_TWIP).unwrap_or(635)),
        cx_emu: u64::try_from(w_twips)
            .unwrap_or(1440)
            .saturating_mul(EMU_PER_TWIP),
        cy_emu: u64::try_from(h_twips)
            .unwrap_or(1440)
            .saturating_mul(EMU_PER_TWIP),
        rel_h: match bx {
            0 => "margin",
            1 => "page",
            3 => "character",
            _ => "column",
        },
        rel_v: match by {
            0 => "margin",
            1 => "page",
            3 => "line",
            _ => "paragraph",
        },
        wrap_mode: wr,
        wrap_side: match wrk {
            1 => "left",
            2 => "right",
            3 => "largest",
            _ => "bothSides",
        },
        behind_doc,
    })
}

/// Parses `PlcftxbxTxt` or `PlcfHdrtxbxTxt` (`FTXBXS`, 22 bytes per entry).
pub(crate) fn parse_plc_txbx(data: &[u8], story_base: u32) -> Vec<TextboxStory> {
    let stride = 4 + FTXBXS_SIZE;
    if data.len() < 4 + stride || !(data.len() - 4).is_multiple_of(stride) {
        return Vec::new();
    }
    let count = ((data.len() - 4) / stride).min(MAX_SHAPES);
    let ftx_base = (count + 1) * 4;
    let mut out = Vec::with_capacity(count);

    for i in 0..count {
        let Ok(cp0) = read_u32(data, i * 4, "PlcftxbxTxt cp0") else {
            break;
        };
        let Ok(cp1) = read_u32(data, (i + 1) * 4, "PlcftxbxTxt cp1") else {
            break;
        };
        let off = ftx_base + i * FTXBXS_SIZE;
        let lid = read_u32(data, off + 14, "FTXBXS lid").unwrap_or(0);
        if cp1 > cp0 {
            out.push(TextboxStory {
                index_1based: u32::try_from(i + 1).unwrap_or(1),
                lid,
                cp_start: story_base.saturating_add(cp0),
                cp_end: story_base.saturating_add(cp1),
            });
        }
    }
    out
}

/// Maps `[MS-ODRAW]` `MSOSPT` shape type to an OOXML `a:prstGeom/@prst` preset name.
pub(crate) const fn msospt_to_prst(shape_type: u16) -> &'static str {
    match shape_type {
        2 => "roundRect",
        3 => "ellipse",
        4 => "diamond",
        5 => "triangle",
        6 => "rtTriangle",
        7 => "parallelogram",
        8 => "trapezoid",
        13 => "rightArrow",
        14 => "downArrow",
        20 | 32 => "line",
        _ => "rect",
    }
}

#[derive(Clone, Copy, Debug)]
struct RecHeader {
    ver: u8,
    instance: u16,
    rec_type: u16,
}

fn read_record(data: &[u8], pos: usize) -> Option<(RecHeader, &[u8], usize)> {
    let ver_inst = read_u16(data, pos, "ODRAW ver/inst").ok()?;
    let rec_type = read_u16(data, pos + 2, "ODRAW recType").ok()?;
    let rec_len = usize::try_from(read_u32(data, pos + 4, "ODRAW recLen").ok()?).ok()?;
    let body_start = pos.checked_add(8)?;
    let body_end = body_start.checked_add(rec_len)?;
    let payload = data.get(body_start..body_end)?;
    let hdr = RecHeader {
        ver: u8::try_from(ver_inst & 0x000F).unwrap_or(0),
        instance: ver_inst >> 4,
        rec_type,
    };
    Some((hdr, payload, body_end))
}

fn walk_dgg(
    store: &mut DrawingStore,
    data: &[u8],
    word_doc: &[u8],
    depth: usize,
    budget: &mut usize,
) {
    if depth >= MAX_ODRAW_DEPTH {
        return;
    }
    let mut pos = 0usize;
    while pos + 8 <= data.len() && *budget > 0 {
        *budget -= 1;
        let Some((hdr, payload, next)) = read_record(data, pos) else {
            break;
        };
        if hdr.rec_type == REC_BSTORE_CONTAINER {
            walk_bstore(store, payload, word_doc, depth + 1, budget);
        }
        pos = next;
    }
}

fn walk_bstore(
    store: &mut DrawingStore,
    data: &[u8],
    word_doc: &[u8],
    depth: usize,
    budget: &mut usize,
) {
    if depth >= MAX_ODRAW_DEPTH {
        return;
    }
    let mut pos = 0usize;
    while pos + 8 <= data.len() && *budget > 0 && store.blips.len() < MAX_SHAPES {
        *budget -= 1;
        let Some((hdr, payload, next)) = read_record(data, pos) else {
            break;
        };
        if hdr.rec_type == REC_FBSE {
            store.blips.push(parse_fbse(payload, word_doc, budget));
        }
        pos = next;
    }
}

fn parse_fbse(payload: &[u8], word_doc: &[u8], budget: &mut usize) -> Option<BlipData> {
    if payload.len() < 36 {
        return None;
    }
    let fo_delay = usize::try_from(read_u32(payload, 28, "FBSE foDelay").ok()?).ok()?;
    let cb_name = usize::from(read_u8(payload, 33, "FBSE cbName").ok()?);
    let embedded_off = 36usize.saturating_add(cb_name);
    if let Some(rest) = payload.get(embedded_off..)
        && rest.len() >= 8
        && let Some(blip) = find_first_blip(rest, word_doc, 0, budget)
    {
        return Some(blip);
    }
    if fo_delay > 0
        && let Some(ext) = word_doc.get(fo_delay..)
        && let Some((hdr, blip_payload, _)) = read_record(ext, 0)
    {
        return decode_blip_record(hdr, blip_payload);
    }
    None
}

fn walk_shapes(store: &mut DrawingStore, data: &[u8], depth: usize, budget: &mut usize) {
    if depth >= MAX_ODRAW_DEPTH || store.shapes.len() >= MAX_SHAPES {
        return;
    }
    let mut pos = 0usize;
    while pos + 8 <= data.len() && *budget > 0 && store.shapes.len() < MAX_SHAPES {
        *budget -= 1;
        let Some((hdr, payload, next)) = read_record(data, pos) else {
            break;
        };
        match hdr.rec_type {
            REC_SP_CONTAINER => {
                if let Some(shape) = parse_sp_container(payload, budget) {
                    store.shapes.push(shape);
                }
            }
            REC_DG_CONTAINER | REC_SPGR_CONTAINER if hdr.ver == 0x0F => {
                walk_shapes(store, payload, depth + 1, budget);
            }
            _ => {}
        }
        pos = next;
    }
}

fn parse_sp_container(payload: &[u8], budget: &mut usize) -> Option<ShapeProps> {
    let mut shape = ShapeProps::default();
    let mut has_fsp = false;
    let mut pos = 0usize;
    while pos + 8 <= payload.len() && *budget > 0 {
        *budget -= 1;
        let Some((hdr, body, next)) = read_record(payload, pos) else {
            break;
        };
        match hdr.rec_type {
            REC_FSP if body.len() >= 8 => {
                shape.spid = read_u32(body, 0, "FSP spid").unwrap_or(0);
                shape.shape_type = hdr.instance;
                has_fsp = true;
            }
            REC_FOPT | REC_TERTIARY_FOPT => apply_fopt(&mut shape, hdr.instance, body),
            t if is_blip_type(t) => {
                shape.embedded_blip = decode_blip_record(hdr, body);
            }
            _ => {}
        }
        pos = next;
    }
    has_fsp.then_some(shape)
}

fn apply_fopt(shape: &mut ShapeProps, count: u16, body: &[u8]) {
    let entries = usize::from(count).min(body.len() / 6);
    for i in 0..entries {
        let off = i * 6;
        let Ok(raw_opid) = read_u16(body, off, "FOPT opid") else {
            break;
        };
        let Ok(val) = read_u32(body, off + 2, "FOPT op") else {
            break;
        };
        apply_fopt_prop(shape, raw_opid & 0x3FFF, val);
    }
}

fn apply_fopt_prop(shape: &mut ShapeProps, pid: u16, val: u32) {
    match pid {
        0x0080 => shape.txid = Some(val),
        0x0104 => shape.pib = Some(val),
        0x0181 => shape.fill_rgb = decode_odraw_color(val),
        0x01BF if (val & 0x0010_0000) != 0 => shape.filled = Some((val & 0x0010) != 0),
        0x01C0 => shape.line_rgb = decode_odraw_color(val),
        0x01CB => shape.line_width_emu = Some(val),
        0x01FF if (val & 0x0008_0000) != 0 => shape.stroked = Some((val & 0x0008) != 0),
        _ => {}
    }
}

fn decode_odraw_color(val: u32) -> Option<String> {
    // High byte flags: 0x08/0x10 = palette/system index; 0x00/0x02 = direct 0x00BBGGRR.
    if (val >> 24) & 0x08 != 0 {
        return None;
    }
    let r = val & 0xFF;
    let g = (val >> 8) & 0xFF;
    let b = (val >> 16) & 0xFF;
    Some(format!("{r:02X}{g:02X}{b:02X}"))
}

fn find_first_blip(
    data: &[u8],
    word_doc: &[u8],
    depth: usize,
    budget: &mut usize,
) -> Option<BlipData> {
    if depth >= MAX_ODRAW_DEPTH {
        return None;
    }
    let mut pos = 0usize;
    while pos + 8 <= data.len() && *budget > 0 {
        *budget -= 1;
        let Some((hdr, payload, next)) = read_record(data, pos) else {
            break;
        };
        if is_blip_type(hdr.rec_type)
            && let Some(blip) = decode_blip_record(hdr, payload)
        {
            return Some(blip);
        }
        if hdr.rec_type == REC_FBSE
            && let Some(blip) = parse_fbse(payload, word_doc, budget)
        {
            return Some(blip);
        }
        if hdr.ver == 0x0F
            && let Some(blip) = find_first_blip(payload, word_doc, depth + 1, budget)
        {
            return Some(blip);
        }
        pos = next;
    }
    None
}

const fn is_blip_type(rec_type: u16) -> bool {
    matches!(
        rec_type,
        REC_BLIP_EMF
            | REC_BLIP_WMF
            | REC_BLIP_JPEG_1
            | REC_BLIP_PNG
            | REC_BLIP_DIB
            | REC_BLIP_TIFF
            | REC_BLIP_JPEG_2
    )
}

fn decode_blip_record(hdr: RecHeader, payload: &[u8]) -> Option<BlipData> {
    match hdr.rec_type {
        REC_BLIP_PNG | REC_BLIP_JPEG_1 | REC_BLIP_JPEG_2 | REC_BLIP_DIB | REC_BLIP_TIFF => {
            decode_bitmap_blip(hdr, payload)
        }
        REC_BLIP_EMF => decode_metafile_blip(hdr, payload, ImageKind::Emf, 0x03D5),
        REC_BLIP_WMF => decode_metafile_blip(hdr, payload, ImageKind::Wmf, 0x0217),
        _ => None,
    }
}

fn decode_bitmap_blip(hdr: RecHeader, payload: &[u8]) -> Option<BlipData> {
    let two_uids = matches!(
        (hdr.rec_type, hdr.instance),
        (REC_BLIP_PNG, 0x06E1)
            | (REC_BLIP_JPEG_1, 0x046B)
            | (REC_BLIP_JPEG_2, 0x06E3)
            | (REC_BLIP_DIB, 0x07A9)
            | (REC_BLIP_TIFF, 0x06E5)
    );
    let skip = if two_uids { 33 } else { 17 };
    let raw = payload.get(skip..)?;
    if raw.is_empty() || u64::try_from(raw.len()).unwrap_or(u64::MAX) > MAX_BLIP_BYTES {
        return None;
    }
    if hdr.rec_type == REC_BLIP_DIB {
        let bmp = wrap_dib_as_bmp(raw)?;
        return Some(BlipData {
            kind: ImageKind::Bmp,
            bytes: bmp,
        });
    }
    let kind = sniff_bitmap_kind(raw, hdr.rec_type);
    Some(BlipData {
        kind,
        bytes: raw.to_vec(),
    })
}

fn sniff_bitmap_kind(raw: &[u8], rec_type: u16) -> ImageKind {
    if raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        ImageKind::Png
    } else if raw.starts_with(b"\xFF\xD8\xFF") {
        ImageKind::Jpeg
    } else if raw.starts_with(b"GIF87a") || raw.starts_with(b"GIF89a") {
        ImageKind::Gif
    } else if raw.starts_with(b"BM") {
        ImageKind::Bmp
    } else if matches!(rec_type, REC_BLIP_JPEG_1 | REC_BLIP_JPEG_2) {
        ImageKind::Jpeg
    } else {
        ImageKind::Png
    }
}

fn wrap_dib_as_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = read_u32(dib, 0, "BITMAPINFOHEADER biSize").ok()?;
    let bit_count = read_u16(dib, 14, "BITMAPINFOHEADER biBitCount").ok()?;
    let clr_used = read_u32(dib, 32, "BITMAPINFOHEADER biClrUsed").ok()?;
    let palette_entries = if clr_used > 0 {
        clr_used
    } else if bit_count <= 8 {
        1u32.checked_shl(u32::from(bit_count)).unwrap_or(0)
    } else {
        0
    };
    let pixel_off = 14u32
        .checked_add(header_size)?
        .checked_add(palette_entries.checked_mul(4)?)?;
    let file_size = 14u32.checked_add(u32::try_from(dib.len()).ok()?)?;

    let mut out = Vec::with_capacity(14 + dib.len());
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&pixel_off.to_le_bytes());
    out.extend_from_slice(dib);
    Some(out)
}

fn decode_metafile_blip(
    hdr: RecHeader,
    payload: &[u8],
    kind: ImageKind,
    two_uid_inst: u16,
) -> Option<BlipData> {
    let uid_bytes = if hdr.instance == two_uid_inst { 32 } else { 16 };
    // OfficeArtMetafileHeader is 34 bytes: cb(4) + rcBounds(16) + ptSize(8) + cbSave(4) + comp(1) + filter(1)
    let hdr_end = uid_bytes + 34;
    let compression = read_u8(payload, uid_bytes + 32, "metafile compression").ok()?;
    let raw = payload.get(hdr_end..)?;
    if raw.is_empty() {
        return None;
    }
    let bytes = if compression == 0 {
        let mut decoder = ZlibDecoder::new(raw).take(MAX_BLIP_BYTES + 1);
        let mut out = Vec::new();
        decoder.read_to_end(&mut out).ok()?;
        if u64::try_from(out.len()).unwrap_or(u64::MAX) > MAX_BLIP_BYTES {
            return None;
        }
        out
    } else if compression == 254 {
        if u64::try_from(raw.len()).unwrap_or(u64::MAX) > MAX_BLIP_BYTES {
            return None;
        }
        raw.to_vec()
    } else {
        return None;
    };
    Some(BlipData { kind, bytes })
}
