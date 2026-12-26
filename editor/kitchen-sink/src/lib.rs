//! Synthetic documents for the tests that bound the work of an edit (**Kitchen-sink document**).
//!
//! A kitchen-sink document holds one editing region, the same in every size: a prose paragraph,
//! a content control (`w:sdt`), a paragraph with an inline picture, a nested numbered list, a
//! paragraph with a hyperlink, a heading of a built-in heading style, kept with the paragraph
//! after it, and a table that runs over a page with a cell merged down three rows, under a header
//! and above a footer with the page number and the number of pages. Pages of plain padding
//! paragraphs, each page ending with a page break, stand before and after the region, half
//! before and half after, so that the region lies in the middle of the document and an edit there
//! has as many pages before it as after it; the first page of padding holds a section of two
//! columns that balances its columns. The sizes differ only in the padding: the work of an edit
//! of the region that grows with the size is work outside the edit.
//!
//! Each place that an edit targets carries an anchor ([`Anchor`]), a word of its text that no
//! other paragraph holds, by which a test finds its paragraph in the source.
//!
//! The pathological documents ([`Pathology`]) each hold one construct whose edit is expensive
//! by its nature: a huge paragraph, a long word without a break, tables nested deep, a table
//! that fits its columns to its text, and a long numbered list.
//!
//! The tests that bound the work of an edit and the editor's browser runs share them. The crate
//! depends only on the package writer of `f-office-opc`, so that a program that writes them,
//! such as a benchmark or test harness, builds no test feature of the library crates.

use std::fmt::Write as _;

use f_office_opc::{
    CONTENT_TYPES_PART, Limits, RELATIONSHIPS_NAMESPACE, relationships_part, write_new_package,
};

pub mod package;
pub mod stress;

/// The namespace of the elements of WordprocessingML (ECMA-376 Part 1, 17).
const MAIN: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// The namespace of the relationship IDs in the parts, which also starts the type of each
/// relationship that ECMA-376 Part 1 defines.
const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// The main document part.
const DOCUMENT: &str = "word/document.xml";

/// A PNG image of one pixel: the region's inline picture, and the picture that a test inserts.
pub const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
    0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const WORD_TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";

/// The pages of the editing region of a kitchen-sink document, as the test fonts lay it out: its
/// paragraphs and the first rows of its table on the first, the rest of the table on the second.
pub const REGION_PAGES: usize = 2;

/// The fewest pages of a kitchen-sink document: the region and a page of padding on each side.
pub const MIN_PAGES: usize = REGION_PAGES + 2;

/// The padding paragraphs of each page of padding.
const PADDING_PARAGRAPHS: usize = 4;

/// The rows of the region's table: more than a page holds, so that it breaks across a page.
const TABLE_ROWS: usize = 32;

/// The rows that the merged cell of the first column of the region's table spans.
const MERGED_ROWS: usize = 3;

/// A place of the editing region that an edit targets, by a word of its paragraph's text that no
/// other paragraph holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Anchor {
    /// The prose paragraph, three lines of plain words.
    Prose,
    /// The second prose paragraph, right after the first, which a merge joins to it.
    ProseNext,
    /// The paragraph of the content control.
    ContentControl,
    /// The paragraph with the inline picture.
    Picture,
    /// The first item of the nested numbered list.
    ListItem,
    /// The paragraph with the hyperlink.
    Link,
    /// The heading, kept with the next paragraph and its lines together, as the built-in
    /// heading styles keep them.
    Heading,
    /// The paragraph after the heading.
    AfterHeading,
    /// A cell of the table, on the table's first page.
    TableCell,
    /// The first paragraph of the region's table's merged cell.
    MergedCell,
    /// The first paragraph of the huge paragraph's document.
    HugeParagraph,
    /// The paragraph of the long word.
    LongWord,
    /// The paragraph of the innermost cell of the nested tables.
    NestedCell,
    /// A cell of the table that fits its columns to its text.
    AutofitCell,
    /// The first item of the long numbered list.
    FirstListItem,
    /// The middle of the long paragraph of a stress document.
    LongParagraph,
    /// The first cell of the middle row of the long table of a stress document.
    LongTableCell,
    /// The paragraph of plain words among the tracked changes of a stress document.
    AmongTrackedChanges,
    /// The middle paragraph beside a floating picture of a stress document.
    BesidePicture,
    /// The middle paragraph with a footnote and an endnote of a stress document.
    NoteReference,
    /// The paragraph after the middle heading of the table of contents' stress document.
    Contents,
    /// The paragraph of Latin words among the scripts of a stress document.
    AmongScripts,
}

