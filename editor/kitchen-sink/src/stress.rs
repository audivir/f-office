//! The stress documents (**Stress shape**): each grows in one dimension of its own, not in pages
//! of padding, such as the rows of a table or the number of tracked changes, and holds the place
//! of its edit, marked by an anchor ([`Anchor`]), in the middle of that dimension. The scale of a
//! document counts that dimension, so that a test compares the work of the same edit at two
//! scales: the work of a local edit that grows with the scale is work outside the edit.

use std::fmt::Write as _;

use super::package::{Note, Part, main_document, one_pixel_png, word_package};
use super::{A, Anchor, PIC, SyntheticDocument, cell, paragraph, run, styles_part, table_borders};

/// The section's properties of a stress document: a Letter page with margins of one inch.
const SECTION: &str = concat!(
    r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/>"#,
    r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
    "</w:sectPr>",
);

/// The sentences of the long paragraph on a page, about: lines of about 90 characters and 40
/// lines on a page.
const SENTENCES_PER_PAGE: usize = 70;

/// The tracked changes of each paragraph of the tracked changes' document.
const CHANGES_PER_PARAGRAPH: usize = 10;

/// The author and the date of each tracked change.
const REVISION: &str = r#"w:author="Kitchen sink" w:date="2026-01-01T00:00:00Z""#;

/// A document that grows in one dimension other than its pages of padding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stress {
    /// One paragraph of about a given number of pages, with the edit's place in its middle.
    LongParagraph,
    /// A table of a given number of rows, with the edit's place in the cell of its middle row.
    LongTable,
    /// Paragraphs that hold a given number of tracked insertions and deletions, ten in each,
    /// with the edit's place in a paragraph of plain words in their middle.
    TrackedChanges,
    /// A given number of paragraphs, each beside a picture of a file of its own that floats at
    /// its right and that its text wraps around, with the edit's place in the middle one.
    FloatingPictures,
    /// A given number of paragraphs, each with a footnote and an endnote, with the edit's place
    /// in the middle one.
    Notes,
    /// A table of contents of a given number of headings, whose page numbers are PAGEREF fields
    /// that the layout of the headings fills, with the edit's place in the paragraph after the
    /// middle heading.
    TableOfContents,
    /// A given number of paragraphs of Chinese and of Arabic text by turns, with the edit's place
    /// in a paragraph of Latin words in their middle.
    Scripts,
}

impl Stress {
    /// Every stress shape.
    pub const ALL: [Self; 7] = [
        Self::LongParagraph,
        Self::LongTable,
        Self::TrackedChanges,
        Self::FloatingPictures,
        Self::Notes,
        Self::TableOfContents,
        Self::Scripts,
    ];

    /// The scales that a test of a pull request compares, the smaller first, and the scale of a
    /// run by hand or at night.
    #[must_use]
    pub const fn scales(self) -> [usize; 3] {
        match self {
            Self::LongParagraph => [1, 5, 20],
            Self::LongTable => [50, 500, 5_000],
            Self::TrackedChanges => [200, 2_000, 10_000],
            Self::FloatingPictures => [10, 100, 1_000],
            Self::Notes | Self::TableOfContents | Self::Scripts => [20, 200, 2_000],
        }
    }

