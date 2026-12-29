//! `[MS-DOC]` Piece Table (`Clx`, `Prc`, `Pcdt`, `PlcPcd`, sections 2.9.38 and 2.8.35).
//!
//! Decodes both compressed CP1252 (`fCompressed = 1`) and UTF-16LE (`fCompressed = 0`) text
//! pieces, supports multi-piece fast-saved documents with `Prc` `grpprl` references, and maps
//! character positions (`CP`) to `WordDocument` byte offsets (`FC`).

use crate::Error;
use crate::bytes::{read_i16, read_u8, read_u16, read_u32, slice};

const CLXT_PRC: u8 = 0x01;
const CLXT_PCDT: u8 = 0x02;
const FC_COMPRESSED_BIT: u32 = 0x4000_0000;
const FC_MASK: u32 = 0x3FFF_FFFF;

/// Official Windows-1252 mapping for bytes `0x80..=0x9F` (`[MS-DOC]` compressed text pieces).
const CP1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}',
    '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

/// Decoded single character inside a piece with its exact `CP`, `WordDocument` `FC`, and piece index.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PieceChar {
    pub(crate) ch: char,
    pub(crate) cp: u32,
    pub(crate) fc: u32,
    pub(crate) piece_idx: usize,
}

/// One piece descriptor from `PlcPcd`.
#[derive(Clone, Debug)]
pub(crate) struct Piece {
    pub(crate) cp_start: u32,
    pub(crate) cp_end: u32,
    /// Byte offset inside `WordDocument` where this piece's characters begin.
    pub(crate) fc_start: u32,
    /// `true` for compressed 1-byte CP1252 (`fCompressed = 1`), `false` for 2-byte UTF-16LE.
    pub(crate) compressed: bool,
    /// Raw 16-bit `Prm` property modifier (`[MS-DOC]` section 2.9.209).
    pub(crate) prm: u16,
}

/// Parsed `[MS-DOC]` `Clx` structure (`Prc` list + `PlcPcd` piece descriptors).
#[derive(Clone, Debug)]
pub(crate) struct PieceTable {
    /// Complex property modifier `grpprl`s from `Prc` entries, indexed by `Prm1.igrpprl`.
    pub(crate) prcs: Vec<Vec<u8>>,
    /// Ordered pieces covering the document's character stream.
    pub(crate) pieces: Vec<Piece>,
}

impl PieceTable {
    /// Parses `Clx` bytes from the table stream.
    pub(crate) fn parse(clx: &[u8]) -> Result<Self, Error> {
        if clx.is_empty() {
            return Err(Error::Corrupt("empty Clx piece table"));
        }
        let mut pos = 0usize;
        let mut prcs = Vec::new();

        while pos < clx.len() {
            let clxt = read_u8(clx, pos, "Clx tag")?;
            pos += 1;
            match clxt {
                CLXT_PRC => {
                    let cb_raw = read_i16(clx, pos, "Prc cbGrpprl")?;
                    pos += 2;
                    let cb = usize::try_from(cb_raw)
                        .map_err(|_| Error::Corrupt("negative Prc cbGrpprl"))?;
                    let grpprl = slice(clx, pos, cb, "Prc grpprl out of bounds")?;
                    prcs.push(grpprl.to_vec());
                    pos += cb;
                }
                CLXT_PCDT => {
                    let lcb = usize::try_from(read_u32(clx, pos, "Pcdt lcb")?)
                        .map_err(|_| Error::Corrupt("Pcdt lcb overflow"))?;
                    pos += 4;
                    let plcpcd = slice(clx, pos, lcb, "PlcPcd out of bounds")?;
                    let pieces = parse_plcpcd(plcpcd)?;
                    return Ok(Self { prcs, pieces });
                }
                _ => return Err(Error::Corrupt("unexpected clxt marker in Clx")),
            }
        }
        Err(Error::Corrupt("Clx missing Pcdt piece table"))
    }

    /// Returns the `grpprl` bytes referenced by a complex `Prm1` on `piece_idx`, if any.
    pub(crate) fn piece_grpprl(&self, piece_idx: usize) -> Option<&[u8]> {
        let piece = self.pieces.get(piece_idx)?;
        if (piece.prm & 1) == 0 {
            return None;
        }
        let idx = usize::from(piece.prm >> 1);
        self.prcs.get(idx).map(Vec::as_slice)
    }

    /// Decodes characters in `cp_start..cp_end` into a vector of [`PieceChar`].
    pub(crate) fn extract_range(
        &self,
        word_doc: &[u8],
        cp_start: u32,
        cp_end: u32,
    ) -> Result<Vec<PieceChar>, Error> {
        if cp_end <= cp_start {
            return Ok(Vec::new());
        }
        // Each character takes at least one byte of the `WordDocument` stream.
        let cap = usize::try_from(cp_end - cp_start)
            .unwrap_or(0)
            .min(word_doc.len())
            .min(4 * 1024 * 1024);
        let mut out = Vec::with_capacity(cap);

        for (piece_idx, piece) in self.pieces.iter().enumerate() {
            if piece.cp_start >= cp_end {
                break;
            }
            let seg_start = piece.cp_start.max(cp_start);
            let seg_end = piece.cp_end.min(cp_end);
            if seg_end <= seg_start {
                continue;
            }
            extract_piece_segment(word_doc, piece, piece_idx, (seg_start, seg_end), &mut out)?;
        }
        Ok(out)
    }
}

