//! The formatting of the text blocks of a DOCX file (**Block format**), without the layout, so
//! without fonts: what Word's formatting panes report of each paragraph and table of the body
//! and of the header and footer parts, with the part and the path of its element.

use crate::{BlockFormats, Error, Options};

/// The formatting of the text blocks of the DOCX file `docx` for the target of `options`
/// (**Block format**): the paragraphs and tables of the body, then those of each header part
/// and of each footer part that a section names, each with its address, its part, the path of
/// its element in the part, such as `w:document/w:body/w:p[12]` or `w:hdr/w:p[2]`, and its
/// format after the cascade of its styles, its list level and its own properties: a paragraph's
/// alignment, indents, spacing and breaks, the font of its text and of each run, and its list
/// with its label; a table's style, borders, merges and fills. The blocks have no pages, which
/// only the layout gives.
///
/// # Errors
///
/// When the file is not a readable DOCX package or breaks a limit of `options`, a part does
/// not read, or the configuration or the target's profile does not read.
pub fn block_formats(docx: &[u8], options: &Options) -> Result<BlockFormats, Error> {
    let opened = crate::open_package_bytes(docx, &options.limits)?;
    let layout = opened.layout(options.layout());
    f_office_docx::read_block_formats(&opened.package, &layout).map_err(|error| match error {
        f_office_docx::Error::Configuration(error) => Error::Configuration(error),
        error => Error::Docx(error),
    })
}
