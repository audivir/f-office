//! `[MS-DOC]` Formatted Disk Pages (`PlcBteChpx`, `PlcBtePapx`, `ChpxFkp`, `PapxFkp`)
//! and Section Table (`PlcfSed` + `Sepx`).

use crate::Error;
use crate::bytes::{read_i32, read_u8, read_u16, read_u32, slice};
use crate::sprm::{ApplySprm, CharProps, ParaProps, SectProps, iter_sprms};

const FKP_SIZE: usize = 512;
const BXPAP_SIZE: usize = 13;
const SED_SIZE: usize = 12;
const PN_MASK: u32 = 0x003F_FFFF;

/// One character formatting run resolved from `ChpxFkp` (`[fc_start, fc_end)`).
#[derive(Clone, Debug)]
pub(crate) struct ChpxRun {
    pub(crate) fc_start: u32,
    pub(crate) fc_end: u32,
    pub(crate) grpprl: Vec<u8>,
}

/// One paragraph formatting entry resolved from `PapxFkp` (`[fc_start, fc_end)`).
#[derive(Clone, Debug)]
pub(crate) struct PapxRun {
    pub(crate) fc_start: u32,
    pub(crate) fc_end: u32,
    pub(crate) istd: u16,
    pub(crate) grpprl: Vec<u8>,
}

/// One section entry from `PlcfSed` ending at `cp_end`.
#[derive(Clone, Debug)]
pub(crate) struct SectionRange {
    pub(crate) cp_end: u32,
    pub(crate) props: SectProps,
}

/// Indexed character FKP runs sorted by `fc_start`.
#[derive(Clone, Debug, Default)]
pub(crate) struct ChpxTable {
    runs: Vec<ChpxRun>,
}

impl ChpxTable {
    /// Parses `PlcBteChpx` in the table stream and all referenced `ChpxFkp` pages in `word_doc`.
    pub(crate) fn parse(word_doc: &[u8], plc_bte: &[u8]) -> Result<Self, Error> {
        let pages = parse_plc_bte(plc_bte)?;
        let mut runs = Vec::new();
        for pn in pages {
            parse_chpx_fkp(word_doc, pn, &mut runs)?;
        }
        runs.sort_by_key(|r| r.fc_start);
        Ok(Self { runs })
    }

    /// Finds the character `grpprl` covering `fc`, if any.
    pub(crate) fn lookup(&self, fc: u32) -> Option<&ChpxRun> {
        let idx = self.runs.partition_point(|r| r.fc_start <= fc);
        let run = self.runs.get(idx.checked_sub(1)?)?;
        (fc >= run.fc_start && fc < run.fc_end).then_some(run)
    }

    /// Whether a character run starts at the byte offset `fc` and Word starts a text object
    /// there: always, unless the run before it ends at `fc`, holds the same sprms byte for
    /// byte, and those sprms come in strictly rising order of their numbers (`ispmd`, the low
    /// 9 bits of each opcode).
    pub(crate) fn starts_text_object(&self, fc: u32) -> bool {
        let Ok(index) = self.runs.binary_search_by_key(&fc, |run| run.fc_start) else {
            return false;
        };
        let Some(run) = self.runs.get(index) else {
            return false;
        };
        let Some(before) = index.checked_sub(1).and_then(|i| self.runs.get(i)) else {
            return true;
        };
        !(before.fc_end == fc && before.grpprl == run.grpprl && in_rising_order(&run.grpprl))
    }

    /// Resolves [`CharProps`] at byte offset `fc`, optionally layering a piece `grpprl`.
    pub(crate) fn props_at(&self, fc: u32, piece_grpprl: Option<&[u8]>) -> CharProps {
        let mut props = CharProps::default();
        if let Some(run) = self.lookup(fc) {
            props.apply_grpprl(&run.grpprl);
        }
        if let Some(p_grp) = piece_grpprl {
            props.apply_grpprl(p_grp);
        }
        props
    }
}

/// The low 9 bits of a sprm's opcode, its number (`ispmd`).
const SPRM_NUMBER: u16 = 0x01FF;

/// Whether the sprms of `grpprl` come in strictly rising order of their numbers.
fn in_rising_order(grpprl: &[u8]) -> bool {
    let numbers: Vec<u16> = iter_sprms(grpprl)
        .iter()
        .map(|sprm| sprm.opcode & SPRM_NUMBER)
        .collect();
    (numbers.iter().zip(numbers.iter().skip(1))).all(|(number, next)| number < next)
}

/// Indexed paragraph FKP runs sorted by `fc_start`.
#[derive(Clone, Debug, Default)]
pub(crate) struct PapxTable {
    runs: Vec<PapxRun>,
}

impl PapxTable {
    /// Parses `PlcBtePapx` in the table stream and all referenced `PapxFkp` pages in `word_doc`.
    pub(crate) fn parse(word_doc: &[u8], plc_bte: &[u8]) -> Result<Self, Error> {
        let pages = parse_plc_bte(plc_bte)?;
        let mut runs = Vec::new();
        for pn in pages {
            parse_papx_fkp(word_doc, pn, &mut runs)?;
        }
        runs.sort_by_key(|r| r.fc_start);
        Ok(Self { runs })
    }

