use f_office_opc::{Limits, Package};

use super::package::one_pixel_png;
use super::stress::Stress;
use super::{Pathology, RELATIONSHIPS, kitchen_sink};

/// The relationships of the main document of `docx`, as ID, type, target and whether external.
fn document_relationships(docx: &[u8]) -> Vec<(String, String, String, bool)> {
    let package = Package::open(docx, &Limits::default()).expect("the package opens");
    let main = package.main_document().expect("a main document");
    assert_eq!(main, "word/document.xml");
    package
        .relationships(&main)
        .expect("the main document's relationships")
        .relationships
        .iter()
        .map(|rel| {
            (
                rel.id.clone(),
                rel.rel_type.clone(),
                rel.target.clone(),
                rel.external,
            )
        })
        .collect()
}

#[test]
fn a_kitchen_sink_opens_with_each_part_that_its_main_document_names() {
    let sink = kitchen_sink(6).expect("the kitchen sink");
    let package = Package::open(&sink.docx, &Limits::default()).expect("the package opens");
    let relationships = document_relationships(&sink.docx);
    let typed = |kind: &str| format!("{RELATIONSHIPS}/{kind}");
    assert_eq!(
        relationships,
        [
            ("rIdHeader", typed("header"), "word/header1.xml", false),
            ("rIdFooter", typed("footer"), "word/footer1.xml", false),
            (
                "rIdPicture",
                typed("image"),
                "word/media/picture.png",
                false
            ),
            (
                "rIdNumbering",
                typed("numbering"),
                "word/numbering.xml",
                false
            ),
            ("rIdStyles", typed("styles"), "word/styles.xml", false),
            ("rIdLink", typed("hyperlink"), "https://example.com/", true),
        ]
        .map(|(id, kind, target, external)| (
            id.to_owned(),
            kind,
            target.to_owned(),
            external
        ))
    );
    for (_, _, target, external) in &relationships {
        if !external {
            assert!(package.part(target).is_some(), "the part {target}");
        }
    }
    assert_eq!(sink.pages, Some(6));
}

#[test]
fn the_same_size_gives_the_same_bytes() {
    assert_eq!(
        kitchen_sink(8).expect("the kitchen sink").docx,
        kitchen_sink(8).expect("the kitchen sink").docx
    );
}

#[test]
fn each_pathology_opens() {
    for pathology in Pathology::ALL {
        let document = pathology.document().expect("the document");
        assert!(
            !document_relationships(&document.docx).is_empty(),
            "{pathology:?}"
        );
    }
}

#[test]
fn a_kitchen_sink_needs_a_page_of_padding_on_each_side() {
    assert!(kitchen_sink(3).is_err());
    assert!(kitchen_sink(4).is_ok());
}

/// The text of the part `name` of `docx`.
fn part_text(docx: &[u8], name: &str) -> String {
    let package = Package::open(docx, &Limits::default()).expect("the package opens");
    let bytes = package.part(name).expect("the part");
    String::from_utf8(bytes.to_vec()).expect("UTF-8")
}

#[test]
fn each_stress_shape_opens_with_its_parts_and_its_anchor_once() {
    for stress in Stress::ALL {
        let [small, large, _] = stress.scales();
        assert!(stress.least_scale() <= small && small < large, "{stress:?}");
        let document = stress.document(small).expect("the document");
        let package = Package::open(&document.docx, &Limits::default()).expect("the package opens");
        for (id, _, target, external) in document_relationships(&document.docx) {
            assert!(
                external || package.part(&target).is_some(),
                "{stress:?}: the part {target} of {id}"
            );
        }
        let main = part_text(&document.docx, "word/document.xml");
        assert_eq!(
            main.matches(stress.anchor().marker()).count(),
            1,
            "{stress:?}"
        );
    }
}

