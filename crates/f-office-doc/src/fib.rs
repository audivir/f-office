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
}

/// Subset of `[MS-DOC]` `FIB` fields needed for Phase 1 conversion.
#[derive(Clone, Debug)]
pub(crate) struct Fib {
    /// Effective version (from `FibRgCswNew` when present, else `FibBase.nFib`).
    pub(crate) version: u16,
    /// Table stream name: `"1Table"` if `fWhichTblStm` is set, else `"0Table"`.
    pub(crate) table_stream_name: &'static str,
    /// Character count of the main document text (`FibRgLw97.ccpText`).
    pub(crate) ccp_text: u32,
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

        // FibRgW97 starts at 0x20 with csw: u16.
        let word_count = usize::from(read_u16(word_doc, 0x20, "FIB csw")?);
        let lw_header = 0x22usize
            .checked_add(word_count.saturating_mul(2))
            .ok_or(Error::Corrupt("FIB FibRgW overflow"))?;

        // FibRgLw97 starts with cslw: u16, followed by cslw * 4 bytes.
        let long_count = usize::from(read_u16(word_doc, lw_header, "FIB cslw")?);
        let lw_start = lw_header + 2;
        if long_count < 4 {
            return Err(Error::Corrupt("FIB FibRgLw97 too short for ccpText"));
        }
        let raw_ccp = read_i32(word_doc, lw_start + 12, "FIB ccpText")?;
        let ccp_text = u32::try_from(raw_ccp).map_err(|_| Error::Corrupt("negative ccpText"))?;

        // FibRgFcLcb starts with cbRgFcLcb: u16, followed by cbRgFcLcb * 8 bytes.
        let fclcb_header = lw_start
            .checked_add(long_count.saturating_mul(4))
            .ok_or(Error::Corrupt("FIB FibRgLw overflow"))?;
        let cb_rg_fclcb = usize::from(read_u16(word_doc, fclcb_header, "FIB cbRgFcLcb")?);
        let fclcb_start = fclcb_header + 2;

        let pair = |idx: usize| -> Result<FcLcb, Error> {
            if idx >= cb_rg_fclcb {
                return Ok(FcLcb::default());
            }
            let off = fclcb_start + idx * 8;
            Ok(FcLcb {
                fc: read_u32(word_doc, off, "FIB fc")?,
                lcb: read_u32(word_doc, off + 4, "FIB lcb")?,
            })
        };

        // Optional FibRgCswNew right after FibRgFcLcb.
        let csw_new_off = fclcb_start
            .checked_add(cb_rg_fclcb.saturating_mul(8))
            .ok_or(Error::Corrupt("FIB FibRgFcLcb overflow"))?;
        let version = if let Ok(csw_new) = read_u16(word_doc, csw_new_off, "FIB cswNew")
            && csw_new > 0
        {
            read_u16(word_doc, csw_new_off + 2, "FIB nFibNew").unwrap_or(base_nfib)
        } else {
            base_nfib
        };

        Ok(Self {
            version,
            table_stream_name,
            ccp_text,
            stshf: pair(1)?,
            plcf_sed: pair(6)?,
            plcf_bte_chpx: pair(12)?,
            plcf_bte_papx: pair(13)?,
            sttbf_ffn: pair(15)?,
            clx: pair(33)?,
        })
    }
}