impl Anchor {
    /// The anchors of the editing region of a kitchen-sink document, in the order of the body.
    pub const REGION: [Self; 10] = [
        Self::Prose,
        Self::ProseNext,
        Self::ContentControl,
        Self::Picture,
        Self::ListItem,
        Self::Link,
        Self::Heading,
        Self::AfterHeading,
        Self::MergedCell,
        Self::TableCell,
    ];

    /// The word of the anchor's paragraph that no other paragraph holds.
    #[must_use]
    pub const fn marker(self) -> &'static str {
        match self {
            Self::Prose => "Proseanchor",
            Self::ProseNext => "Nextanchor",
            Self::ContentControl => "Controlanchor",
            Self::Picture => "Pictureanchor",
            Self::ListItem => "Listanchor",
            Self::Link => "Linkanchor",
            Self::Heading => "Headinganchor",
            Self::AfterHeading => "Afterheadinganchor",
            Self::TableCell => "Cellanchor",
            Self::MergedCell => "Mergedanchor",
            Self::HugeParagraph => "Hugeanchor",
            Self::LongWord => "Wordanchor",
            Self::NestedCell => "Nestedanchor",
            Self::AutofitCell => "Autofitanchor",
            Self::FirstListItem => "Firstitemanchor",
            Self::LongParagraph => "Longanchor",
            Self::LongTableCell => "Rowanchor",
            Self::AmongTrackedChanges => "Revisionanchor",
            Self::BesidePicture => "Floatanchor",
            Self::NoteReference => "Noteanchor",
            Self::Contents => "Contentsanchor",
            Self::AmongScripts => "Scriptanchor",
        }
    }
}

/// A synthetic document and the pages that the test fonts lay it out on.
#[derive(Clone, Debug)]
pub struct SyntheticDocument {
    /// What the document is, for messages.
    pub name: String,
    /// The DOCX file.
    pub docx: Vec<u8>,
    /// The pages that a layout of the document with the test fonts has, which a test asserts
    /// before it edits; none when the document asserts no count.
    pub pages: Option<usize>,
}