    /// What its scale counts, for messages.
    #[must_use]
    pub const fn unit(self) -> &'static str {
        match self {
            Self::LongParagraph => "pages",
            Self::LongTable => "rows",
            Self::TrackedChanges => "tracked changes",
            Self::FloatingPictures => "pictures",
            Self::Notes => "notes",
            Self::TableOfContents => "headings",
            Self::Scripts => "paragraphs",
        }
    }

    /// The smallest scale: a page of the long paragraph, else two of its units, so that the
    /// edit's place has one before it and one after it.
    #[must_use]
    pub const fn least_scale(self) -> usize {
        match self {
            Self::LongParagraph => 1,
            _ => 2,
        }
    }

    /// The anchor of the place of its edit.
    #[must_use]
    pub const fn anchor(self) -> Anchor {
        match self {
            Self::LongParagraph => Anchor::LongParagraph,
            Self::LongTable => Anchor::LongTableCell,
            Self::TrackedChanges => Anchor::AmongTrackedChanges,
            Self::FloatingPictures => Anchor::BesidePicture,
            Self::Notes => Anchor::NoteReference,
            Self::TableOfContents => Anchor::Contents,
            Self::Scripts => Anchor::AmongScripts,
        }
    }

    /// Its document at the scale `scale`, in [`Self::unit`].
    ///
    /// # Errors
    ///
    /// Returns an error if `scale` is below [`Self::least_scale`], or if the package cannot be
    /// written.
    pub fn document(self, scale: usize) -> Result<SyntheticDocument, String> {
        if scale < self.least_scale() {
            return Err(format!(
                "a {self:?} document of {scale} {} leaves no place before or after its edit's",
                self.unit()
            ));
        }
        let styles = styles_part();
        let mut parts = vec![Part::Xml {
            id: "rIdStyles",
            kind: "styles",
            name: "styles.xml",
            xml: &styles,
        }];
        let (body, pictures) = match self {
            Self::LongParagraph => (long_paragraph(scale), Vec::new()),
            Self::LongTable => (long_table(scale), Vec::new()),
            Self::TrackedChanges => (tracked_changes(scale), Vec::new()),
            Self::FloatingPictures => (
                floating_pictures(scale),
                (0..scale).map(picture_file).collect(),
            ),
            Self::Notes => (noted_paragraphs(scale), Vec::new()),
            Self::TableOfContents => (table_of_contents(scale), Vec::new()),
            Self::Scripts => (scripts(scale), Vec::new()),
        };
        let notes: Vec<(Note, String)> = if self == Self::Notes {
            [Note::Footnote, Note::Endnote]
                .into_iter()
                .map(|note| (note, notes_part(note, scale)))
                .collect()
        } else {
            Vec::new()
        };
        parts.extend(notes.iter().map(|(note, xml)| Part::Xml {
            id: note.kind(),
            kind: note.kind(),
            name: note.file(),
            xml,
        }));
        parts.extend(
            pictures
                .iter()
                .map(|(id, name, bytes)| Part::Png { id, name, bytes }),
        );
        Ok(SyntheticDocument {
            name: format!("{self:?} of {scale} {}", self.unit()),
            docx: word_package(&main_document(&format!("{body}{SECTION}")), &parts)?,
            pages: None,
        })
    }
}

/// The sentence number `n` of a stress document's plain text.
fn sentence(n: usize) -> String {
    format!("Sentence {n:05} of the stress document goes on with plain words.")
}

/// One paragraph of about `pages` pages, the anchor's word in the middle of its sentences.
fn long_paragraph(pages: usize) -> String {
    let sentences = pages * SENTENCES_PER_PAGE;
    let mut text = String::new();
    for n in 0..sentences {
        if n == sentences / 2 {
            let _ = write!(
                text,
                "{} marks the middle. ",
                Anchor::LongParagraph.marker()
            );
        }
        let _ = write!(text, "{} ", sentence(n));
    }
    [
        paragraph("A short paragraph stands before the long one."),
        paragraph(text.trim_end()),
        paragraph("A short paragraph follows the long one."),
    ]
    .concat()
}

/// A table of three columns and `rows` rows, the anchor's word in the first cell of the middle
/// row.
fn long_table(rows: usize) -> String {
    let mut out = String::new();
    for row in 0..rows {
        out.push_str("<w:tr>");
        for column in 0..3 {
            let text = if row == rows / 2 && column == 0 {
                format!("{} holds row {row:05}", Anchor::LongTableCell.marker())
            } else {
                format!("Row {row:05} column {column}")
            };
            out.push_str(&cell(3000, "", &paragraph(&text)));
        }
        out.push_str("</w:tr>");
    }
    format!(
        concat!(
            r#"{before}<w:tbl><w:tblPr><w:tblW w:w="9000" w:type="dxa"/>{borders}</w:tblPr>"#,
            r#"<w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>"#,
            r#"{rows}</w:tbl>{after}"#,
        ),
        before = paragraph("A short paragraph stands before the table."),
        borders = table_borders(),
        rows = out,
        after = paragraph("A short paragraph follows the table."),
    )
}

