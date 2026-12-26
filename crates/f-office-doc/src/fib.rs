//! `[MS-DOC]` File Information Block (`FIB`, section 2.5.1).

use crate::Error;
use crate::bytes::{read_i32, read_u16, read_u32};

/// Magic word identifying a Word 97-2003 binary (`[MS-DOC]` section 2.5.2 `FibBase.wIdent`).
const FIB_IDENT: u16 = 0xA5EC;
/// Minimum supported `nFib` version (Word 97, `[MS-DOC]` section 2.5.2).
const MIN_NFIB_WORD97: u16 = 0x00C1;

const FLAG_ENCRYPTED: u16 = 0x0100;
const FLAG_WHICH_TBL_STM: u16 = 0x0200;

/// Byte range `(fc, lcb)` within a `[MS-DOC]` stream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FcLcb {
    pub(crate) fc: u32,
    pub(crate) lcb: u32,
}

impl FcLcb {
    /// Extracts this range from `stream`, returning an empty slice when `lcb == 0`.
    pub(crate) fn slice<'a>(self, stream: &'a [u8], ctx: &'static str) -> Result<&'a [u8], Error> {
        if self.lcb == 0 {
            return Ok(&[]);
        }
        let start = usize::try_from(self.fc).map_err(|_| Error::Corrupt(ctx))?;
        let len = usize::try_from(self.lcb).map_err(|_| Error::Corrupt(ctx))?;
        let end = start.checked_add(len).ok_or(Error::Corrupt(ctx))?;
        stream.get(start..end).ok_or(Error::Corrupt(ctx))
    }

    /// Extracts from `fc` to the end of `stream` after validating that `fc + lcb <= stream.len()`.
    /// Used by `PlfLst`, whose `lcbPlfLst` covers only the `LSTF` header array while the `LVL`
    /// records follow immediately after in the table stream (`[MS-DOC]` section 2.7.4).
    pub(crate) fn slice_to_end<'a>(
        self,
        stream: &'a [u8],
        ctx: &'static str,
    ) -> Result<&'a [u8], Error> {
        if self.lcb == 0 {
            return Ok(&[]);
        }
        let start = usize::try_from(self.fc).map_err(|_| Error::Corrupt(ctx))?;
        let len = usize::try_from(self.lcb).map_err(|_| Error::Corrupt(ctx))?;
        let end = start.checked_add(len).ok_or(Error::Corrupt(ctx))?;
        if end > stream.len() {
            return Err(Error::Corrupt(ctx));
        }
        stream.get(start..).ok_or(Error::Corrupt(ctx))
    }
}

/// Story character counts from `FibRgLw97` (`[MS-DOC]` section 2.5.4).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct StoryCounts {
    pub(crate) text: u32,
    pub(crate) ftn: u32,
    pub(crate) hdd: u32,
    pub(crate) mcr: u32,
    pub(crate) atn: u32,
    pub(crate) edn: u32,
    pub(crate) txbx: u32,
    pub(crate) hdr_txbx: u32,
}

impl StoryCounts {
    /// Absolute starting `CP` of the footnotes story (`ccpText`).
    pub(crate) const fn ftn_base(self) -> u32 {
        self.text
    }

    /// Absolute starting `CP` of the header/footer story (`ccpText + ccpFtn`).
    pub(crate) const fn hdd_base(self) -> u32 {
        self.text.saturating_add(self.ftn)
    }

    /// Absolute starting `CP` of the comments story (`ccpText + ccpFtn + ccpHdd + ccpMcr`).
    pub(crate) const fn atn_base(self) -> u32 {
        self.hdd_base()
            .saturating_add(self.hdd)
            .saturating_add(self.mcr)
    }

    /// Absolute starting `CP` of the endnotes story (`atn_base + ccpAtn`).
    pub(crate) const fn edn_base(self) -> u32 {
        self.atn_base().saturating_add(self.atn)
    }

    /// Absolute starting `CP` of the main-document textbox story (`edn_base + ccpEdn`).
    pub(crate) const fn txbx_base(self) -> u32 {
        self.edn_base().saturating_add(self.edn)
    }

    /// Absolute starting `CP` of the header/footer textbox story (`txbx_base + ccpTxbx`).
    pub(crate) const fn hdr_txbx_base(self) -> u32 {
        self.txbx_base().saturating_add(self.txbx)
    }

    /// The `CP` just after the last character of the last story (`hdr_txbx_base +
    /// ccpHdrTxbx`).
    pub(crate) const fn end(self) -> u32 {
        self.hdr_txbx_base().saturating_add(self.hdr_txbx)
    }
}

