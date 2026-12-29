//! Public API of F-Office.
//!
//! F-Office renders Office Open XML documents the way Microsoft Office does, starting with
//! Word's DOCX format. This crate opens a file and lays it out into a display list, which
//! `f-office-raster` draws as pixels, or writes it as a PDF file. The other `f-office-*` crates
//! are internal and have no stability promise before 1.0.

use std::fmt;

mod blank;
mod block_formats;
pub mod edit;
mod export;
mod fidelity;
mod font_needs;
mod incremental;
mod outline;
pub mod package_check;
mod pdf_nav;
mod pdf_structure;
mod pictures;
mod redline;
mod review;
mod search;
#[cfg(any(test, feature = "development"))]
pub mod suite;
mod unlaid;

pub use blank::{BlankDocument, BlankError, EastAsianDefaults, PageSize, blank_document};
pub use block_formats::block_formats;
pub use fidelity::{
    FidelityLevel, FidelityReport, FontMatchKind, FontStatus, MissingGlyphGroup, Omission,
    OmissionDetail, OmissionKind,
};
pub use font_needs::{FontNeed, font_needs};
pub use incremental::{LayoutContinuation, LayoutProgress, PreparedDocument};
pub use outline::OutlineEntry;
pub use redline::redline;
pub use review::{CommentInfo, MarkupMode, PageBox, Revision, RevisionKind};
pub use search::{MatchBox, SearchOptions, SearchQuery, TextMatch};
pub use unlaid::UnlaidDocument;

#[cfg(any(test, feature = "development"))]
use f_office_docx::PlacedLine;
use f_office_docx::TextMap;
use f_office_fonts::FontDb;
use f_office_opc::Package;

/// The configuration: the setup of Word's machine and the user's choice of fonts, and the types
/// of its keys.
pub use f_office_doc::{Error as DocError, is_ole_compound_file, to_docx as doc_to_docx};
pub use f_office_docx::configuration;
/// Why a target's ID names no target, or the configuration or the target's profile does not
/// read: the error of `Target::from_str` and of [`Error::Configuration`].
pub use f_office_docx::configuration::Error as ConfigurationError;
/// Opt-in Word field formula evaluation (`=`, numeric picture switches, and table grids).
pub use f_office_docx::fields_eval;
/// The editable source of a document and the transactions that edit it.
pub use f_office_docx::transaction;
pub use f_office_docx::{
    ART_PICTURES_BYTE_LIMIT, ART_PICTURES_CLIP_DEPTH_LIMIT, ART_PICTURES_COMMAND_LIMIT,
    ART_PICTURES_REACH_LIMIT, ART_PICTURES_SHAPE_LIMIT, ART_PICTURES_SIZE_LIMIT, Address,
    AddressError, AddressStep, ArtPictures, ArtPicturesError, ArtPicturesFault, CellFrame,
    CellPlace, CheckpointDisabled, Configuration, ContentKind, DateTime, DirtyPage, EditFailure,
    EditableLayoutEngine, EndHyphen, FastPathBailout, HyphenationLanguage, HyphenationLoadError,
    HyphenationPatterns, IncrementalEditUpdate, LineTextEnd, LineTurn, LinkTarget,
    NumberSeparators, NumberSeparatorsError, ParagraphHead, ReflowReason, Region, StoryBookmark,
    StoryLink, StoryNoteReference, StoryParagraph, Target, TextBlock, TextBlockKind, TextCluster,
    TextLine, TextStory,
};
pub use f_office_docx::{
    Alignment, BlockFormat, BlockFormats, BorderLine, BorderSide, BorderStyle, CellFormat,
    DashStyle, Depth, FieldKind, FontLook, FormattedBlock, Gap, HighlightColor, Indent,
    LineSpacing, LineStyle, ListItem, Merge, ParagraphFormat, ParagraphLook, Relief, Spacing,
    Strike, TableFormat, TextSpan, Underline, VerticalAlign,
};
pub use f_office_fonts::FaceStyle;
pub use f_office_fonts::FontDb as FontDatabase;
pub use f_office_opc::{
    CompoundFile, Error as PackageError, Limits, RandomAccessRead, WriteError, XmlLimits,
};
pub use f_office_paint::{DisplayList, ImageFault, ImageFormat, Page};
pub use f_office_units::Length;
pub use f_office_warnings::Name;

/// The warnings of the DOCX layout, which [`Warning::Docx`] holds, and the types of their
/// fields.
pub mod docx {
    pub use f_office_docx::{
        ChartReason, Drawing, DrawingMlFeature, DrawingMlWarning, Feature, FontOutcome, FontRecord,
        GroupTransform, Limit, MetafileRecordType, MetafileWarning, NoteKind, ReadAs, Reason,
        SubstituteLayout, SvgWarning, UnicodeBlock, ValuePlace, Warning,
    };
    pub use f_office_fonts::ShapeFailure;
}

/// The warnings of the PDF writer, which [`Warning::Pdf`] holds.
pub mod pdf {
    pub use f_office_pdf::Warning;
}

// A finished display list, and the document that holds
// it, stay `Send + Sync`.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<DisplayList>();
    shared::<Document>();
};

/// Timing spans of the rendering stages: `open` (the package),
/// `docx` (reading the parts and the layout), `layout` (the layout passes inside `docx`) and
/// `pdf` (writing the PDF file), recorded on a thread that called [`timing::arm`].
#[cfg(feature = "timing")]
pub mod timing {
    pub use f_office_docx::timing::{arm, take};
}

/// Why a document could not be rendered.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The package could not be read.
    Package(f_office_opc::Error),
    /// A legacy Word 97-2003 (`.doc`) binary could not be converted to `.docx`.
    Doc(f_office_doc::Error),
    /// The DOCX content could not be laid out.
    Docx(f_office_docx::Error),
    /// The pages could not be written as PDF.
    Pdf(f_office_pdf::Error),
    /// The configuration or the target's profile does not read.
    Configuration(ConfigurationError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Package(_) => "the package could not be read",
            Self::Doc(_) => "the legacy Word (.doc) file could not be converted to DOCX",
            Self::Docx(_) => "the DOCX content could not be laid out",
            Self::Pdf(_) => "the pages could not be written as PDF",
            Self::Configuration(_) => "the configuration or the target's profile does not read",
        })
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(match self {
            Self::Package(error) => error,
            Self::Doc(error) => error,
            Self::Docx(error) => error,
            Self::Pdf(error) => error,
            Self::Configuration(error) => error,
        })
    }
}

