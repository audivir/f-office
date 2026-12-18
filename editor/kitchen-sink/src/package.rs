//! The package writer of the synthetic documents: a main document and the parts that it relates
//! to, each with its relationship and its content type, written by the package writer of
//! `f-office-opc`.

use std::fmt::Write as _;

use f_office_opc::{CONTENT_TYPES_PART, Limits, write_new_package};

use super::{
    A, DOCUMENT, MAIN, PIC, RELATIONSHIPS, WORD_TYPE, WP, relationship, relationships_of, run,
};

/// The namespace of the elements of Office Math, which a paragraph of an equation uses.
const MATH: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";

/// A part that the main document of a synthetic document relates to.
#[derive(Clone, Copy, Debug)]
pub enum Part<'a> {
    /// An XML part of WordprocessingML.
    Xml {
        /// The ID of its relationship from the main document.
        id: &'a str,
        /// Its kind, which names both its relationship type and its content type, such as
        /// `footnotes` or `styles`.
        kind: &'a str,
        /// Its file name in the folder `word/`.
        name: &'a str,
        /// Its content.
        xml: &'a str,
    },
    /// A PNG picture.
    Png {
        /// The ID of its relationship from the main document.
        id: &'a str,
        /// Its file name in the folder `word/media/`.
        name: &'a str,
        /// The bytes of its file.
        bytes: &'a [u8],
    },
    /// A hyperlink outside the package.
    Hyperlink {
        /// The ID of its relationship from the main document.
        id: &'a str,
        /// The address that it links to.
        url: &'a str,
    },
}

/// The main document of `body`, the children of its `w:body`, with the prefixes of
/// WordprocessingML, of relationships, of drawings, of pictures and of Office Math declared.
#[must_use]
pub fn main_document(body: &str) -> String {
    format!(
        r#"<w:document xmlns:w="{MAIN}" xmlns:r="{RELATIONSHIPS}" xmlns:wp="{WP}" xmlns:a="{A}" xmlns:pic="{PIC}" xmlns:m="{MATH}"><w:body>{body}</w:body></w:document>"#
    )
}

/// The XML of a part of WordprocessingML whose root element `w:{root}` holds `content`, with the
/// prefixes of WordprocessingML and of relationships declared.
#[must_use]
pub fn word_part(root: &str, content: &str) -> String {
    format!(r#"<w:{root} xmlns:w="{MAIN}" xmlns:r="{RELATIONSHIPS}">{content}</w:{root}>"#)
}

/// A kind of note, with its part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Note {
    /// A footnote, at the foot of the page of its reference.
    Footnote,
    /// An endnote, at the end of the document.
    Endnote,
}

/// The names that WordprocessingML gives a kind of note.
#[derive(Clone, Copy, Debug)]
struct NoteNames {
    /// The element of one note, which the element of a reference to it starts with.
    element: &'static str,
    /// The kind of its part, which names the part's relationship type, content type and root
    /// element.
    kind: &'static str,
    /// The file name of its part in the folder `word/`.
    file: &'static str,
}

impl Note {
    /// Its names.
    const fn names(self) -> NoteNames {
        match self {
            Self::Footnote => NoteNames {
                element: "footnote",
                kind: "footnotes",
                file: "footnotes.xml",
            },
            Self::Endnote => NoteNames {
                element: "endnote",
                kind: "endnotes",
                file: "endnotes.xml",
            },
        }
    }

    /// The kind of its part, which names the part's relationship type, content type and root
    /// element.
    #[must_use]
    pub const fn kind(self) -> &'static str {
        self.names().kind
    }

    /// The file name of its part in the folder `word/`.
    #[must_use]
    pub const fn file(self) -> &'static str {
        self.names().file
    }

    /// The element of one note.
    const fn element(self) -> &'static str {
        self.names().element
    }

    /// The run of the body that refers to the note `id`, a superscript mark.
    #[must_use]
    pub fn reference(self, id: usize) -> String {
        format!(
            r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:{}Reference w:id="{id}"/></w:r>"#,
            self.element()
        )
    }

    /// The XML of its part, of the separator and the continuation separator that Word writes
    /// first and of `notes`, each its ID and the text after its mark, in one paragraph.
    #[must_use]
    pub fn part(self, notes: &[(usize, String)]) -> String {
        let note = self.element();
        let mut content = format!(
            concat!(
                r#"<w:{note} w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:{note}>"#,
                r#"<w:{note} w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:{note}>"#,
            ),
            note = note,
        );
        for (id, text) in notes {
            let _ = write!(
                content,
                r#"<w:{note} w:id="{id}"><w:p><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:{note}Ref/></w:r>{}</w:p></w:{note}>"#,
                run(text)
            );
        }
        word_part(self.kind(), &content)
    }
}

