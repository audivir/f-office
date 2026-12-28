//! Loading font files by their paths, for native builds.
//!
//! [`FontDb::add_files`] reads of each file only what the faces' descriptions need: the start
//! of the file that holds its table directories, and the tables that
//! [`FaceDescription::read`] reads. It keeps the file's length and modification time, and the
//! file's bytes load at the first choice of one of its faces ([`FontDb::load`]).

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use skrifa::Tag;
use skrifa::font::{Blob, Font};
use skrifa::raw::{CollectionRef, FontRef, MinByteRange, ReadError, TableDirectory};

use crate::face::FaceDescription;
use crate::file::{FaceOrigin, FaceSource, FileNotRead, LoadedFile, NotReadCause};
use crate::{FontDb, FontError, FontId};

/// File extensions of OpenType fonts and font collections.
const EXTENSIONS: [&str; 4] = ["ttf", "otf", "ttc", "otc"];

/// The tables that a face's description reads ([`FaceDescription::read`]).
const DESCRIPTION_TABLES: [Tag; 6] = [
    Tag::new(b"head"),
    Tag::new(b"hhea"),
    Tag::new(b"hmtx"),
    Tag::new(b"OS/2"),
    Tag::new(b"post"),
    Tag::new(b"name"),
];

/// The tag of the character map table, which [`FolderFile::charmap_font`] reads alone while a
/// file's bytes have not loaded.
const CMAP: Tag = Tag::new(b"cmap");
/// Table tags whose non-empty presence marks a face as carrying OpenType color glyphs.
const COLOR_TABLES: [Tag; 3] = [Tag::new(b"COLR"), Tag::new(b"CBDT"), Tag::new(b"sbix")];

/// The first four bytes of a font collection.
const COLLECTION_TAG: &[u8] = b"ttcf";

/// The bytes of a file's start that are read first, and the fewest bytes that are read when the
/// parse of its table directories needs more.
const FIRST_READ: u64 = 4096;

impl FontDb {
    /// Adds the fonts of the files `files`, in the order given, and returns the new IDs.
    ///
    /// The faces take their IDs in the order of `files`, and so does the choice between two
    /// faces of equal style: the face query keeps the first ([`FontDb::query`]). The order is
    /// the caller's, the order of its font sources, and never the files' names. Each file must
    /// be a font file ([`is_font_file`]) that holds fonts that [`FontDb::add_font`] would take
    /// from its bytes. Of each file, only the table directories and the tables of the faces'
    /// names, style and metrics are read here, and the bytes at the first choice of one of its
    /// faces ([`FontDb::load`]). This helper exists only in native builds.
    ///
    /// # Errors
    ///
    /// Returns the first file that is not added, with the cause: a file that is not a font
    /// file, one whose bytes are not fonts that the database takes, or one that cannot be read
    /// (a font file not added). The files before it stay added, and the files
    /// after it are not read.
    pub fn add_files(&mut self, files: &[PathBuf]) -> Result<Vec<FontId>, FileNotAdded> {
        let mut ids = Vec::new();
        for path in files {
            let not_added = |cause| FileNotAdded {
                path: path.clone(),
                cause,
            };
            if !is_font_file(path) {
                return Err(not_added(NotAddedCause::NotAFontFile));
            }
            let (file, descriptions) = read_descriptions(path.clone())
                .map_err(|error| not_added(NotAddedCause::Unreadable(error)))?
                .map_err(|error| not_added(NotAddedCause::Font(error)))?;
            let added = self
                .add_faces(FaceSource::Folder(file), descriptions, FaceOrigin::Caller)
                .map_err(|error| not_added(NotAddedCause::Font(error)))?;
            ids.extend(added);
        }
        Ok(ids)
    }
}

/// A file that [`FontDb::add_files`] was given and did not add (a font file not added).
#[derive(Debug)]
#[non_exhaustive]
pub struct FileNotAdded {
    /// The file's path, as the caller gave it.
    pub path: PathBuf,
    /// Why the file was not added.
    pub cause: NotAddedCause,
}

/// Why [`FontDb::add_files`] did not add a file.
#[derive(Debug)]
#[non_exhaustive]
pub enum NotAddedCause {
    /// The file's extension is not one of a font file ([`is_font_file`]).
    NotAFontFile,
    /// The file's bytes are not fonts that the database takes, as [`FontDb::add_font`] would
    /// say of them.
    Font(FontError),
    /// The file could not be opened or read.
    Unreadable(io::Error),
}

