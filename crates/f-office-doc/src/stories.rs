//! `[MS-DOC]` auxiliary stories and annotations:
//! headers/footers (`PlcfHdd`), footnotes (`PlcffndRef`/`PlcffndTxt`),
//! endnotes (`PlcfendRef`/`PlcfendTxt`), comments (`PlcfandRef`/`PlcfandTxt`/`GrpXstAtnOwners`),
//! and tracked-change author/date tables (`SttbfRMark`, `DTTM`).

use crate::Error;
use crate::bytes::{read_i16, read_u16, read_u32, records_that_fit, slice};

const ATRD_SIZE: usize = 30;
const BKF_SIZE: usize = 4;

/// Decodes a 32-bit `[MS-DOC]` `DTTM` (section 2.9.65) into an ISO-8601 UTC timestamp string.
#[must_use]
pub(crate) fn decode_dttm(dttm: u32) -> Option<String> {
    if dttm == 0 {
        return None;
    }
    let mint = dttm & 0x3F;
    let hr = (dttm >> 6) & 0x1F;
    let dom = (dttm >> 11) & 0x1F;
    let mon = (dttm >> 16) & 0x0F;
    let yr = 1900 + ((dttm >> 20) & 0x1FF);
    if !(1..=12).contains(&mon) || !(1..=31).contains(&dom) || hr > 23 || mint > 59 {
        return None;
    }
    Some(format!("{yr:04}-{mon:02}-{dom:02}T{hr:02}:{mint:02}:00Z"))
}

/// Parses `SttbfRMark` (`[MS-DOC]` section 2.9.279) into an indexed list of revision authors.
pub(crate) fn parse_sttbf_rmark(data: &[u8]) -> Result<Vec<String>, Error> {
    if data.len() < 6 {
        return Ok(Vec::new());
    }
    let f_extend = read_u16(data, 0, "SttbfRMark fExtend")?;
    let (c_data, cb_extra, mut pos) = if f_extend == 0xFFFF {
        (
            usize::from(read_u16(data, 2, "SttbfRMark cData")?),
            usize::from(read_u16(data, 4, "SttbfRMark cbExtra")?),
            6usize,
        )
    } else {
        (
            usize::from(f_extend),
            usize::from(read_u16(data, 2, "SttbfRMark cbExtra")?),
            4usize,
        )
    };

    // Each name takes at least its 2-byte `cch`.
    let mut out = Vec::with_capacity(records_that_fit(c_data, data.len().saturating_sub(pos), 2));
    for _ in 0..c_data {
        if pos + 2 > data.len() {
            break;
        }
        let cch = usize::from(read_u16(data, pos, "SttbfRMark cch")?);
        pos += 2;
        let bytes = slice(data, pos, cch.saturating_mul(2), "SttbfRMark name")?;
        pos += cch.saturating_mul(2);
        pos = pos.saturating_add(cb_extra).min(data.len());
        out.push(decode_utf16le(bytes)?);
    }
    Ok(out)
}

/// Parses `GrpXstAtnOwners` (sequence of length-prefixed UTF-16LE author names).
pub(crate) fn parse_atn_owners(data: &[u8]) -> Result<Vec<String>, Error> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 2 <= data.len() {
        let cch = usize::from(read_u16(data, pos, "AtnOwner cch")?);
        pos += 2;
        let byte_len = cch.saturating_mul(2);
        if pos + byte_len > data.len() {
            break;
        }
        let raw = slice(data, pos, byte_len, "AtnOwner chars")?;
        pos += byte_len;
        out.push(decode_utf16le(raw)?);
    }
    Ok(out)
}

/// Header/footer slot within a section (`PlcfHdd`, section 2.8.22).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeaderFooterKind {
    EvenHeader,
    DefaultHeader,
    EvenFooter,
    DefaultFooter,
    FirstHeader,
    FirstFooter,
}

impl HeaderFooterKind {
    /// Returns whether this slot is a header (`true`) or footer (`false`).
    pub(crate) const fn is_header(self) -> bool {
        matches!(
            self,
            Self::EvenHeader | Self::DefaultHeader | Self::FirstHeader
        )
    }

    /// OOXML `w:type` attribute value (`"even"`, `"default"`, `"first"`).
    pub(crate) const fn ooxml_type(self) -> &'static str {
        match self {
            Self::EvenHeader | Self::EvenFooter => "even",
            Self::DefaultHeader | Self::DefaultFooter => "default",
            Self::FirstHeader | Self::FirstFooter => "first",
        }
    }

    const ALL: [Self; 6] = [
        Self::EvenHeader,
        Self::DefaultHeader,
        Self::EvenFooter,
        Self::DefaultFooter,
        Self::FirstHeader,
        Self::FirstFooter,
    ];
}

/// One non-empty header or footer story slice (absolute document `CP` range).
#[derive(Clone, Debug)]
pub(crate) struct HeaderFooterStory {
    pub(crate) section_idx: usize,
    pub(crate) kind: HeaderFooterKind,
    pub(crate) cp_start: u32,
    pub(crate) cp_end: u32,
}