/// What a rendering left out of the file, or drew in another way than the file asks, while it
/// went on with the rest. A warning holds no content of the document, only the names that the
/// file uses to point at a part or a font, cut and with printable characters only ([`Name`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Warning {
    /// A warning of the DOCX layout.
    Docx(docx::Warning),
    /// A warning of the PDF writer.
    Pdf(pdf::Warning),
    /// A picture whose file the target's PDF writer writes again, such as each JPEG file at
    /// its quality, and that keeps its own file because its data does not decode.
    PictureNotWrittenAgain {
        /// The picture's format.
        format: ImageFormat,
    },
    /// An edit changed a package that holds a digital signature, which no longer matches the
    /// changed parts ([`edit::apply`]).
    SignatureBroken,
    /// A removed or replaced element held the reference of a footnote or an endnote, whose note
    /// stays in its part ([`edit::apply`]).
    NoteKept,
    /// A page of the tagged PDF whose content carries no marks, because the layout did not say
    /// what each of its items shows ([`Document::write_pdf`]).
    UntaggedPage {
        /// The page's number, counted from 1.
        page: usize,
    },
}

impl Warning {
    /// The warning's kind, a short name that stays the same across versions and holds no name
    /// of the file, such as `font-substituted`, for a caller that counts warnings or writes them
    /// where the names of the file may not go.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Docx(warning) => warning.kind(),
            Self::Pdf(warning) => warning.kind(),
            Self::PictureNotWrittenAgain { .. } => "picture-not-written-again",
            Self::SignatureBroken => "signature-broken",
            Self::NoteKept => "note-kept",
            Self::UntaggedPage { .. } => "untagged-page",
        }
    }
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Docx(warning) => warning.fmt(f),
            Self::Pdf(warning) => warning.fmt(f),
            Self::PictureNotWrittenAgain { format } => write!(
                f,
                "a picture in {format} format keeps its own file, which the target's PDF writer \
                 writes again: its data does not decode"
            ),
            Self::SignatureBroken => f.write_str(
                "the package holds a digital signature, which the edits break: sign the new file again",
            ),
            Self::NoteKept => f.write_str(
                "a removed block held the reference of a footnote or an endnote, and the note stays in its part: remove it by its part and path if it must go",
            ),
            Self::UntaggedPage { page } => write!(
                f,
                "page {page} of the tagged PDF carries no marks: the layout did not say what each of its items shows"
            ),
        }
    }
}

/// The warnings of a call, each distinct warning once with the number of times it came.
pub type Warnings = f_office_warnings::Warnings<Warning>;

/// The value of a call with its warnings.
pub type Warned<T> = f_office_warnings::Warned<T, Warning>;

/// The error chain of `error`: its own text, then the text of each cause that
/// [`source`](std::error::Error::source) gives, joined by `: `. Each error of F-Office writes only
/// its own text and gives its cause through `source`, so a place that shows an error to a person
/// writes this, so that the cause stays visible.
#[must_use]
pub fn error_chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(next) = cause {
        text.push_str(": ");
        text.push_str(&next.to_string());
        cause = next.source();
    }
    text
}

/// Choices for opening a document that the document itself does not make. Start from
/// [`Options::default`] and set the fields that differ, so that a new field breaks no caller.
/// The default lays out for the default target with its defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Options {
    /// The local date and time that `DATE` and `TIME` fields show, as Word shows the time of
    /// printing. Without it, they show the results stored in the file, so that the same file
    /// always gives the same pages.
    pub now: Option<DateTime>,
    /// The name of the document's file, such as `report.docx`, as Word opened it. A `FILENAME`
    /// field of a header or footer shows it without its extension, as Word for Windows shows
    /// the name of the file that it opened when it prints. Without it, such fields show the
    /// results stored in the file, so that the same file always gives the same pages.
    pub file_name: Option<String>,
    /// The configuration of the pages: the target and the setup of Word's machine, such as the
    /// resolution of the printer that Word lays out for ([`Configuration::of`]).
    pub configuration: Configuration,
    /// The development override of the target profile's values, such as quirk variants,
    /// after the configuration.
    #[cfg(any(test, feature = "development"))]
    pub overrides: f_office_docx::profile::Overrides,
    /// The limits that protect the readers against a hostile file: those of the ZIP file and
    /// those of each XML part. A limit of the ZIP file that the file breaks stops the document
    /// ([`Error::Package`]), with an error that names the limit. An XML part that breaks a limit
    /// does not read, and the part policy decides: the main document part and the package's
    /// relationships stop the document ([`Error::Docx`]), and another part is skipped with a
    /// warning.
    pub limits: Limits,
    /// How tracked changes and comments are displayed during layout (defaults to
    /// [`MarkupMode::NoMarkup`]).
    pub markup_mode: MarkupMode,
    /// The hyphenation patterns of the languages that automatic hyphenation may break, which
    /// the caller owns, as it owns its fonts. The default holds the languages that the build
    /// embeds: English, French and Spanish, and with the feature `extended-hyphenation` the
    /// other languages of [`HyphenationLanguage`]. A caller loads another language into its
    /// own value ([`HyphenationPatterns::load`]); a document that asks for automatic hyphenation
    /// warns of each language that the target hyphenates and whose patterns the value lacks.
    pub hyphenation_patterns: HyphenationPatterns,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            now: None,
            file_name: None,
            configuration: Configuration::of(Target::default()),
            #[cfg(any(test, feature = "development"))]
            overrides: f_office_docx::profile::Overrides::default(),
            limits: Limits::default(),
            markup_mode: MarkupMode::NoMarkup,
            hyphenation_patterns: HyphenationPatterns::embedded(),
        }
    }
}

impl Options {
    /// Options for the plain test device of `f-office-docx`, with the markup drawn, on which the
    /// layout tests count places. The tests give Carlito alone, which draws the text of the
    /// families that their documents ask for.
    #[cfg(test)]
    pub(crate) fn base() -> Self {
        let mut configuration = f_office_docx::profile::testing::configuration();
        configuration
            .fonts
            .installed
            .insert("Carlito".to_owned(), true);
        for family in ["Times New Roman", "Calibri", "Arial", "Aptos"] {
            configuration
                .fonts
                .uses
                .insert(family.to_owned(), "Carlito".to_owned());
        }
        Self {
            configuration,
            overrides: f_office_docx::profile::testing::overrides(),
            markup_mode: MarkupMode::AllMarkup,
            ..Self::default()
        }
    }

    /// The options of the layout: the same choices without the limits, which the package
    /// carries to every reader of its parts.
    fn layout(&self) -> f_office_docx::Options {
        let mut layout = f_office_docx::Options::default();
        layout.now = self.now;
        layout.file_name.clone_from(&self.file_name);
        layout.configuration = self.configuration.clone();
        layout.markup_mode = self.markup_mode;
        layout
            .hyphenation_patterns
            .clone_from(&self.hyphenation_patterns);
        #[cfg(any(test, feature = "development"))]
        {
            layout.overrides = self.overrides.clone();
        }
        layout
    }
}

