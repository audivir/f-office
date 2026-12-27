//! The step that each command starts with: read the file from the file store, load the fonts,
//! and open and lay out the document for the target.

use std::path::Path;
use std::sync::Arc;

use f_office::{
    BlockFormats, CommentInfo, Document, FontDatabase, FontNeed, MarkupMode, Options, Page,
    RandomAccessRead, Revision, TextBlock, UnlaidDocument, Warned,
};

use crate::configuration::Layered;
use crate::context::Context;
use crate::failure::{ErrorKind, Failure};
use crate::output::Notes;

/// Reads `file`, loads the fonts of the context and lays the document out for its target, with
/// the warnings of the fonts and of the layout on `notes`.
///
/// # Errors
///
/// When the configuration does not read, the file cannot be read, the fonts do not load, or the
/// document does not open.
pub(crate) fn open(
    file: &Path,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Document, Failure> {
    open_with_markup(file, MarkupMode::NoMarkup, context, notes)
}

/// Reads `file`, loads the fonts of the context and lays the document out for its target under
/// `markup_mode`, with the warnings of the fonts and of the layout on `notes`.
///
/// # Errors
///
/// When the configuration does not read, the file cannot be read, the fonts do not load, or the
/// document does not open.
pub(crate) fn open_with_markup(
    file: &Path,
    markup_mode: MarkupMode,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Document, Failure> {
    let layered = context.layered()?;
    let source = source(file, context)?;
    let fonts = context.fonts(notes)?;
    let opened = lay_out_source(source, fonts, (layered, context), markup_mode)
        .map_err(|error| Failure::of_document(file, &error, layered))?;
    notes.warnings(&opened.warnings);
    Ok(opened.value)
}

/// A document that a call that needs no layout opened: laid out when the host has fonts, as
/// every call of such a host is, else read without the layout.
#[derive(Debug)]
pub(crate) enum Opened {
    /// Laid out with the host's fonts.
    Laid(Box<Document>),
    /// Read without the layout, by a host without fonts.
    Unlaid(UnlaidDocument),
}

impl Opened {
    /// The laid out `document`.
    pub(crate) fn laid(document: Document) -> Self {
        Self::Laid(Box::new(document))
    }

    /// The paragraphs and tables of the body, with pages when it was laid out.
    pub(crate) fn text_blocks(&self) -> &[TextBlock] {
        match self {
            Self::Laid(document) => document.text_blocks(),
            Self::Unlaid(document) => document.text_blocks(),
        }
    }

    /// The tracked revisions, with boxes when it was laid out.
    pub(crate) fn revisions(&self) -> &[Revision] {
        match self {
            Self::Laid(document) => document.revisions(),
            Self::Unlaid(document) => document.revisions(),
        }
    }

    /// The comments, with boxes when it was laid out.
    pub(crate) fn comments(&self) -> &[CommentInfo] {
        match self {
            Self::Laid(document) => document.comments(),
            Self::Unlaid(document) => document.comments(),
        }
    }

    /// The pages, or none when it was not laid out.
    pub(crate) fn pages(&self) -> Option<&[Page]> {
        match self {
            Self::Laid(document) => Some(document.pages()),
            Self::Unlaid(_) => None,
        }
    }

    /// The number of pages, or none when it was not laid out.
    pub(crate) fn page_count(&self) -> Option<usize> {
        self.pages().map(<[Page]>::len)
    }
}

/// Opens `file` under `markup_mode` for a call that needs no layout: laid out when the host has
/// fonts, else read without the layout, with the warnings on `notes`.
///
/// # Errors
///
/// When the configuration does not read, the file cannot be read, the fonts do not load, or the
/// document does not open.
pub(crate) fn open_for_text(
    file: &Path,
    markup_mode: MarkupMode,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Opened, Failure> {
    let layered = context.layered()?;
    let source = source(file, context)?;
    let fonts = context.layout_fonts(notes)?;
    let opened = match fonts {
        Some(fonts) => lay_out_source(source, fonts, (layered, context), markup_mode)
            .map(|laid| laid.map(Opened::laid)),
        None => UnlaidDocument::open_source(source, &options((layered, context), markup_mode))
            .map(|unlaid| unlaid.map(Opened::Unlaid)),
    }
    .map_err(|error| Failure::of_document(file, &error, layered))?;
    notes.warnings(&opened.warnings);
    Ok(opened.value)
}

/// The formatting of the text blocks of `file` (**Block format**), read without the layout:
/// those of the body, the headers and the footers, with their parts and paths.
///
/// # Errors
///
/// When the configuration does not read, the file cannot be read, or the document does not
/// open.
pub(crate) fn block_formats(file: &Path, context: &Context) -> Result<BlockFormats, Failure> {
    let layered = context.layered()?;
    let bytes = read(file, context)?;
    let options = options((layered, context), MarkupMode::NoMarkup);
    f_office::block_formats(&bytes, &options)
        .map_err(|error| Failure::of_document(file, &error, layered))
}

/// The DOCX file `bytes` under `markup_mode`: laid out with `fonts` when the host has them, else
/// read without the layout, with the warnings. The configuration `layered` and the host of
/// `context` give the options of the engine.
///
/// # Errors
///
/// When the document does not open.
pub(crate) fn opened_bytes(
    bytes: &[u8],
    fonts: Option<&FontDatabase>,
    host: (&Layered, &Context),
    markup_mode: MarkupMode,
) -> Result<Warned<Opened>, f_office::Error> {
    let options = options(host, markup_mode);
    match fonts {
        Some(fonts) => Document::open(bytes, fonts, &options).map(|laid| laid.map(Opened::laid)),
        None => UnlaidDocument::open(bytes, &options).map(|unlaid| unlaid.map(Opened::Unlaid)),
    }
}

/// The fonts that the layout of the DOCX file `bytes` looks for, in any markup mode, and that
/// `fonts` lacks, each once: first those that its text asks for, then, when `fonts` has a face
/// of each, those that its layout with `fonts` looks for. The configuration `layered` and the
/// host of `context` give the options of the engine.
///
/// # Errors
///
/// When the document does not open.
pub(crate) fn fonts_lacking(
    bytes: &[u8],
    fonts: &FontDatabase,
    host: (&Layered, &Context),
) -> Result<Vec<FontNeed>, f_office::Error> {
    Document::fonts_lacking(bytes, fonts, &options(host, MarkupMode::NoMarkup))
}

/// The options of the engine for the configuration `layered` under `markup_mode`, with the
/// hyphenation patterns of the host of `context` when it loads its own.
fn options((layered, context): (&Layered, &Context), markup_mode: MarkupMode) -> Options {
    let mut options = Options::default();
    options.configuration = layered.configuration.clone();
    options.markup_mode = markup_mode;
    if let Some(patterns) = context.hyphenation_patterns() {
        options.hyphenation_patterns.clone_from(patterns);
    }
    options
}

/// The failure of `file`, which cannot be read for `error`.
fn unreadable(file: &Path, error: &std::io::Error) -> Failure {
    Failure::new(
        ErrorKind::InputUnreadable,
        format!("{} cannot be read: {error}: check the path", file.display()),
    )
}

/// The file `file` of the context's file store, as a source that a document reads in parts, so
/// that a large file is never all in memory.
///
/// # Errors
///
/// When the file cannot be read or is a folder.
pub(crate) fn source(file: &Path, context: &Context) -> Result<Arc<dyn RandomAccessRead>, Failure> {
    (context.files().source(file)).map_err(|error| unreadable(file, &error))
}

/// The bytes of `file` in the context's file store.
///
/// # Errors
///
/// When the file cannot be read or is a folder.
pub(crate) fn read(file: &Path, context: &Context) -> Result<Vec<u8>, Failure> {
    read_at_most(file, u64::MAX, context)
}

/// The bytes of `file` in the context's file store, but at most one byte more than
/// `limit_bytes`, so that a caller can refuse a larger file.
///
/// # Errors
///
/// When the file cannot be read or is a folder.
pub(crate) fn read_at_most(
    file: &Path,
    limit_bytes: u64,
    context: &Context,
) -> Result<Vec<u8>, Failure> {
    (context.files().read_capped(file, limit_bytes)).map_err(|error| unreadable(file, &error))
}

/// The DOCX file of `source` laid out with `fonts`, the configuration `layered`, the host of
/// `context` and `markup_mode`, read in parts, with the warnings of the layout.
///
/// # Errors
///
/// When the document does not open.
pub(crate) fn lay_out_source(
    source: Arc<dyn RandomAccessRead>,
    fonts: &FontDatabase,
    host: (&Layered, &Context),
    markup_mode: MarkupMode,
) -> Result<Warned<Document>, f_office::Error> {
    Document::open_source(source, fonts, &options(host, markup_mode))
}
