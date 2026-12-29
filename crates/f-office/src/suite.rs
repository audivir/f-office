//! Unstable internal inspection helpers with no semver stability guarantee.
//! Holds placed line data, device-space layout access, and (behind `development`)
//! target profiles and quirks. Normal callers should use the rest of the crate.

#[cfg(feature = "development")]
pub use f_office_docx::on_off;
#[cfg(any(test, feature = "development"))]
pub use f_office_docx::profile;
#[cfg(any(test, feature = "development"))]
pub use f_office_docx::quirks;
/// Source of paragraph IDs for tests that build placed lines without a layout,
/// behind the feature `testing`.
#[cfg(feature = "testing")]
pub use f_office_docx::testing::ParagraphIds;
pub use f_office_docx::{
    AlignedParts, Alignment, BaselineForm, CellEdgeParts, CellPlace, DrawnGlyph, EdgeCheck,
    FirstItem, Fit, LineArea, LineSpacing, LineStory, LineText, ObjectStart, ParagraphId,
    PlacedLine, Step, StepsStart, StoryPart, TableColumns,
};

pub use f_office_pdf::{
    PdfDestination, PdfLink, PdfLinkTarget, PdfNavigation, PdfOutlineItem, PdfRect,
};

use crate::{Document, Error, FontDb, Options, Warned};

pub mod roundtrip;

/// The links and the outline that [`Document::write_pdf`] writes into the PDF of `document`
/// beside the pages of its display list.
#[must_use]
pub fn pdf_navigation(document: &Document) -> PdfNavigation {
    crate::pdf_nav::build(document).0
}

/// The exact place of every line of the body, the headers and the footers of `document`,
/// including table cells.
#[must_use]
pub fn placed_lines(document: &Document) -> &[PlacedLine] {
    &document.lines
}

/// The widths of the grid columns that layout gave each table of the body of `document`,
/// including nested tables.
#[must_use]
pub fn table_columns(document: &Document) -> &[TableColumns] {
    &document.tables
}

/// Opens a DOCX file as [`Document::open_with_art`] does, keeping glyph positions on the layout
/// device without the PDF writer's adjustments.
///
/// # Errors
///
/// As [`Document::open`].
pub fn open_with_device_places(
    docx: &[u8],
    (fonts, art): (&FontDb, &crate::ArtPictures),
    options: &Options,
) -> Result<Warned<Document>, Error> {
    let mut layout = options.layout();
    layout.device_places = true;
    Document::open_with((docx, fonts, art), &options.limits, &layout)
}