/// A DOCX file opened and laid out once for a target: its display list, which an output draws or
/// writes, the places of its lines, and the text blocks of its body. It holds no state of the
/// parse or the layout: what the layout left out or drew in another way comes out of
/// [`Document::open`] beside it.
#[derive(Clone, Debug)]
pub struct Document {
    list: DisplayList,
    #[cfg(any(test, feature = "development"))]
    lines: Vec<PlacedLine>,
    #[cfg(any(test, feature = "development"))]
    tables: Vec<f_office_docx::TableColumns>,
    text_blocks: Vec<TextBlock>,
    text_map: TextMap,
    revisions: Vec<Revision>,
    comments: Vec<CommentInfo>,
    page_numbers: Vec<String>,
    bookmark_pages: std::collections::BTreeMap<String, String>,
    fidelity: FidelityReport,
    fonts: FontDb,
    /// The item sources of each page of `list`, in the order of a walk through its items that
    /// goes into each group whose source is [`f_office_docx::ItemSource::Group`], or none where
    /// the layout gave none, as for the pages of a layout that is still running.
    item_sources: Vec<Vec<f_office_docx::ItemSource>>,
    /// The cells of the rows of each table of the body, which the cells of the item sources
    /// name.
    table_cells: Vec<f_office_docx::TableCells>,
    /// The language tags that the item sources and their glyphs name, in the order of their
    /// identifiers.
    languages: Vec<String>,
    /// The figures that the item sources name, in the order of their identifiers.
    figures: Vec<f_office_docx::Figure>,
    /// The document language, as a BCP 47 language tag.
    language: Option<String>,
}

impl Document {
    /// Opens a DOCX file and lays it out into pages for the target of `options`, with the
    /// warnings of what it left out or drew in another way. The layout runs once, here.
    ///
    /// # Errors
    ///
    /// Returns an error when the file is not a readable DOCX package or its content cannot be
    /// laid out, or when the configuration or the target's profile does not read.
    pub fn open(docx: &[u8], fonts: &FontDb, options: &Options) -> Result<Warned<Self>, Error> {
        Self::open_with_art(docx, fonts, &ArtPictures::new(), options)
    }

    /// Opens a DOCX file as [`Document::open`] does, with the pictures of the art page borders
    /// `art`, which the caller adds beside the fonts ([`ArtPictures::add`]). A page border's side
    /// of an art style whose picture `art` lacks is not drawn, with a warning.
    ///
    /// # Errors
    ///
    /// As [`Document::open`].
    pub fn open_with_art(
        docx: &[u8],
        fonts: &FontDb,
        art: &ArtPictures,
        options: &Options,
    ) -> Result<Warned<Self>, Error> {
        Self::open_with((docx, fonts, art), &options.limits, &options.layout())
    }

