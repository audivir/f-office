//! Pure-Rust `[MS-CFB]` (OLE2 Compound File Binary Format) reader.
//!
//! Supports version 3 (512-byte sectors) and version 4 (4096-byte sectors) compound files,
//! including DIFAT chains, FAT, `MiniFAT`, `MiniStream`, and directory tree traversal with strict
//! bounds and cycle checks.

use std::collections::HashSet;

use crate::Error;
use crate::bytes::{read_u8, read_u16, read_u32, read_u64, slice};

/// The 8-byte OLE2 Compound File Binary signature (`[MS-CFB]` section 2.2).
pub const OLE_SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

const HEADER_SIZE: usize = 512;
const HEADER_DIFAT_OFFSET: usize = 0x4C;
const HEADER_DIFAT_ENTRIES: usize = 109;
const DIR_ENTRY_SIZE: usize = 128;

const MAX_REG_SECT: u32 = 0xFFFF_FFFA;
const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
const FREE_SECT: u32 = 0xFFFF_FFFF;

const OBJ_STREAM: u8 = 2;
const OBJ_ROOT: u8 = 5;

/// Cap extracted stream size at 128 MiB to guard against hostile sector chains.
const MAX_STREAM_BYTES: usize = 128 * 1024 * 1024;
/// Cap total FAT/directory/DIFAT chain hops to guard against giant hostile files.
const MAX_CHAIN_SECTORS: usize = 262_144;

/// Parsed OLE2 Compound File Binary container.
#[derive(Debug)]
pub(crate) struct CompoundFile<'a> {
    raw: &'a [u8],
    sector_size: usize,
    mini_sector_size: usize,
    mini_stream_cutoff: u32,
    fat: Vec<u32>,
    mini_fat: Vec<u32>,
    mini_stream: Vec<u8>,
    entries: Vec<Option<DirEntry>>,
}

/// One parsed `[MS-CFB]` directory entry.
#[derive(Debug)]
struct DirEntry {
    name: String,
    obj_type: u8,
    left_sibling: u32,
    right_sibling: u32,
    child_id: u32,
    start_sector: u32,
    stream_size: u64,
}

/// Parsed `[MS-CFB]` header fields.
struct Header {
    major_version: u16,
    sector_size: usize,
    mini_sector_size: usize,
    mini_stream_cutoff: u32,
    num_fat_sectors: u32,
    first_dir_sector: u32,
    first_mini_fat_sector: u32,
    num_mini_fat_sectors: u32,
    first_difat_sector: u32,
    num_difat_sectors: u32,
}

impl<'a> CompoundFile<'a> {
    /// Parses an OLE2 compound file from `raw`.
    pub(crate) fn parse(raw: &'a [u8]) -> Result<Self, Error> {
        if raw.get(..8) != Some(&OLE_SIGNATURE) {
            return Err(Error::NotCompoundFile);
        }
        if raw.len() < HEADER_SIZE {
            return Err(Error::Corrupt("CFB header truncated"));
        }
        let header = parse_header(raw)?;
        let fat_sectors = read_difat(raw, &header)?;
        let fat = read_fat(raw, &header, &fat_sectors)?;
        let entries = read_directory(raw, &header, &fat)?;
        let mini_fat = read_mini_fat(raw, &header, &fat)?;
        let mini_stream = read_mini_stream(raw, &header, &fat, &entries)?;

        Ok(Self {
            raw,
            sector_size: header.sector_size,
            mini_sector_size: header.mini_sector_size,
            mini_stream_cutoff: header.mini_stream_cutoff,
            fat,
            mini_fat,
            mini_stream,
            entries,
        })
    }

    /// Returns the direct child stream of `Root Entry` named `name`, traversing only the root
    /// storage's red-black sibling tree per `[MS-CFB]` section 2.6 so streams inside embedded
    /// sub-storages (e.g. `ObjectPool`) cannot shadow root streams.
    fn find_root_stream(&self, name: &str) -> Option<&DirEntry> {
        let root = self
            .entries
            .first()
            .and_then(Option::as_ref)
            .filter(|e| e.obj_type == OBJ_ROOT)
            .or_else(|| {
                self.entries
                    .iter()
                    .flatten()
                    .find(|e| e.obj_type == OBJ_ROOT)
            })?;
        let mut stack = Vec::new();
        if root.child_id != FREE_SECT {
            stack.push(root.child_id);
        }
        let mut seen = HashSet::new();
        while let Some(sid) = stack.pop() {
            if !seen.insert(sid) {
                continue;
            }
            let Ok(idx) = usize::try_from(sid) else {
                continue;
            };
            let Some(Some(entry)) = self.entries.get(idx) else {
                continue;
            };
            if entry.obj_type == OBJ_STREAM && entry.name == name {
                return Some(entry);
            }
            if entry.left_sibling != FREE_SECT {
                stack.push(entry.left_sibling);
            }
            if entry.right_sibling != FREE_SECT {
                stack.push(entry.right_sibling);
            }
        }
        None
    }