impl fmt::Display for FileNotAdded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.path.display();
        match &self.cause {
            NotAddedCause::NotAFontFile => write!(
                f,
                "{path} is not a font file: its extension is not ttf, otf, ttc or otc"
            ),
            NotAddedCause::Font(error) => write!(f, "{path} is not added: {error}"),
            NotAddedCause::Unreadable(error) => write!(f, "{path} cannot be read: {error}"),
        }
    }
}

impl std::error::Error for FileNotAdded {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.cause {
            NotAddedCause::NotAFontFile => None,
            NotAddedCause::Font(error) => Some(error),
            NotAddedCause::Unreadable(error) => Some(error),
        }
    }
}

impl From<FileNotAdded> for io::Error {
    /// An I/O error of the file's own kind when it could not be read, and of the kind
    /// `InvalidData` otherwise, whose message names the file.
    fn from(not_added: FileNotAdded) -> Self {
        let kind = match &not_added.cause {
            NotAddedCause::Unreadable(error) => error.kind(),
            NotAddedCause::NotAFontFile | NotAddedCause::Font(_) => io::ErrorKind::InvalidData,
        };
        Self::new(kind, not_added)
    }
}

/// Whether `path` has the extension of a font file: `ttf`, `otf`, `ttc` or `otc`, in any case.
/// [`FontDb::add_files`] takes only such files.
#[must_use]
pub fn is_font_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(extension))
        })
}

/// A font file of a folder, whose bytes load at the first call of [`FolderFile::load`].
pub(crate) struct FolderFile {
    path: PathBuf,
    /// The file's name, which a warning shows in place of its whole path.
    name: String,
    /// The file's length and modification time when its folder was read.
    stamp: Stamp,
    /// The number of faces in the file.
    faces: u32,
    /// The offset and length of each face's `cmap` table in the file, in the file's order, or
    /// `None` for a face without one that lies within the file.
    cmaps: Box<[Option<(u32, u32)>]>,
    /// The font of each face's `cmap` table alone, read at the first call of
    /// [`FolderFile::charmap_font`] for the face while the file's bytes have not loaded.
    charmaps: Box<[OnceLock<Option<Font>>]>,
    /// The result of the first load, which every later call gives.
    loaded: OnceLock<Result<LoadedFile, NotReadCause>>,
}

impl FolderFile {
    /// The loaded file, which loads at the first call.
    ///
    /// # Errors
    ///
    /// Returns the file's name and the cause when the file did not load.
    pub(crate) fn load(&self) -> Result<&LoadedFile, FileNotRead> {
        self.loaded().map_err(|cause| FileNotRead {
            file: self.name.clone(),
            cause,
        })
    }

    /// The loaded file, which loads at the first call, or why it did not load.
    pub(crate) fn loaded(&self) -> Result<&LoadedFile, NotReadCause> {
        self.loaded
            .get_or_init(|| self.read())
            .as_ref()
            .map_err(|cause| *cause)
    }

    /// The loaded file only if it is already in memory, never triggering a disk read.
    pub(crate) fn already_loaded(&self) -> Option<&LoadedFile> {
        self.loaded.get().and_then(|res| res.as_ref().ok())
    }

    /// The font that the character map of the face `index` reads from: the face's font when the
    /// file's bytes have loaded, and otherwise a font of the face's `cmap` table alone, read from
    /// the file at the first call, or `None` when that table does not read.
    pub(crate) fn charmap_font(&self, index: u32) -> Option<&Font> {
        let index = usize::try_from(index).ok()?;
        if let Some(Ok(file)) = self.loaded.get() {
            return file.fonts.get(index);
        }
        self.charmaps
            .get(index)?
            .get_or_init(|| self.read_cmap(index))
            .as_ref()
    }

    /// A font of the `cmap` table of the face `index` alone, read from the file when its length
    /// and modification time are still the ones of its stamp.
    fn read_cmap(&self, index: usize) -> Option<Font> {
        let (offset, length) = (*self.cmaps.get(index)?)?;
        let mut file = File::open(&self.path).ok()?;
        if Stamp::of(&file).ok()? != self.stamp {
            return None;
        }
        file.seek(SeekFrom::Start(u64::from(offset))).ok()?;
        let mut bytes = Vec::with_capacity(usize::try_from(length).unwrap_or(0));
        (&mut file)
            .take(u64::from(length))
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() != usize::try_from(length).ok()? {
            return None;
        }
        let blob = Blob::from(bytes);
        let source: Arc<dyn Fn(Tag) -> Option<Blob> + Send + Sync> =
            Arc::new(move |tag| (tag == CMAP).then(|| blob.clone()));
        Font::new(source, 0)
    }