/// Paragraphs of `changes` tracked changes, an insertion and a deletion by turns between plain
/// words, ten in each paragraph, and the anchor's paragraph of plain words among them after half
/// of them.
fn tracked_changes(changes: usize) -> String {
    let paragraphs = changes.div_ceil(CHANGES_PER_PARAGRAPH);
    let mut out = String::new();
    for index in 0..paragraphs {
        if index == paragraphs / 2 {
            out.push_str(&paragraph(&format!(
                "{} stands among the tracked changes with plain words.",
                Anchor::AmongTrackedChanges.marker()
            )));
        }
        out.push_str("<w:p>");
        let first = index * CHANGES_PER_PARAGRAPH;
        for id in first..changes.min(first + CHANGES_PER_PARAGRAPH) {
            out.push_str(&run("plain words "));
            if id % 2 == 0 {
                let _ = write!(
                    out,
                    r#"<w:ins w:id="{id}" {REVISION}>{}</w:ins>"#,
                    run(&format!("inserted words {id:05} "))
                );
            } else {
                let _ = write!(
                    out,
                    r#"<w:del w:id="{id}" {REVISION}><w:r><w:delText xml:space="preserve">deleted words {id:05} </w:delText></w:r></w:del>"#
                );
            }
        }
        out.push_str("</w:p>");
    }
    out
}

/// The relationship ID, the file name and the bytes of the picture number `n` of the floating
/// pictures' document, each of a color of its own.
fn picture_file(n: usize) -> (String, String, Vec<u8>) {
    let [_, _, high, low] = u32::try_from(n).unwrap_or(u32::MAX).to_be_bytes();
    (
        format!("rIdPicture{n}"),
        format!("picture{n}.png"),
        one_pixel_png([high, low, 0x80, 0xFF]),
    )
}

/// `pictures` paragraphs, each beside the picture of its own file that floats at the right of
/// its column and that its text wraps around on both sides, the anchor's word in the middle one.
fn floating_pictures(pictures: usize) -> String {
    let mut out = String::new();
    for n in 0..pictures {
        let id = n + 1;
        let words = if n == pictures / 2 {
            format!(
                "{} wraps around its picture.",
                Anchor::BesidePicture.marker()
            )
        } else {
            format!("Paragraph {n:05} wraps around its picture.")
        };
        let text = [words, sentence(n), sentence(n + 1), sentence(n + 2)].join(" ");
        let _ = write!(
            out,
            concat!(
                r#"<w:p><w:r><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" "#,
                r#"simplePos="0" relativeHeight="{id}" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1">"#,
                r#"<wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:align>right</wp:align></wp:positionH>"#,
                r#"<wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV>"#,
                r#"<wp:extent cx="914400" cy="457200"/><wp:effectExtent l="0" t="0" r="0" b="0"/>"#,
                r#"<wp:wrapSquare wrapText="bothSides"/><wp:docPr id="{id}" name="Picture {id}"/><wp:cNvGraphicFramePr/>"#,
                r#"<a:graphic xmlns:a="{a}"><a:graphicData uri="{pic}"><pic:pic xmlns:pic="{pic}">"#,
                r#"<pic:nvPicPr><pic:cNvPr id="{id}" name="picture{n}.png"/><pic:cNvPicPr/></pic:nvPicPr>"#,
                r#"<pic:blipFill><a:blip r:embed="rIdPicture{n}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>"#,
                r#"<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="457200"/></a:xfrm>"#,
                r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic>"#,
                r#"</wp:anchor></w:drawing></w:r>{text}</w:p>"#,
            ),
            id = id,
            n = n,
            a = A,
            pic = PIC,
            text = run(&text),
        );
    }
    out
}