    /// Returns whether a root-level stream entry with `name` exists in the directory.
    pub(crate) fn has_stream(&self, name: &str) -> bool {
        self.find_root_stream(name).is_some()
    }

    /// Reads the complete bytes of the root-level stream named `name`, or `Ok(None)` if absent.
    pub(crate) fn read_stream(&self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        let Some(entry) = self.find_root_stream(name) else {
            return Ok(None);
        };
        let size = usize::try_from(entry.stream_size)
            .map_err(|_| Error::Corrupt("stream size exceeds addressable memory"))?;
        if size > MAX_STREAM_BYTES {
            return Err(Error::Corrupt("stream exceeds safety size limit"));
        }
        if size == 0 {
            return Ok(Some(Vec::new()));
        }
        if entry.stream_size < u64::from(self.mini_stream_cutoff) {
            let bytes = self.read_mini_chain(entry.start_sector, size)?;
            Ok(Some(bytes))
        } else {
            let bytes = read_sector_chain(
                self.raw,
                self.sector_size,
                &self.fat,
                entry.start_sector,
                Some(size),
            )?;
            Ok(Some(bytes))
        }
    }

    fn read_mini_chain(&self, start: u32, size: usize) -> Result<Vec<u8>, Error> {
        let chain = follow_chain(&self.mini_fat, start)?;
        // The chain's mini sectors hold at most the whole mini stream.
        let mut out = Vec::with_capacity(size.min(self.mini_stream.len()));
        for sector in chain {
            let offset = usize::try_from(sector)
                .ok()
                .and_then(|s| s.checked_mul(self.mini_sector_size))
                .ok_or(Error::Corrupt("mini sector offset overflow"))?;
            let chunk = slice(
                &self.mini_stream,
                offset,
                self.mini_sector_size,
                "mini sector out of bounds",
            )?;
            let remain = size.saturating_sub(out.len());
            let take = remain.min(chunk.len());
            let taken = chunk
                .get(..take)
                .ok_or(Error::Corrupt("mini sector slice error"))?;
            out.extend_from_slice(taken);
            if out.len() >= size {
                break;
            }
        }
        if out.len() < size {
            return Err(Error::Corrupt("mini stream chain shorter than stream size"));
        }
        Ok(out)
    }
}

fn parse_header(raw: &[u8]) -> Result<Header, Error> {
    let major_version = read_u16(raw, 0x1A, "CFB major version")?;
    let byte_order = read_u16(raw, 0x1C, "CFB byte order")?;
    if byte_order != 0xFFFE {
        return Err(Error::Corrupt("invalid CFB byte order marker"));
    }
    let sector_shift = read_u16(raw, 0x1E, "CFB sector shift")?;
    let mini_shift = read_u16(raw, 0x20, "CFB mini sector shift")?;
    let sector_size = match (major_version, sector_shift) {
        (3, 9) => 512,
        (4, 12) => 4096,
        _ => return Err(Error::Corrupt("unsupported CFB version or sector size")),
    };
    if mini_shift != 6 {
        return Err(Error::Corrupt("unsupported CFB mini sector shift"));
    }
    if raw.len() < sector_size {
        return Err(Error::Corrupt("CFB file shorter than one header sector"));
    }
    let num_fat_sectors = read_u32(raw, 0x2C, "CFB FAT sector count")?;
    let first_dir_sector = read_u32(raw, 0x30, "CFB directory start sector")?;
    let mini_stream_cutoff = read_u32(raw, 0x38, "CFB mini stream cutoff")?;
    let first_mini_fat_sector = read_u32(raw, 0x3C, "CFB MiniFAT start sector")?;
    let num_mini_fat_sectors = read_u32(raw, 0x40, "CFB MiniFAT sector count")?;
    let first_difat_sector = read_u32(raw, 0x44, "CFB DIFAT start sector")?;
    let num_difat_sectors = read_u32(raw, 0x48, "CFB DIFAT sector count")?;

    Ok(Header {
        major_version,
        sector_size,
        mini_sector_size: 64,
        mini_stream_cutoff,
        num_fat_sectors,
        first_dir_sector,
        first_mini_fat_sector,
        num_mini_fat_sectors,
        first_difat_sector,
        num_difat_sectors,
    })
}

