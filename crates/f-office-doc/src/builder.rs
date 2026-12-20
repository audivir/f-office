//! Synthetic `[MS-CFB]` and `[MS-DOC]` binary builder for integration and unit tests.
//!
//! Constructs valid OLE2 v3 (512-byte sector) or v4 (4096-byte sector) Word 97-2003 `.doc`
//! binaries directly from the Microsoft Open Specifications (`[MS-CFB]`, `[MS-DOC]`).

use crate::cfb::OLE_SIGNATURE;

const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
const FREE_SECT: u32 = 0xFFFF_FFFF;
const FAT_SECT: u32 = 0xFFFF_FFFD;

/// Target `[MS-CFB]` container version.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CfbVersion {
    /// Version 3 (512-byte sectors).
    #[default]
    V3,
    /// Version 4 (4096-byte sectors).
    V4,
}

/// Which table stream (`0Table` or `1Table`) holds `[MS-DOC]` tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableStream {
    /// `0Table` (`fWhichTblStm = 0`).
    Table0,
    /// `1Table` (`fWhichTblStm = 1`).
    #[default]
    Table1,
}

struct CfbWriter {
    sector_size: usize,
    data_sectors: Vec<Vec<u8>>,
    fat: Vec<u32>,
    mini_stream: Vec<u8>,
    mini_fat: Vec<u32>,
}

impl CfbWriter {
    fn new(v4: bool) -> Self {
        Self {
            sector_size: if v4 { 4096 } else { 512 },
            data_sectors: Vec::new(),
            fat: Vec::new(),
            mini_stream: Vec::new(),
            mini_fat: Vec::new(),
        }
    }

    fn alloc_chain(&mut self, bytes: &[u8]) -> u32 {
        if bytes.is_empty() {
            return END_OF_CHAIN;
        }
        let start = u32::try_from(self.data_sectors.len()).unwrap_or(0);
        let chunks = bytes.len().div_ceil(self.sector_size);
        for i in 0..chunks {
            let mut sec = vec![0u8; self.sector_size];
            let s = i * self.sector_size;
            let e = (s + self.sector_size).min(bytes.len());
            if let Some(src) = bytes.get(s..e)
                && let Some(dst) = sec.get_mut(..src.len())
            {
                dst.copy_from_slice(src);
            }
            self.data_sectors.push(sec);
            let next = if i + 1 < chunks {
                u32::try_from(self.data_sectors.len()).unwrap_or(END_OF_CHAIN)
            } else {
                END_OF_CHAIN
            };
            self.fat.push(next);
        }
        start
    }

    fn alloc_mini_chain(&mut self, bytes: &[u8]) -> u32 {
        let start = u32::try_from(self.mini_fat.len()).unwrap_or(0);
        let chunks = bytes.len().div_ceil(64);
        for i in 0..chunks {
            let mut ms = [0u8; 64];
            let s = i * 64;
            let e = (s + 64).min(bytes.len());
            if let Some(src) = bytes.get(s..e)
                && let Some(dst) = ms.get_mut(..src.len())
            {
                dst.copy_from_slice(src);
            }
            self.mini_stream.extend_from_slice(&ms);
            let next = if i + 1 < chunks {
                u32::try_from(self.mini_fat.len() + 1).unwrap_or(END_OF_CHAIN)
            } else {
                END_OF_CHAIN
            };
            self.mini_fat.push(next);
        }
        start
    }

    fn write_mini_fat_sectors(&mut self) -> (u32, u32) {
        if self.mini_fat.is_empty() {
            return (END_OF_CHAIN, 0);
        }
        let mut mf_bytes = Vec::with_capacity(self.mini_fat.len() * 4);
        for entry in &self.mini_fat {
            mf_bytes.extend_from_slice(&entry.to_le_bytes());
        }
        let pad = (self.sector_size - (mf_bytes.len() % self.sector_size)) % self.sector_size;
        for _ in 0..(pad / 4) {
            mf_bytes.extend_from_slice(&FREE_SECT.to_le_bytes());
        }
        let secs = u32::try_from(mf_bytes.len() / self.sector_size).unwrap_or(0);
        let start = self.alloc_chain(&mf_bytes);
        (start, secs)
    }

    fn append_fat(&mut self) -> (usize, usize) {
        let entries_per_fat = self.sector_size / 4;
        let mut num_fat = self.fat.len().div_ceil(entries_per_fat).max(1);
        while (self.fat.len() + num_fat).div_ceil(entries_per_fat) > num_fat {
            num_fat += 1;
        }
        let fat_start = self.data_sectors.len();
        self.fat.resize(self.fat.len() + num_fat, FAT_SECT);
        self.fat.resize(num_fat * entries_per_fat, FREE_SECT);
        for s in 0..num_fat {
            let mut sec = Vec::with_capacity(self.sector_size);
            let base = s * entries_per_fat;
            for j in 0..entries_per_fat {
                let val = self.fat.get(base + j).copied().unwrap_or(FREE_SECT);
                sec.extend_from_slice(&val.to_le_bytes());
            }
            self.data_sectors.push(sec);
        }
        (fat_start, num_fat)
    }