    /// Resolves [`ParaProps`] and raw `grpprl` covering the paragraph mark at `fc`, expanding any
    /// `sprmPHugePapx` (`0x6645` / `0x6646`) out-of-line property lists from `data_stream`.
    pub(crate) fn lookup_at(
        &self,
        fc: u32,
        piece_grpprl: Option<&[u8]>,
        data_stream: &[u8],
    ) -> (ParaProps, Vec<u8>) {
        let mut props = ParaProps::default();
        let mut raw = Vec::new();
        let idx = self.runs.partition_point(|r| r.fc_start <= fc);
        if let Some(idx_prev) = idx.checked_sub(1)
            && let Some(run) = self.runs.get(idx_prev)
            && fc >= run.fc_start
            && fc < run.fc_end
        {
            props.istd = run.istd;
            append_expanded_papx(&run.grpprl, data_stream, &mut props, &mut raw);
        }
        if let Some(p_grp) = piece_grpprl {
            append_expanded_papx(p_grp, data_stream, &mut props, &mut raw);
        }
        (props, raw)
    }
}

fn append_expanded_papx(
    grpprl: &[u8],
    data_stream: &[u8],
    props: &mut ParaProps,
    raw: &mut Vec<u8>,
) {
    for sprm in iter_sprms(grpprl) {
        if matches!(sprm.opcode, 0x6645 | 0x6646)
            && let Ok(off_u32) = read_u32(sprm.operand, 0, "sprmPHugePapx offset")
            && let Ok(off) = usize::try_from(off_u32)
            && let Ok(cb_u16) = read_u16(data_stream, off, "HugePapx cb")
            && let Ok(huge) = slice(data_stream, off + 2, usize::from(cb_u16), "HugePapx body")
        {
            props.apply_grpprl(huge);
            raw.extend_from_slice(huge);
        } else {
            props.apply_sprm(sprm);
        }
    }
    raw.extend_from_slice(grpprl);
}

fn parse_plc_bte(plc_bte: &[u8]) -> Result<Vec<u32>, Error> {
    if plc_bte.is_empty() {
        return Ok(Vec::new());
    }
    if plc_bte.len() < 4 || !(plc_bte.len() - 4).is_multiple_of(8) {
        return Err(Error::Corrupt("invalid PlcBte size"));
    }
    let count = (plc_bte.len() - 4) / 8;
    let pn_base = (count + 1) * 4;
    let mut pages = Vec::with_capacity(count);
    for i in 0..count {
        let raw_pn = read_u32(plc_bte, pn_base + i * 4, "PlcBte pn")?;
        pages.push(raw_pn & PN_MASK);
    }
    Ok(pages)
}

fn fkp_page(word_doc: &[u8], pn: u32) -> Result<&[u8], Error> {
    let off = usize::try_from(pn)
        .ok()
        .and_then(|p| p.checked_mul(FKP_SIZE))
        .ok_or(Error::Corrupt("FKP page offset overflow"))?;
    slice(word_doc, off, FKP_SIZE, "FKP page out of bounds")
}

fn parse_chpx_fkp(word_doc: &[u8], pn: u32, out: &mut Vec<ChpxRun>) -> Result<(), Error> {
    let page = fkp_page(word_doc, pn)?;
    let crun = usize::from(read_u8(page, FKP_SIZE - 1, "ChpxFkp crun")?);
    let rgb_base = (crun + 1) * 4;
    if rgb_base + crun > FKP_SIZE - 1 {
        return Err(Error::Corrupt("ChpxFkp crun exceeds page size"));
    }
    for i in 0..crun {
        let fc_start = read_u32(page, i * 4, "ChpxFkp fcStart")?;
        let fc_end = read_u32(page, (i + 1) * 4, "ChpxFkp fcEnd")?;
        let b_offset = usize::from(read_u8(page, rgb_base + i, "ChpxFkp bOffset")?);
        let grpprl = if b_offset == 0 {
            Vec::new()
        } else {
            let pos = b_offset * 2;
            let cb = usize::from(read_u8(page, pos, "Chpx cb")?);
            slice(page, pos + 1, cb, "Chpx grpprl out of bounds")?.to_vec()
        };
        out.push(ChpxRun {
            fc_start,
            fc_end,
            grpprl,
        });
    }
    Ok(())
}