    /// Reads the file's bytes, when its length and modification time are still the ones of its
    /// stamp, and the font of each of its faces.
    fn read(&self) -> Result<LoadedFile, NotReadCause> {
        let unreadable = |error: io::Error| NotReadCause::Unreadable(error.kind());
        let mut file = File::open(&self.path).map_err(unreadable)?;
        if Stamp::of(&file).map_err(unreadable)? != self.stamp {
            return Err(NotReadCause::Changed);
        }
        let mut bytes = Vec::with_capacity(usize::try_from(self.stamp.len).unwrap_or(0));
        file.read_to_end(&mut bytes).map_err(unreadable)?;
        if u64::try_from(bytes.len()).ok() != Some(self.stamp.len) {
            return Err(NotReadCause::Changed);
        }
        let data: Arc<[u8]> = bytes.into();
        let fonts = (0..self.faces)
            .map(|index| Font::new(Blob::Shared(Arc::new(Arc::clone(&data))), index))
            .collect::<Option<Vec<_>>>()
            .ok_or(NotReadCause::Changed)?;
        Ok(LoadedFile::new(data.into(), fonts))
    }
}

/// The length and modification time of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

impl Stamp {
    fn of(file: &File) -> io::Result<Self> {
        let metadata = file.metadata()?;
        Ok(Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

/// The font file at `path` with the description of each of its faces, in the file's order, or
/// the error of [`FontDb::add_font`] when it would reject the file's bytes: the file is not an
/// OpenType font or collection, a face's table directory does not read, or a face lacks a table
/// that its description needs.
fn read_descriptions(
    path: PathBuf,
) -> io::Result<Result<(FolderFile, Vec<FaceDescription>), FontError>> {
    let mut file = File::open(&path)?;
    let stamp = Stamp::of(&file)?;
    let mut start = Start {
        file: &mut file,
        len: stamp.len,
        bytes: Vec::new(),
    };
    let Some(directories) = start.directories()? else {
        return Ok(Err(FontError::NotAFont));
    };
    let mut tables = HashMap::new();
    let mut descriptions = Vec::new();
    let mut cmaps = Vec::new();
    for records in &directories {
        cmaps.push(
            records
                .iter()
                .find(|(tag, ..)| *tag == CMAP)
                .map(|&(_, offset, length)| (offset, length))
                .filter(|&(offset, length)| {
                    offset
                        .checked_add(length)
                        .is_some_and(|end| u64::from(end) <= stamp.len)
                }),
        );
        let has_color = records
            .iter()
            .any(|(tag, _, len)| *len > 0 && COLOR_TABLES.contains(tag));
        let font = start.description_font(records, &mut tables)?;
        match font.as_ref().map(FaceDescription::read) {
            Some(Ok(description)) => descriptions.push(description.with_color(has_color)),
            Some(Err(error)) => return Ok(Err(error)),
            None => return Ok(Err(FontError::NotAFont)),
        }
    }
    let Ok(faces) = u32::try_from(descriptions.len()) else {
        return Ok(Err(FontError::TooManyFaces));
    };
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let file = FolderFile {
        path,
        name,
        stamp,
        faces,
        charmaps: cmaps.iter().map(|_| OnceLock::new()).collect(),
        cmaps: cmaps.into(),
        loaded: OnceLock::new(),
    };
    Ok(Ok((file, descriptions)))
}

/// The table records of a face's table directory: each table's tag, offset and length.
type Records = Vec<(Tag, u32, u32)>;

/// The table records of a face's table directory, or `OutOfBounds` when the bytes end before
/// its last record. `skrifa` reads a directory whose bytes end there as one without records, so
/// the parse must ask for more of the file itself; the whole file gives the same face no tables,
/// which [`FaceDescription::read`] rejects, as this error does.
fn records(directory: &TableDirectory<'_>) -> Result<Records, ReadError> {
    if directory.offset_data().len() < directory.min_byte_range().end {
        return Err(ReadError::OutOfBounds);
    }
    let records = directory.table_records().iter();
    Ok(records
        .map(|record| (record.tag(), record.offset(), record.length()))
        .collect())
}

/// A font file and the bytes of its start that are read so far.
struct Start<'a> {
    file: &'a mut File,
    /// The file's length.
    len: u64,
    bytes: Vec<u8>,
}

impl Start<'_> {
    /// The table records of each face of the file, in the file's order, as `skrifa` reads them
    /// from the whole file when it makes the face's font, or `None` when it would make none: the
    /// file is not an OpenType font or collection, or a face's table directory does not read.
    fn directories(&mut self) -> io::Result<Option<Vec<Records>>> {
        let tag = self.parse(|bytes| {
            bytes
                .get(..4)
                .ok_or(ReadError::OutOfBounds)
                .map(<[u8]>::to_vec)
        })?;
        if tag.ok().as_deref() != Some(COLLECTION_TAG) {
            let face = self.parse(|bytes| records(FontRef::new(bytes)?.table_directory()))?;
            return Ok(face.ok().map(|face| vec![face]));
        }
        let Ok(count) = self.parse(|bytes| CollectionRef::new(bytes).map(|fonts| fonts.len()))?
        else {
            return Ok(None);
        };
        let mut faces = Vec::new();
        for index in 0..count {
            let face = self.parse(|bytes| {
                let font = CollectionRef::new(bytes)?.get(index)?;
                records(font.table_directory())
            })?;
            let Ok(face) = face else {
                return Ok(None);
            };
            faces.push(face);
        }
        Ok(Some(faces))
    }

    /// Parses the bytes read so far with `parse`, and reads more of the file while the parse runs
    /// out of bytes before the end of the file. A parse that reads each value at its place in the
    /// bytes so gives the result that it gives on the whole file.
    fn parse<T>(
        &mut self,
        parse: impl Fn(&[u8]) -> Result<T, ReadError>,
    ) -> io::Result<Result<T, ReadError>> {
        loop {
            let parsed = parse(&self.bytes);
            if !matches!(parsed, Err(ReadError::OutOfBounds)) || !self.read_more()? {
                return Ok(parsed);
            }
        }
    }

    /// Reads as many bytes again as are read so far, at least [`FIRST_READ`] and at most to the
    /// end of the file, and returns whether any came.
    fn read_more(&mut self) -> io::Result<bool> {
        let had = u64::try_from(self.bytes.len()).unwrap_or(u64::MAX);
        let more = had.max(FIRST_READ).min(self.len.saturating_sub(had));
        self.file.seek(SeekFrom::Start(had))?;
        (&mut *self.file).take(more).read_to_end(&mut self.bytes)?;
        Ok(u64::try_from(self.bytes.len()).unwrap_or(u64::MAX) > had)
    }

    /// The font of a face's description: the tables of [`DESCRIPTION_TABLES`] that `records`
    /// list within the file, as `skrifa`'s font of the whole file finds them (the first record
    /// of each tag, and a record at offset 0 as a table at the file's start), and no other
    /// table. `read` keeps each table that is read, by offset and length, for the faces of a
    /// collection that share it.
    fn description_font(
        &mut self,
        records: &Records,
        read: &mut HashMap<(u32, u32), Blob>,
    ) -> io::Result<Option<Font>> {
        let mut tables = Vec::new();
        for tag in DESCRIPTION_TABLES {
            let Some(&(_, offset, length)) = records.iter().find(|(listed, ..)| *listed == tag)
            else {
                continue;
            };
            if offset
                .checked_add(length)
                .is_none_or(|end| u64::from(end) > self.len)
            {
                continue;
            }
            let blob = match read.get(&(offset, length)) {
                Some(blob) => blob.clone(),
                None => self.table(offset, length)?,
            };
            read.insert((offset, length), blob.clone());
            tables.push((tag, blob));
        }
        let source: Arc<dyn Fn(Tag) -> Option<Blob> + Send + Sync> = Arc::new(move |tag| {
            let found = tables.iter().find(|(listed, _)| *listed == tag);
            found.map(|(_, blob)| blob.clone())
        });
        Ok(Font::new(source, 0))
    }

    /// The bytes of the table at `offset` with `length`, which lies within the file.
    fn table(&mut self, offset: u32, length: u32) -> io::Result<Blob> {
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let end = start.saturating_add(usize::try_from(length).unwrap_or(usize::MAX));
        if let Some(bytes) = self.bytes.get(start..end) {
            return Ok(Blob::from(bytes.to_vec()));
        }
        self.file.seek(SeekFrom::Start(u64::from(offset)))?;
        let mut bytes = Vec::with_capacity(usize::try_from(length).unwrap_or(0));
        (&mut *self.file)
            .take(u64::from(length))
            .read_to_end(&mut bytes)?;
        if bytes.len() != usize::try_from(length).unwrap_or(usize::MAX) {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(Blob::from(bytes))
    }
}

#[cfg(test)]
mod tests;