    fn finish(self, header: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity((self.data_sectors.len() + 1) * self.sector_size);
        out.extend_from_slice(header);
        for sec in self.data_sectors {
            out.extend_from_slice(&sec);
        }
        out
    }
}

/// Builds a valid `[MS-CFB]` OLE2 compound file (v3 512B or v4 4096B sectors) holding `streams`.
///
/// Per `[MS-CFB]` section 2.2, streams shorter than the 4096-byte cutoff are stored in the
/// `MiniStream`/`MiniFAT`, while streams of 4096 bytes or more are stored in regular FAT sectors.
#[must_use]
pub fn build_cfb(streams: &[(&str, &[u8])], v4: bool, _use_mini_fat: bool) -> Vec<u8> {
    let mut w = CfbWriter::new(v4);
    let mut dir_records: Vec<(&str, u8, u32, u64)> = Vec::new();
    for &(name, bytes) in streams {
        let start = if !bytes.is_empty() && bytes.len() < 4096 {
            w.alloc_mini_chain(bytes)
        } else {
            w.alloc_chain(bytes)
        };
        dir_records.push((name, 2, start, bytes.len() as u64));
    }
    let mini_bytes = std::mem::take(&mut w.mini_stream);
    let mini_size = mini_bytes.len() as u64;
    let mini_start = w.alloc_chain(&mini_bytes);
    let (first_mf, num_mf) = w.write_mini_fat_sectors();

    let dir_bytes = build_directory_bytes(mini_start, mini_size, &dir_records);
    let first_dir = w.alloc_chain(&dir_bytes);
    let num_dir = if v4 {
        u32::try_from(dir_bytes.len().div_ceil(w.sector_size)).unwrap_or(1)
    } else {
        0
    };
    let (fat_start, num_fat) = w.append_fat();
    let header = build_cfb_header(
        w.sector_size,
        v4,
        (num_dir, first_dir),
        (first_mf, num_mf),
        (fat_start, num_fat),
    );
    w.finish(&header)
}

fn build_directory_bytes(
    mini_start: u32,
    mini_size: u64,
    records: &[(&str, u8, u32, u64)],
) -> Vec<u8> {
    let mut dir_bytes = Vec::new();
    let child_id: u32 = if records.is_empty() { FREE_SECT } else { 1 };
    dir_bytes.extend_from_slice(&encode_dir_entry(
        "Root Entry",
        5,
        mini_start,
        mini_size,
        FREE_SECT,
        FREE_SECT,
        child_id,
    ));
    for (idx, &(name, obj_type, start, size)) in records.iter().enumerate() {
        let right = if idx + 1 < records.len() {
            u32::try_from(idx + 2).unwrap_or(FREE_SECT)
        } else {
            FREE_SECT
        };
        dir_bytes.extend_from_slice(&encode_dir_entry(
            name, obj_type, start, size, FREE_SECT, right, FREE_SECT,
        ));
    }
    dir_bytes
}

fn build_cfb_header(
    sector_size: usize,
    v4: bool,
    dir: (u32, u32),
    mini_fat: (u32, u32),
    fat: (usize, usize),
) -> Vec<u8> {
    let mut header = vec![0u8; sector_size];
    put_slice(&mut header, 0x00, &OLE_SIGNATURE);
    put_u16(&mut header, 0x18, 0x003E);
    put_u16(&mut header, 0x1A, if v4 { 4 } else { 3 });
    put_u16(&mut header, 0x1C, 0xFFFE);
    put_u16(&mut header, 0x1E, if v4 { 12 } else { 9 });
    put_u16(&mut header, 0x20, 6);
    put_u32(&mut header, 0x28, dir.0);
    put_u32(&mut header, 0x2C, u32::try_from(fat.1).unwrap_or(1));
    put_u32(&mut header, 0x30, dir.1);
    put_u32(&mut header, 0x38, 4096);
    put_u32(&mut header, 0x3C, mini_fat.0);
    put_u32(&mut header, 0x40, mini_fat.1);
    put_u32(&mut header, 0x44, END_OF_CHAIN);
    put_u32(&mut header, 0x48, 0);
    for i in 0..109usize {
        let entry = if i < fat.1 {
            u32::try_from(fat.0 + i).unwrap_or(FREE_SECT)
        } else {
            FREE_SECT
        };
        put_u32(&mut header, 0x4C + i * 4, entry);
    }
    header
}