fn sector_bytes_min(
    raw: &[u8],
    sector_size: usize,
    sector: u32,
    min_needed: usize,
) -> Result<&[u8], Error> {
    let idx = usize::try_from(sector).map_err(|_| Error::Corrupt("sector index overflow"))?;
    let offset = idx
        .checked_add(1)
        .and_then(|n| n.checked_mul(sector_size))
        .ok_or(Error::Corrupt("sector byte offset overflow"))?;
    let avail = raw.len().saturating_sub(offset);
    let required = min_needed.min(sector_size);
    if offset > raw.len() || avail < required {
        return Err(Error::Corrupt("sector out of file bounds"));
    }
    let len = avail.min(sector_size);
    slice(raw, offset, len, "sector out of file bounds")
}

fn sector_bytes(raw: &[u8], sector_size: usize, sector: u32) -> Result<&[u8], Error> {
    sector_bytes_min(raw, sector_size, sector, sector_size)
}

fn read_difat(raw: &[u8], header: &Header) -> Result<Vec<u32>, Error> {
    let mut fat_sectors = Vec::new();
    for i in 0..HEADER_DIFAT_ENTRIES {
        let entry = read_u32(raw, HEADER_DIFAT_OFFSET + i * 4, "header DIFAT entry")?;
        if entry != FREE_SECT && entry <= MAX_REG_SECT {
            fat_sectors.push(entry);
        }
    }
    let entries_per_difat = header.sector_size / 4 - 1;
    let mut cur = header.first_difat_sector;
    let mut seen = HashSet::new();
    for _ in 0..header.num_difat_sectors {
        if cur == END_OF_CHAIN || cur == FREE_SECT {
            break;
        }
        if cur > MAX_REG_SECT || !seen.insert(cur) {
            return Err(Error::Corrupt("invalid or cyclic DIFAT chain"));
        }
        let sec = sector_bytes(raw, header.sector_size, cur)?;
        for i in 0..entries_per_difat {
            let entry = read_u32(sec, i * 4, "DIFAT sector entry")?;
            if entry != FREE_SECT && entry <= MAX_REG_SECT {
                fat_sectors.push(entry);
            }
        }
        cur = read_u32(sec, entries_per_difat * 4, "DIFAT next pointer")?;
    }
    let expected = usize::try_from(header.num_fat_sectors)
        .map_err(|_| Error::Corrupt("FAT sector count overflow"))?;
    if fat_sectors.len() > expected && expected > 0 {
        fat_sectors.truncate(expected);
    }
    Ok(fat_sectors)
}

fn read_fat(raw: &[u8], header: &Header, fat_sectors: &[u32]) -> Result<Vec<u32>, Error> {
    let entries_per_sector = header.sector_size / 4;
    let total = fat_sectors
        .len()
        .checked_mul(entries_per_sector)
        .ok_or(Error::Corrupt("FAT size overflow"))?;
    if total > MAX_CHAIN_SECTORS * 4 {
        return Err(Error::Corrupt("FAT exceeds safety limit"));
    }
    let mut fat = Vec::with_capacity(total);
    for &sec_id in fat_sectors {
        let sec = sector_bytes(raw, header.sector_size, sec_id)?;
        for i in 0..entries_per_sector {
            fat.push(read_u32(sec, i * 4, "FAT entry")?);
        }
    }
    Ok(fat)
}

fn follow_chain(table: &[u32], start: u32) -> Result<Vec<u32>, Error> {
    let mut chain = Vec::new();
    let mut seen = HashSet::new();
    let mut cur = start;
    while cur != END_OF_CHAIN {
        if cur > MAX_REG_SECT {
            return Err(Error::Corrupt("invalid sector number in chain"));
        }
        if !seen.insert(cur) || chain.len() >= MAX_CHAIN_SECTORS {
            return Err(Error::Corrupt("cyclic or oversized sector chain"));
        }
        chain.push(cur);
        let idx = usize::try_from(cur).map_err(|_| Error::Corrupt("sector index overflow"))?;
        cur = *table
            .get(idx)
            .ok_or(Error::Corrupt("sector chain points past FAT"))?;
    }
    Ok(chain)
}