/// The DOCX package of the main document `document` and the parts `parts`, in their order.
///
/// # Errors
///
/// Returns an error if the package writer refuses the parts.
pub fn word_package(document: &str, parts: &[Part<'_>]) -> Result<Vec<u8>, String> {
    let mut content_types = String::from(concat!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
        r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
        r#"<Default Extension="xml" ContentType="application/xml"/>"#,
        r#"<Default Extension="png" ContentType="image/png"/>"#,
    ));
    let mut type_of = |name: &str, kind: &str| {
        let _ = write!(
            content_types,
            r#"<Override PartName="/{name}" ContentType="{WORD_TYPE}.{kind}+xml"/>"#
        );
    };
    type_of(DOCUMENT, "document.main");
    let mut relationships = Vec::with_capacity(parts.len());
    let mut files: Vec<(String, &[u8])> = Vec::with_capacity(parts.len());
    for part in parts {
        match *part {
            Part::Xml {
                id,
                kind,
                name,
                xml,
            } => {
                type_of(&format!("word/{name}"), kind);
                relationships.push(relationship(id, kind, name, false));
                files.push((format!("word/{name}"), xml.as_bytes()));
            }
            Part::Png { id, name, bytes } => {
                relationships.push(relationship(id, "image", &format!("media/{name}"), false));
                files.push((format!("word/media/{name}"), bytes));
            }
            Part::Hyperlink { id, url } => {
                relationships.push(relationship(id, "hyperlink", url, true));
            }
        }
    }
    content_types.push_str("</Types>");
    let package_relationships = relationships_of(
        "",
        &[relationship("main", "officeDocument", DOCUMENT, false)],
    );
    let document_relationships = relationships_of(DOCUMENT, &relationships);
    let mut all: Vec<(&str, &[u8])> = vec![
        (CONTENT_TYPES_PART, content_types.as_bytes()),
        (&package_relationships.0, package_relationships.1.as_bytes()),
        (DOCUMENT, document.as_bytes()),
        (
            &document_relationships.0,
            document_relationships.1.as_bytes(),
        ),
    ];
    all.extend(files.iter().map(|(name, bytes)| (name.as_str(), *bytes)));
    write_new_package(&all, &Limits::default()).map_err(|error| error.to_string())
}

/// A PNG picture of one pixel of the color `rgba`, whose bytes differ for each color: a test
/// that needs distinct picture files takes one color for each.
#[must_use]
pub fn one_pixel_png(rgba: [u8; 4]) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        let length = u32::try_from(data.len()).unwrap_or(u32::MAX);
        png.extend_from_slice(&length.to_be_bytes());
        let start = png.len();
        png.extend_from_slice(kind);
        png.extend_from_slice(data);
        let crc = crc32(png.get(start..).unwrap_or_default());
        png.extend_from_slice(&crc.to_be_bytes());
    };
    // One pixel, 8 bits a channel, true color with alpha.
    chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
    // The row's filter byte and its pixel, in one stored block of a zlib stream.
    let [red, green, blue, alpha] = rgba;
    let row = [0, red, green, blue, alpha];
    let mut zlib = vec![0x78, 0x01, 0x01, 5, 0, 0xFA, 0xFF];
    zlib.extend_from_slice(&row);
    zlib.extend_from_slice(&adler32(&row).to_be_bytes());
    chunk(b"IDAT", &zlib);
    chunk(b"IEND", &[]);
    png
}

/// The CRC-32 of PNG's chunks (ISO 3309) of `bytes`.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// The Adler-32 checksum of a zlib stream (RFC 1950) of `bytes`.
fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}