fn encode_dir_entry(
    name: &str,
    obj_type: u8,
    start_sector: u32,
    size: u64,
    left: u32,
    right: u32,
    child: u32,
) -> [u8; 128] {
    let mut e = [0u8; 128];
    let utf16: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    for (i, &u) in utf16.iter().take(32).enumerate() {
        put_u16(&mut e, i * 2, u);
    }
    let name_bytes = u16::try_from(utf16.len().min(32) * 2).unwrap_or(0);
    put_u16(&mut e, 64, name_bytes);
    if let Some(slot) = e.get_mut(66) {
        *slot = obj_type;
    }
    if let Some(slot) = e.get_mut(67) {
        *slot = 1;
    }
    put_u32(&mut e, 68, left);
    put_u32(&mut e, 72, right);
    put_u32(&mut e, 76, child);
    put_u32(&mut e, 116, start_sector);
    put_slice(&mut e, 120, &size.to_le_bytes());
    e
}

/// Piece encoding choice for [`DocBuilder`].
#[derive(Clone, Debug)]
pub enum PieceEncoding {
    /// Compressed 1-byte CP1252 (`fCompressed = 1`).
    CompressedCp1252(Vec<u8>),
    /// Uncompressed 2-byte UTF-16LE (`fCompressed = 0`).
    Utf16(String),
}

/// Specification of one text piece in [`DocBuilder`].
#[derive(Clone, Debug)]
pub struct PieceSpec {
    /// Text bytes/string for this piece.
    pub encoding: PieceEncoding,
    /// Optional piece-level `Prc` `grpprl` (`Prm1`) applied to this piece.
    pub prc_grpprl: Option<Vec<u8>>,
}

/// Specification of one character formatting run relative to `0x0400`.
#[derive(Clone, Debug)]
pub struct ChpxSpec {
    /// Inclusive start byte offset relative to text base `0x0400`.
    pub rel_start: u32,
    /// Exclusive end byte offset relative to text base `0x0400`.
    pub rel_end: u32,
    /// Raw `CHPX` `grpprl` bytes.
    pub grpprl: Vec<u8>,
}

/// Specification of one paragraph formatting run relative to `0x0400`.
#[derive(Clone, Debug)]
pub struct PapxSpec {
    /// Inclusive start byte offset relative to text base `0x0400`.
    pub rel_start: u32,
    /// Exclusive end byte offset relative to text base `0x0400`.
    pub rel_end: u32,
    /// Paragraph style index `istd`.
    pub istd: u16,
    /// Raw `PAPX` `grpprl` bytes.
    pub grpprl: Vec<u8>,
}

/// Specification of one style in `STSH`.
#[derive(Clone, Debug)]
pub struct StyleSpec {
    /// Style name (e.g. `"Normal"`, `"Heading 1"`).
    pub name: String,
    /// `true` = paragraph style (`stk=1`), `false` = character style (`stk=2`).
    pub is_paragraph: bool,
    /// Optional base style `istd`.
    pub based_on: Option<u16>,
    /// Optional next style `istd`.
    pub next: Option<u16>,
    /// Raw `PAPX` `grpprl` (for paragraph styles).
    pub papx: Vec<u8>,
    /// Raw `CHPX` `grpprl`.
    pub chpx: Vec<u8>,
}

/// Specification of one section in `PlcfSed`.
#[derive(Clone, Debug)]
pub struct SectionSpec {
    /// Ending `CP` of this section.
    pub cp_end: u32,
    /// Raw `SEPX` `grpprl` bytes.
    pub grpprl: Vec<u8>,
}

/// Extra raw table-stream blobs, optional `Data` stream, and story counts for builder tests.
#[derive(Clone, Debug, Default)]
pub struct ExtraStories {
    /// Override for main-body `ccpText` when extra stories follow in the piece stream.
    pub ccp_text_override: Option<u32>,
    /// Footnote story character count.
    pub ccp_ftn: u32,
    /// Header/footer story character count.
    pub ccp_hdd: u32,
    /// Comment story character count.
    pub ccp_atn: u32,
    /// Endnote story character count.
    pub ccp_edn: u32,
    /// Main-document textbox story character count (`ccpTxbx`).
    pub ccp_txbx: u32,
    /// Header/footer textbox story character count (`ccpHdrTxbx`).
    pub ccp_hdr_txbx: u32,
    /// Optional OLE2 `Data` stream bytes (for inline `PICF` pictures).
    pub data_stream: Vec<u8>,
    /// Raw table-stream blobs indexed by `FibRgFcLcb97` pair index.
    pub raw_tables: Vec<(usize, Vec<u8>)>,
}