/// Parses `PlcfHdd` into per-section header/footer `CP` ranges.
pub(crate) fn parse_plcf_hdd(
    plcf_hdd: &[u8],
    hdd_cp_base: u32,
) -> Result<Vec<HeaderFooterStory>, Error> {
    if plcf_hdd.len() < 8 || !plcf_hdd.len().is_multiple_of(4) {
        return Ok(Vec::new());
    }
    let count = plcf_hdd.len() / 4;
    let mut cps = Vec::with_capacity(count);
    for i in 0..count {
        cps.push(read_u32(plcf_hdd, i * 4, "PlcfHdd cp")?);
    }

    let mut stories = Vec::new();
    // Stories 0..6 are footnote/endnote separators; section stories start at index 6 in groups
    // of 6 per section. Word appends one trailing guard interval (`\r\r\r`) at the end of
    // `PlcfHdd`, so rounding down to a multiple of 6 excludes the sentinel without dropping
    // complete section blocks.
    if cps.len() <= 7 {
        return Ok(stories);
    }
    let section_stories = ((cps.len() - 1).saturating_sub(6) / 6) * 6;
    for rel in 0..section_stories {
        let idx = 6 + rel;
        let s_cp = cps.get(idx).copied().unwrap_or(0);
        let e_cp = cps.get(idx + 1).copied().unwrap_or(s_cp);
        if e_cp <= s_cp {
            continue;
        }
        let kind = HeaderFooterKind::ALL
            .get(rel % 6)
            .copied()
            .unwrap_or(HeaderFooterKind::DefaultHeader);
        stories.push(HeaderFooterStory {
            section_idx: rel / 6,
            kind,
            cp_start: hdd_cp_base.saturating_add(s_cp),
            cp_end: hdd_cp_base.saturating_add(e_cp),
        });
    }
    Ok(stories)
}

/// One footnote or endnote entry linking a main-body reference `CP` to its note story `CP` range.
#[derive(Clone, Debug)]
pub(crate) struct NoteEntry {
    pub(crate) id: usize,
    pub(crate) ref_cp: u32,
    pub(crate) cp_start: u32,
    pub(crate) cp_end: u32,
}

/// Parses a `PlcffndRef`/`PlcffndTxt` or `PlcfendRef`/`PlcfendTxt` pair.
pub(crate) fn parse_notes(
    plcf_ref: &[u8],
    plcf_txt: &[u8],
    ref_struct_size: usize,
    story_cp_base: u32,
) -> Result<Vec<NoteEntry>, Error> {
    let ref_cps = parse_plc_cps(plcf_ref, ref_struct_size)?;
    let txt_cps = parse_plc_cps(plcf_txt, 0)?;
    let count = ref_cps.len().min(txt_cps.len().saturating_sub(1));
    let mut notes = Vec::with_capacity(count);

    for i in 0..count {
        let ref_cp = ref_cps.get(i).copied().unwrap_or(0);
        let s = txt_cps.get(i).copied().unwrap_or(0);
        let e = txt_cps.get(i + 1).copied().unwrap_or(s);
        notes.push(NoteEntry {
            id: i + 1,
            ref_cp,
            cp_start: story_cp_base.saturating_add(s),
            cp_end: story_cp_base.saturating_add(e),
        });
    }
    Ok(notes)
}

/// One parsed comment (`PlcfandRef` + `PlcfandTxt` + optional `PlcfAtnBkf`/`PlcfAtnBkl`).
#[derive(Clone, Debug)]
pub(crate) struct CommentEntry {
    pub(crate) id: usize,
    pub(crate) author: String,
    pub(crate) initials: String,
    pub(crate) ref_cp: u32,
    pub(crate) range_start_cp: u32,
    pub(crate) range_end_cp: u32,
    pub(crate) txt_start_cp: u32,
    pub(crate) txt_end_cp: u32,
}

/// Parses comment metadata, range anchors, and story ranges.
pub(crate) fn parse_comments(
    plcf_ref: &[u8],
    plcf_txt: &[u8],
    bookmark_starts: &[u8],
    bookmark_ends: &[u8],
    owners: &[String],
    atn_cp_base: u32,
) -> Result<Vec<CommentEntry>, Error> {
    if plcf_ref.len() < 4 + 4 + ATRD_SIZE {
        return Ok(Vec::new());
    }
    let stride = 4 + ATRD_SIZE;
    if !(plcf_ref.len() - 4).is_multiple_of(stride) {
        return Ok(Vec::new());
    }
    let count = (plcf_ref.len() - 4) / stride;
    let atrd_base = (count + 1) * 4;
    let txt_cps = parse_plc_cps(plcf_txt, 0)?;
    let start_cps = parse_plc_cps(bookmark_starts, BKF_SIZE)?;
    let end_cps = parse_plc_cps(bookmark_ends, 0)?;

    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let ref_cp = read_u32(plcf_ref, i * 4, "PlcfandRef cp")?;
        let atrd = slice(plcf_ref, atrd_base + i * ATRD_SIZE, ATRD_SIZE, "ATRDPre10")?;
        let initials = parse_atrd_initials(atrd)?;
        let ibst = read_i16(atrd, 20, "ATRDPre10 ibst")?;
        let author = usize::try_from(ibst)
            .ok()
            .and_then(|idx| owners.get(idx))
            .cloned()
            .unwrap_or_else(|| "Author".to_owned());

        let range_start_cp = start_cps.get(i).copied().unwrap_or(ref_cp);
        let range_end_cp = end_cps
            .get(i)
            .copied()
            .unwrap_or(ref_cp)
            .max(range_start_cp);
        let ts = txt_cps.get(i).copied().unwrap_or(0);
        let te = txt_cps.get(i + 1).copied().unwrap_or(ts);

        out.push(CommentEntry {
            id: i,
            author,
            initials,
            ref_cp,
            range_start_cp,
            range_end_cp,
            txt_start_cp: atn_cp_base.saturating_add(ts),
            txt_end_cp: atn_cp_base.saturating_add(te),
        });
    }
    Ok(out)
}

