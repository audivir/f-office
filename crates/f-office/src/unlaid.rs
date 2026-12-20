//! A DOCX file read for a target without the layout (**Unlaid document**), so without fonts:
//! what a reader of the document lists, without pages and boxes.

use std::sync::Arc;

use f_office_opc::Package;

use crate::{CommentInfo, Error, Options, RandomAccessRead, Revision, TextBlock, Warned, Warning};

/// A DOCX file read for the target of its options without the layout, so without fonts: the
/// text blocks of its body, which have no pages, and its tracked revisions and comments, which
/// have no boxes. A host without fonts reads a document with it where it needs no pages.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct UnlaidDocument {
    text_blocks: Vec<TextBlock>,
    revisions: Vec<Revision>,
    comments: Vec<CommentInfo>,
}

impl UnlaidDocument {
    /// Reads a DOCX file for the target of `options`, without the layout, with the warnings of
    /// what the reading left out.
    ///
    /// # Errors
    ///
    /// Returns an error when the file is not a readable DOCX package, or when the configuration
    /// or the target's profile does not read.
    pub fn open(docx: &[u8], options: &Options) -> Result<Warned<Self>, Error> {
        let package = crate::open_package_bytes(docx, &options.limits)?;
        Self::of_package(&package, options)
    }

    /// Reads a DOCX file from a random-access byte source as [`UnlaidDocument::open`] does,
    /// without copying the whole file into memory.
    ///
    /// # Errors
    ///
    /// As [`UnlaidDocument::open`].
    pub fn open_source(
        source: Arc<dyn RandomAccessRead>,
        options: &Options,
    ) -> Result<Warned<Self>, Error> {
        let package = crate::open_package_source(source, &options.limits)?;
        Self::of_package(&package, options)
    }

    /// Reads the indexed `package` with `options`.
    fn of_package(package: &Package, options: &Options) -> Result<Warned<Self>, Error> {
        let read =
            f_office_docx::read_unlaid(package, &options.layout()).map_err(
                |error| match error {
                    f_office_docx::Error::Configuration(error) => Error::Configuration(error),
                    error => Error::Docx(error),
                },
            )?;
        let warnings = read.warnings.map(Warning::Docx);
        let f_office_docx::Unlaid {
            text_blocks,
            revisions,
            comments,
            ..
        } = read.value;
        let document = Self {
            text_blocks,
            revisions,
            comments,
        };
        Ok(Warned::new(document, warnings))
    }

    /// The paragraphs and tables of the body in the order of the document, as
    /// [`Document::text_blocks`](crate::Document::text_blocks) gives them, with no pages.
    #[must_use]
    pub fn text_blocks(&self) -> &[TextBlock] {
        &self.text_blocks
    }

    /// The tracked revisions, as [`Document::revisions`](crate::Document::revisions) gives
    /// them, with no boxes.
    #[must_use]
    pub fn revisions(&self) -> &[Revision] {
        &self.revisions
    }

    /// The comments, as [`Document::comments`](crate::Document::comments) gives them, with no
    /// boxes.
    #[must_use]
    pub fn comments(&self) -> &[CommentInfo] {
        &self.comments
    }
}