/// Builder for valid synthetic Word 97-2003 `.doc` binaries strictly per `[MS-DOC]`.
#[derive(Clone, Debug)]
pub struct DocBuilder {
    /// `nFib` version (default `0x00C1` = Word 97).
    pub n_fib: u16,
    /// Set `fEncrypted` flag in FIB (for negative encryption tests).
    pub encrypted: bool,
    /// Table stream name (`Table1` default or `Table0`).
    pub table_stream: TableStream,
    /// `[MS-CFB]` version (`V3` 512B or `V4` 4096B sectors).
    pub cfb_version: CfbVersion,
    /// Pack small streams into `MiniFAT`.
    pub use_mini_fat: bool,
    /// Font names for `SttbfFfn`.
    pub fonts: Vec<String>,
    /// Styles for `STSH`.
    pub styles: Vec<StyleSpec>,
    /// Text pieces for `Clx`/`PlcPcd`.
    pub pieces: Vec<PieceSpec>,
    /// Character FKP runs relative to text start `0x0400`.
    pub chpx_runs: Vec<ChpxSpec>,
    /// Paragraph FKP runs relative to text start `0x0400`.
    pub papx_runs: Vec<PapxSpec>,
    /// Section definitions for `PlcfSed`.
    pub sections: Vec<SectionSpec>,
    /// Optional Phase 2 auxiliary stories and raw table-stream tables.
    pub extra: ExtraStories,
}

impl Default for DocBuilder {
    fn default() -> Self {
        Self {
            n_fib: 0x00C1,
            encrypted: false,
            table_stream: TableStream::Table1,
            cfb_version: CfbVersion::V3,
            use_mini_fat: false,
            fonts: vec!["Times New Roman".to_owned(), "Arial".to_owned()],
            styles: vec![StyleSpec {
                name: "Normal".to_owned(),
                is_paragraph: true,
                based_on: None,
                next: Some(0),
                papx: Vec::new(),
                chpx: Vec::new(),
            }],
            pieces: Vec::new(),
            chpx_runs: Vec::new(),
            papx_runs: Vec::new(),
            sections: Vec::new(),
            extra: ExtraStories::default(),
        }
    }
}

impl DocBuilder {
    /// Builds the complete `.doc` OLE2 binary bytes.
    #[must_use]
    pub fn build(&self) -> Vec<u8> {
        let text_base: usize = 0x0400;
        let mut word_doc = vec![0u8; text_base];
        let mut table_stm = Vec::<u8>::new();

        let encoded = append_pieces(&mut word_doc, &self.pieces);
        pad_to(&mut word_doc, 512);

        let chpx_fclcb = write_chpx_fkp(&mut word_doc, &mut table_stm, text_base, &self.chpx_runs);
        let papx_fclcb = write_papx_fkp(&mut word_doc, &mut table_stm, text_base, &self.papx_runs);
        let sed_fclcb = write_sections(&mut word_doc, &mut table_stm, &self.sections);
        let ffn_fclcb = write_sttbf_ffn(&mut table_stm, &self.fonts);
        let stsh_fclcb = write_stsh(&mut table_stm, &self.styles);
        let clx_fclcb = write_clx(
            &mut table_stm,
            &encoded.prcs,
            &encoded.cp_bounds,
            &encoded.pcds,
        );

        let mut pairs = vec![
            (1, stsh_fclcb),
            (6, sed_fclcb),
            (12, chpx_fclcb),
            (13, papx_fclcb),
            (15, ffn_fclcb),
            (33, clx_fclcb),
        ];
        for (idx, blob) in &self.extra.raw_tables {
            let fc = u32::try_from(table_stm.len()).unwrap_or(0);
            table_stm.extend_from_slice(blob);
            let lcb = u32::try_from(blob.len()).unwrap_or(0);
            pairs.push((*idx, (fc, lcb)));
        }

        let use_table1 = self.table_stream == TableStream::Table1;
        let ccp_text = self.extra.ccp_text_override.unwrap_or(encoded.cp_total);
        write_fib(
            &mut word_doc,
            self.n_fib,
            self.encrypted,
            use_table1,
            [
                ccp_text,
                self.extra.ccp_ftn,
                self.extra.ccp_hdd,
                0,
                self.extra.ccp_atn,
                self.extra.ccp_edn,
                self.extra.ccp_txbx,
                self.extra.ccp_hdr_txbx,
            ],
            &pairs,
        );

        let mut data_stm = self.extra.data_stream.clone();
        if !self.use_mini_fat {
            if word_doc.len() < 4096 {
                word_doc.resize(4096, 0);
            }
            if table_stm.len() < 4096 {
                table_stm.resize(4096, 0);
            }
            if !data_stm.is_empty() && data_stm.len() < 4096 {
                data_stm.resize(4096, 0);
            }
        }
        let tbl_name = if use_table1 { "1Table" } else { "0Table" };
        let mut streams: Vec<(&str, &[u8])> =
            vec![("WordDocument", &word_doc), (tbl_name, &table_stm)];
        if !data_stm.is_empty() {
            streams.push(("Data", &data_stm));
        }
        build_cfb(
            &streams,
            self.cfb_version == CfbVersion::V4,
            self.use_mini_fat,
        )
    }
}

struct EncodedPieces {
    prcs: Vec<Vec<u8>>,
    cp_bounds: Vec<u32>,
    pcds: Vec<(u32, u16)>,
    cp_total: u32,
}

