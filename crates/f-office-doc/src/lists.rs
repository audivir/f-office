//! `[MS-DOC]` List Formatting (`PlfLst` section 2.8.15 and `PlfLfo` section 2.8.14) -> `word/numbering.xml`.

use crate::Error;
use crate::bytes::{read_i32, read_u8, read_u16, read_u32, slice};
use crate::sprm::{ApplySprm, CharProps, ParaProps};

const LSTF_SIZE: usize = 28;
const LVLF_SIZE: usize = 28;
const LFO_SIZE: usize = 16;

/// One parsed list level (`LVL`, section 2.9.134).
#[derive(Clone, Debug)]
pub(crate) struct ListLevel {
    pub(crate) ilvl: u8,
    pub(crate) start_at: i32,
    pub(crate) nfc: u8,
    pub(crate) jc: u8,
    /// `0=tab`, `1=space`, `2=nothing`.
    pub(crate) follow: u8,
    /// OOXML level text (e.g. `"%1."`, `"\u{2022}"`).
    pub(crate) lvl_text: String,
    pub(crate) para: ParaProps,
    pub(crate) char_props: CharProps,
}

/// One parsed abstract list definition (`LSTF` + `LVL`s).
#[derive(Clone, Debug)]
pub(crate) struct AbstractList {
    pub(crate) abstract_num_id: usize,
    pub(crate) lsid: i32,
    pub(crate) levels: Vec<ListLevel>,
}

/// One per-level override (`LFOLVL`, `[MS-DOC]` section 2.9.133) inside an `LFO`.
#[derive(Clone, Debug)]
pub(crate) struct ListLevelOverride {
    pub(crate) ilvl: u8,
    pub(crate) start_override: Option<i32>,
    pub(crate) level: Option<ListLevel>,
}

/// One parsed list override (`LFO`, 1-based `ilfo` -> `abstract_num_id`).
#[derive(Clone, Debug)]
pub(crate) struct ListOverride {
    pub(crate) num_id: usize,
    pub(crate) abstract_num_id: usize,
    pub(crate) level_overrides: Vec<ListLevelOverride>,
}

/// Parsed `[MS-DOC]` numbering definitions (`PlfLst` + `PlfLfo`).
#[derive(Clone, Debug, Default)]
pub(crate) struct NumberingTable {
    pub(crate) abstracts: Vec<AbstractList>,
    pub(crate) overrides: Vec<ListOverride>,
}

impl NumberingTable {
    /// Parses `PlfLst` and `PlfLfo` bytes from the table stream.
    pub(crate) fn parse(plf_lst: &[u8], plf_lfo: &[u8]) -> Result<Self, Error> {
        if plf_lst.is_empty() || plf_lfo.is_empty() {
            return Ok(Self::default());
        }
        let abstracts = parse_plf_lst(plf_lst)?;
        let overrides = parse_plf_lfo(plf_lfo, &abstracts)?;
        Ok(Self {
            abstracts,
            overrides,
        })
    }

    /// Returns `true` when there is at least one concrete list override to emit.
    pub(crate) fn is_empty(&self) -> bool {
        self.overrides.is_empty()
    }

    /// Returns whether 1-based `ilfo` maps to a valid `w:numId`.
    pub(crate) fn has_num_id(&self, ilfo: u16) -> bool {
        ilfo > 0 && usize::from(ilfo) <= self.overrides.len()
    }
}

fn parse_plf_lst(data: &[u8]) -> Result<Vec<AbstractList>, Error> {
    if data.len() < 2 {
        return Ok(Vec::new());
    }
    let c_lst = usize::from(read_u16(data, 0, "PlfLst cLst")?);
    let mut lstf_meta = Vec::with_capacity(c_lst);
    let mut pos = 2usize;

    for idx in 0..c_lst {
        let rec = slice(data, pos, LSTF_SIZE, "LSTF out of bounds")?;
        pos += LSTF_SIZE;
        let lsid = read_i32(rec, 0, "LSTF lsid")?;
        let flags = read_u8(rec, 26, "LSTF flags")?;
        let level_count = if (flags & 0x01) != 0 { 1usize } else { 9usize };
        lstf_meta.push((idx, lsid, level_count));
    }

    let mut abstracts = Vec::with_capacity(c_lst);
    for (idx, lsid, level_count) in lstf_meta {
        let mut levels = Vec::with_capacity(level_count);
        for lvl_i in 0..level_count {
            if pos + LVLF_SIZE > data.len() {
                break;
            }
            let level_idx = u8::try_from(lvl_i).unwrap_or(0);
            let level = parse_lvl(data, &mut pos, level_idx)?;
            levels.push(level);
        }
        abstracts.push(AbstractList {
            abstract_num_id: idx,
            lsid,
            levels,
        });
    }
    Ok(abstracts)
}

