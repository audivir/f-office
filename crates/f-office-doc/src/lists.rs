//! `[MS-DOC]` List Formatting (`PlfLst` section 2.8.15 and `PlfLfo` section 2.8.14) -> `word/numbering.xml`.

use crate::Error;
use crate::bytes::{read_i32, read_u8, read_u16, read_u32, records_that_fit, slice};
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
    /// Legal-style numbering (`LVLF.fLegal`, `<w:isLgl/>`).
    pub(crate) is_legal: bool,
    /// Optional restart level override (`Some(0)` for `fNoRestart`, or `ilvlRestartLim`).
    pub(crate) lvl_restart: Option<u8>,
    /// Linked paragraph style `istd` from `LSTF.rgistdPara[ilvl]`.
    pub(crate) p_style_istd: Option<u16>,
    /// Legacy Word 6.0 list spacing `(dxaSpace, dxaIndent)` when `LVLF.fWord6` is set.
    pub(crate) legacy: Option<(i32, i32)>,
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
    let mut lstf_meta = Vec::with_capacity(records_that_fit(c_lst, data.len() - 2, LSTF_SIZE));
    let mut pos = 2usize;

    for idx in 0..c_lst {
        let rec = slice(data, pos, LSTF_SIZE, "LSTF out of bounds")?;
        pos += LSTF_SIZE;
        let lsid = read_i32(rec, 0, "LSTF lsid")?;
        let mut rg_istd = [0x0FFFu16; 9];
        for (k, slot) in rg_istd.iter_mut().enumerate() {
            *slot = read_u16(rec, 8 + k * 2, "LSTF rgistdPara")?;
        }
        let flags = read_u8(rec, 26, "LSTF flags")?;
        let level_count = if (flags & 0x01) != 0 { 1usize } else { 9usize };
        lstf_meta.push((idx, lsid, level_count, rg_istd));
    }

    let mut abstracts = Vec::with_capacity(lstf_meta.len());
    for (idx, lsid, level_count, rg_istd) in lstf_meta {
        let mut levels = Vec::with_capacity(level_count);
        for lvl_i in 0..level_count {
            if pos + LVLF_SIZE > data.len() {
                break;
            }
            let level_idx = u8::try_from(lvl_i).unwrap_or(0);
            let linked_istd = rg_istd.get(lvl_i).copied().filter(|&id| id != 0x0FFF);
            let level = parse_lvl(data, &mut pos, level_idx, linked_istd)?;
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

fn parse_lvl(
    data: &[u8],
    pos: &mut usize,
    ilvl: u8,
    p_style_istd: Option<u16>,
) -> Result<ListLevel, Error> {
    let hdr = slice(data, *pos, LVLF_SIZE, "LVLF out of bounds")?;
    *pos += LVLF_SIZE;

    let start_at = read_i32(hdr, 0, "LVLF iStartAt")?;
    let nfc = read_u8(hdr, 4, "LVLF nfc")?;
    let bits5 = read_u8(hdr, 5, "LVLF bits5")?;
    let jc = bits5 & 0x03;
    let is_legal = (bits5 & 0x04) != 0;
    let no_restart = (bits5 & 0x08) != 0;
    // [MS-DOC] section 2.9.150 `LVLF`: bit 6 (0x40) is `fWord6` (`fLegacy`),
    // while bit 4 (0x10) is `fIndentSav` and bit 5 (0x20) is `fConverted`.
    let is_word6 = (bits5 & 0x40) != 0;
    let follow = read_u8(hdr, 15, "LVLF ixchFollow")?;
    let dxa_space = read_i32(hdr, 16, "LVLF dxaSpace")?;
    let dxa_indent = read_i32(hdr, 20, "LVLF dxaIndent")?;
    let cb_chpx = usize::from(read_u8(hdr, 24, "LVLF cbGrpprlChpx")?);
    let cb_papx = usize::from(read_u8(hdr, 25, "LVLF cbGrpprlPapx")?);
    let restart_lim = read_u8(hdr, 26, "LVLF ilvlRestartLim")?;
    let lvl_restart = if no_restart {
        Some(0)
    } else if restart_lim > 0 {
        Some(restart_lim)
    } else {
        None
    };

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
        is_legal,
        lvl_restart,
        p_style_istd,
        legacy: is_word6.then_some((dxa_space, dxa_indent)),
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
    let meta = read_lfos(data, abstracts)?;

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
                    parse_lvl(data, &mut pos, ilvl, None).ok()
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

/// Reads the `LFO` records of `PlfLfo` as (`w:numId`, abstract list, `clfolvl`): `lfoMac` of
/// them, or as many as the bytes after `lfoMac` hold.
fn read_lfos(data: &[u8], abstracts: &[AbstractList]) -> Result<Vec<(usize, usize, usize)>, Error> {
    let lfo_mac_raw = read_i32(data, 0, "PlfLfo lfoMac")?;
    let lfo_mac = usize::try_from(lfo_mac_raw).map_err(|_| Error::Corrupt("negative lfoMac"))?;
    let count = records_that_fit(lfo_mac, data.len().saturating_sub(4), LFO_SIZE);
    let mut meta = Vec::with_capacity(count);
    for i in 0..count {
        let off = 4 + i * LFO_SIZE;
        let lsid = read_i32(data, off, "LFO lsid")?;
        let clfolvl = usize::from(read_u8(data, off + 12, "LFO clfolvl")?);
        let abstract_num_id = abstracts
            .iter()
            .find(|a| a.lsid == lsid)
            .map_or(0, |a| a.abstract_num_id);
        meta.push((i + 1, abstract_num_id, clfolvl));
    }
    Ok(meta)
}

/// Maps `[MS-DOC]` `nfc` number format code (`MSONFC`, section 2.9.150) to OOXML `w:numFmt/@w:val`.
pub(crate) const fn ooxml_num_fmt(nfc: u8) -> &'static str {
    match nfc {
        1 => "upperRoman",
        2 => "lowerRoman",
        3 => "upperLetter",
        4 => "lowerLetter",
        5 => "ordinal",
        6 => "cardinalText",
        7 => "ordinalText",
        9 => "chicago",
        10 => "ideographDigital",
        11 => "japaneseCounting",
        12 => "aiueo",
        13 => "iroha",
        14 => "decimalFullWidth",
        15 => "decimalHalfWidth",
        16 => "japaneseLegal",
        17 => "japaneseDigitalTenThousand",
        18 => "decimalEnclosedCircle",
        19 => "decimalFullWidth2",
        20 => "aiueoFullWidth",
        21 => "irohaFullWidth",
        22 => "decimalZero",
        23 => "bullet",
        30 => "ideographTraditional",
        31 => "ideographZodiac",
        32 => "ideographZodiacTraditional",
        33 => "taiwaneseCounting",
        34 => "ideographLegalTraditional",
        35 => "taiwaneseCountingThousand",
        36 => "taiwaneseDigital",
        37 => "chineseCounting",
        38 => "chineseLegalSimplified",
        39 => "chineseCountingThousand",
        41 => "koreanDigital",
        42 => "koreanCounting",
        43 => "koreanLegal",
        44 => "koreanDigital2",
        45 => "hebrew1",
        46 => "arabicAlpha",
        47 => "hebrew2",
        48 => "arabicAbjad",
        53 => "thaiLetters",
        54 => "thaiNumbers",
        55 => "thaiCounting",
        56 => "vietnameseCounting",
        57 => "numberInDash",
        58 => "russianLower",
        59 => "russianUpper",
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

#[cfg(test)]
mod tests {
    use super::{LFO_SIZE, read_lfos};

    #[test]
    fn an_lfo_count_larger_than_its_bytes_reserves_only_the_records_that_fit() {
        // `lfoMac` claims 0x0F00_0000 records, about 6 GB of entries, and the bytes hold one.
        let mut plf_lfo = 0x0F00_0000_i32.to_le_bytes().to_vec();
        plf_lfo.extend_from_slice(&[0; LFO_SIZE]);
        let lfos = read_lfos(&plf_lfo, &[]).unwrap();
        assert_eq!(lfos, [(1, 0, 0)]);
        assert!(lfos.capacity() < 16, "reserved {} entries", lfos.capacity());
    }
}