fn append_pieces(word_doc: &mut Vec<u8>, pieces: &[PieceSpec]) -> EncodedPieces {
    let mut prcs: Vec<Vec<u8>> = Vec::new();
    let mut cp_cursor = 0u32;
    let mut cp_bounds = vec![0u32];
    let mut pcds: Vec<(u32, u16)> = Vec::new();

    for piece in pieces {
        let fc_raw = match &piece.encoding {
            PieceEncoding::CompressedCp1252(bytes) => {
                let off = u32::try_from(word_doc.len()).unwrap_or(0);
                word_doc.extend_from_slice(bytes);
                cp_cursor += u32::try_from(bytes.len()).unwrap_or(0);
                (off * 2) | 0x4000_0000
            }
            PieceEncoding::Utf16(s) => {
                if !word_doc.len().is_multiple_of(2) {
                    word_doc.push(0);
                }
                let off = u32::try_from(word_doc.len()).unwrap_or(0);
                let units: Vec<u16> = s.encode_utf16().collect();
                for u in &units {
                    word_doc.extend_from_slice(&u.to_le_bytes());
                }
                cp_cursor += u32::try_from(units.len()).unwrap_or(0);
                off
            }
        };
        cp_bounds.push(cp_cursor);
        let prm = if let Some(ref grp) = piece.prc_grpprl {
            let idx = u16::try_from(prcs.len()).unwrap_or(0);
            prcs.push(grp.clone());
            (idx << 1) | 1
        } else {
            0
        };
        pcds.push((fc_raw, prm));
    }
    EncodedPieces {
        prcs,
        cp_bounds,
        pcds,
        cp_total: cp_cursor,
    }
}

fn write_fib(
    word_doc: &mut [u8],
    n_fib: u16,
    encrypted: bool,
    use_table1: bool,
    story_ccps: [u32; 8],
    pairs: &[(usize, (u32, u32))],
) {
    put_u16(word_doc, 0x00, 0xA5EC);
    put_u16(word_doc, 0x02, n_fib);
    let mut flags = 0x1000u16;
    if encrypted {
        flags |= 0x0100;
    }
    if use_table1 {
        flags |= 0x0200;
    }
    put_u16(word_doc, 0x0A, flags);

    let word_count = 14usize;
    put_u16(word_doc, 0x20, u16::try_from(word_count).unwrap_or(14));
    let lw_hdr = 0x22 + word_count * 2;

    let long_count = 22usize;
    put_u16(word_doc, lw_hdr, u16::try_from(long_count).unwrap_or(22));
    let lw_start = lw_hdr + 2;
    for (i, &ccp) in story_ccps.iter().enumerate() {
        put_u32(word_doc, lw_start + (3 + i) * 4, ccp);
    }

    let fclcb_hdr = lw_start + long_count * 4;
    let cb_rg = 93usize;
    put_u16(word_doc, fclcb_hdr, u16::try_from(cb_rg).unwrap_or(93));
    let fclcb_start = fclcb_hdr + 2;
    for &(idx, (fc, lcb)) in pairs {
        put_u32(word_doc, fclcb_start + idx * 8, fc);
        put_u32(word_doc, fclcb_start + idx * 8 + 4, lcb);
    }
}

fn write_clx(
    table: &mut Vec<u8>,
    prcs: &[Vec<u8>],
    cp_bounds: &[u32],
    pcds: &[(u32, u16)],
) -> (u32, u32) {
    let start = u32::try_from(table.len()).unwrap_or(0);
    for grp in prcs {
        table.push(0x01);
        let cb = i16::try_from(grp.len()).unwrap_or(0);
        table.extend_from_slice(&cb.to_le_bytes());
        table.extend_from_slice(grp);
    }
    table.push(0x02);
    let plcpcd_len = u32::try_from(cp_bounds.len() * 4 + pcds.len() * 8).unwrap_or(0);
    table.extend_from_slice(&plcpcd_len.to_le_bytes());
    for &cp in cp_bounds {
        table.extend_from_slice(&cp.to_le_bytes());
    }
    for &(fc, prm) in pcds {
        table.extend_from_slice(&0u16.to_le_bytes());
        table.extend_from_slice(&fc.to_le_bytes());
        table.extend_from_slice(&prm.to_le_bytes());
    }
    let lcb = u32::try_from(table.len()).unwrap_or(0) - start;
    (start, lcb)
}

fn write_chpx_fkp(
    word_doc: &mut Vec<u8>,
    table: &mut Vec<u8>,
    text_base: usize,
    runs: &[ChpxSpec],
) -> (u32, u32) {
    if runs.is_empty() {
        return (0, 0);
    }
    pad_to(word_doc, 512);
    let pn = u32::try_from(word_doc.len() / 512).unwrap_or(0);
    let base = u32::try_from(text_base).unwrap_or(0);
    let page = build_chpx_page(base, runs);
    word_doc.extend_from_slice(&page);
    append_plc_bte(
        table,
        base + runs.first().map_or(0, |r| r.rel_start),
        base + runs.last().map_or(0, |r| r.rel_end),
        pn,
    )
}