    /// Opens a DOCX file from disk and lays it out into pages for the target of `options`,
    /// reading only the ZIP central directory and the parts needed for layout without loading
    /// the entire file into memory.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be opened as a DOCX package, its content cannot be
    /// laid out, or the configuration or target profile does not read.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_file(
        path: &std::path::Path,
        fonts: &FontDb,
        options: &Options,
    ) -> Result<Warned<Self>, Error> {
        Self::open_file_with_art(path, fonts, &ArtPictures::new(), options)
    }

    /// Opens a DOCX file from disk as [`Document::open_file`] does, with art page-border
    /// pictures `art`.
    ///
    /// # Errors
    ///
    /// As [`Document::open_file`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_file_with_art(
        path: &std::path::Path,
        fonts: &FontDb,
        art: &ArtPictures,
        options: &Options,
    ) -> Result<Warned<Self>, Error> {
        let opened =
            f_office_docx::timing::span("open", || open_package_file(path, &options.limits))?;
        Self::open_package(
            (&opened.package, fonts, art),
            &opened.layout(options.layout()),
        )
    }

    /// Opens a DOCX package from a caller-provided random-access byte source (such as a browser
    /// `File.slice()` or OPFS sync handle) without copying the whole archive into memory.
    ///
    /// # Errors
    ///
    /// As [`Document::open`].
    pub fn open_source(
        source: std::sync::Arc<dyn RandomAccessRead>,
        fonts: &FontDb,
        options: &Options,
    ) -> Result<Warned<Self>, Error> {
        Self::open_source_with_art(source, fonts, &ArtPictures::new(), options)
    }

    /// Opens a DOCX package from a random-access byte source as [`Document::open_source`] does,
    /// with art page-border pictures `art`.
    ///
    /// # Errors
    ///
    /// As [`Document::open`].
    pub fn open_source_with_art(
        source: std::sync::Arc<dyn RandomAccessRead>,
        fonts: &FontDb,
        art: &ArtPictures,
        options: &Options,
    ) -> Result<Warned<Self>, Error> {
        let opened =
            f_office_docx::timing::span("open", || open_package_source(source, &options.limits))?;
        Self::open_package(
            (&opened.package, fonts, art),
            &opened.layout(options.layout()),
        )
    }

    /// Opens a DOCX or legacy Word 97-2003 `.doc` file within `limits` with its fonts and art
    /// pictures, and lays it out with the layout's own options, as [`Document::open_with_art`]
    /// does.
    fn open_with(
        (docx, fonts, art): (&[u8], &FontDb, &ArtPictures),
        limits: &Limits,
        layout: &f_office_docx::Options,
    ) -> Result<Warned<Self>, Error> {
        let opened = f_office_docx::timing::span("open", || open_package_bytes(docx, limits))?;
        Self::open_package(
            (&opened.package, fonts, art),
            &opened.layout(layout.clone()),
        )
    }

    /// Lays out an already-indexed OPC `package` with `fonts`, `art`, and `layout`.
    fn open_package(
        (package, fonts, art): (&Package, &FontDb, &ArtPictures),
        layout: &f_office_docx::Options,
    ) -> Result<Warned<Self>, Error> {
        let laid_out = f_office_docx::timing::span("docx", || {
            f_office_docx::layout_lines(package, (fonts, art), layout)
        })
        .map_err(|error| match error {
            f_office_docx::Error::Configuration(error) => Error::Configuration(error),
            error => Error::Docx(error),
        })?;
        let (doc, warnings) = incremental::finish_laid_out(laid_out);
        Ok(Warned::new(doc, warnings))
    }

    /// The display list of the pages, the only border between the layout and an output.
    #[must_use]
    pub fn display_list(&self) -> &DisplayList {
        &self.list
    }

    /// Typed rendering fidelity summary derived from layout font records and warnings.
    #[must_use]
    pub fn fidelity(&self) -> &FidelityReport {
        &self.fidelity
    }

    /// Returns the shallow font database snapshot (including any document-embedded fonts) that
    /// laid out this document, so rasterizers and PDF writers always match its `FontId`s.
    #[must_use]
    pub fn fonts(&self) -> &FontDb {
        &self.fonts
    }

    /// The pages in order: the pages of the display list ([`Document::display_list`]).
    #[must_use]
    pub fn pages(&self) -> &[Page] {
        self.list.pages()
    }

    /// The number of pages.
    #[must_use]
    pub fn page_count(&self) -> usize {
        self.pages().len()
    }

    /// The page at `index`, counted from 0, or none past the last page.
    #[must_use]
    pub fn page(&self, index: usize) -> Option<&Page> {
        self.pages().get(index)
    }

    /// The formatted page number text of the page at `index` (counted from 0), respecting section
    /// restarts, page number formats, and chapter prefixes, or none past the last page.
    #[must_use]
    pub fn page_number(&self, index: usize) -> Option<&str> {
        self.page_numbers.get(index).map(String::as_str)
    }

    pub(crate) fn page_numbers(&self) -> &[String] {
        &self.page_numbers
    }

    pub(crate) fn bookmark_pages(&self) -> &std::collections::BTreeMap<String, String> {
        &self.bookmark_pages
    }

    /// The width and the height of the page at `index`, counted from 0, without drawing it, or
    /// none past the last page.
    #[must_use]
    pub fn page_size(&self, index: usize) -> Option<(Length, Length)> {
        self.page(index).map(|page| (page.width(), page.height()))
    }

    /// The paragraphs and tables of the body in the order of the document, each with its
    /// address, which counts from 1, its kind with its style and text, and the indices of the
    /// pages that its lines lie on, which count from 0 as [`Document::page`] does. The pages are
    /// those of this document's layout, so of the configuration that it was opened with
    /// ([`Options::configuration`]): the same file can give other pages for another target.
    /// The paragraphs of a table's cells follow the table. Headers, footers, notes and text
    /// boxes are not text blocks.
    #[must_use]
    pub fn text_blocks(&self) -> &[TextBlock] {
        &self.text_blocks
    }

    /// Tracked revisions collected from the document before layout projection, each with its
    /// revision identifier, kind, author, date, body address, plain text, and laid-out page boxes
    /// where visible.
    #[must_use]
    pub fn revisions(&self) -> &[Revision] {
        &self.revisions
    }

    /// Comments collected from `word/comments.xml`, `word/commentsExtended.xml`, and main-body
    /// comment anchors, including parent thread links, resolution status, and laid-out page boxes.
    #[must_use]
    pub fn comments(&self) -> &[CommentInfo] {
        &self.comments
    }

    /// The text map of the page at `index`, counted from 0 (**Text map**): its lines in reading
    /// order, the header first, then the body, the endnotes, the frames, the text boxes, the
    /// footnotes and the footer.
    /// Each line names its story and its paragraph in [`Document::story_text`], with its range
    /// of the paragraph's text, its line box and its clusters in visual order with their edges
    /// on the page. It is empty past the last page.
    #[must_use]
    pub fn text_map(&self, index: usize) -> Vec<TextLine> {
        self.text_map.page(index)
    }

    /// The text maps of the pages at `indices`, each as [`Document::text_map`] gives it, from
    /// one read of each story on them: a viewer that needs many pages, such as for a search,
    /// reads the body once and not once for each page.
    #[must_use]
    pub fn text_maps(&self, indices: &[usize]) -> Vec<Vec<TextLine>> {
        self.text_map.pages(indices)
    }

    /// The text of `story` by paragraph (**Story text**): the texts of the paragraph's laid out
    /// lines joined, so that a field gives its shown result, a list label is given as drawn,
    /// hidden text is left out, and an automatic hyphen at a wrap is not in it.
    #[must_use]
    pub fn story_text(&self, story: TextStory) -> Vec<StoryParagraph> {
        self.text_map.story(story)
    }

    /// Writes the pages as a tagged PDF file, with the fonts subset and embedded, clickable link
    /// annotations, document outlines (bookmarks), the language of the document's text and its
    /// logical structure, and the warnings of the PDF writer.
    ///
    /// Each page becomes one PDF page of the same size, with every glyph at its laid out position
    /// and with its text, so that a viewer can search and copy it. The structure names the
    /// document's headings, paragraphs, lists and tables in reading order, with the rows and
    /// cells of each table and the link annotations of each hyperlink of the body, and marks
    /// running headers, footers and decorations as artifacts; it changes nothing that the pages
    /// show. The same
    /// document and fonts always give the same bytes.
    ///
    /// # Errors
    ///
    /// Returns an error when the pages cannot be written as PDF.
    pub fn write_pdf(&self) -> Result<Warned<Vec<u8>>, Error> {
        let (navigation, links) = pdf_nav::build(self);
        let structure = pdf_structure::build(self, &links);
        let pdf = f_office_docx::timing::span("pdf", || {
            f_office_pdf::write_pdf_with_structure(
                &self.list,
                &self.fonts,
                &navigation,
                &structure.value,
            )
        })
        .map_err(Error::Pdf)?;
        let mut warnings = structure.warnings;
        warnings.extend(pdf.warnings, Warning::Pdf);
        Ok(Warned::new(pdf.value, warnings))
    }

    /// Streams the pages directly as a tagged PDF 1.7 document into `writer` without buffering
    /// the complete PDF bytes in memory, including clickable link annotations, document
    /// outlines, the language of the document's text and its logical structure, as
    /// [`Document::write_pdf`] writes them.
    ///
    /// # Errors
    ///
    /// Returns an error when the pages cannot be written as PDF or when writing to `writer` fails.
    pub fn write_pdf_to<W: std::io::Write>(&self, writer: &mut W) -> Result<Warned<()>, Error> {
        let (navigation, links) = pdf_nav::build(self);
        let structure = pdf_structure::build(self, &links);
        let pdf = f_office_docx::timing::span("pdf", || {
            f_office_pdf::write_pdf_with_structure_to(
                &self.list,
                &self.fonts,
                &navigation,
                &structure.value,
                writer,
            )
        })
        .map_err(Error::Pdf)?;
        let mut warnings = structure.warnings;
        warnings.extend(pdf.warnings, Warning::Pdf);
        Ok(Warned::new((), warnings))
    }

    /// Explicitly refreshes cached `=` formulas, `SEQ` counters, and two-pass `TOC`/`TOF` fields
    /// (with laid-out `PAGEREF` page numbers, capped at 3 fixed-point iterations) in `docx`.
    ///
    /// Unlike [`Document::open`], which keeps cached field results untouched for 100% read/render
    /// purity, this opt-in helper rewrites cached field results in place for edit workflows.
    ///
    /// # Errors
    ///
    /// Returns [`edit::EditError`] when the package cannot be opened, refreshed, or written.
    pub fn refresh_fields(
        docx: &[u8],
        fonts: &FontDatabase,
        options: &Options,
    ) -> Result<Warned<edit::RefreshedFields>, edit::EditError> {
        edit::refresh_fields_with_fonts(docx, fonts, options)
    }
}

/// Cap legacy `.doc` byte reads from random-access sources to 128 MiB.
const MAX_LEGACY_DOC_BYTES: u64 = 128 * 1024 * 1024;

/// A package that F-Office opened, with the store of its text, which says where the layout
/// finds the text objects of its runs.
pub(crate) struct OpenedPackage {
    pub(crate) package: Package,
    text_store: f_office_docx::TextStore,
}

impl OpenedPackage {
    /// A DOCX package, whose text objects follow from its markup.
    const fn docx(package: Package) -> Self {
        Self {
            package,
            text_store: f_office_docx::TextStore::PackageMarkup,
        }
    }