fn parse_papx_fkp(word_doc: &[u8], pn: u32, out: &mut Vec<PapxRun>) -> Result<(), Error> {
    let page = fkp_page(word_doc, pn)?;
    let cpara = usize::from(read_u8(page, FKP_SIZE - 1, "PapxFkp cpara")?);
    let rgbx_base = (cpara + 1) * 4;
    if rgbx_base + cpara * BXPAP_SIZE > FKP_SIZE - 1 {
        return Err(Error::Corrupt("PapxFkp cpara exceeds page size"));
    }
    for i in 0..cpara {
        let fc_start = read_u32(page, i * 4, "PapxFkp fcStart")?;
        let fc_end = read_u32(page, (i + 1) * 4, "PapxFkp fcEnd")?;
        let b_offset = usize::from(read_u8(
            page,
            rgbx_base + i * BXPAP_SIZE,
            "PapxFkp bOffset",
        )?);
        let (istd, grpprl) = if b_offset == 0 {
            (0, Vec::new())
        } else {
            read_papx_in_fkp(page, b_offset * 2)?
        };
        out.push(PapxRun {
            fc_start,
            fc_end,
            istd,
            grpprl,
        });
    }
    Ok(())
}

fn read_papx_in_fkp(page: &[u8], pos: usize) -> Result<(u16, Vec<u8>), Error> {
    let cb = usize::from(read_u8(page, pos, "PapxInFkp cb")?);
    let (data_start, total_len) = if cb == 0 {
        let cb_inner = usize::from(read_u8(page, pos + 1, "PapxInFkp cbInner")?);
        (pos + 2, cb_inner * 2)
    } else {
        (pos + 1, cb * 2 - 1)
    };
    if total_len < 2 {
        return Ok((0, Vec::new()));
    }
    let body = slice(
        page,
        data_start,
        total_len,
        "PapxInFkp grpprl out of bounds",
    )?;
    let istd = read_u16(body, 0, "PapxInFkp istd")?;
    let grpprl = body.get(2..).unwrap_or(&[]).to_vec();
    Ok((istd, grpprl))
}

/// Parses `PlcfSed` in the table stream and each referenced `Sepx` in `word_doc`.
pub(crate) fn parse_sections(word_doc: &[u8], plcf_sed: &[u8]) -> Result<Vec<SectionRange>, Error> {
    if plcf_sed.is_empty() {
        return Ok(Vec::new());
    }
    if plcf_sed.len() < 4 || !(plcf_sed.len() - 4).is_multiple_of(4 + SED_SIZE) {
        return Err(Error::Corrupt("invalid PlcfSed size"));
    }
    let count = (plcf_sed.len() - 4) / (4 + SED_SIZE);
    let sed_base = (count + 1) * 4;
    let mut sections = Vec::with_capacity(count);

    for i in 0..count {
        let cp_end = read_u32(plcf_sed, (i + 1) * 4, "PlcfSed cpEnd")?;
        let fc_sepx = read_i32(plcf_sed, sed_base + i * SED_SIZE + 2, "Sed fcSepx")?;
        let mut props = SectProps::default();
        if fc_sepx >= 0 {
            let off = usize::try_from(fc_sepx).map_err(|_| Error::Corrupt("Sepx offset"))?;
            let cb = usize::from(read_u16(word_doc, off, "Sepx cb")?);
            let grpprl = slice(word_doc, off + 2, cb, "Sepx grpprl out of bounds")?;
            props.apply_grpprl(grpprl);
        }
        sections.push(SectionRange { cp_end, props });
    }
    Ok(sections)
}

#[cfg(test)]
mod tests {
    use super::{ChpxRun, ChpxTable, in_rising_order};

    fn run(fc_start: u32, fc_end: u32, grpprl: &[u8]) -> ChpxRun {
        ChpxRun {
            fc_start,
            fc_end,
            grpprl: grpprl.to_vec(),
        }
    }

    #[test]
    fn starts_a_text_object_at_a_run_unless_it_repeats_the_sprms_before_in_rising_order() {
        // sprmCFBold (number 0x35) before sprmCHps (0x43) rises; the other order falls.
        let rising = [0x35, 0x08, 1, 0x43, 0x4A, 24, 0];
        let falling = [0x43, 0x4A, 24, 0, 0x35, 0x08, 1];
        let table = ChpxTable {
            runs: vec![
                run(0x600, 0x610, &rising),
                run(0x610, 0x620, &rising),
                run(0x620, 0x630, &falling),
                run(0x630, 0x640, &falling),
                run(0x640, 0x650, &[]),
                run(0x650, 0x660, &[]),
                run(0x670, 0x680, &[]),
            ],
        };
        let starts: Vec<bool> = [0x600, 0x610, 0x618, 0x620, 0x630, 0x640, 0x650, 0x670]
            .iter()
            .map(|&fc| table.starts_text_object(fc))
            .collect();
        // The first run starts one, a run that repeats rising sprms starts none, a place inside
        // a run starts none, other sprms and repeated falling sprms start one, a run with no
        // sprms after another starts none, and a run that does not touch the one before starts
        // one.
        assert_eq!(starts, [true, false, false, true, true, true, false, true]);
    }

    #[test]
    fn counts_two_sprms_of_one_number_as_out_of_order() {
        assert!(in_rising_order(&[]));
        assert!(in_rising_order(&[0x43, 0x4A, 24, 0]));
        assert!(!in_rising_order(&[0x43, 0x4A, 24, 0, 0x43, 0x4A, 24, 0]));
    }
}