fn build_chpx_page(base: u32, runs: &[ChpxSpec]) -> [u8; 512] {
    let mut page = [0u8; 512];
    let crun = runs.len();
    let mut heap = 511usize;
    for (i, run) in runs.iter().enumerate() {
        put_u32(&mut page, i * 4, base + run.rel_start);
        let rgb_pos = (crun + 1) * 4 + i;
        if !run.grpprl.is_empty() {
            let need = (1 + run.grpprl.len() + 1) & !1;
            heap = heap.saturating_sub(need) & !1;
            put_u8(&mut page, heap, u8::try_from(run.grpprl.len()).unwrap_or(0));
            put_slice(&mut page, heap + 1, &run.grpprl);
            put_u8(&mut page, rgb_pos, u8::try_from(heap / 2).unwrap_or(0));
        }
    }
    let last_end = runs.last().map_or(0, |r| r.rel_end);
    put_u32(&mut page, crun * 4, base + last_end);
    put_u8(&mut page, 511, u8::try_from(crun).unwrap_or(0));
    page
}

fn write_papx_fkp(
    word_doc: &mut Vec<u8>,
    table: &mut Vec<u8>,
    text_base: usize,
    runs: &[PapxSpec],
) -> (u32, u32) {
    if runs.is_empty() {
        return (0, 0);
    }
    pad_to(word_doc, 512);
    let pn = u32::try_from(word_doc.len() / 512).unwrap_or(0);
    let base = u32::try_from(text_base).unwrap_or(0);
    let page = build_papx_page(base, runs);
    word_doc.extend_from_slice(&page);
    append_plc_bte(
        table,
        base + runs.first().map_or(0, |r| r.rel_start),
        base + runs.last().map_or(0, |r| r.rel_end),
        pn,
    )
}

fn build_papx_page(base: u32, runs: &[PapxSpec]) -> [u8; 512] {
    let mut page = [0u8; 512];
    let cpara = runs.len();
    let mut heap = 511usize;
    for (i, run) in runs.iter().enumerate() {
        put_u32(&mut page, i * 4, base + run.rel_start);
        let bx_pos = (cpara + 1) * 4 + i * 13;
        let mut body = Vec::with_capacity(2 + run.grpprl.len());
        body.extend_from_slice(&run.istd.to_le_bytes());
        body.extend_from_slice(&run.grpprl);
        if !body.len().is_multiple_of(2) {
            body.push(0);
        }
        heap = heap.saturating_sub(2 + body.len()) & !1;
        put_u8(&mut page, heap, 0);
        put_u8(
            &mut page,
            heap + 1,
            u8::try_from(body.len() / 2).unwrap_or(0),
        );
        put_slice(&mut page, heap + 2, &body);
        put_u8(&mut page, bx_pos, u8::try_from(heap / 2).unwrap_or(0));
    }
    let last_end = runs.last().map_or(0, |r| r.rel_end);
    put_u32(&mut page, cpara * 4, base + last_end);
    put_u8(&mut page, 511, u8::try_from(cpara).unwrap_or(0));
    page
}

fn append_plc_bte(table: &mut Vec<u8>, first_fc: u32, last_fc: u32, pn: u32) -> (u32, u32) {
    let fc = u32::try_from(table.len()).unwrap_or(0);
    table.extend_from_slice(&first_fc.to_le_bytes());
    table.extend_from_slice(&last_fc.to_le_bytes());
    table.extend_from_slice(&pn.to_le_bytes());
    (fc, 12)
}

fn write_sections(
    word_doc: &mut Vec<u8>,
    table: &mut Vec<u8>,
    sections: &[SectionSpec],
) -> (u32, u32) {
    if sections.is_empty() {
        return (0, 0);
    }
    let mut sepx_offsets = Vec::with_capacity(sections.len());
    for s in sections {
        if s.grpprl.is_empty() {
            sepx_offsets.push(-1i32);
        } else {
            let off = i32::try_from(word_doc.len()).unwrap_or(-1);
            let cb = u16::try_from(s.grpprl.len()).unwrap_or(0);
            word_doc.extend_from_slice(&cb.to_le_bytes());
            word_doc.extend_from_slice(&s.grpprl);
            sepx_offsets.push(off);
        }
    }
    let start = u32::try_from(table.len()).unwrap_or(0);
    table.extend_from_slice(&0u32.to_le_bytes());
    for s in sections {
        table.extend_from_slice(&s.cp_end.to_le_bytes());
    }
    for off in sepx_offsets {
        table.extend_from_slice(&0u16.to_le_bytes());
        table.extend_from_slice(&off.to_le_bytes());
        table.extend_from_slice(&0u16.to_le_bytes());
        table.extend_from_slice(&0u32.to_le_bytes());
    }
    let lcb = u32::try_from(table.len()).unwrap_or(0) - start;
    (start, lcb)
}