fn read_sector_chain(
    raw: &[u8],
    sector_size: usize,
    fat: &[u32],
    start: u32,
    expected_len: Option<usize>,
) -> Result<Vec<u8>, Error> {
    let chain = follow_chain(fat, start)?;
    let total = expected_len.unwrap_or_else(|| chain.len().saturating_mul(sector_size));
    if total > MAX_STREAM_BYTES {
        return Err(Error::Corrupt("sector chain exceeds safety limit"));
    }
    // The chain's sectors hold at most the whole file.
    let mut out = Vec::with_capacity(total.min(raw.len()));
    for sec_id in chain {
        if let Some(limit) = expected_len {
            let remain = limit.saturating_sub(out.len());
            if remain == 0 {
                break;
            }
            let sec = sector_bytes_min(raw, sector_size, sec_id, remain)?;
            let take = remain.min(sec.len());
            let taken = sec
                .get(..take)
                .ok_or(Error::Corrupt("sector slice error"))?;
            out.extend_from_slice(taken);
            if out.len() >= limit {
                break;
            }
        } else {
            let sec = sector_bytes(raw, sector_size, sec_id)?;
            out.extend_from_slice(sec);
        }
    }
    if let Some(limit) = expected_len
        && out.len() < limit
    {
        return Err(Error::Corrupt("sector chain shorter than stream size"));
    }
    Ok(out)
}

fn read_directory(
    raw: &[u8],
    header: &Header,
    fat: &[u32],
) -> Result<Vec<Option<DirEntry>>, Error> {
    let dir_bytes = read_sector_chain(raw, header.sector_size, fat, header.first_dir_sector, None)?;
    let count = dir_bytes.len() / DIR_ENTRY_SIZE;
    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let entry = slice(
            &dir_bytes,
            i * DIR_ENTRY_SIZE,
            DIR_ENTRY_SIZE,
            "directory entry",
        )?;
        let obj_type = read_u8(entry, 66, "directory object type")?;
        if obj_type == 0 {
            entries.push(None);
            continue;
        }
        let name_len = usize::from(read_u16(entry, 64, "directory name length")?);
        if name_len > 64 || name_len % 2 != 0 {
            return Err(Error::Corrupt("invalid directory entry name length"));
        }
        let name = decode_dir_name(entry, name_len)?;
        let left_sibling = read_u32(entry, 68, "directory left sibling")?;
        let right_sibling = read_u32(entry, 72, "directory right sibling")?;
        let child_id = read_u32(entry, 76, "directory child id")?;
        let start_sector = read_u32(entry, 116, "directory start sector")?;
        let raw_size = read_u64(entry, 120, "directory stream size")?;
        // Per [MS-CFB] section 2.6.1, v3 files ignore the upper 32 bits of stream size.
        let stream_size = if header.major_version == 3 {
            raw_size & 0xFFFF_FFFF
        } else {
            raw_size
        };
        entries.push(Some(DirEntry {
            name,
            obj_type,
            left_sibling,
            right_sibling,
            child_id,
            start_sector,
            stream_size,
        }));
    }
    Ok(entries)
}

fn decode_dir_name(entry: &[u8], byte_len: usize) -> Result<String, Error> {
    let mut units = Vec::with_capacity(byte_len / 2);
    for i in 0..(byte_len / 2) {
        let u = read_u16(entry, i * 2, "directory name UTF-16")?;
        if u == 0 {
            break;
        }
        units.push(u);
    }
    Ok(String::from_utf16_lossy(&units))
}

fn read_mini_fat(raw: &[u8], header: &Header, fat: &[u32]) -> Result<Vec<u32>, Error> {
    if header.num_mini_fat_sectors == 0 || header.first_mini_fat_sector == END_OF_CHAIN {
        return Ok(Vec::new());
    }
    let bytes = read_sector_chain(
        raw,
        header.sector_size,
        fat,
        header.first_mini_fat_sector,
        None,
    )?;
    let count = bytes.len() / 4;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        out.push(read_u32(&bytes, i * 4, "MiniFAT entry")?);
    }
    Ok(out)
}

fn read_mini_stream(
    raw: &[u8],
    header: &Header,
    fat: &[u32],
    entries: &[Option<DirEntry>],
) -> Result<Vec<u8>, Error> {
    let Some(root) = entries.iter().flatten().find(|e| e.obj_type == OBJ_ROOT) else {
        return Ok(Vec::new());
    };
    if root.stream_size == 0 || root.start_sector == END_OF_CHAIN {
        return Ok(Vec::new());
    }
    let size = usize::try_from(root.stream_size)
        .map_err(|_| Error::Corrupt("MiniStream size overflow"))?;
    read_sector_chain(raw, header.sector_size, fat, root.start_sector, Some(size))
}