/// A run of `text`.
fn run(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

/// A paragraph of `text`.
fn paragraph(text: &str) -> String {
    format!("<w:p>{}</w:p>", run(text))
}

/// A paragraph of `text` whose last run breaks the page after it.
fn paragraph_then_page_break(text: &str) -> String {
    format!(
        r#"<w:p>{}<w:r><w:br w:type="page"/></w:r></w:p>"#,
        run(text)
    )
}

/// A plain sentence of padding number `n`, the same length for every `n`.
fn padding_sentence(n: usize) -> String {
    format!(
        "Padding paragraph {n:05} keeps the pages apart with plain words that wrap over two lines \
         of the page and hold no anchor of an edit."
    )
}

/// The first page of padding, the `page`th of the document's padding: a paragraph that ends a
/// section of one column, two paragraphs of a section of two columns that starts on the same
/// page and balances its columns, as the continuous section after it asks, and a paragraph that
/// breaks the page.
fn columns_padding_page(page: usize) -> String {
    let text = |index: usize| padding_sentence(page * PADDING_PARAGRAPHS + index);
    let section_end = |(before, after): (&str, &str), index: usize| {
        format!(
            "<w:p><w:pPr><w:sectPr>{before}{PAGE}{after}</w:sectPr></w:pPr>{}</w:p>",
            run(&text(index))
        )
    };
    [
        section_end((HEADER_AND_FOOTER, ""), 0),
        paragraph(&text(1)),
        section_end((CONTINUOUS, r#"<w:cols w:num="2" w:space="720"/>"#), 2),
        paragraph_then_page_break(&text(3)),
    ]
    .concat()
}

/// One page of padding, the `page`th of the document's padding, which ends with a page break
/// unless it is the document's last page.
fn padding_page(page: usize, last: bool) -> String {
    let mut out = String::new();
    for index in 0..PADDING_PARAGRAPHS {
        let text = padding_sentence(page * PADDING_PARAGRAPHS + index);
        if index + 1 == PADDING_PARAGRAPHS && !last {
            out.push_str(&paragraph_then_page_break(&text));
        } else {
            out.push_str(&paragraph(&text));
        }
    }
    out
}

/// The paragraph with the inline picture of the relationship `rIdPicture`.
fn picture_paragraph() -> String {
    format!(
        concat!(
            r#"<w:p><w:r><w:t xml:space="preserve">{marker} stands before the picture </w:t></w:r>"#,
            r#"<w:r><w:drawing><wp:inline><wp:extent cx="457200" cy="457200"/><wp:docPr id="1" name="Picture 1"/>"#,
            r#"<a:graphic><a:graphicData uri="{pic}"><pic:pic><pic:nvPicPr><pic:cNvPr id="1" name="picture.png"/><pic:cNvPicPr/></pic:nvPicPr>"#,
            r#"<pic:blipFill><a:blip r:embed="rIdPicture"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>"#,
            r#"<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="457200" cy="457200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>"#,
            r#"</pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#,
            r#"<w:r><w:t xml:space="preserve"> and after it.</w:t></w:r></w:p>"#,
        ),
        marker = Anchor::Picture.marker(),
        pic = PIC,
    )
}

/// An item of the numbered list `num` at the level `level`, of `text`.
fn list_item(num: u32, level: u32, text: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{num}"/></w:numPr></w:pPr>{}</w:p>"#,
        run(text)
    )
}

/// The namespace of the elements that Word 2010 added, such as ligatures.
const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";

/// The styles part, as Word writes it for a new document: document defaults equal to those of
/// Word's own template (12 pt, kerning from 1 pt and standard ligatures; 8 pt after a paragraph
/// and lines of 278/240), and the four default styles; with the region's heading style, Word's
/// Heading 2, whose paragraphs are kept with the next one and keep their lines together. The
/// defaults name Calibri for Latin text in place of the theme's minor font, so that the test
/// font Carlito, which stands for Calibri, draws the documents whatever template theme the
/// layout takes for a document without a theme part. The other paragraphs lay out as without
/// the part, and an edit that adds a style changes the part, as in a document that Word saved.
fn styles_part() -> String {
    format!(
        concat!(
            r#"<w:styles xmlns:w="{MAIN}" xmlns:w14="{W14}"><w:docDefaults><w:rPrDefault><w:rPr>"#,
            r#"<w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/>"#,
            r#"<w:kern w:val="2"/><w:sz w:val="24"/><w:szCs w:val="24"/>"#,
            r#"<w14:ligatures w14:val="standard"/></w:rPr></w:rPrDefault>"#,
            r#"<w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="278" w:lineRule="auto"/>"#,
            r#"</w:pPr></w:pPrDefault></w:docDefaults>"#,
            r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/>"#,
            r#"<w:qFormat/></w:style>"#,
            r#"<w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont">"#,
            r#"<w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/>"#,
            r#"<w:unhideWhenUsed/></w:style>"#,
            r#"<w:style w:type="table" w:default="1" w:styleId="TableNormal">"#,
            r#"<w:name w:val="Normal Table"/><w:uiPriority w:val="99"/><w:semiHidden/>"#,
            r#"<w:unhideWhenUsed/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar>"#,
            r#"<w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/>"#,
            r#"<w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/>"#,
            r#"</w:tblCellMar></w:tblPr></w:style>"#,
            r#"<w:style w:type="numbering" w:default="1" w:styleId="NoList">"#,
            r#"<w:name w:val="No List"/><w:uiPriority w:val="99"/><w:semiHidden/>"#,
            r#"<w:unhideWhenUsed/></w:style>"#,
            r#"<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/>"#,
            r#"<w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="9"/>"#,
            r#"<w:unhideWhenUsed/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/>"#,
            r#"<w:spacing w:before="160" w:after="80"/><w:outlineLvl w:val="1"/></w:pPr>"#,
            r#"<w:rPr><w:sz w:val="32"/><w:szCs w:val="32"/></w:rPr></w:style></w:styles>"#,
        ),
        MAIN = MAIN,
        W14 = W14,
    )
}

/// The numbering part: one decimal list of three levels, as numbers 1 and 2.
fn numbering_part() -> String {
    let mut levels = String::new();
    for level in 0..3 {
        let indent = 720 * (level + 1);
        let _ = write!(
            levels,
            concat!(
                r#"<w:lvl w:ilvl="{level}"><w:start w:val="1"/><w:numFmt w:val="decimal"/>"#,
                r#"<w:lvlText w:val="%{number}."/><w:lvlJc w:val="left"/>"#,
                r#"<w:pPr><w:ind w:left="{indent}" w:hanging="360"/></w:pPr></w:lvl>"#,
            ),
            level = level,
            number = level + 1,
            indent = indent,
        );
    }
    format!(
        concat!(
            r#"<w:numbering xmlns:w="{main}"><w:abstractNum w:abstractNumId="0">{levels}</w:abstractNum>"#,
            r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
            r#"<w:num w:numId="2"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#,
        ),
        main = MAIN,
        levels = levels,
    )
}

/// The borders of every edge of a table.
fn table_borders() -> String {
    let mut borders = String::from("<w:tblBorders>");
    for edge in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        let _ = write!(
            borders,
            r#"<w:{edge} w:val="single" w:sz="4" w:space="0" w:color="auto"/>"#
        );
    }
    borders.push_str("</w:tblBorders>");
    borders
}

/// A cell of `width` twips that holds `content`, with the cell properties `properties`.
fn cell(width: u32, properties: &str, content: &str) -> String {
    format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/>{properties}</w:tcPr>{content}</w:tc>"#
    )
}