fn write_sttbf_ffn(table: &mut Vec<u8>, fonts: &[String]) -> (u32, u32) {
    if fonts.is_empty() {
        return (0, 0);
    }
    let start = u32::try_from(table.len()).unwrap_or(0);
    let c_data = u16::try_from(fonts.len()).unwrap_or(0);
    table.extend_from_slice(&c_data.to_le_bytes());
    table.extend_from_slice(&0u16.to_le_bytes());
    for name in fonts {
        let mut body = vec![0u8; 39];
        put_u8(&mut body, 0, 0x10);
        for u in name.encode_utf16().chain(std::iter::once(0)) {
            body.extend_from_slice(&u.to_le_bytes());
        }
        table.push(u8::try_from(body.len()).unwrap_or(0));
        table.extend_from_slice(&body);
    }
    let lcb = u32::try_from(table.len()).unwrap_or(0) - start;
    (start, lcb)
}

fn write_stsh(table: &mut Vec<u8>, styles: &[StyleSpec]) -> (u32, u32) {
    if styles.is_empty() {
        return (0, 0);
    }
    let start = u32::try_from(table.len()).unwrap_or(0);
    let mut stshi = vec![0u8; 18];
    put_u16(&mut stshi, 0, u16::try_from(styles.len()).unwrap_or(0));
    put_u16(&mut stshi, 2, 10);
    table.extend_from_slice(&u16::try_from(stshi.len()).unwrap_or(18).to_le_bytes());
    table.extend_from_slice(&stshi);

    for (idx, s) in styles.iter().enumerate() {
        let istd = u16::try_from(idx).unwrap_or(0);
        let std_buf = encode_std(istd, s);
        table.extend_from_slice(&u16::try_from(std_buf.len()).unwrap_or(0).to_le_bytes());
        table.extend_from_slice(&std_buf);
    }

    let lcb = u32::try_from(table.len()).unwrap_or(0) - start;
    (start, lcb)
}

fn encode_std(istd: u16, s: &StyleSpec) -> Vec<u8> {
    let mut std_buf = vec![0u8; 10];
    let stk = if s.is_paragraph { 1u16 } else { 2u16 };
    let base = s.based_on.unwrap_or(0x0FFF) & 0x0FFF;
    let next = s.next.unwrap_or(0x0FFF) & 0x0FFF;
    let cupx = if s.is_paragraph { 2u16 } else { 1u16 };
    put_u16(&mut std_buf, 0, istd & 0x0FFF);
    put_u16(&mut std_buf, 2, stk | (base << 4));
    put_u16(&mut std_buf, 4, cupx | (next << 4));

    let units: Vec<u16> = s.name.encode_utf16().collect();
    std_buf.extend_from_slice(&u16::try_from(units.len()).unwrap_or(0).to_le_bytes());
    for u in units {
        std_buf.extend_from_slice(&u.to_le_bytes());
    }
    std_buf.extend_from_slice(&0u16.to_le_bytes());

    if s.is_paragraph {
        let mut papx = Vec::with_capacity(2 + s.papx.len());
        papx.extend_from_slice(&istd.to_le_bytes());
        papx.extend_from_slice(&s.papx);
        append_upx(&mut std_buf, &papx);
    }
    append_upx(&mut std_buf, &s.chpx);
    std_buf
}

fn append_upx(dst: &mut Vec<u8>, body: &[u8]) {
    dst.extend_from_slice(&u16::try_from(body.len()).unwrap_or(0).to_le_bytes());
    dst.extend_from_slice(body);
    if !body.len().is_multiple_of(2) {
        dst.push(0);
    }
}

fn pad_to(buf: &mut Vec<u8>, align: usize) {
    let rem = buf.len() % align;
    if rem != 0 {
        buf.resize(buf.len() + (align - rem), 0);
    }
}

fn put_u8(buf: &mut [u8], off: usize, val: u8) {
    if let Some(slot) = buf.get_mut(off) {
        *slot = val;
    }
}

fn put_u16(buf: &mut [u8], off: usize, val: u16) {
    let [lo, hi] = val.to_le_bytes();
    put_u8(buf, off, lo);
    put_u8(buf, off + 1, hi);
}

fn put_u32(buf: &mut [u8], off: usize, val: u32) {
    put_slice(buf, off, &val.to_le_bytes());
}

fn put_slice(buf: &mut [u8], off: usize, src: &[u8]) {
    if let Some(dst) = buf.get_mut(off..off + src.len()) {
        dst.copy_from_slice(src);
    }
}