/// Auxiliary Phase 2 & 3 table ranges from `FibRgFcLcb97` (`[MS-DOC]` section 2.5.6).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct AuxTables {
    pub(crate) plcffnd_ref: FcLcb,
    pub(crate) plcffnd_txt: FcLcb,
    pub(crate) plcfand_ref: FcLcb,
    pub(crate) plcfand_txt: FcLcb,
    pub(crate) plcf_hdd: FcLcb,
    pub(crate) plcf_fld_mom: FcLcb,
    pub(crate) plcf_fld_hdr: FcLcb,
    pub(crate) plcf_fld_ftn: FcLcb,
    pub(crate) plcf_fld_atn: FcLcb,
    pub(crate) sttbf_bkmk: FcLcb,
    pub(crate) plcf_bkf: FcLcb,
    pub(crate) plcf_bkl: FcLcb,
    pub(crate) dop: FcLcb,
    pub(crate) grp_xst_atn_owners: FcLcb,
    pub(crate) plc_spa_mom: FcLcb,
    pub(crate) plc_spa_hdr: FcLcb,
    pub(crate) plcf_atn_bkf: FcLcb,
    pub(crate) plcf_atn_bkl: FcLcb,
    pub(crate) plcfend_ref: FcLcb,
    pub(crate) plcfend_txt: FcLcb,
    pub(crate) plcf_fld_edn: FcLcb,
    pub(crate) dgg_info: FcLcb,
    pub(crate) sttbf_rmark: FcLcb,
    pub(crate) plcftxbx_txt: FcLcb,
    pub(crate) plcf_fld_txbx: FcLcb,
    pub(crate) plcf_hdrtxbx_txt: FcLcb,
    pub(crate) plcf_fld_hdr_txbx: FcLcb,
    pub(crate) plf_lst: FcLcb,
    pub(crate) plf_lfo: FcLcb,
}

/// Subset of `[MS-DOC]` `FIB` fields needed for conversion.
#[derive(Clone, Debug)]
pub(crate) struct Fib {
    /// Effective version (from `FibRgCswNew` when present, else `FibBase.nFib`).
    pub(crate) version: u16,
    /// East Asian document language ID from `FibRgW97.lidFE` (`[MS-DOC]` section 2.5.5, word 13).
    pub(crate) lid_fe: u16,
    /// Table stream name: `"1Table"` if `fWhichTblStm` is set, else `"0Table"`.
    pub(crate) table_stream_name: &'static str,
    /// Story character counts from `FibRgLw97`.
    pub(crate) stories: StoryCounts,
    /// Style sheet (`STSH`) location in the table stream (pair index 1).
    pub(crate) stshf: FcLcb,
    /// Section descriptor table (`PlcfSed`) in the table stream (pair index 6).
    pub(crate) plcf_sed: FcLcb,
    /// Character FKP bin table (`PlcBteChpx`) in the table stream (pair index 12).
    pub(crate) plcf_bte_chpx: FcLcb,
    /// Paragraph FKP bin table (`PlcBtePapx`) in the table stream (pair index 13).
    pub(crate) plcf_bte_papx: FcLcb,
    /// Font table (`SttbfFfn`) in the table stream (pair index 15).
    pub(crate) sttbf_ffn: FcLcb,
    /// Piece table (`Clx`) in the table stream (pair index 33).
    pub(crate) clx: FcLcb,
    /// Phase 2 auxiliary story, list, comment, and revision tables.
    pub(crate) aux: AuxTables,
}

impl Fib {
    /// Parses the File Information Block from the beginning of the `WordDocument` stream.
    pub(crate) fn parse(word_doc: &[u8]) -> Result<Self, Error> {
        if word_doc.len() < 32 {
            return Err(Error::Corrupt("WordDocument stream shorter than FibBase"));
        }
        let w_ident = read_u16(word_doc, 0x00, "FIB wIdent")?;
        if w_ident != FIB_IDENT {
            return Err(Error::Corrupt("invalid FIB wIdent magic"));
        }
        let base_nfib = read_u16(word_doc, 0x02, "FIB nFib")?;
        if base_nfib < MIN_NFIB_WORD97 {
            return Err(Error::UnsupportedVersion { n_fib: base_nfib });
        }
        let flags = read_u16(word_doc, 0x0A, "FIB flags")?;
        if (flags & FLAG_ENCRYPTED) != 0 {
            return Err(Error::Encrypted);
        }
        let table_stream_name = if (flags & FLAG_WHICH_TBL_STM) != 0 {
            "1Table"
        } else {
            "0Table"
        };

        let word_count = usize::from(read_u16(word_doc, 0x20, "FIB csw")?);
        let lid_fe = if word_count >= 14 {
            read_u16(word_doc, 0x22 + 13 * 2, "FIB lidFE")?
        } else {
            0
        };
        let lw_header = 0x22usize
            .checked_add(word_count.saturating_mul(2))
            .ok_or(Error::Corrupt("FIB FibRgW overflow"))?;
        let long_count = usize::from(read_u16(word_doc, lw_header, "FIB cslw")?);
        let lw_start = lw_header + 2;
        let stories = parse_story_counts(word_doc, lw_start, long_count)?;

        let fclcb_header = lw_start
            .checked_add(long_count.saturating_mul(4))
            .ok_or(Error::Corrupt("FIB FibRgLw overflow"))?;
        let cb_rg_fclcb = usize::from(read_u16(word_doc, fclcb_header, "FIB cbRgFcLcb")?);
        let fclcb_start = fclcb_header + 2;

        let csw_new_off = fclcb_start
            .checked_add(cb_rg_fclcb.saturating_mul(8))
            .ok_or(Error::Corrupt("FIB FibRgFcLcb overflow"))?;
        let version = read_new_nfib(word_doc, csw_new_off, base_nfib);

        Ok(Self {
            version,
            lid_fe,
            table_stream_name,
            stories,
            stshf: read_pair(word_doc, fclcb_start, cb_rg_fclcb, 1)?,
            plcf_sed: read_pair(word_doc, fclcb_start, cb_rg_fclcb, 6)?,
            plcf_bte_chpx: read_pair(word_doc, fclcb_start, cb_rg_fclcb, 12)?,
            plcf_bte_papx: read_pair(word_doc, fclcb_start, cb_rg_fclcb, 13)?,
            sttbf_ffn: read_pair(word_doc, fclcb_start, cb_rg_fclcb, 15)?,
            clx: read_pair(word_doc, fclcb_start, cb_rg_fclcb, 33)?,
            aux: parse_aux_tables(word_doc, fclcb_start, cb_rg_fclcb)?,
        })
    }
}