/// The region's table: two columns, [`TABLE_ROWS`] rows, the first column's first cell merged
/// down [`MERGED_ROWS`] rows, and the anchor of a cell in its tenth row.
fn region_table() -> String {
    let mut rows = String::new();
    for row in 0..TABLE_ROWS {
        let first = match row {
            0 => cell(
                2000,
                r#"<w:vMerge w:val="restart"/>"#,
                &paragraph(&format!("{} spans three rows", Anchor::MergedCell.marker())),
            ),
            r if r < MERGED_ROWS => cell(2000, "<w:vMerge/>", "<w:p/>"),
            r => cell(2000, "", &paragraph(&format!("Row {r:02}"))),
        };
        let text = if row == 9 {
            format!(
                "{} holds the words of row {row:02}",
                Anchor::TableCell.marker()
            )
        } else {
            format!("The second column of row {row:02}")
        };
        let second = cell(7000, "", &paragraph(&text));
        let _ = write!(rows, "<w:tr>{first}{second}</w:tr>");
    }
    format!(
        concat!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="9000" w:type="dxa"/>{borders}</w:tblPr>"#,
            r#"<w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="7000"/></w:tblGrid>{rows}</w:tbl>"#,
        ),
        borders = table_borders(),
        rows = rows,
    )
}

