//! Safe little-endian readers with checked bounds (no unchecked indexing or panics).

use crate::Error;

/// Reads a single byte at `offset`.
pub(crate) fn read_u8(data: &[u8], offset: usize, ctx: &'static str) -> Result<u8, Error> {
    data.get(offset).copied().ok_or(Error::Corrupt(ctx))
}

/// Reads a little-endian `u16` at `offset`.
pub(crate) fn read_u16(data: &[u8], offset: usize, ctx: &'static str) -> Result<u16, Error> {
    let end = offset.checked_add(2).ok_or(Error::Corrupt(ctx))?;
    let bytes: [u8; 2] = data
        .get(offset..end)
        .and_then(|s| s.try_into().ok())
        .ok_or(Error::Corrupt(ctx))?;
    Ok(u16::from_le_bytes(bytes))
}

/// Reads a little-endian `i16` at `offset`.
pub(crate) fn read_i16(data: &[u8], offset: usize, ctx: &'static str) -> Result<i16, Error> {
    read_u16(data, offset, ctx).map(u16::cast_signed)
}

/// Reads a little-endian `u32` at `offset`.
pub(crate) fn read_u32(data: &[u8], offset: usize, ctx: &'static str) -> Result<u32, Error> {
    let end = offset.checked_add(4).ok_or(Error::Corrupt(ctx))?;
    let bytes: [u8; 4] = data
        .get(offset..end)
        .and_then(|s| s.try_into().ok())
        .ok_or(Error::Corrupt(ctx))?;
    Ok(u32::from_le_bytes(bytes))
}

/// Reads a little-endian `i32` at `offset`.
pub(crate) fn read_i32(data: &[u8], offset: usize, ctx: &'static str) -> Result<i32, Error> {
    read_u32(data, offset, ctx).map(u32::cast_signed)
}

/// Reads a little-endian `u64` at `offset`.
pub(crate) fn read_u64(data: &[u8], offset: usize, ctx: &'static str) -> Result<u64, Error> {
    let end = offset.checked_add(8).ok_or(Error::Corrupt(ctx))?;
    let bytes: [u8; 8] = data
        .get(offset..end)
        .and_then(|s| s.try_into().ok())
        .ok_or(Error::Corrupt(ctx))?;
    Ok(u64::from_le_bytes(bytes))
}

/// Returns a checked subslice `data[offset..offset + len]`.
pub(crate) fn slice<'a>(
    data: &'a [u8],
    offset: usize,
    len: usize,
    ctx: &'static str,
) -> Result<&'a [u8], Error> {
    let end = offset.checked_add(len).ok_or(Error::Corrupt(ctx))?;
    data.get(offset..end).ok_or(Error::Corrupt(ctx))
}

/// Returns how many records of `record_len` bytes fit in `available` bytes, at most `count`.
///
/// A reader reserves this many entries for a count that it reads from the file, so a count
/// larger than its bytes reserves no memory that no record can fill.
pub(crate) fn records_that_fit(count: usize, available: usize, record_len: usize) -> usize {
    count.min(available / record_len.max(1))
}

/// Sets or clears bitmask `bit` in `flags`.
pub(crate) fn set_bit_flag(flags: &mut u8, bit: u8, on: bool) {
    if on {
        *flags |= bit;
    } else {
        *flags &= !bit;
    }
}