#[test]
fn a_stress_shape_grows_in_its_own_dimension() {
    let count = |stress: Stress, scale: usize, what: &str| {
        let document = stress.document(scale).expect("the document");
        let mut text = part_text(&document.docx, "word/document.xml");
        if stress == Stress::Notes {
            text = part_text(&document.docx, "word/footnotes.xml")
                + &part_text(&document.docx, "word/endnotes.xml");
        }
        text.matches(what).count()
    };
    for (stress, what, each) in [
        (Stress::LongTable, "<w:tr>", 1),
        (Stress::TrackedChanges, "<w:ins ", 0),
        (Stress::FloatingPictures, "<wp:anchor ", 1),
        (Stress::Notes, "Ref/>", 2),
        (Stress::TableOfContents, "PAGEREF _Toc", 1),
    ] {
        let [small, large, _] = stress.scales();
        if each > 0 {
            assert_eq!(count(stress, small, what), small * each, "{stress:?}");
            assert_eq!(count(stress, large, what), large * each, "{stress:?}");
        } else {
            // Insertions and deletions by turns: half of the changes are insertions.
            assert_eq!(count(stress, small, what), small / 2, "{stress:?}");
            assert_eq!(count(stress, small, "<w:del "), small / 2, "{stress:?}");
        }
    }
    let paragraph = |pages: usize| {
        let document = Stress::LongParagraph.document(pages).expect("the document");
        part_text(&document.docx, "word/document.xml")
            .matches("Sentence ")
            .count()
    };
    assert_eq!(paragraph(5), 5 * paragraph(1));
}

#[test]
fn the_same_scale_gives_the_same_bytes() {
    for stress in Stress::ALL {
        let [small, ..] = stress.scales();
        assert_eq!(
            stress.document(small).expect("the document").docx,
            stress.document(small).expect("the document").docx,
            "{stress:?}"
        );
    }
}

#[test]
fn a_stress_shape_needs_a_place_on_each_side_of_its_edit() {
    for stress in Stress::ALL {
        assert!(
            stress.document(stress.least_scale() - 1).is_err(),
            "{stress:?}"
        );
        assert!(stress.document(stress.least_scale()).is_ok(), "{stress:?}");
    }
}

#[test]
fn the_floating_pictures_are_files_of_distinct_bytes() {
    let [small, ..] = Stress::FloatingPictures.scales();
    let document = Stress::FloatingPictures
        .document(small)
        .expect("the document");
    let package = Package::open(&document.docx, &Limits::default()).expect("the package opens");
    let mut files: Vec<Vec<u8>> = (0..small)
        .map(|n| {
            package
                .part(&format!("word/media/picture{n}.png"))
                .expect("the picture")
                .to_vec()
        })
        .collect();
    files.sort();
    files.dedup();
    assert_eq!(files.len(), small);
}

#[test]
fn a_one_pixel_png_has_the_chunks_and_checksums_of_the_format() {
    let png = one_pixel_png([0x12, 0x34, 0x56, 0x78]);
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    // The header chunk and its CRC, as the region's picture writes them.
    assert_eq!(png.get(8..33), super::TINY_PNG.get(8..33));
    // The end chunk: no data, and the CRC-32 of its type.
    assert!(png.ends_with(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]));
    // The data chunk: a zlib stream of one stored block of the filter byte and the pixel, then
    // the Adler-32 of those five bytes: a = 1 + 0x12 + 0x34 + 0x56 + 0x78 = 0x115 and b is the sum
    // of a after each byte, 1 + 0x13 + 0x47 + 0x9D + 0x115 = 0x20D.
    let data = [
        0x78, 0x01, 0x01, 5, 0, 0xFA, 0xFF, 0, 0x12, 0x34, 0x56, 0x78, 0x02, 0x0D, 0x01, 0x15,
    ];
    assert_eq!(png.get(41..57), Some(data.as_slice()));
    assert_ne!(png, one_pixel_png([0x12, 0x34, 0x56, 0x79]));
}