fn parse_story_counts(
    word_doc: &[u8],
    lw_start: usize,
    long_count: usize,
) -> Result<StoryCounts, Error> {
    if long_count < 4 {
        return Err(Error::Corrupt("FIB FibRgLw97 too short for ccpText"));
    }
    let read_ccp = |idx: usize| -> Result<u32, Error> {
        if idx >= long_count {
            return Ok(0);
        }
        let raw = read_i32(word_doc, lw_start + idx * 4, "FIB ccp")?;
        u32::try_from(raw).map_err(|_| Error::Corrupt("negative story ccp"))
    };
    Ok(StoryCounts {
        text: read_ccp(3)?,
        ftn: read_ccp(4)?,
        hdd: read_ccp(5)?,
        mcr: read_ccp(6)?,
        atn: read_ccp(7)?,
        edn: read_ccp(8)?,
        txbx: read_ccp(9)?,
        hdr_txbx: read_ccp(10)?,
    })
}

fn read_pair(word_doc: &[u8], start: usize, count: usize, idx: usize) -> Result<FcLcb, Error> {
    if idx >= count {
        return Ok(FcLcb::default());
    }
    let off = start + idx * 8;
    Ok(FcLcb {
        fc: read_u32(word_doc, off, "FIB fc")?,
        lcb: read_u32(word_doc, off + 4, "FIB lcb")?,
    })
}

fn parse_aux_tables(word_doc: &[u8], start: usize, count: usize) -> Result<AuxTables, Error> {
    Ok(AuxTables {
        plcffnd_ref: read_pair(word_doc, start, count, 2)?,
        plcffnd_txt: read_pair(word_doc, start, count, 3)?,
        plcfand_ref: read_pair(word_doc, start, count, 4)?,
        plcfand_txt: read_pair(word_doc, start, count, 5)?,
        plcf_hdd: read_pair(word_doc, start, count, 11)?,
        plcf_fld_mom: read_pair(word_doc, start, count, 16)?,
        plcf_fld_hdr: read_pair(word_doc, start, count, 17)?,
        plcf_fld_ftn: read_pair(word_doc, start, count, 18)?,
        plcf_fld_atn: read_pair(word_doc, start, count, 19)?,
        sttbf_bkmk: read_pair(word_doc, start, count, 21)?,
        plcf_bkf: read_pair(word_doc, start, count, 22)?,
        plcf_bkl: read_pair(word_doc, start, count, 23)?,
        dop: read_pair(word_doc, start, count, 31)?,
        grp_xst_atn_owners: read_pair(word_doc, start, count, 36)?,
        plc_spa_mom: read_pair(word_doc, start, count, 40)?,
        plc_spa_hdr: read_pair(word_doc, start, count, 41)?,
        plcf_atn_bkf: read_pair(word_doc, start, count, 42)?,
        plcf_atn_bkl: read_pair(word_doc, start, count, 43)?,
        plcfend_ref: read_pair(word_doc, start, count, 46)?,
        plcfend_txt: read_pair(word_doc, start, count, 47)?,
        plcf_fld_edn: read_pair(word_doc, start, count, 48)?,
        dgg_info: read_pair(word_doc, start, count, 50)?,
        sttbf_rmark: read_pair(word_doc, start, count, 51)?,
        plcftxbx_txt: read_pair(word_doc, start, count, 56)?,
        plcf_fld_txbx: read_pair(word_doc, start, count, 57)?,
        plcf_hdrtxbx_txt: read_pair(word_doc, start, count, 58)?,
        plcf_fld_hdr_txbx: read_pair(word_doc, start, count, 59)?,
        plf_lst: read_pair(word_doc, start, count, 73)?,
        plf_lfo: read_pair(word_doc, start, count, 74)?,
    })
}

fn read_new_nfib(word_doc: &[u8], off: usize, fallback: u16) -> u16 {
    if let Ok(csw_new) = read_u16(word_doc, off, "FIB cswNew")
        && csw_new > 0
    {
        read_u16(word_doc, off + 2, "FIB nFibNew").unwrap_or(fallback)
    } else {
        fallback
    }
}