fn parse_lvl(data: &[u8], pos: &mut usize, ilvl: u8) -> Result<ListLevel, Error> {
    let hdr = slice(data, *pos, LVLF_SIZE, "LVLF out of bounds")?;
    *pos += LVLF_SIZE;

    let start_at = read_i32(hdr, 0, "LVLF iStartAt")?;
    let nfc = read_u8(hdr, 4, "LVLF nfc")?;
    let jc = read_u8(hdr, 5, "LVLF jc")? & 0x03;
    let follow = read_u8(hdr, 15, "LVLF ixchFollow")?;
    let cb_chpx = usize::from(read_u8(hdr, 24, "LVLF cbGrpprlChpx")?);
    let cb_papx = usize::from(read_u8(hdr, 25, "LVLF cbGrpprlPapx")?);

    let papx_bytes = slice(data, *pos, cb_papx, "LVL grpprlPapx out of bounds")?;
    *pos += cb_papx;
    let chpx_bytes = slice(data, *pos, cb_chpx, "LVL grpprlChpx out of bounds")?;
    *pos += cb_chpx;

    let mut para = ParaProps::default();
    para.apply_grpprl(papx_bytes);
    let mut char_props = CharProps::default();
    char_props.apply_grpprl(chpx_bytes);

    let lvl_text = parse_lvl_xst(data, pos)?;
    Ok(ListLevel {
        ilvl,
        start_at,
        nfc,
        jc,
        follow,
        lvl_text,
        para,
        char_props,
    })
}

fn parse_lvl_xst(data: &[u8], pos: &mut usize) -> Result<String, Error> {
    if *pos + 2 > data.len() {
        return Ok(String::new());
    }
    let cch = usize::from(read_u16(data, *pos, "LVL xst cch")?);
    *pos += 2;
    let raw = slice(data, *pos, cch.saturating_mul(2), "LVL xst chars")?;
    *pos += cch.saturating_mul(2);

    let mut out = String::new();
    for i in 0..cch {
        let u = read_u16(raw, i * 2, "LVL xst char")?;
        if u <= 8 {
            out.push('%');
            out.push(char::from(b'1' + u8::try_from(u).unwrap_or(0)));
        } else if let Some(ch) = char::from_u32(u32::from(u)) {
            out.push(ch);
        }
    }
    Ok(out)
}

fn parse_plf_lfo(data: &[u8], abstracts: &[AbstractList]) -> Result<Vec<ListOverride>, Error> {
    if data.len() < 4 {
        return Ok(Vec::new());
    }
    let lfo_mac_raw = read_i32(data, 0, "PlfLfo lfoMac")?;
    let lfo_mac = usize::try_from(lfo_mac_raw).map_err(|_| Error::Corrupt("negative lfoMac"))?;
    let mut meta = Vec::with_capacity(lfo_mac);

    for i in 0..lfo_mac {
        let off = 4 + i * LFO_SIZE;
        if off + LFO_SIZE > data.len() {
            break;
        }
        let lsid = read_i32(data, off, "LFO lsid")?;
        let clfolvl = usize::from(read_u8(data, off + 12, "LFO clfolvl")?);
        let abstract_num_id = abstracts
            .iter()
            .find(|a| a.lsid == lsid)
            .map_or(0, |a| a.abstract_num_id);
        meta.push((i + 1, abstract_num_id, clfolvl));
    }

    // LFOData records follow immediately after the lfoMac LFO entries (`[MS-DOC]` section 2.9.132).
    let mut pos = 4 + meta.len() * LFO_SIZE;
    let mut overrides = Vec::with_capacity(meta.len());
    for (num_id, abstract_num_id, clfolvl) in meta {
        let mut level_overrides = Vec::new();
        if pos + 4 <= data.len() {
            // Skip LFOData.cp (4 bytes).
            pos += 4;
            for _ in 0..clfolvl {
                if pos + 8 > data.len() {
                    break;
                }
                let start_at = read_i32(data, pos, "LFOLVL iStartAt")?;
                let flags = read_u32(data, pos + 4, "LFOLVL flags")?;
                pos += 8;
                let ilvl = u8::try_from(flags & 0x0F).unwrap_or(0);
                let f_start_at = (flags & 0x10) != 0;
                let f_formatting = (flags & 0x20) != 0;
                let level = if f_formatting && pos + LVLF_SIZE <= data.len() {
                    parse_lvl(data, &mut pos, ilvl).ok()
                } else {
                    None
                };
                level_overrides.push(ListLevelOverride {
                    ilvl,
                    start_override: f_start_at.then_some(start_at),
                    level,
                });
            }
        }
        overrides.push(ListOverride {
            num_id,
            abstract_num_id,
            level_overrides,
        });
    }
    Ok(overrides)
}

/// Maps `[MS-DOC]` `nfc` number format code (section 2.9.150) to OOXML `w:numFmt/@w:val`.
pub(crate) const fn ooxml_num_fmt(nfc: u8) -> &'static str {
    match nfc {
        1 => "upperRoman",
        2 => "lowerRoman",
        3 => "upperLetter",
        4 => "lowerLetter",
        5 => "ordinal",
        22 => "decimalZero",
        23 => "bullet",
        255 => "none",
        _ => "decimal",
    }
}

/// Maps `[MS-DOC]` `ixchFollow` (`0=tab`, `1=space`, `2=nothing`) to OOXML `w:suff/@w:val`.
pub(crate) const fn ooxml_list_suff(follow: u8) -> &'static str {
    match follow {
        1 => "space",
        2 => "nothing",
        _ => "tab",
    }
}
