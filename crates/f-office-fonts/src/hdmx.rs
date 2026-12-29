//! Glyph widths from the `hdmx` table, as the OpenType specification (`hdmx`) lays it out.

use skrifa::raw::{FontData, TableProvider};
use skrifa::{FontRef, Tag};

use crate::{FontDb, FontId};

impl FontDb {
    /// Returns the width of `glyph` of face `id` in whole pixels that the face's `hdmx` table
    /// lists for `ppem` pixels per em.
    ///
    /// Returns `None` for an unknown face or glyph, a face without the table, or a table that
    /// does not list `ppem`.
    #[must_use]
    pub fn listed_width(&self, id: FontId, glyph: u32, ppem: u16) -> Option<u8> {
        let face = self.face(id)?;
        let font = FontRef::from_index(face.data()?, face.index).ok()?;
        let table = font.data_for_tag(Tag::new(b"hdmx"))?;
        width(table.as_bytes(), usize::try_from(glyph).ok()?, ppem)
    }
}

/// The width of [`FontDb::listed_width`] from the bytes of an `hdmx` table: after the version, the
/// count of the records and their size, each record holds its pixels per em, its largest width
/// and the width of each glyph.
fn width(table: &[u8], glyph: usize, ppem: u16) -> Option<u8> {
    let data = FontData::new(table);
    let count = usize::from(data.read_at::<u16>(2).ok()?);
    let size = usize::try_from(data.read_at::<u32>(4).ok()?).ok()?;
    let mut records = table.get(8..)?.chunks_exact(size.max(2)).take(count);
    let record = records.find(|record| record.first().copied().map(u16::from) == Some(ppem))?;
    record.get(glyph.checked_add(2)?).copied()
}

#[cfg(test)]
mod tests {
    use super::width;

    #[test]
    fn reads_the_width_of_a_glyph_at_a_listed_size() {
        // two records of two glyphs, each padded to 4 bytes.
        let table = [0, 0, 0, 2, 0, 0, 0, 4, 12, 9, 3, 9, 75, 60, 25, 60];
        assert_eq!(width(&table, 1, 75), Some(60));
        assert_eq!(width(&table, 0, 12), Some(3));
        assert_eq!(width(&table, 0, 74), None);
        assert_eq!(width(&table, 2, 75), None);
        assert_eq!(width(&table[..14], 0, 75), None);
        assert_eq!(width(&[0, 0, 0, 1, 0, 0, 0, 0], 0, 75), None);
    }
}