/// The editing region, which starts on a new page and ends with a page break.
fn region() -> String {
    let prose = paragraph(&format!(
        "{} opens the region with plain words that the caret edits, and enough of them to wrap \
         over three lines of the page, so that a letter typed in its middle keeps every line \
         where it was and the height of the paragraph stays the same.",
        Anchor::Prose.marker()
    ));
    let next = paragraph(&format!(
        "{} follows the first prose paragraph with one line of words.",
        Anchor::ProseNext.marker()
    ));
    let control = format!(
        r#"<w:sdt><w:sdtPr><w:id w:val="101"/></w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>"#,
        paragraph(&format!(
            "{} is the text inside the content control.",
            Anchor::ContentControl.marker()
        ))
    );
    let list = [
        list_item(
            1,
            0,
            &format!(
                "{} is the first item of the list",
                Anchor::ListItem.marker()
            ),
        ),
        list_item(1, 1, "The second item is one level in"),
        list_item(1, 2, "The third item is two levels in"),
        list_item(1, 0, "The fourth item is back at the first level"),
        list_item(1, 0, "The fifth item ends the list"),
    ]
    .concat();
    let link = format!(
        r#"<w:p>{}<w:hyperlink r:id="rIdLink">{}</w:hyperlink>{}</w:p>"#,
        run(&format!("{} points to ", Anchor::Link.marker())),
        run("the linked words"),
        run(" and goes on after them."),
    );
    let heading = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr>{}</w:p>"#,
        run(&format!("{} names the table", Anchor::Heading.marker()))
    );
    let after_heading = paragraph(&format!(
        "{} follows the heading with words that wrap over two lines of the page, and the \
         heading stays on the page with it.",
        Anchor::AfterHeading.marker()
    ));
    [
        prose,
        next,
        control,
        picture_paragraph(),
        list,
        link,
        heading,
        after_heading,
        region_table(),
        paragraph_then_page_break("The paragraph after the table ends the region."),
    ]
    .concat()
}

/// The default header and footer of the relationships `rIdHeader` and `rIdFooter`, which a
/// section's properties name.
const HEADER_AND_FOOTER: &str = concat!(
    r#"<w:headerReference w:type="default" r:id="rIdHeader"/>"#,
    r#"<w:footerReference w:type="default" r:id="rIdFooter"/>"#,
);

/// The page of every section: a Letter page with margins of one inch.
const PAGE: &str = concat!(
    r#"<w:pgSz w:w="12240" w:h="15840"/>"#,
    r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
);

/// The start of a section on the page where the section before it ends.
const CONTINUOUS: &str = r#"<w:type w:val="continuous"/>"#;