    /// The package of the legacy Word 97-2003 `.doc` binary `bytes`, converted in memory with
    /// the marks of the text objects of Word's layout of the binary on its runs.
    fn converted(bytes: &[u8], limits: &Limits) -> Result<Self, Error> {
        let docx = f_office_doc::to_docx_for_layout(bytes, &f_office_docx::page_part_buffers)
            .map_err(Error::Doc)?;
        let package = Package::open(&docx, limits).map_err(Error::Package)?;
        Ok(Self {
            package,
            text_store: f_office_docx::TextStore::BinaryPages,
        })
    }

    /// The options `layout` with the store of this package's text.
    pub(crate) fn layout(&self, mut layout: f_office_docx::Options) -> f_office_docx::Options {
        layout.text_store = self.text_store;
        layout
    }
}

/// Opens a DOCX package from `bytes`, transparently converting legacy Word 97-2003 `.doc`
/// binaries (`CompoundFile::WordBinary`) to in-memory `.docx` first.
pub(crate) fn open_package_bytes(bytes: &[u8], limits: &Limits) -> Result<OpenedPackage, Error> {
    match Package::open(bytes, limits) {
        Ok(pkg) => Ok(OpenedPackage::docx(pkg)),
        Err(PackageError::CompoundFile(CompoundFile::WordBinary)) => {
            OpenedPackage::converted(bytes, limits)
        }
        Err(err) => Err(Error::Package(err)),
    }
}

/// Opens a DOCX or legacy `.doc` file from disk within `limits`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn open_package_file(
    path: &std::path::Path,
    limits: &Limits,
) -> Result<OpenedPackage, Error> {
    match Package::open_file(path, limits) {
        Ok(pkg) => Ok(OpenedPackage::docx(pkg)),
        Err(PackageError::CompoundFile(CompoundFile::WordBinary)) => {
            let bytes = std::fs::read(path).map_err(|_| {
                Error::Doc(DocError::Corrupt(
                    "failed to read legacy Word file from disk",
                ))
            })?;
            OpenedPackage::converted(&bytes, limits)
        }
        Err(err) => Err(Error::Package(err)),
    }
}

/// Opens a DOCX or legacy `.doc` from a random-access byte `source` within `limits`.
pub(crate) fn open_package_source(
    source: std::sync::Arc<dyn RandomAccessRead>,
    limits: &Limits,
) -> Result<OpenedPackage, Error> {
    let fallback = std::sync::Arc::clone(&source);
    match Package::open_source(source, limits) {
        Ok(pkg) => Ok(OpenedPackage::docx(pkg)),
        Err(PackageError::CompoundFile(CompoundFile::WordBinary)) => {
            let bytes = read_source_bytes(fallback.as_ref())?;
            OpenedPackage::converted(&bytes, limits)
        }
        Err(err) => Err(Error::Package(err)),
    }
}