/// `notes` paragraphs, each with a footnote and an endnote of its number after its words, the
/// anchor's word in the middle one.
fn noted_paragraphs(notes: usize) -> String {
    let mut out = String::new();
    for n in 0..notes {
        let id = n + 1;
        let words = if n == notes / 2 {
            format!(
                "{} carries a footnote and an endnote",
                Anchor::NoteReference.marker()
            )
        } else {
            format!("Paragraph {n:05} carries a footnote and an endnote")
        };
        let _ = write!(
            out,
            "<w:p>{}{}{}{}</w:p>",
            run(&words),
            Note::Footnote.reference(id),
            run(" and more words"),
            Note::Endnote.reference(id),
        );
    }
    out
}

/// The part of `notes` notes of the kind `note`, numbered from 1.
fn notes_part(note: Note, notes: usize) -> String {
    let texts: Vec<(usize, String)> = (1..=notes)
        .map(|id| (id, format!(" The {} number {id:05}.", note.kind())))
        .collect();
    note.part(&texts)
}

/// A run of a field's character `kind`: `begin`, `separate` or `end`.
fn field_char(kind: &str) -> String {
    format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#)
}

/// A run of a field's instruction `instruction`.
fn instruction(instruction: &str) -> String {
    format!(r#"<w:r><w:instrText xml:space="preserve"> {instruction} </w:instrText></w:r>"#)
}

/// A table of contents of `headings` headings, as Word writes one: a TOC field whose result holds
/// a line for each heading with a PAGEREF field of the heading's bookmark, then the headings of
/// outline level 1, each with a paragraph of words after it, the anchor's word in the paragraph
/// after the middle heading.
fn table_of_contents(headings: usize) -> String {
    const TABS: &str =
        r#"<w:pPr><w:tabs><w:tab w:val="right" w:leader="dot" w:pos="9350"/></w:tabs></w:pPr>"#;
    let mut out = String::new();
    for n in 0..headings {
        let start = if n == 0 {
            [
                field_char("begin"),
                instruction(r#"TOC \o "1-3" \h \z \u"#),
                field_char("separate"),
            ]
            .concat()
        } else {
            String::new()
        };
        let _ = write!(
            out,
            "<w:p>{TABS}{start}{}<w:r><w:tab/></w:r>{}{}{}{}{}</w:p>",
            run(&format!("Heading {n:05}")),
            field_char("begin"),
            instruction(&format!(r"PAGEREF _Toc{n:05} \h")),
            field_char("separate"),
            run("1"),
            field_char("end"),
        );
    }
    let _ = write!(out, "<w:p>{}</w:p>", field_char("end"));
    for n in 0..headings {
        let _ = write!(
            out,
            r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:bookmarkStart w:id="{n}" w:name="_Toc{n:05}"/>{}<w:bookmarkEnd w:id="{n}"/></w:p>"#,
            run(&format!("Heading {n:05}"))
        );
        let words = if n == headings / 2 {
            format!("{} follows the middle heading.", Anchor::Contents.marker())
        } else {
            sentence(n)
        };
        out.push_str(&paragraph(&format!("{words} {}", sentence(n + 1))));
    }
    out
}

/// A sentence of Chinese text.
const CHINESE: &str = "这是用于测试排版的中文句子，它会在页面上换行。";

/// A sentence of Arabic text.
const ARABIC: &str = "هذه جملة عربية لاختبار التخطيط وهي تلتف على الصفحة. ";

/// `paragraphs` paragraphs of Chinese and of Arabic text by turns, a paragraph from right to
/// left for the Arabic, and the anchor's paragraph of Latin words among them after half of them.
fn scripts(paragraphs: usize) -> String {
    let mut out = String::new();
    for n in 0..paragraphs {
        if n == paragraphs / 2 {
            out.push_str(&paragraph(&format!(
                "{} stands among the scripts with Latin words.",
                Anchor::AmongScripts.marker()
            )));
        }
        if n % 2 == 0 {
            let _ = write!(
                out,
                r#"<w:p><w:r><w:rPr><w:rFonts w:hint="eastAsia"/><w:lang w:eastAsia="zh-CN"/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
                CHINESE.repeat(4)
            );
        } else {
            let _ = write!(
                out,
                r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/><w:lang w:bidi="ar-SA"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                ARABIC.repeat(3).trim_end()
            );
        }
    }
    out
}