/// The DOCX package of the body `body`, with the header, the footer with the page number and
/// the number of pages, the picture, the numbering and the hyperlink that the region names. The
/// body's last section starts on the page where the section before it ends, so that a section
/// of columns before it balances its columns.
fn package_of(body: &str) -> Result<Vec<u8>, String> {
    let document = format!(
        r#"<w:document xmlns:w="{MAIN}" xmlns:r="{RELATIONSHIPS}" xmlns:wp="{WP}" xmlns:a="{A}" xmlns:pic="{PIC}"><w:body>{body}<w:sectPr>{HEADER_AND_FOOTER}{CONTINUOUS}{PAGE}</w:sectPr></w:body></w:document>"#
    );
    let header = format!(
        r#"<w:hdr xmlns:w="{MAIN}"><w:p>{}</w:p></w:hdr>"#,
        run("The header of every page")
    );
    let footer = format!(
        r#"<w:ftr xmlns:w="{MAIN}"><w:p>{}<w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple>{}<w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p></w:ftr>"#,
        run("Page "),
        run(" of ")
    );
    let content_types = format!(
        concat!(
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
            r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
            r#"<Default Extension="xml" ContentType="application/xml"/>"#,
            r#"<Default Extension="png" ContentType="image/png"/>"#,
            r#"<Override PartName="/word/document.xml" ContentType="{word}.document.main+xml"/>"#,
            r#"<Override PartName="/word/header1.xml" ContentType="{word}.header+xml"/>"#,
            r#"<Override PartName="/word/footer1.xml" ContentType="{word}.footer+xml"/>"#,
            r#"<Override PartName="/word/numbering.xml" ContentType="{word}.numbering+xml"/>"#,
            r#"<Override PartName="/word/styles.xml" ContentType="{word}.styles+xml"/>"#,
            "</Types>",
        ),
        word = WORD_TYPE,
    );
    let package_relationships = relationships_of(
        "",
        &[relationship("main", "officeDocument", DOCUMENT, false)],
    );
    let document_relationships = relationships_of(
        DOCUMENT,
        &[
            relationship("rIdHeader", "header", "header1.xml", false),
            relationship("rIdFooter", "footer", "footer1.xml", false),
            relationship("rIdPicture", "image", "media/picture.png", false),
            relationship("rIdNumbering", "numbering", "numbering.xml", false),
            relationship("rIdStyles", "styles", "styles.xml", false),
            relationship("rIdLink", "hyperlink", "https://example.com/", true),
        ],
    );
    let (numbering, styles) = (numbering_part(), styles_part());
    let parts: [(&str, &[u8]); 9] = [
        (CONTENT_TYPES_PART, content_types.as_bytes()),
        (&package_relationships.0, package_relationships.1.as_bytes()),
        (DOCUMENT, document.as_bytes()),
        (
            &document_relationships.0,
            document_relationships.1.as_bytes(),
        ),
        ("word/header1.xml", header.as_bytes()),
        ("word/footer1.xml", footer.as_bytes()),
        ("word/media/picture.png", TINY_PNG),
        ("word/numbering.xml", numbering.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
    ];
    write_new_package(&parts, &Limits::default()).map_err(|error| error.to_string())
}

/// The relationship element of the ID `id`, the type `kind` under [`RELATIONSHIPS`] and the
/// target `target`, which lies outside the package when `external`.
fn relationship(id: &str, kind: &str, target: &str, external: bool) -> String {
    let mode = if external {
        r#" TargetMode="External""#
    } else {
        ""
    };
    format!(r#"<Relationship Id="{id}" Type="{RELATIONSHIPS}/{kind}" Target="{target}"{mode}/>"#)
}

/// The name and the content of the relationships part of the part `source`, or of the package
/// for `""`, that holds `relationships`.
fn relationships_of(source: &str, relationships: &[String]) -> (String, String) {
    (
        relationships_part(source),
        format!(
            r#"<Relationships xmlns="{RELATIONSHIPS_NAMESPACE}">{}</Relationships>"#,
            relationships.concat()
        ),
    )
}

/// The kitchen-sink document of `pages` pages, at least [`MIN_PAGES`]: the region in the
/// middle, with the pages of padding split between before and after it.
///
/// # Errors
///
/// Returns an error if `pages` leaves no page of padding on either side or the package cannot be
/// written.
pub fn kitchen_sink(pages: usize) -> Result<SyntheticDocument, String> {
    if pages < MIN_PAGES {
        return Err(format!(
            "a kitchen-sink document of {pages} pages has no padding"
        ));
    }
    let padding = pages - REGION_PAGES;
    let before = padding / 2;
    let after = padding - before;
    let mut body = String::new();
    for page in 0..before {
        if page == 0 {
            body.push_str(&columns_padding_page(page));
        } else {
            body.push_str(&padding_page(page, false));
        }
    }
    body.push_str(&region());
    for page in 0..after {
        body.push_str(&padding_page(before + page, page + 1 == after));
    }
    Ok(SyntheticDocument {
        name: format!("kitchen sink of {pages} pages"),
        docx: package_of(&body)?,
        pages: Some(pages),
    })
}

/// A document whose one construct makes its edit expensive by its nature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Pathology {
    /// One paragraph of several pages.
    HugeParagraph,
    /// A word of several lines without a break opportunity.
    LongWord,
    /// Tables nested in a cell of a table, six deep.
    NestedTables,
    /// A table whose columns fit the widths of its text.
    AutofitTable,
    /// A numbered list of many items, which an edit of its first item numbers again.
    LongList,
}

impl Pathology {
    /// Every pathology.
    pub const ALL: [Self; 5] = [
        Self::HugeParagraph,
        Self::LongWord,
        Self::NestedTables,
        Self::AutofitTable,
        Self::LongList,
    ];

    /// The anchor of the place of its edit.
    #[must_use]
    pub const fn anchor(self) -> Anchor {
        match self {
            Self::HugeParagraph => Anchor::HugeParagraph,
            Self::LongWord => Anchor::LongWord,
            Self::NestedTables => Anchor::NestedCell,
            Self::AutofitTable => Anchor::AutofitCell,
            Self::LongList => Anchor::FirstListItem,
        }
    }

    /// The body of its document.
    fn body(self) -> String {
        match self {
            Self::HugeParagraph => {
                let mut text = format!(
                    "{} starts a paragraph of many pages.",
                    Anchor::HugeParagraph.marker()
                );
                for n in 0..1_500 {
                    let _ = write!(text, " Sentence {n:04} of the huge paragraph goes on.");
                }
                paragraph(&text)
            }
            Self::LongWord => {
                let word: String = "abcdefghij".repeat(400);
                [
                    paragraph(&format!(
                        "{} {word} ends the long word.",
                        Anchor::LongWord.marker()
                    )),
                    paragraph("A short paragraph follows the long word."),
                ]
                .concat()
            }
            Self::NestedTables => {
                let mut inner = paragraph(&format!(
                    "{} is the innermost cell.",
                    Anchor::NestedCell.marker()
                ));
                for depth in 0..6 {
                    inner = format!(
                        concat!(
                            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/>{borders}</w:tblPr>"#,
                            r#"<w:tblGrid><w:gridCol w:w="{width}"/></w:tblGrid><w:tr>{cell}</w:tr></w:tbl><w:p/>"#,
                        ),
                        borders = table_borders(),
                        width = 9000 - 600 * depth,
                        cell = cell(9000 - 600 * depth, "", &inner),
                    );
                }
                [inner, paragraph("A paragraph follows the nested tables.")].concat()
            }
            Self::AutofitTable => {
                let mut rows = String::new();
                for row in 0..20 {
                    rows.push_str("<w:tr>");
                    for column in 0..4 {
                        let text = if row == 0 && column == 0 {
                            format!("{} short", Anchor::AutofitCell.marker())
                        } else {
                            "word ".repeat(1 + (row * 3 + column * 5) % 7)
                        };
                        let _ = write!(
                            rows,
                            r#"<w:tc><w:tcPr><w:tcW w:w="0" w:type="auto"/></w:tcPr>{}</w:tc>"#,
                            paragraph(text.trim_end())
                        );
                    }
                    rows.push_str("</w:tr>");
                }
                format!(
                    concat!(
                        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblLayout w:type="autofit"/>{borders}</w:tblPr>"#,
                        r#"<w:tblGrid><w:gridCol/><w:gridCol/><w:gridCol/><w:gridCol/></w:tblGrid>{rows}</w:tbl><w:p/>"#,
                    ),
                    borders = table_borders(),
                    rows = rows,
                )
            }
            Self::LongList => {
                let mut items = list_item(
                    2,
                    0,
                    &format!("{} is the first item", Anchor::FirstListItem.marker()),
                );
                for n in 1..300 {
                    items.push_str(&list_item(2, 0, &format!("Item {n:03} of the long list")));
                }
                items
            }
        }
    }

    /// Its document.
    ///
    /// # Errors
    ///
    /// Returns an error if the package cannot be written.
    pub fn document(self) -> Result<SyntheticDocument, String> {
        Ok(SyntheticDocument {
            name: format!("{self:?}"),
            docx: package_of(&self.body())?,
            pages: None,
        })
    }
}

#[cfg(test)]
mod tests;