fn read_source_bytes(source: &dyn RandomAccessRead) -> Result<Vec<u8>, Error> {
    let total = source.len();
    if total > MAX_LEGACY_DOC_BYTES {
        return Err(Error::Doc(DocError::Corrupt(
            "legacy Word source exceeds size limit",
        )));
    }
    let len = usize::try_from(total)
        .map_err(|_| Error::Doc(DocError::Corrupt("legacy Word source length overflow")))?;
    let mut out = vec![0u8; len];
    let mut offset = 0usize;
    while offset < len {
        let Some(slice) = out.get_mut(offset..) else {
            break;
        };
        let read = source
            .read_at(offset as u64, slice)
            .map_err(|_| Error::Doc(DocError::Corrupt("failed to read legacy Word source")))?;
        if read == 0 {
            break;
        }
        offset += read;
    }
    out.truncate(offset);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{Document, Error, FontDb, Options, error_chain};

    #[test]
    fn says_the_warnings_of_the_output_with_their_kinds() {
        use super::{ImageFault, ImageFormat, Warning, pdf};
        let skipped = Warning::Pdf(pdf::Warning::ImageSkipped {
            format: ImageFormat::Wmf,
            fault: ImageFault::Format,
        });
        assert_eq!(skipped.kind(), "pdf-image-skipped");
        assert_eq!(
            skipped.to_string(),
            "an image in WMF format is left out of the PDF: the output draws no image of this \
             format"
        );
        let kept = Warning::PictureNotWrittenAgain {
            format: ImageFormat::Jpeg,
        };
        assert_eq!(kept.kind(), "picture-not-written-again");
        assert_eq!(
            kept.to_string(),
            "a picture in JPEG format keeps its own file, which the target's PDF writer writes \
             again: its data does not decode"
        );
    }

    #[test]
    fn rejects_a_file_that_is_not_a_package_for_every_target() {
        let error = Document::open(b"not a zip", &FontDb::new(), &Options::default()).unwrap_err();
        assert!(matches!(error, Error::Package(_)));
        assert_ne!(error.to_string(), "");
        // The same error, with the same text and cause, for every target.
        for target in super::Target::all() {
            let options = Options {
                configuration: super::Configuration::of(target),
                ..Options::default()
            };
            let with = Document::open(b"not a zip", &FontDb::new(), &options).unwrap_err();
            assert!(matches!(with, Error::Package(_)));
            assert_eq!(error_chain(&with), error_chain(&error));
        }
    }

    #[test]
    fn gives_the_pdf_error_as_its_cause() {
        let error = Error::Pdf(f_office_pdf::Error::NoPages);
        assert_eq!(error.to_string(), "the pages could not be written as PDF");
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(cause.as_deref(), Some("the display list has no page"));
    }

    #[test]
    fn writes_the_error_chain_down_to_the_first_cause() {
        let error = Document::open(b"not a zip", &FontDb::new(), &Options::default()).unwrap_err();
        let chain = error_chain(&error);
        assert_eq!(chain, "the package could not be read: not a ZIP package");
        let docx = Error::Docx(f_office_docx::Error::Package(
            f_office_opc::Error::NoMainDocument,
        ));
        assert_eq!(
            error_chain(&docx),
            "the DOCX content could not be laid out: the package could not be read: package has \
             no main document"
        );
        let leaf = f_office_pdf::Error::NoPages;
        assert_eq!(error_chain(&leaf), "the display list has no page");
    }

    fn sample_legacy_doc_bytes() -> Vec<u8> {
        use f_office_doc::testing::{
            ChpxSpec, DocBuilder, PapxSpec, PieceEncoding, PieceSpec, SectionSpec, StyleSpec,
        };

        let mut h1_papx = vec![0x61, 0x24, 0x01]; // sprmPJc = center
        h1_papx.extend_from_slice(&[0x13, 0xA4, 240, 0]); // sprmPDyaBefore = 240
        h1_papx.extend_from_slice(&[0x14, 0xA4, 120, 0]); // sprmPDyaAfter = 120
        let mut h1_chpx = vec![0x35, 0x08, 0x01]; // sprmCFBold = true
        h1_chpx.extend_from_slice(&[0x43, 0x4A, 32, 0]); // sprmCHps = 32 (16pt)
        h1_chpx.extend_from_slice(&[0x4F, 0x4A, 1, 0]); // sprmCRgFtc0 = Arial

        let mut body_chpx = vec![0x36, 0x08, 0x01]; // sprmCFItalic = true
        body_chpx.extend_from_slice(&[0x3E, 0x2A, 0x01]); // sprmCKul = single
        body_chpx.extend_from_slice(&[0x70, 0x68, 0x1F, 0x4E, 0x79, 0x00]); // RGB 1F4E79

        let mut body_papx = vec![0x5E, 0x84, 0xD0, 0x02]; // left indent 720 dxa
        body_papx.extend_from_slice(&[0x12, 0x64, 0x68, 0x01, 0x01, 0x00]); // 1.5x line spacing

        DocBuilder {
            fonts: vec!["Times New Roman".to_owned(), "Arial".to_owned()],
            styles: vec![
                StyleSpec {
                    name: "Normal".to_owned(),
                    is_paragraph: true,
                    based_on: None,
                    next: Some(0),
                    papx: Vec::new(),
                    chpx: Vec::new(),
                },
                StyleSpec {
                    name: "Heading 1".to_owned(),
                    is_paragraph: true,
                    based_on: Some(0),
                    next: Some(0),
                    papx: h1_papx,
                    chpx: h1_chpx,
                },
            ],
            pieces: vec![
                PieceSpec {
                    encoding: PieceEncoding::CompressedCp1252(
                        b"Legacy Word 97 \x93Heading\x94\r".to_vec(),
                    ),
                    prc_grpprl: None,
                },
                PieceSpec {
                    encoding: PieceEncoding::Utf16(
                        "Body paragraph rendered through f-office.\r".to_owned(),
                    ),
                    prc_grpprl: None,
                },
            ],
            papx_runs: vec![
                PapxSpec {
                    rel_start: 0,
                    rel_end: 25,
                    istd: 1,
                    grpprl: Vec::new(),
                },
                PapxSpec {
                    rel_start: 25,
                    rel_end: 110,
                    istd: 0,
                    grpprl: body_papx,
                },
            ],
            chpx_runs: vec![
                ChpxSpec {
                    rel_start: 0,
                    rel_end: 25,
                    grpprl: Vec::new(),
                },
                ChpxSpec {
                    rel_start: 25,
                    rel_end: 110,
                    grpprl: body_chpx,
                },
            ],
            sections: vec![SectionSpec {
                cp_end: 67,
                grpprl: Vec::new(),
            }],
            ..Default::default()
        }
        .build()
    }

    #[test]
    fn opens_and_renders_legacy_word_97_doc_end_to_end() -> Result<(), String> {
        let doc_bytes = sample_legacy_doc_bytes();
        assert!(super::is_ole_compound_file(&doc_bytes));

        let converted = super::doc_to_docx(&doc_bytes).map_err(|e| e.to_string())?;
        let findings = super::package_check::check(
            &converted,
            super::Target::default(),
            &super::Limits::default(),
        )
        .map_err(|e| e.to_string())?;
        assert!(
            findings.is_empty(),
            "converted .docx must pass 3-layer package_check cleanly: {findings:?}"
        );

        let unlaid = super::UnlaidDocument::open(&doc_bytes, &Options::default())
            .map_err(|e| e.to_string())?
            .value;
        assert_eq!(unlaid.text_blocks().len(), 2);
        super::PreparedDocument::open(&doc_bytes, &Options::default())
            .map_err(|e| e.to_string())?;
        super::block_formats(&doc_bytes, &Options::default()).map_err(|e| e.to_string())?;

        let fonts = super::test_fonts::carlito();
        let doc = Document::open(&doc_bytes, &fonts, &Options::base())
            .map_err(|e| e.to_string())?
            .value;
        assert_eq!(doc.page_count(), 1);
        let pdf = doc.write_pdf().map_err(|e| e.to_string())?.value;
        assert!(pdf.starts_with(b"%PDF-1.7"));
        Ok(())
    }

    #[test]
    fn opens_a_legacy_doc_for_the_layout_with_the_marks_of_its_text_objects() -> Result<(), String>
    {
        let doc_bytes = sample_legacy_doc_bytes();
        let limits = super::Limits::default();
        let main_part = |opened: &super::OpenedPackage| -> Result<String, String> {
            let bytes = opened
                .package
                .read_part("word/document.xml")
                .map_err(|e| e.to_string())?
                .ok_or("no main part")?;
            String::from_utf8(bytes).map_err(|e| e.to_string())
        };
        let store = |opened: &super::OpenedPackage| {
            opened.layout(f_office_docx::Options::default()).text_store
        };

        let opened = super::open_package_bytes(&doc_bytes, &limits).map_err(|e| e.to_string())?;
        assert_eq!(store(&opened), f_office_docx::TextStore::BinaryPages);
        let main = main_part(&opened)?;
        assert!(main.contains(r#"<w:r to:start="1""#), "{main}");

        // The marked package stays a package that Word opens.
        let marked =
            f_office_doc::to_docx_for_layout(&doc_bytes, &f_office_docx::page_part_buffers)
                .map_err(|e| e.to_string())?;
        let findings = super::package_check::check(&marked, super::Target::default(), &limits)
            .map_err(|e| e.to_string())?;
        assert!(findings.is_empty(), "{findings:?}");

        // The file that a plain conversion writes holds no mark, and opens as a DOCX file.
        let converted = super::doc_to_docx(&doc_bytes).map_err(|e| e.to_string())?;
        let opened = super::open_package_bytes(&converted, &limits).map_err(|e| e.to_string())?;
        assert_eq!(store(&opened), f_office_docx::TextStore::PackageMarkup);
        assert!(!main_part(&opened)?.contains("to:start"));
        Ok(())
    }

    #[test]
    fn surfaces_typed_doc_errors_for_encrypted_and_pre_word_97_doc() {
        use f_office_doc::testing::{DocBuilder, PieceEncoding, PieceSpec};

        let encrypted = DocBuilder {
            encrypted: true,
            pieces: vec![PieceSpec {
                encoding: PieceEncoding::CompressedCp1252(b"Secret\r".to_vec()),
                prc_grpprl: None,
            }],
            ..Default::default()
        }
        .build();
        let err = Document::open(&encrypted, &FontDb::new(), &Options::default());
        assert!(matches!(err, Err(Error::Doc(super::DocError::Encrypted))));

        let old = DocBuilder {
            n_fib: 0x0065,
            pieces: vec![PieceSpec {
                encoding: PieceEncoding::CompressedCp1252(b"Old\r".to_vec()),
                prc_grpprl: None,
            }],
            ..Default::default()
        }
        .build();
        let err_old = Document::open(&old, &FontDb::new(), &Options::default());
        assert!(matches!(
            err_old,
            Err(Error::Doc(super::DocError::UnsupportedVersion {
                n_fib: 0x0065
            }))
        ));
    }

    fn build_phase2_aux_tables(
        main_len: u32,
        ftn_len: u32,
        hdd_len: u32,
        atn_len: u32,
        edn_len: u32,
    ) -> Vec<(usize, Vec<u8>)> {
        let plc = |cps: &[u32], payloads: &[&[u8]]| {
            let mut out = Vec::new();
            for &cp in cps {
                out.extend_from_slice(&cp.to_le_bytes());
            }
            for p in payloads {
                out.extend_from_slice(p);
            }
            out
        };

        let mut plf_lst = Vec::new();
        plf_lst.extend_from_slice(&1u16.to_le_bytes());
        plf_lst.extend_from_slice(&7i32.to_le_bytes());
        plf_lst.extend_from_slice(&0i32.to_le_bytes());
        for _ in 0..9 {
            plf_lst.extend_from_slice(&0x0FFFu16.to_le_bytes());
        }
        plf_lst.extend_from_slice(&[1, 0]);
        let mut lvlf = [0u8; 28];
        lvlf[0..4].copy_from_slice(&1i32.to_le_bytes());
        plf_lst.extend_from_slice(&lvlf);
        plf_lst.extend_from_slice(&2u16.to_le_bytes());
        plf_lst.extend_from_slice(&0u16.to_le_bytes());
        plf_lst.extend_from_slice(&u16::from(b'.').to_le_bytes());

        let mut plf_lfo = Vec::new();
        plf_lfo.extend_from_slice(&1i32.to_le_bytes());
        let mut lfo = [0u8; 16];
        lfo[0..4].copy_from_slice(&7i32.to_le_bytes());
        plf_lfo.extend_from_slice(&lfo);

        let mut rmark = vec![0xFF, 0xFF, 1, 0, 0, 0, 5, 0];
        for u in "Alice".encode_utf16() {
            rmark.extend_from_slice(&u.to_le_bytes());
        }

        let mut owners = vec![3, 0];
        for u in "Bob".encode_utf16() {
            owners.extend_from_slice(&u.to_le_bytes());
        }
        let mut atrd = [0u8; 30];
        atrd[0..2].copy_from_slice(&1u16.to_le_bytes());
        atrd[2..4].copy_from_slice(&u16::from(b'B').to_le_bytes());

        vec![
            (2, plc(&[21, main_len], &[&[1, 0]])),
            (3, plc(&[0, ftn_len], &[])),
            (4, plc(&[19, main_len], &[&atrd])),
            (5, plc(&[0, atn_len], &[])),
            (
                11,
                plc(
                    &[0, 0, 0, 0, 0, 0, 0, 0, 18, 18, hdd_len, hdd_len, hdd_len],
                    &[],
                ),
            ),
            (36, owners),
            (42, plc(&[15, main_len], &[&[0, 0, 0, 0]])),
            (43, plc(&[19, main_len], &[])),
            (46, plc(&[23, main_len], &[&[1, 0]])),
            (47, plc(&[0, edn_len], &[])),
            (51, rmark),
            (73, plf_lst),
            (74, plf_lfo),
        ]
    }

    fn build_phase2_runs(
        p0_end: u32,
        p1_end: u32,
        main_len: u32,
    ) -> (
        Vec<f_office_doc::testing::ChpxSpec>,
        Vec<f_office_doc::testing::PapxSpec>,
    ) {
        use f_office_doc::testing::{ChpxSpec, PapxSpec};
        let s8 = |op: u16, v: u8| [op.to_le_bytes().as_slice(), &[v]].concat();
        let s16 = |op: u16, v: u16| [op.to_le_bytes().as_slice(), &v.to_le_bytes()].concat();
        let s32 = |op: u16, v: u32| [op.to_le_bytes().as_slice(), &v.to_le_bytes()].concat();
        let mut tdef_op = vec![2u8];
        for v in [0i16, 3000, 6000] {
            tdef_op.extend_from_slice(&v.to_le_bytes());
        }
        tdef_op.resize(tdef_op.len() + 40, 0);
        let tdef = [
            0xD608u16.to_le_bytes().as_slice(),
            &u16::try_from(tdef_op.len() + 1).unwrap_or(1).to_le_bytes(),
            &tdef_op,
        ]
        .concat();
        let dttm: u32 = 0x1E | (0x0E << 6) | (0x0F << 11) | (0x06 << 16) | (0x7E << 20);
        let del_c = [s8(0x0800, 1), s16(0x4863, 0), s32(0x6864, dttm)].concat();
        let ins_c = [s8(0x0801, 1), s16(0x4804, 0), s32(0x6805, dttm)].concat();
        let list_p = [s16(0x460B, 1), s8(0x260A, 0)].concat();
        let in_tbl = s8(0x2416, 1);
        let row1_ttp = [in_tbl.clone(), s8(0x2417, 1), s8(0x3404, 1), tdef.clone()].concat();
        let row2_ttp = [in_tbl.clone(), s8(0x2417, 1), tdef].concat();
        let ch = |rel_start, rel_end, grpprl| ChpxSpec {
            rel_start,
            rel_end,
            grpprl,
        };
        let pa = |rel_start, rel_end, grpprl| PapxSpec {
            rel_start,
            rel_end,
            istd: 0,
            grpprl,
        };
        (
            vec![
                ch(0, 7, Vec::new()),
                ch(7, 11, del_c),
                ch(11, 15, ins_c),
                ch(15, main_len, Vec::new()),
            ],
            vec![
                pa(0, p0_end, Vec::new()),
                pa(p0_end, p1_end, list_p),
                pa(p1_end, p1_end + 6, in_tbl.clone()),
                pa(p1_end + 6, p1_end + 7, row1_ttp),
                pa(p1_end + 7, p1_end + 11, in_tbl),
                pa(p1_end + 11, main_len, row2_ttp),
            ],
        )
    }

    fn build_phase2_showcase_doc() -> Vec<u8> {
        use f_office_doc::testing::{
            DocBuilder, ExtraStories, PieceEncoding, PieceSpec, SectionSpec,
        };

        let p0 = b"Clause old new note\x05 \x02 \x02\r";
        let p1 = b"Item \x13 HYPERLINK \"https://f-office.org\" \x14Link\x15\r";
        let p2 = b"H1\x07H2\x07\x07A\x07B\x07\x07";
        let ftn = b"Footnote body\r";
        let hdd = b"Header \x13 PAGE \x141\x15\rFooter\r";
        let atn = b"Check clause\r";
        let edn = b"Endnote body\r";

        let mut all = Vec::new();
        for chunk in [&p0[..], &p1[..], &p2[..], ftn, hdd, atn, edn] {
            all.extend_from_slice(chunk);
        }

        let p0_end = u32::try_from(p0.len()).unwrap_or(0);
        let p1_end = p0_end + u32::try_from(p1.len()).unwrap_or(0);
        let main_len = p1_end + u32::try_from(p2.len()).unwrap_or(0);
        let ftn_len = u32::try_from(ftn.len()).unwrap_or(0);
        let hdd_len = u32::try_from(hdd.len()).unwrap_or(0);
        let atn_len = u32::try_from(atn.len()).unwrap_or(0);
        let edn_len = u32::try_from(edn.len()).unwrap_or(0);
        let (chpx_runs, papx_runs) = build_phase2_runs(p0_end, p1_end, main_len);

        DocBuilder {
            pieces: vec![PieceSpec {
                encoding: PieceEncoding::CompressedCp1252(all),
                prc_grpprl: None,
            }],
            chpx_runs,
            papx_runs,
            sections: vec![SectionSpec {
                cp_end: main_len,
                grpprl: Vec::new(),
            }],
            extra: ExtraStories {
                ccp_text_override: Some(main_len),
                ccp_ftn: ftn_len,
                ccp_hdd: hdd_len,
                ccp_atn: atn_len,
                ccp_edn: edn_len,
                raw_tables: build_phase2_aux_tables(main_len, ftn_len, hdd_len, atn_len, edn_len),
                ..Default::default()
            },
            ..Default::default()
        }
        .build()
    }

    #[test]
    fn phase2_legacy_doc_tables_lists_stories_revisions_and_comments_pass_package_check()
    -> Result<(), String> {
        let doc_bytes = build_phase2_showcase_doc();
        let converted = super::doc_to_docx(&doc_bytes).map_err(|e| e.to_string())?;
        let findings = super::package_check::check(
            &converted,
            super::Target::default(),
            &super::Limits::default(),
        )
        .map_err(|e| e.to_string())?;
        assert!(
            findings.is_empty(),
            "Phase 2 converted .docx must pass 3-layer package_check with 0 findings: {findings:?}"
        );

        let unlaid = super::UnlaidDocument::open(&doc_bytes, &Options::default())
            .map_err(|e| e.to_string())?
            .value;
        assert_eq!(unlaid.revisions().len(), 2, "expected 1 del + 1 ins");
        assert_eq!(unlaid.comments().len(), 1, "expected 1 comment");

        let fonts = super::test_fonts::carlito();
        let laid = Document::open(&doc_bytes, &fonts, &Options::base())
            .map_err(|e| e.to_string())?
            .value;
        assert!(laid.page_count() >= 1);
        let pdf = laid.write_pdf().map_err(|e| e.to_string())?.value;
        assert!(pdf.starts_with(b"%PDF-1.7"));
        Ok(())
    }

    fn build_phase3_showcase_doc() -> Vec<u8> {
        use f_office_doc::testing::{
            ChpxSpec, DocBuilder, ExtraStories, PieceEncoding, PieceSpec, SectionSpec,
            build_bitmap_blip, build_fspa, build_picf, build_plc, build_sp_container,
            build_tiny_png, chpx_inline_pic, odraw_record,
        };

        let png = build_tiny_png([0x2B, 0x57, 0x9A]);
        let picf = build_picf(1440, 720, &build_bitmap_blip(0xF01E, 0x06E0, &png));

        // Floating textbox shape (spid 1025, lTxid = 1 << 16, fill #E8F0FE, 1 pt border)
        let sp = build_sp_container(
            1025,
            202,
            &[
                (0x0080, 1u32 << 16),
                (0x0181, 0x00FE_F0E8),
                (0x01C0, 0x0040_4040),
            ],
        );
        let dg = odraw_record(0x0F, 0, 0xF002, &odraw_record(0x0F, 0, 0xF003, &sp));
        let mut dgg_info = odraw_record(0x0F, 0, 0xF000, &[]);
        dgg_info.push(0x00);
        dgg_info.extend_from_slice(&dg);

        let flags = (1u16 << 1) | (2u16 << 3) | (2u16 << 5);
        let plc_spa = build_plc(&[5, 10], &[build_fspa(1025, (720, 720, 3600, 1440), flags)]);

        let mut ftx = vec![0u8; 22];
        ftx[14..18].copy_from_slice(&1025u32.to_le_bytes());
        let plc_txbx = build_plc(&[0, 12], &[ftx]);

        let mut dop = vec![0u8; 544];
        dop[8..10].copy_from_slice(&0x000Fu16.to_le_bytes());
        dop[10..12].copy_from_slice(&720u16.to_le_bytes());
        dop[512..516].copy_from_slice(&((1u32 << 1) | (1u32 << 9) | (1u32 << 17)).to_le_bytes());

        let mut all = b"Pic \x01\x08end\r".to_vec();
        all.extend_from_slice(b"Callout box\r");

        DocBuilder {
            pieces: vec![PieceSpec {
                encoding: PieceEncoding::CompressedCp1252(all),
                prc_grpprl: None,
            }],
            chpx_runs: vec![
                ChpxSpec {
                    rel_start: 0,
                    rel_end: 4,
                    grpprl: Vec::new(),
                },
                ChpxSpec {
                    rel_start: 4,
                    rel_end: 5,
                    grpprl: chpx_inline_pic(0),
                },
                ChpxSpec {
                    rel_start: 5,
                    rel_end: 22,
                    grpprl: Vec::new(),
                },
            ],
            sections: vec![SectionSpec {
                cp_end: 10,
                grpprl: Vec::new(),
            }],
            extra: ExtraStories {
                ccp_text_override: Some(10),
                ccp_txbx: 12,
                data_stream: picf,
                raw_tables: vec![(31, dop), (40, plc_spa), (50, dgg_info), (56, plc_txbx)],
                ..Default::default()
            },
            ..Default::default()
        }
        .build()
    }

    #[test]
    fn phase3_legacy_doc_images_textbox_and_dop_pass_package_check_and_render() -> Result<(), String>
    {
        let doc_bytes = build_phase3_showcase_doc();
        let converted = super::doc_to_docx(&doc_bytes).map_err(|e| e.to_string())?;
        let findings = super::package_check::check(
            &converted,
            super::Target::default(),
            &super::Limits::default(),
        )
        .map_err(|e| e.to_string())?;
        assert!(
            findings.is_empty(),
            "Phase 3 converted .docx must pass 3-layer package_check with 0 findings: {findings:?}"
        );

        let fonts = super::test_fonts::carlito();
        let laid = Document::open(&doc_bytes, &fonts, &Options::base())
            .map_err(|e| e.to_string())?
            .value;
        assert_eq!(laid.page_count(), 1);
        let pdf = laid.write_pdf().map_err(|e| e.to_string())?.value;
        assert!(pdf.starts_with(b"%PDF-1.7"));
        Ok(())
    }
}

#[cfg(test)]
mod comment_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod pdf_structure_tests;
#[cfg(test)]
mod pdf_tests;
#[cfg(test)]
mod picture_tests;
#[cfg(test)]
mod test_fonts;
#[cfg(test)]
mod text_block_tests;
#[cfg(test)]
mod text_extraction_tests;