fn extract_piece_segment(
    word_doc: &[u8],
    piece: &Piece,
    piece_idx: usize,
    (seg_start, seg_end): (u32, u32),
    out: &mut Vec<PieceChar>,
) -> Result<(), Error> {
    let skip = seg_start - piece.cp_start;
    let count = usize::try_from(seg_end - seg_start)
        .map_err(|_| Error::Corrupt("piece length overflow"))?;

    if piece.compressed {
        let fc_start = piece
            .fc_start
            .checked_add(skip)
            .ok_or(Error::Corrupt("piece fc overflow"))?;
        let off = usize::try_from(fc_start).map_err(|_| Error::Corrupt("piece fc overflow"))?;
        let raw = slice(word_doc, off, count, "compressed piece out of bounds")?;
        for (i, &b) in raw.iter().enumerate() {
            let delta = u32::try_from(i).map_err(|_| Error::Corrupt("CP overflow"))?;
            out.push(PieceChar {
                ch: decode_cp1252(b),
                cp: seg_start + delta,
                fc: fc_start + delta,
                piece_idx,
            });
        }
    } else {
        let fc_start = piece
            .fc_start
            .checked_add(skip.saturating_mul(2))
            .ok_or(Error::Corrupt("piece fc overflow"))?;
        let off = usize::try_from(fc_start).map_err(|_| Error::Corrupt("piece fc overflow"))?;
        let byte_len = count
            .checked_mul(2)
            .ok_or(Error::Corrupt("UTF-16 piece byte length overflow"))?;
        let raw = slice(word_doc, off, byte_len, "UTF-16 piece out of bounds")?;
        decode_utf16_segment(raw, seg_start, fc_start, piece_idx, out)?;
    }
    Ok(())
}

fn parse_plcpcd(plcpcd: &[u8]) -> Result<Vec<Piece>, Error> {
    if plcpcd.len() < 4 || !(plcpcd.len() - 4).is_multiple_of(12) {
        return Err(Error::Corrupt("invalid PlcPcd size"));
    }
    let count = (plcpcd.len() - 4) / 12;
    let pcd_base = (count + 1) * 4;
    let mut pieces = Vec::with_capacity(count);

    for i in 0..count {
        let cp_start = read_u32(plcpcd, i * 4, "PlcPcd cpStart")?;
        let cp_end = read_u32(plcpcd, (i + 1) * 4, "PlcPcd cpEnd")?;
        if cp_end < cp_start {
            return Err(Error::Corrupt("PlcPcd non-monotonic CP range"));
        }
        let pcd_off = pcd_base + i * 8;
        let fc_raw = read_u32(plcpcd, pcd_off + 2, "Pcd fc")?;
        let prm = read_u16(plcpcd, pcd_off + 6, "Pcd prm")?;
        let compressed = (fc_raw & FC_COMPRESSED_BIT) != 0;
        let fc_val = fc_raw & FC_MASK;
        let fc_start = if compressed { fc_val / 2 } else { fc_val };

        pieces.push(Piece {
            cp_start,
            cp_end,
            fc_start,
            compressed,
            prm,
        });
    }
    Ok(pieces)
}

fn decode_utf16_segment(
    raw: &[u8],
    seg_cp_start: u32,
    seg_fc_start: u32,
    piece_idx: usize,
    out: &mut Vec<PieceChar>,
) -> Result<(), Error> {
    let units = raw.len() / 2;
    let mut i = 0usize;
    while i < units {
        let u = read_u16(raw, i * 2, "UTF-16 code unit")?;
        let delta = u32::try_from(i).map_err(|_| Error::Corrupt("CP overflow"))?;
        let cp = seg_cp_start + delta;
        let fc = seg_fc_start + delta * 2;
        if (0xD800..=0xDBFF).contains(&u) && i + 1 < units {
            let low = read_u16(raw, (i + 1) * 2, "UTF-16 low surrogate")?;
            if (0xDC00..=0xDFFF).contains(&low) {
                let code = 0x10000 + ((u32::from(u) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                let ch = char::from_u32(code).unwrap_or('\u{FFFD}');
                out.push(PieceChar {
                    ch,
                    cp,
                    fc,
                    piece_idx,
                });
                i += 2;
                continue;
            }
        }
        let ch = char::from_u32(u32::from(u)).unwrap_or('\u{FFFD}');
        out.push(PieceChar {
            ch,
            cp,
            fc,
            piece_idx,
        });
        i += 1;
    }
    Ok(())
}

/// Decodes a single Windows-1252 byte to Unicode.
#[must_use]
pub(crate) fn decode_cp1252(byte: u8) -> char {
    if (0x80..=0x9F).contains(&byte) {
        CP1252_HIGH
            .get(usize::from(byte - 0x80))
            .copied()
            .unwrap_or('\u{FFFD}')
    } else {
        char::from(byte)
    }
}