/// One document bookmark range (`SttbfBkmk` + `PlcfBkf` + `PlcfBkl`, `[MS-DOC]` section 2.8.8).
#[derive(Clone, Debug)]
pub(crate) struct BookmarkEntry {
    pub(crate) id: usize,
    pub(crate) name: String,
    pub(crate) start_cp: u32,
    pub(crate) end_cp: u32,
}

/// Parses document bookmarks from `SttbfBkmk`, `PlcfBkf`, and `PlcfBkl`.
pub(crate) fn parse_bookmarks(
    sttbf_bkmk: &[u8],
    starts: &[u8],
    ends: &[u8],
) -> Result<Vec<BookmarkEntry>, Error> {
    let names = parse_sttbf_rmark(sttbf_bkmk)?;
    if names.is_empty() || starts.len() < 4 + 4 + BKF_SIZE {
        return Ok(Vec::new());
    }
    let stride = 4 + BKF_SIZE;
    if !(starts.len() - 4).is_multiple_of(stride) {
        return Ok(Vec::new());
    }
    let count = (starts.len() - 4) / stride;
    let bkf_base = (count + 1) * 4;
    let end_cps = parse_plc_cps(ends, 0)?;

    let mut out = Vec::with_capacity(count.min(names.len()));
    for (i, name) in names.into_iter().take(count).enumerate() {
        if name.is_empty() {
            continue;
        }
        let start_cp = read_u32(starts, i * 4, "PlcfBkf cp")?;
        let ibkl = usize::from(read_u16(starts, bkf_base + i * BKF_SIZE, "FBKF ibkl")?);
        let end_cp = end_cps.get(ibkl).copied().unwrap_or(start_cp).max(start_cp);
        out.push(BookmarkEntry {
            id: out.len(),
            name,
            start_cp,
            end_cp,
        });
    }
    Ok(out)
}

/// Appends `(absolute_cp, flt)` entries for every `0x13` field-begin marker in a `PlcfFld` table
/// (`[MS-DOC]` section 2.8.25).
pub(crate) fn parse_plcf_fld(data: &[u8], story_cp_base: u32, out: &mut Vec<(u32, u8)>) {
    if data.len() < 10 || !(data.len() - 4).is_multiple_of(6) {
        return;
    }
    let count = (data.len() - 4) / 6;
    let fld_base = (count + 1) * 4;
    for i in 0..count {
        let Ok(cp_rel) = read_u32(data, i * 4, "PlcfFld cp") else {
            break;
        };
        let ch = data.get(fld_base + i * 2).copied().unwrap_or(0) & 0x1F;
        let flt = data.get(fld_base + i * 2 + 1).copied().unwrap_or(0);
        if ch == 0x13 && flt != 0 {
            out.push((story_cp_base.saturating_add(cp_rel), flt));
        }
    }
}

fn parse_atrd_initials(atrd: &[u8]) -> Result<String, Error> {
    let cch = usize::from(read_u16(atrd, 0, "ATRD initials cch")?).min(9);
    let raw = slice(atrd, 2, cch * 2, "ATRD initials chars")?;
    decode_utf16le(raw)
}

fn parse_plc_cps(data: &[u8], struct_size: usize) -> Result<Vec<u32>, Error> {
    let stride = 4 + struct_size;
    if data.len() < 4 || !(data.len() - 4).is_multiple_of(stride) {
        return Ok(Vec::new());
    }
    let count = (data.len() - 4) / stride;
    let total_cps = if struct_size == 0 { count + 1 } else { count };
    let mut cps = Vec::with_capacity(total_cps);
    for i in 0..total_cps {
        cps.push(read_u32(data, i * 4, "Plc cp")?);
    }
    Ok(cps)
}

fn decode_utf16le(raw: &[u8]) -> Result<String, Error> {
    let n = raw.len() / 2;
    let mut units = Vec::with_capacity(n);
    for i in 0..n {
        let u = read_u16(raw, i * 2, "UTF-16LE unit")?;
        if u == 0 {
            break;
        }
        units.push(u);
    }
    Ok(String::from_utf16_lossy(&units))
}
