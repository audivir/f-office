//! Streaming PDF object writer that flushes each indirect object directly to an `io::Write`
//! sink while tracking only per-object byte offsets for the trailing cross-reference table.

use std::io::{self, Write};

use flate2::Compression;
use flate2::write::ZlibEncoder;
use pdf_writer::{Chunk, Name, Ref, TextStr};

use crate::Error;

/// Header bytes for PDF 1.7 with binary comment marker.
const PDF_HEADER: &[u8] = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n";

/// What the `/Catalog` names: the page tree, and the outline, the language of the text and the
/// structure tree root when the PDF has them.
pub(crate) struct CatalogEntries<'a> {
    pub(crate) pages: Ref,
    pub(crate) outlines: Option<Ref>,
    pub(crate) lang: Option<&'a str>,
    /// The structure tree root; a PDF that has one is marked as a tagged PDF (`/MarkInfo`).
    pub(crate) struct_tree_root: Option<Ref>,
}

/// Streams PDF indirect objects directly to `W`, keeping only a compact offset table in RAM.
pub(crate) struct StreamPdf<'w, W: Write> {
    writer: &'w mut W,
    offset: u64,
    next_id: i32,
    offsets: Vec<Option<u64>>,
}

impl<'w, W: Write> StreamPdf<'w, W> {
    /// Starts a new PDF 1.7 stream by writing the file header.
    pub(crate) fn start(writer: &'w mut W) -> Result<Self, Error> {
        writer.write_all(PDF_HEADER).map_err(|e| write_err(&e))?;
        Ok(Self {
            writer,
            offset: PDF_HEADER.len() as u64,
            next_id: 1,
            offsets: vec![None],
        })
    }

    /// Allocates a fresh indirect object reference.
    pub(crate) fn alloc(&mut self) -> Ref {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.offsets.push(None);
        Ref::new(id)
    }

    /// Writes a single-object `Chunk` (starting at byte 0 for object `id`) directly to the sink
    /// and records its byte offset for the trailing cross-reference table.
    pub(crate) fn emit(&mut self, id: Ref, chunk: &Chunk) -> Result<(), Error> {
        let bytes = chunk.as_bytes();
        let slot =
            usize::try_from(id.get()).map_err(|_| Error::Write("object id overflow".into()))?;
        if let Some(entry) = self.offsets.get_mut(slot) {
            *entry = Some(self.offset);
        }
        self.writer.write_all(bytes).map_err(|e| write_err(&e))?;
        self.offset = self.offset.saturating_add(bytes.len() as u64);
        Ok(())
    }

    /// Finishes the PDF by writing the `/Catalog`, cross-reference table, and trailer.
    pub(crate) fn finish(mut self, entries: &CatalogEntries<'_>) -> Result<(), Error> {
        let catalog_ref = self.alloc();
        let mut chunk = Chunk::new();
        {
            let mut catalog = chunk.indirect(catalog_ref).dict();
            catalog
                .pair(Name(b"Type"), Name(b"Catalog"))
                .pair(Name(b"Pages"), entries.pages);
            if let Some(outlines) = entries.outlines {
                catalog.pair(Name(b"Outlines"), outlines);
            }
            if let Some(lang) = entries.lang {
                catalog.pair(Name(b"Lang"), TextStr(lang));
            }
            if let Some(root) = entries.struct_tree_root {
                catalog.pair(Name(b"StructTreeRoot"), root);
                catalog
                    .insert(Name(b"MarkInfo"))
                    .dict()
                    .pair(Name(b"Marked"), true);
            }
        }
        self.emit(catalog_ref, &chunk)?;

        let xref_offset = self.offset;
        let count = self.offsets.len();
        write!(self.writer, "xref\n0 {count}\n0000000000 65535 f \n").map_err(|e| write_err(&e))?;
        for entry in self.offsets.iter().skip(1) {
            match entry {
                Some(pos) => {
                    writeln!(self.writer, "{pos:010} 00000 n ").map_err(|e| write_err(&e))?;
                }
                None => writeln!(self.writer, "0000000000 65535 f ").map_err(|e| write_err(&e))?,
            }
        }
        write!(
            self.writer,
            "trailer\n<< /Size {count} /Root {} 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
            catalog_ref.get()
        )
        .map_err(|e| write_err(&e))?;
        self.writer.flush().map_err(|e| write_err(&e))?;
        Ok(())
    }
}

/// Compresses `bytes` using zlib (`FlateDecode`).
pub(crate) fn deflate(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).map_err(|e| write_err(&e))?;
    encoder.finish().map_err(|e| write_err(&e))
}

/// Maps an I/O error into [`Error::Write`].
fn write_err(err: &io::Error) -> Error {
    Error::Write(err.to_string())
}