/// Encodes a single `[MS-ODRAW]` 8-byte record header + payload.
#[must_use]
pub fn odraw_record(ver: u16, inst: u16, rec_type: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(&((inst << 4) | (ver & 0x0F)).to_le_bytes());
    out.extend_from_slice(&rec_type.to_le_bytes());
    out.extend_from_slice(&u32::try_from(payload.len()).unwrap_or(0).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// Encodes an `[MS-ODRAW]` single-UID bitmap blip record (PNG, JPEG, DIB, or GIF).
#[must_use]
pub fn build_bitmap_blip(rec_type: u16, inst: u16, raw: &[u8]) -> Vec<u8> {
    let mut payload = vec![0u8; 17];
    if let Some(tag) = payload.get_mut(16) {
        *tag = 0xFF;
    }
    payload.extend_from_slice(raw);
    odraw_record(0, inst, rec_type, &payload)
}

/// Encodes a minimal `[MS-DOC]` `PICF` record wrapping an inline ODRAW blip.
#[must_use]
pub fn build_picf(dxa: u16, dya: u16, blip_rec: &[u8]) -> Vec<u8> {
    let sp_rec = odraw_record(0x0F, 0, 0xF004, &[]);
    let total = 68 + sp_rec.len() + blip_rec.len();
    let mut picf = vec![0u8; 68];
    put_slice(
        &mut picf,
        0,
        &i32::try_from(total).unwrap_or(68).to_le_bytes(),
    );
    put_u16(&mut picf, 4, 68);
    put_u16(&mut picf, 6, 0x0064); // MM_SHAPE
    put_u16(&mut picf, 28, dxa);
    put_u16(&mut picf, 30, dya);
    put_u16(&mut picf, 32, 1000);
    put_u16(&mut picf, 34, 1000);
    picf.extend_from_slice(&sp_rec);
    picf.extend_from_slice(blip_rec);
    picf
}

/// Encodes `sprmCFSpec = 1` + `sprmCPicLocation = pic_loc` for an inline `0x01` picture run.
#[must_use]
pub fn chpx_inline_pic(pic_loc: u32) -> Vec<u8> {
    let mut out = vec![0x55, 0x08, 1];
    out.extend_from_slice(&0x6A03u16.to_le_bytes());
    out.extend_from_slice(&pic_loc.to_le_bytes());
    out
}

/// Encodes an `[MS-ODRAW]` `OfficeArtSpContainer` with `FSP` and `FOPT` property pairs.
#[must_use]
pub fn build_sp_container(spid: u32, shape_type: u16, fopt_props: &[(u16, u32)]) -> Vec<u8> {
    let mut fsp = Vec::with_capacity(8);
    fsp.extend_from_slice(&spid.to_le_bytes());
    fsp.extend_from_slice(&0x0000_0A00u32.to_le_bytes());
    let mut body = odraw_record(2, shape_type, 0xF00A, &fsp);

    let mut fopt = Vec::with_capacity(fopt_props.len() * 6);
    for &(pid, val) in fopt_props {
        fopt.extend_from_slice(&pid.to_le_bytes());
        fopt.extend_from_slice(&val.to_le_bytes());
    }
    let count = u16::try_from(fopt_props.len()).unwrap_or(0);
    body.extend_from_slice(&odraw_record(3, count, 0xF00B, &fopt));
    odraw_record(0x0F, 0, 0xF004, &body)
}

/// Encodes a 26-byte `[MS-DOC]` `FSPA` floating-shape anchor record.
#[must_use]
pub fn build_fspa(spid: u32, rect: (i32, i32, i32, i32), flags: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(26);
    out.extend_from_slice(&spid.to_le_bytes());
    out.extend_from_slice(&rect.0.to_le_bytes());
    out.extend_from_slice(&rect.1.to_le_bytes());
    out.extend_from_slice(&rect.2.to_le_bytes());
    out.extend_from_slice(&rect.3.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out
}

/// Encodes an `[MS-DOC]` `PLC` table (`cps` followed by fixed-size `records`).
#[must_use]
pub fn build_plc(cps: &[u32], records: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for &cp in cps {
        out.extend_from_slice(&cp.to_le_bytes());
    }
    for r in records {
        out.extend_from_slice(r);
    }
    out
}

/// Generates a valid 1x1 RGB PNG image of the given `[r, g, b]` color using `flate2`.
#[must_use]
pub fn build_tiny_png(rgb: [u8; 3]) -> Vec<u8> {
    use std::io::Write as _;

    use flate2::write::ZlibEncoder;
    use flate2::{Compression, Crc};

    fn chunk(dst: &mut Vec<u8>, tag: [u8; 4], body: &[u8]) {
        dst.extend_from_slice(&u32::try_from(body.len()).unwrap_or(0).to_be_bytes());
        let start = dst.len();
        dst.extend_from_slice(&tag);
        dst.extend_from_slice(body);
        let mut crc = Crc::new();
        crc.update(dst.get(start..).unwrap_or_default());
        dst.extend_from_slice(&crc.sum().to_be_bytes());
    }

    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&1u32.to_be_bytes());
    ihdr.extend_from_slice(&1u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut png, *b"IHDR", &ihdr);

    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    let _ = enc.write_all(&[0, rgb[0], rgb[1], rgb[2]]);
    let idat = enc.finish().unwrap_or_default();
    chunk(&mut png, *b"IDAT", &idat);
    chunk(&mut png, *b"IEND", &[]);
    png
}
