//! The one layout walk: the whole layout, the streaming layout that pauses after each block or
//! page, and the editor's recorded layout and its reflows lay out the same pages and the same
//! lines.

use std::fmt::Write as _;

use super::table_rows::assert_each_resume_lays_out_the_full_layout;
use super::*;
use crate::testing::{WordParts as _, docx};
use crate::text_map::TextStory;
use crate::{LaidOut, LayoutStep};

/// A Letter page with a header and a footer of their own (`h1`, `f1`), as the inside of a
/// section's `w:sectPr`.
const PAGE: &str = concat!(
    r#"<w:headerReference w:type="default" r:id="h1"/>"#,
    r#"<w:footerReference w:type="default" r:id="f1"/>"#,
    r#"<w:pgSz w:w="12240" w:h="15840"/>"#,
    r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
);

fn para(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

/// `count` paragraphs of one line each, numbered from `first`.
fn lines(first: usize, count: usize) -> String {
    (first..first + count).fold(String::new(), |mut body, i| {
        let _ = write!(body, "{}", para(&format!("Line {i:03} of the body.")));
        body
    })
}

/// A paragraph of about `lines` lines.
fn long_paragraph(lines: usize) -> String {
    para(&"Words of an edit that wrap onto many more lines of the page. ".repeat(lines * 3 / 2))
}

/// A document whose body is `body` with a last section of [`PAGE`], whose header and footer
/// each hold one line.
fn with_header_and_footer(body: &str) -> Vec<u8> {
    docx(&format!("{body}<w:sectPr>{PAGE}</w:sectPr>"))
        .plain_styles()
        .word_part(
            "h1",
            "header",
            "header1.xml",
            "hdr",
            &para("The running head"),
        )
        .word_part(
            "f1",
            "footer",
            "footer1.xml",
            "ftr",
            &para("The running foot"),
        )
        .zip()
        .unwrap()
}

/// A floating table of one cell that holds `text`; two of them in a row are one table.
fn floating_table(text: &str) -> String {
    format!(
        concat!(
            r#"<w:tbl><w:tblPr>"#,
            r#"<w:tblpPr w:leftFromText="180" w:rightFromText="180" w:vertAnchor="text" w:horzAnchor="margin" w:tblpX="0" w:tblpY="0"/>"#,
            r#"<w:tblW w:w="4000" w:type="dxa"/></w:tblPr>"#,
            r#"<w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid>"#,
            r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
        ),
        para(text)
    )
}

/// A table of `rows` rows of one cell each, which runs over pages.
fn long_table(rows: usize) -> String {
    let mut table = String::from(
        r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid>"#,
    );
    for row in 0..rows {
        let _ = write!(
            table,
            r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr>"#,
            para(&format!("Row {row:03} of the table."))
        );
    }
    table.push_str("</w:tbl>");
    table
}

/// The layout of `bytes` by the streaming layout, which pauses once the body has `max_pages`
/// more finished pages or after `max_blocks` blocks in each slice.
fn streamed(
    bytes: &[u8],
    (fonts, art): (&FontDb, &ArtPictures),
    (max_pages, max_blocks): (Option<usize>, usize),
) -> LaidOut {
    let package = Package::open(bytes, &Limits::default()).unwrap();
    let mut layout = crate::PreparedDocx::open(package, &Options::default())
        .unwrap()
        .into_incremental();
    loop {
        let step = layout.step((fonts, art), max_pages, max_blocks).unwrap();
        if let LayoutStep::Finished { laid_out, .. } = step {
            return laid_out.value;
        }
    }
}

/// Checks that `ours`, a layout of `what`, has the pages, the drawing items with their glyph
/// places, and the text map lines of `theirs`.
fn assert_same_layout(ours: &LaidOut, theirs: &LaidOut, what: &str) {
    let (our_pages, their_pages) = (ours.list.pages(), theirs.list.pages());
    assert_eq!(our_pages.len(), their_pages.len(), "{what}: page count");
    for (page, (our, their)) in our_pages.iter().zip(their_pages).enumerate() {
        assert_eq!(our.items(), their.items(), "{what}: items of page {page}");
        assert_eq!(
            ours.text_map.page(page),
            theirs.text_map.page(page),
            "{what}: lines of page {page}"
        );
    }
}

/// The text of the body lines of page `page` of `engine`.
fn body_text_of_page(engine: &EditableLayoutEngine, page: usize) -> String {
    let paragraphs = engine.text_map().story(crate::text_map::TextStory::Body);
    engine
        .text_map()
        .page(page)
        .iter()
        .filter_map(|line| {
            let paragraph = paragraphs.get(line.paragraph)?;
            paragraph.text.get(line.start as usize..line.end as usize)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The body of the document of [`every_walk_lays_out_the_same_pages_and_lines`], with `edited`
/// as its sixth block: a section that ends on a page of its own, with two floating tables that
/// are one table and a table that runs over pages, and a second section.
fn sections_and_tables(edited: &str) -> String {
    format!(
        "{}{edited}{}{}{}{}{}{}<w:p><w:pPr><w:sectPr>{PAGE}</w:sectPr></w:pPr>{}</w:p>{}",
        lines(0, 5),
        lines(6, 4),
        floating_table("First floating row"),
        floating_table("Second floating row"),
        para("After the floating tables."),
        long_table(100),
        lines(100, 30),
        "<w:r><w:t>End of the first section.</w:t></w:r>",
        lines(200, 20),
    )
}

/// The whole layout, the streaming layout with a pause after each block (also between the two
/// floating tables that are one table) or after each page, and the editor's recorded layout and
/// its reflow after an edit lay out the same pages, glyph places and lines.
#[test]
fn every_walk_lays_out_the_same_pages_and_lines() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let bytes = with_header_and_footer(&sections_and_tables(&para("Line 005 of the body.")));
    let whole = cold_layout_of(&bytes, &fonts, &art);
    assert!(
        whole.list.pages().len() >= 4,
        "the document must run over pages"
    );
    for (what, budget) in [
        ("a pause after each block", (None, 1)),
        ("a pause after each page", (Some(1), usize::MAX)),
    ] {
        let stream = streamed(&bytes, (&fonts, &art), budget);
        assert_same_layout(&stream, &whole, what);
    }
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    assert_matches_layout_of(&engine, &bytes, &fonts, &art);
    let first_page = body_text_of_page(&engine, 0);
    for row in ["First floating row", "Second floating row"] {
        assert!(first_page.contains(row), "{row} is missing: {first_page:?}");
    }

    let update = engine
        .update_paragraph(5, &long_paragraph(25), (&fonts, &art))
        .unwrap();
    assert!(!update.fast_path, "the edit must lay the pages out again");
    let edited = with_header_and_footer(&sections_and_tables(&long_paragraph(25)));
    assert_matches_layout_of(&engine, &edited, &fonts, &art);
}

/// A reflow that adds pages gives its pages the lines of their headers and footers, and keeps
/// those of the pages before and after it with their pages.
#[test]
fn a_reflow_keeps_the_lines_of_the_headers_and_footers_of_every_page() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let body = |edited: &str| format!("{}{edited}{}", lines(0, 70), lines(71, 79));
    let bytes = with_header_and_footer(&body(&para("Line 070 of the body.")));
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    assert_matches_layout_of(&engine, &bytes, &fonts, &art);
    let pages_before = engine.pages().len();

    let update = engine
        .update_paragraph(70, &long_paragraph(60), (&fonts, &art))
        .unwrap();
    assert!(
        !update.fast_path && update.reflowed_pages < update.total_pages,
        "the edit must reflow from its page's checkpoint: {update:?}"
    );
    assert!(
        engine.pages().len() > pages_before,
        "the edit must add a page"
    );
    assert_matches_layout_of(
        &engine,
        &with_header_and_footer(&body(&long_paragraph(60))),
        &fonts,
        &art,
    );
}

/// A reflow from a page inside a section that ends before a later section ends the section as a
/// whole layout does: the section's last paragraph, which ends with a page break, gives the
/// next section's first paragraph its space before.
#[test]
fn a_reflow_inside_an_earlier_section_ends_that_section_as_a_whole_layout() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let body = |edited: &str| {
        format!(
            "{}{edited}{}{}{}{}",
            lines(0, 60),
            lines(61, 9),
            concat!(
                r#"<w:p><w:pPr><w:spacing w:after="480"/><w:sectPr><w:pgSz w:w="12240" w:h="15840"/>"#,
                r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
                r#"</w:sectPr></w:pPr><w:r><w:t>End of the first section.</w:t><w:br w:type="page"/></w:r></w:p>"#,
            ),
            r#"<w:p><w:pPr><w:spacing w:before="720"/></w:pPr><w:r><w:t>Start of the second section.</w:t></w:r></w:p>"#,
            lines(100, 10),
        )
    };
    let bytes = docx_of_body(&body(&para("Line 060 of the body.")));
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    assert_matches_layout_of(&engine, &bytes, &fonts, &art);

    let update = engine
        .update_paragraph(60, &long_paragraph(25), (&fonts, &art))
        .unwrap();
    assert!(
        !update.fast_path && update.reflowed_pages < update.total_pages,
        "the edit must reflow from a page inside the first section: {update:?}"
    );
    assert_matches_layout_of(
        &engine,
        &docx_of_body(&body(&long_paragraph(25))),
        &fonts,
        &art,
    );
}

/// A paragraph with a text box that holds `text`, anchored to the page `top` EMUs down.
fn text_box_paragraph(top: u32, text: &str) -> String {
    format!(
        concat!(
            r#"<w:p><w:r><w:t>Anchor</w:t></w:r><w:r><w:drawing"#,
            r#" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing""#,
            r#" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#,
            r#" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">"#,
            r#"<wp:anchor behindDoc="0"><wp:positionH relativeFrom="page"><wp:posOffset>4572000</wp:posOffset></wp:positionH>"#,
            r#"<wp:positionV relativeFrom="page"><wp:posOffset>{top}</wp:posOffset></wp:positionV>"#,
            r#"<wp:extent cx="1270000" cy="635000"/><wp:wrapNone/><a:graphic><a:graphicData><wps:wsp>"#,
            r#"<wps:txbx><w:txbxContent>{text}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp>"#,
            r#"</a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>"#,
        ),
        top = top,
        text = para(text),
    )
}

/// A reflow that starts at a later page numbers the text boxes of its pages as a whole layout
/// does: each page counts its own frames and text boxes, so the boxes of the pages before do
/// not change the numbers of the pages that the reflow lays out.
#[test]
fn a_reflow_numbers_the_text_boxes_of_its_pages_as_a_whole_layout() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let body = |edited: &str| {
        format!(
            "{}{}{}{}{edited}{}",
            text_box_paragraph(914_400, "First box"),
            lines(1, 59),
            text_box_paragraph(1_828_800, "Second box"),
            lines(61, 5),
            lines(67, 20),
        )
    };
    let bytes = docx_of_body(&body(&para("Line 066 of the body.")));
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    assert_matches_layout_of(&engine, &bytes, &fonts, &art);
    let box_pages: Vec<usize> = (0..engine.pages().len())
        .filter(|&page| {
            engine
                .text_map()
                .page(page)
                .iter()
                .any(|line| matches!(line.story, crate::text_map::TextStory::TextBox { .. }))
        })
        .collect();
    assert_eq!(box_pages.len(), 2, "the boxes must lie on two pages");

    let update = engine
        .update_paragraph(66, &long_paragraph(5), (&fonts, &art))
        .unwrap();
    assert!(
        !update.fast_path && update.reflowed_pages < update.total_pages,
        "the edit must reflow from the page of the second box: {update:?}"
    );
    let second = crate::text_map::TextStory::TextBox {
        page: box_pages[1],
        number: 0,
    };
    assert!(
        engine
            .text_map()
            .page(box_pages[1])
            .iter()
            .any(|line| line.story == second),
        "the second box is the first box of its page"
    );
    assert_matches_layout_of(
        &engine,
        &docx_of_body(&body(&long_paragraph(5))),
        &fonts,
        &art,
    );
}

/// A list of one level with the labels `1.`, `2.` and so on, as the list 1.
const LIST: &str = r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#;

/// An item of [`LIST`] that holds `text`.
fn list_item(text: &str) -> String {
    let properties = r#"<w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>"#;
    para(text).replacen("<w:p>", &format!("<w:p>{properties}"), 1)
}

/// An item of [`LIST`] with a text box of `items`, anchored to the page `top` EMUs down.
fn item_with_box(top: u32, items: &[&str]) -> String {
    let story: String = items.iter().map(|text| list_item(text)).collect();
    text_box_paragraph(top, "BOX")
        .replacen(&para("BOX"), &story, 1)
        .replacen(
            "<w:p>",
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>"#,
            1,
        )
}

/// A document of `body` with [`LIST`].
fn listed(body: &str) -> Vec<u8> {
    docx(body)
        .plain_styles()
        .word_part("num", "numbering", "numbering.xml", "numbering", LIST)
        .zip()
        .unwrap()
}

/// Adds the labels of [`LIST`] among `items` to `found`, each with its place down the page.
fn push_labels(items: &[f_office_paint::Item], found: &mut Vec<(f_office_units::Length, String)>) {
    for item in items {
        match item {
            f_office_paint::Item::Glyphs(run) => {
                let digits = run.text.strip_suffix('.');
                if digits.is_some_and(|digits| digits.parse::<u32>().is_ok()) {
                    found.extend(run.glyphs.first().map(|glyph| (glyph.y, run.text.clone())));
                }
            }
            f_office_paint::Item::Group(group) => push_labels(&group.items, found),
            _ => {}
        }
    }
}

/// The labels of [`LIST`] on the first page of `engine`, in their order down the page.
fn labels(engine: &EditableLayoutEngine) -> Vec<String> {
    let mut found = Vec::new();
    push_labels(engine.pages()[0].items(), &mut found);
    found.sort();
    found.into_iter().map(|(_, text)| text).collect()
}

/// The lists of the text boxes count through all boxes in the order of the text, apart from the
/// body, and an item more in one box moves the numbers of the box after it.
#[test]
fn an_edit_of_a_text_box_numbers_the_later_boxes_again() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    // The later box stands above the first one, below the items of the body.
    let first = |items: &[&str]| item_with_box(6_858_000, items);
    let body = |first: &str| {
        format!(
            "{first}{}{}",
            list_item("two"),
            item_with_box(4_572_000, &["c"])
        )
    };
    let before = listed(&body(&first(&["a", "b"])));
    let mut engine =
        EditableLayoutEngine::open_bytes(&before, Options::default(), (&fonts, &art), None)
            .unwrap();
    assert_eq!(labels(&engine), ["1.", "2.", "3.", "3.", "1.", "2."]);

    let edited = first(&["a", "b", "more"]);
    engine.update_paragraph(0, &edited, (&fonts, &art)).unwrap();
    assert_eq!(labels(&engine), ["1.", "2.", "3.", "4.", "1.", "2.", "3."]);
    assert_matches_layout_of(&engine, &listed(&body(&edited)), &fonts, &art);
}

/// The boxes of the older markup count before the others, so an item more in one of them moves
/// the numbers of a box that the text anchors before it.
#[test]
fn an_edit_of_an_older_text_box_numbers_the_boxes_before_it_again() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let older = |items: &[&str]| {
        let story: String = items.iter().map(|text| list_item(text)).collect();
        format!(
            r#"<w:p><w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="position:absolute;margin-left:300pt;margin-top:540pt;width:100pt;height:80pt;mso-position-horizontal-relative:page;mso-position-vertical-relative:page"><v:textbox><w:txbxContent>{story}</w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"#
        )
    };
    let body = |last: &str| format!("{}{last}", item_with_box(4_572_000, &["c"]));
    let before = listed(&body(&older(&["a"])));
    let mut engine =
        EditableLayoutEngine::open_bytes(&before, Options::default(), (&fonts, &art), None)
            .unwrap();
    assert_eq!(labels(&engine), ["1.", "2.", "1."]);

    let edited = older(&["a", "b"]);
    engine.update_paragraph(1, &edited, (&fonts, &art)).unwrap();
    assert_eq!(labels(&engine), ["1.", "3.", "1.", "2."]);
    assert_matches_layout_of(&engine, &listed(&body(&edited)), &fonts, &art);
}

/// The lists of a header and of the footnotes count apart from the body, those of the footnotes
/// in the order of their references: an edit that adds a list item leaves the header's label,
/// and one that adds the first reference moves the numbers in the later footnotes.
#[test]
fn an_edit_numbers_the_lists_of_the_footnotes_again() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let note = |id: u32| {
        format!(
            r#"<w:footnote w:id="{id}">{}</w:footnote>"#,
            list_item("note")
        )
    };
    let refer = |id: u32| {
        para("text").replacen(
            "</w:p>",
            &format!(r#"<w:r><w:footnoteReference w:id="{id}"/></w:r></w:p>"#),
            1,
        )
    };
    let section = r#"<w:sectPr><w:headerReference w:type="default" r:id="h1"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;
    let document = |first: &str| {
        docx(&format!("{first}{}{}{section}", refer(1), refer(2)))
            .plain_styles()
            .word_part("num", "numbering", "numbering.xml", "numbering", LIST)
            .word_part("h1", "header", "header1.xml", "hdr", &list_item("head"))
            .word_part(
                "notes",
                "footnotes",
                "footnotes.xml",
                "footnotes",
                &[1, 2, 3].map(note).concat(),
            )
            .zip()
            .unwrap()
    };
    let mut engine = EditableLayoutEngine::open_bytes(
        &document(&para("text")),
        Options::default(),
        (&fonts, &art),
        None,
    )
    .unwrap();
    assert_eq!(labels(&engine), ["1.", "1.", "2."]);

    for (edited, expected) in [
        (list_item("text"), ["1.", "1.", "1.", "2."]),
        (refer(3), ["1.", "1.", "2.", "3."]),
    ] {
        engine.update_paragraph(0, &edited, (&fonts, &art)).unwrap();
        assert_eq!(labels(&engine), expected);
        assert_matches_layout_of(&engine, &document(&edited), &fonts, &art);
    }
}

/// A Letter page whose section has a title page: its first page shows the header `h2`, and the
/// later pages the header `h1`, as the inside of a section's `w:sectPr`.
const TITLE_PAGE: &str = concat!(
    r#"<w:headerReference w:type="first" r:id="h2"/>"#,
    r#"<w:headerReference w:type="default" r:id="h1"/>"#,
    r#"<w:pgSz w:w="12240" w:h="15840"/>"#,
    r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
    r#"<w:titlePg/>"#,
);

/// A document whose body is `body` with a last section of [`TITLE_PAGE`]: the header of its
/// first page reaches below the top margin and pushes that page's body down, and the header of
/// the later pages holds one line.
fn with_a_tall_first_header(body: &str) -> Vec<u8> {
    docx(&format!("{body}<w:sectPr>{TITLE_PAGE}</w:sectPr>"))
        .plain_styles()
        .word_part(
            "h1",
            "header",
            "header1.xml",
            "hdr",
            &para("The running head"),
        )
        .word_part("h2", "header", "header2.xml", "hdr", &lines(900, 8))
        .zip()
        .unwrap()
}

/// A reflow that starts on the first page of a section whose first page shows a taller header
/// starts the body of the later pages where a whole layout does, below their own header.
#[test]
fn a_reflow_from_a_title_page_starts_the_later_pages_below_their_own_header() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let body = |edited: &str| format!("{}{edited}{}", lines(0, 2), lines(3, 120));
    let bytes = with_a_tall_first_header(&body(&para("Line 002 of the body.")));
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    assert_matches_layout_of(&engine, &bytes, &fonts, &art);
    let body_top = |engine: &EditableLayoutEngine, page: usize| {
        engine
            .text_map()
            .page(page)
            .iter()
            .find(|line| line.story == crate::text_map::TextStory::Body)
            .map(|line| line.top)
    };
    assert!(
        body_top(&engine, 0) > body_top(&engine, 1),
        "the first page's header must push its body below that of the second page"
    );

    let update = engine
        .update_paragraph(2, &long_paragraph(3), (&fonts, &art))
        .unwrap();
    assert!(
        !update.fast_path,
        "the edit must lay the pages out again: {update:?}"
    );
    assert_matches_layout_of(
        &engine,
        &with_a_tall_first_header(&body(&long_paragraph(3))),
        &fonts,
        &art,
    );
}

/// Editing the first paragraph in a document whose list label introduces the flow's first tab
/// stays on the fast path instead of bailing out with `NumberingChanged` before `flow_step`
/// records `earlier_tab`.
#[test]
fn fast_path_succeeds_on_first_list_item_with_label_tab() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let numbering = r#"<w:abstractNum w:abstractNumId="2"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1)"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="2"/></w:num>"#;
    let item = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let build = |first: &str| {
        docx(&format!("{}{}", item(first), item("Second item")))
            .plain_styles()
            .word_part("num", "numbering", "numbering.xml", "numbering", numbering)
            .zip()
            .unwrap()
    };
    let before = build("First item");
    let mut engine =
        EditableLayoutEngine::open_bytes(&before, Options::default(), (&fonts, &art), None)
            .unwrap();
    let edited = item("First itemx");
    let update = engine.update_paragraph(0, &edited, (&fonts, &art)).unwrap();
    assert!(
        update.fast_path,
        "first list item edit must take fast path: {update:?}"
    );
    assert_matches_layout_of(&engine, &build("First itemx"), &fonts, &art);
}

/// A checkpoint on a page started by an explicit page break preserves `page_from_break` and
/// continuous page numbering when a continuous section immediately adopts that page.
#[test]
fn a_reflow_preserves_continuous_section_on_page_from_break() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let sect1 = concat!(
        r#"<w:sectPr>"#,
        r#"<w:headerReference w:type="default" r:id="h1"/>"#,
        r#"<w:footerReference w:type="default" r:id="f1"/>"#,
        r#"<w:pgSz w:w="11906" w:h="16838"/>"#,
        r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
        r#"</w:sectPr>"#,
    );
    let sect2 = concat!(
        r#"<w:sectPr>"#,
        r#"<w:headerReference w:type="default" r:id="h2"/>"#,
        r#"<w:footerReference w:type="default" r:id="f1"/>"#,
        r#"<w:type w:val="continuous"/>"#,
        r#"<w:pgSz w:w="11906" w:h="16838"/>"#,
        r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
        r#"</w:sectPr>"#,
    );
    let page_field_footer = concat!(
        r#"<w:p><w:r><w:t>Page </w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText> PAGE </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        r#"<w:r><w:t>1</w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
    );
    let build = |tail: &str| {
        let body = format!(
            concat!(
                r#"<w:p><w:r><w:t>Page one text</w:t></w:r></w:p>"#,
                r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#,
                r#"<w:p><w:pPr>{}</w:pPr></w:p>"#,
                r#"{}{}"#,
            ),
            sect1, tail, sect2,
        );
        docx(&body)
            .plain_styles()
            .word_part("h1", "header", "header1.xml", "hdr", &para("Section One"))
            .word_part("h2", "header", "header2.xml", "hdr", &para("Section Two"))
            .word_part("f1", "footer", "footer1.xml", "ftr", page_field_footer)
            .zip()
            .unwrap()
    };
    let before = build(&para("Short body"));
    let mut engine =
        EditableLayoutEngine::open_bytes(&before, Options::default(), (&fonts, &art), None)
            .unwrap();
    assert_eq!(engine.pages().len(), 2);
    let grown = long_paragraph(4);
    let update = engine.update_paragraph(3, &grown, (&fonts, &art)).unwrap();
    assert!(!update.fast_path);
    assert_matches_layout_of(&engine, &build(&grown), &fonts, &art);
}

/// A paragraph with `w:spacing w:before` that overflows naturally onto a new page retains its
/// dropped `first_space_before` on checkpoint resume so exact-line baselines stay cold-identical.
#[test]
fn a_reflow_preserves_dropped_space_before_on_natural_overflow() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let exact_spaced = r#"<w:p><w:pPr><w:spacing w:before="22" w:after="0" w:line="300" w:lineRule="exact"/></w:pPr></w:p>"#;
    let short_page = concat!(
        r#"<w:sectPr><w:pgSz w:w="11906" w:h="3800"/>"#,
        r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#,
    );
    let fill = 4usize;
    let build = |last: &str| {
        let body = format!("{}{exact_spaced}{last}{short_page}", lines(0, fill));
        docx(&body).plain_styles().zip().unwrap()
    };
    let before = build(&para("Tail line"));
    let mut engine =
        EditableLayoutEngine::open_bytes(&before, Options::default(), (&fonts, &art), None)
            .unwrap();
    assert!(
        engine.pages().len() >= 2,
        "document must span at least 2 pages"
    );
    assert_eq!(
        engine.text_map().page(1).first().map(|l| l.paragraph),
        Some(fill),
        "exact-spaced paragraph must overflow naturally onto page 2"
    );
    let last_idx = fill + 1;
    let grown = long_paragraph(4);
    let update = engine
        .update_paragraph(last_idx, &grown, (&fonts, &art))
        .unwrap();
    assert!(!update.fast_path);
    assert_matches_layout_of(&engine, &build(&grown), &fonts, &art);
}

/// A fast-path edit of a paragraph whose following sibling drops its space after via
/// `w:contextualSpacing` keeps `following_after = 0` so the last line's baseline matches cold layout.
#[test]
fn fast_path_preserves_contextual_spacing_drops_after() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let styles = concat!(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal">"#,
        r#"<w:name w:val="Normal"/></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="ListParagraph">"#,
        r#"<w:name w:val="List Paragraph"/>"#,
        r#"<w:pPr><w:spacing w:after="200" w:line="276" w:lineRule="auto"/><w:contextualSpacing/></w:pPr>"#,
        r#"</w:style>"#,
    );
    let make_para = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="ListParagraph"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let build = |first: &str| {
        docx(&format!("{}{}", make_para(first), make_para("Second line")))
            .word_part("styles", "styles", "styles.xml", "styles", styles)
            .zip()
            .unwrap()
    };
    let before = build("First line");
    let mut engine =
        EditableLayoutEngine::open_bytes(&before, Options::default(), (&fonts, &art), None)
            .unwrap();
    let edited = make_para("First linex");
    let update = engine.update_paragraph(0, &edited, (&fonts, &art)).unwrap();
    assert!(
        update.fast_path,
        "contextualSpacing edit must stay on fast path: {update:?}"
    );
    assert_matches_layout_of(&engine, &build("First linex"), &fonts, &art);
}

/// Typing inside a block-level content control (`w:sdt`) followed by a quiet paragraph trims the
/// unchanged trailing paragraph from the reading window and stays on the single-paragraph fast
/// path with exact cold-layout parity.
#[test]
fn fast_path_succeeds_in_block_content_control() {
    use crate::text_source::Affinity;
    use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};

    let fonts = test_fonts();
    let art = ArtPictures::default();
    let body = concat!(
        r#"<w:p><w:r><w:t>Before</w:t></w:r></w:p>"#,
        r#"<w:sdt><w:sdtPr><w:id w:val="101"/></w:sdtPr><w:sdtContent>"#,
        r#"<w:p><w:r><w:t>Inside control</w:t></w:r></w:p>"#,
        r#"</w:sdtContent></w:sdt>"#,
        r#"<w:p><w:r><w:t>After</w:t></w:r></w:p>"#,
    );
    let bytes = docx_of_body(body);
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    let key = engine.source().paragraphs()[1];
    let (_, update) = engine
        .edit(
            &[Edit::ReplaceText {
                range: EditRange::caret(EditPosition::new(key, 6, Affinity::After)),
                text: "x".to_owned(),
            }],
            (None, HistoryMode::New),
            (&fonts, &art),
        )
        .unwrap();
    assert!(
        update.fast_path,
        "typing inside block-level w:sdt must take fast path: {update:?}"
    );
    let saved = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_matches_layout_of(&engine, &saved, &fonts, &art);
}

/// Compares two display-list items, comparing inline images by geometry and decoded bytes, also
/// inside groups, such as an inline picture under its cell's clip.
fn assert_draw_item_matches(inc: &f_office_paint::Item, cold: &f_office_paint::Item) {
    match (inc, cold) {
        (f_office_paint::Item::Image(a), f_office_paint::Item::Image(b)) => {
            assert_eq!(
                (a.x, a.y, a.width, a.height, a.clip, a.turn, a.image.format),
                (b.x, b.y, b.width, b.height, b.clip, b.turn, b.image.format),
            );
            assert_eq!(
                a.image.load_bytes().as_deref(),
                b.image.load_bytes().as_deref()
            );
        }
        (f_office_paint::Item::Group(a), f_office_paint::Item::Group(b)) => {
            assert_eq!(
                (&a.clip, a.places, a.opacity),
                (&b.clip, b.places, b.opacity)
            );
            assert_eq!(a.items.len(), b.items.len());
            for (inc, cold) in a.items.iter().zip(&b.items) {
                assert_draw_item_matches(inc, cold);
            }
        }
        _ => assert_eq!(inc, cold),
    }
}

/// Compares page 0 items (comparing inline images by geometry + bytes) and text map against cold layout.
fn assert_first_page_with_images_matches(
    engine: &EditableLayoutEngine,
    saved: &[u8],
    fonts: &FontDb,
    art: &ArtPictures,
) {
    let fresh = cold_layout_of(saved, fonts, art);
    assert_eq!(engine.pages().len(), fresh.list.pages().len());
    let (inc_items, fresh_items) = (engine.pages()[0].items(), fresh.list.pages()[0].items());
    assert_eq!(inc_items.len(), fresh_items.len());
    for (inc, cold) in inc_items.iter().zip(fresh_items.iter()) {
        assert_draw_item_matches(inc, cold);
    }
    assert_eq!(engine.text_map().page(0), fresh.text_map.page(0));
}

/// Minimal 1x1 PNG used by inline-image incremental layout tests.
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

/// An inline DrawingML picture run referencing relationship `rel_id`.
fn inline_picture_run(id: u32, name: &str, rel_id: &str) -> String {
    format!(
        r#"<w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><wp:extent cx="95250" cy="95250"/><wp:docPr id="{id}" name="{name}"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="{name}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{rel_id}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="95250" cy="95250"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}

/// Typing beside an inline DrawingML picture stays on the single-paragraph fast path in a
/// single-column section and matches cold layout bit-for-bit.
#[test]
fn fast_path_succeeds_beside_inline_picture() {
    use crate::text_source::Affinity;
    use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};

    let fonts = test_fonts();
    let art = ArtPictures::default();
    let pic = inline_picture_run(1, "Pic", "img1");
    let body = format!(
        r#"<w:p><w:r><w:t xml:space="preserve">Before </w:t></w:r>{pic}<w:r><w:t xml:space="preserve"> after</w:t></w:r></w:p>"#
    );
    let bytes = docx(&body)
        .plain_styles()
        .part("word/media/image1.png", TINY_PNG)
        .relationship("word/document.xml", "img1", "image", "media/image1.png")
        .zip()
        .unwrap();
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    let key = engine.source().paragraphs()[0];
    let (_, update) = engine
        .edit(
            &[Edit::ReplaceText {
                range: EditRange::caret(EditPosition::new(key, 6, Affinity::After)),
                text: "x".to_owned(),
            }],
            (None, HistoryMode::New),
            (&fonts, &art),
        )
        .unwrap();
    assert!(
        update.fast_path,
        "typing beside inline picture must take fast path: {update:?}"
    );
    let saved = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_first_page_with_images_matches(&engine, &saved, &fonts, &art);
}

/// Consecutive single-cell edits in an autofit table keep `TableFrame`'s cached per-cell bounds
/// in sync, taking the fast path when widths stay unchanged and bailing out to reflow when a
/// later cell edit widens its column.
#[test]
fn incremental_table_cell_edits_keep_autofit_bounds_in_sync() {
    use crate::text_source::Affinity;
    use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};

    let fonts = test_fonts();
    let art = ArtPictures::default();
    let body = concat!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr>"#,
        r#"<w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>alpha</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:p><w:r><w:t>gamma delta epsilon</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>anchor line wider than cell zero</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:p><w:r><w:t>three four</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    );
    let bytes = docx_of_body(body);
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    let paras = engine.source().paragraphs();
    // Two small edits in cell (0, 0) stay narrower than row 1's anchor line -> fast path.
    let (_, u1) = engine
        .edit(
            &[Edit::ReplaceText {
                range: EditRange::caret(EditPosition::new(paras[0], 5, Affinity::After)),
                text: "1".to_owned(),
            }],
            (None, HistoryMode::New),
            (&fonts, &art),
        )
        .unwrap();
    assert!(
        u1.fast_path,
        "cell (0,0) edit must stay on fast path: {u1:?}"
    );
    let saved1 = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_matches_layout_of(&engine, &saved1, &fonts, &art);

    let (_, u1b) = engine
        .edit(
            &[Edit::ReplaceText {
                range: EditRange::caret(EditPosition::new(paras[0], 6, Affinity::After)),
                text: "2".to_owned(),
            }],
            (None, HistoryMode::New),
            (&fonts, &art),
        )
        .unwrap();
    assert!(
        u1b.fast_path,
        "second cell (0,0) edit must stay on fast path: {u1b:?}"
    );
    let saved1b = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_matches_layout_of(&engine, &saved1b, &fonts, &art);

    // Edit in cell (1, 1) widening its unbroken word must detect the column change and match cold.
    let (_, u2) = engine
        .edit(
            &[Edit::ReplaceText {
                range: EditRange::caret(EditPosition::new(paras[3], 5, Affinity::After)),
                text: "supercalifragilisticexpialidocious".to_owned(),
            }],
            (None, HistoryMode::New),
            (&fonts, &art),
        )
        .unwrap();
    assert!(
        !u2.fast_path,
        "widening word in autofit cell must trigger reflow: {u2:?}"
    );
    let saved2 = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_matches_layout_of(&engine, &saved2, &fonts, &art);

    // Undo back through the widening edit and the verified fast-path edit, matching cold each time.
    engine.undo((&fonts, &art)).unwrap();
    let saved_undo1 = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_matches_layout_of(&engine, &saved_undo1, &fonts, &art);
    engine.undo((&fonts, &art)).unwrap();
    let saved_undo2 = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_matches_layout_of(&engine, &saved_undo2, &fonts, &art);
}

/// Checkpoint-resumed incremental reflow carries `seen_office_art` from earlier kept pages so
/// effect pictures on reflowed pages receive the same half-pixel trim as a cold layout.
#[test]
fn reflow_trims_effect_picture_when_earlier_page_has_office_art() {
    use crate::text_source::Affinity;
    use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};

    let fonts = test_fonts();
    let art = ArtPictures::default();
    let page0_pic = inline_picture_run(1, "Page0Pic", "img1");
    let page1_shadow = concat!(
        // Page 1: an editable paragraph plus an inline shape with a blurred outer shadow (EffectPicture).
        r#"<w:p><w:r><w:t>Page two heading</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
        r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
        r#"xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">"#,
        r#"<wp:extent cx="914400" cy="457200"/><wp:docPr id="2" name="ShadowBox"/>"#,
        r#"<a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">"#,
        r#"<wps:wsp><wps:cNvSpPr/><wps:spPr>"#,
        r#"<a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="457200"/></a:xfrm>"#,
        r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#,
        r#"<a:solidFill><a:srgbClr val="4472C4"/></a:solidFill>"#,
        r#"<a:effectLst><a:outerShdw blurRad="50800" dist="38100" dir="2700000" algn="tl" rotWithShape="0">"#,
        r#"<a:srgbClr val="000000"><a:alpha val="40000"/></a:srgbClr></a:outerShdw></a:effectLst>"#,
        r#"</wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
    );
    let body = format!(r#"<w:p>{page0_pic}<w:r><w:br w:type="page"/></w:r></w:p>{page1_shadow}"#);
    let bytes = docx(&body)
        .plain_styles()
        .part("word/media/image1.png", TINY_PNG)
        .relationship("word/document.xml", "img1", "image", "media/image1.png")
        .zip()
        .unwrap();
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    assert_eq!(engine.pages().len(), 2);
    let page1_para = engine.source().paragraphs()[1];
    // Insert a paragraph split on page 1 so reflow resumes from page 1's checkpoint (keeping page 0).
    let (_, update) = engine
        .edit(
            &[Edit::ReplaceText {
                range: EditRange::caret(EditPosition::new(page1_para, 4, Affinity::After)),
                text: "\nmore ".to_owned(),
            }],
            (None, HistoryMode::New),
            (&fonts, &art),
        )
        .unwrap();
    assert!(!update.fast_path, "paragraph split must trigger reflow");
    let saved = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    let fresh = cold_layout_of(&saved, &fonts, &art);
    assert!(
        fresh.list.pages()[1].items().iter().any(|item| matches!(
            item,
            f_office_paint::Item::Image(img)
                if img.image.format == f_office_paint::ImageFormat::EffectPicture
        )),
        "page 1 must contain an effect picture shadow"
    );
    assert_all_pages_with_images_match(&engine, &fresh);
}

fn assert_all_pages_with_images_match(engine: &EditableLayoutEngine, fresh: &LaidOut) {
    assert_eq!(engine.pages().len(), fresh.list.pages().len());
    for (p, (inc_page, cold_page)) in engine.pages().iter().zip(fresh.list.pages()).enumerate() {
        assert_eq!(
            inc_page.items().len(),
            cold_page.items().len(),
            "page {p} item count mismatch"
        );
        for (inc, cold) in inc_page.items().iter().zip(cold_page.items()) {
            assert_draw_item_matches(inc, cold);
        }
        assert_eq!(engine.text_map().page(p), fresh.text_map.page(p));
    }
}

/// Editing single-line paragraphs inside HTML `w:divId` containers stays on the single-paragraph
/// fast path and preserves div horizontal/vertical margins identically to cold layout.
#[test]
fn fast_path_succeeds_for_div_paragraphs_and_preserves_div_margins() {
    use crate::text_source::Affinity;
    use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};

    let fonts = test_fonts();
    let art = ArtPictures::default();
    let web_settings = concat!(
        r#"<w:divs>"#,
        r#"<w:div w:id="10"><w:marLeft w:val="720"/><w:marRight w:val="360"/>"#,
        r#"<w:marTop w:val="240"/><w:marBottom w:val="180"/></w:div>"#,
        r#"<w:div w:id="20"><w:marLeft w:val="360"/></w:div>"#,
        r#"</w:divs>"#,
    );
    let body = concat!(
        r#"<w:p><w:pPr><w:divId w:val="10"/></w:pPr><w:r><w:t>First div line</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:divId w:val="10"/></w:pPr><w:r><w:t>Middle div line</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:divId w:val="10"/></w:pPr><w:r><w:t>Last div line</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:divId w:val="20"/></w:pPr><w:r><w:t>Second div line</w:t></w:r></w:p>"#,
    );
    let bytes = docx(body)
        .plain_styles()
        .word_part(
            "w1",
            "webSettings",
            "webSettings.xml",
            "webSettings",
            web_settings,
        )
        .zip()
        .unwrap();
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    let paras = engine.source().paragraphs();
    for (idx, &key) in paras.iter().enumerate() {
        let (_, update) = engine
            .edit(
                &[Edit::ReplaceText {
                    range: EditRange::caret(EditPosition::new(key, 1, Affinity::After)),
                    text: "x".to_owned(),
                }],
                (None, HistoryMode::New),
                (&fonts, &art),
            )
            .unwrap();
        assert!(
            update.fast_path,
            "div paragraph {idx} edit must stay on fast path: {update:?}"
        );
        let saved = engine
            .source()
            .write_package(&bytes, &Limits::default())
            .unwrap();
        assert_matches_layout_of(&engine, &saved, &fonts, &art);
    }
}

/// Single-cell fast-path replay restores the row's carried `table_twips.row_end` so clipped
/// exact-height rows compute identical clip rectangles without bailing out on `PagePrefix`.
#[test]
fn table_cell_fast_path_preserves_row_end_twips_clipping() {
    use crate::text_source::Affinity;
    use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};

    let fonts = test_fonts();
    let art = ArtPictures::default();
    // Exact row height of 261 twips (13.05 pt) yields a non-zero fractional half-dot remainder in
    // `table_twips.row_end`; multi-line text in the cell forces `clip_cell` to emit a clip rect.
    let body = concat!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="6000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>"#,
        r#"<w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>"#,
        r#"<w:tr><w:trPr><w:trHeight w:val="261" w:hRule="exact"/></w:trPr>"#,
        r#"<w:tc><w:p><w:r><w:t>Header cell</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:p><w:r><w:t>Right cell</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:trPr><w:trHeight w:val="261" w:hRule="exact"/></w:trPr>"#,
        r#"<w:tc><w:p><w:r><w:t>Clipped cell text that wraps onto a second line inside the exact row</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:p><w:r><w:t>Other cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    );
    let bytes = docx_of_body(body);
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    let paras = engine.source().paragraphs();
    let (_, update) = engine
        .edit(
            &[Edit::ReplaceText {
                range: EditRange::caret(EditPosition::new(paras[2], 7, Affinity::After)),
                text: "s".to_owned(),
            }],
            (None, HistoryMode::New),
            (&fonts, &art),
        )
        .unwrap();
    assert!(
        update.fast_path,
        "exact-height clipped cell edit must stay on fast path: {update:?}"
    );
    let saved = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_matches_layout_of(&engine, &saved, &fonts, &art);
}

/// Typing in a table cell that holds an inline picture stays on the cell's fast path and gives
/// the pages of a cold layout: the picture's own clip parts the cell's group on the finished
/// page into the text before it, the picture and the text after it, and the cell's slot takes
/// those parts as its places.
#[test]
fn table_cell_fast_path_takes_a_cell_parted_by_an_inline_picture() {
    use crate::text_source::Affinity;
    use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};

    let fonts = test_fonts();
    let art = ArtPictures::default();
    let left = inline_picture_run(1, "Left", "img1");
    let right = inline_picture_run(2, "Right", "img1");
    let border = r#"w:val="single" w:sz="4" w:space="0""#;
    let body = format!(
        concat!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblBorders>"#,
            r#"<w:top {border}/><w:left {border}/><w:bottom {border}/><w:right {border}/>"#,
            r#"<w:insideH {border}/><w:insideV {border}/></w:tblBorders></w:tblPr>"#,
            r#"<w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid>"#,
            r#"<w:tr><w:trPr><w:trHeight w:val="3516"/></w:trPr>"#,
            r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>"#,
            r#"<w:p><w:r><w:t xml:space="preserve">Before </w:t></w:r>{left}</w:p>"#,
            r#"<w:p/><w:p><w:r><w:t>Left text</w:t></w:r></w:p></w:tc>"#,
            r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>"#,
            r#"<w:p>{right}</w:p><w:p><w:r><w:t>Right text</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
            r#"<w:p><w:r><w:t>After the table</w:t></w:r></w:p>"#,
        ),
        border = border,
        left = left,
        right = right,
    );
    let bytes = docx(&body)
        .plain_styles()
        .part("word/media/image1.png", TINY_PNG)
        .relationship("word/document.xml", "img1", "image", "media/image1.png")
        .zip()
        .unwrap();
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    let paras = engine.source().paragraphs();
    // The text after the left cell's picture, the text before it in its own paragraph, and the
    // text after the right cell's picture.
    for (key, offset) in [(paras[2], 4), (paras[0], 2), (paras[4], 5)] {
        let (_, update) = engine
            .edit(
                &[Edit::ReplaceText {
                    range: EditRange::caret(EditPosition::new(key, offset, Affinity::After)),
                    text: "s".to_owned(),
                }],
                (None, HistoryMode::New),
                (&fonts, &art),
            )
            .unwrap();
        assert!(
            update.fast_path,
            "an edit in a cell with an inline picture must stay on the fast path: {update:?}"
        );
        let saved = engine
            .source()
            .write_package(&bytes, &Limits::default())
            .unwrap();
        assert_all_pages_with_images_match(&engine, &cold_layout_of(&saved, &fonts, &art));
    }
}

/// Recutting an open `vMerge` cell across a page break replaces the cell's `TextMap` lines in
/// place rather than appending them after subsequent cells, preserving paragraph reading order.
#[test]
fn vmerge_split_recut_keeps_cell_text_map_in_reading_order() {
    use crate::text_source::Affinity;
    use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};

    let fonts = test_fonts();
    let art = ArtPictures::default();
    let mut rows = String::new();
    for i in 0..18 {
        let merge = if i == 0 {
            r#"<w:vMerge w:val="restart"/>"#
        } else {
            "<w:vMerge/>"
        };
        let col0 = if i == 0 { "MergedLead" } else { "" };
        let _ = write!(
            rows,
            r#"<w:tr><w:trPr><w:trHeight w:val="1200" w:hRule="atLeast"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/>{merge}</w:tcPr><w:p><w:r><w:t>{col0}</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>Row {i:02} right cell</w:t></w:r></w:p></w:tc></w:tr>"#
        );
    }
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="8000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="5000"/></w:tblGrid>{rows}</w:tbl>"#
    );
    let bytes = docx_of_body(&body);
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    assert!(
        engine.pages().len() >= 2,
        "vMerge table must span >= 2 pages"
    );
    let page0 = engine.text_map().page(0);
    assert!(
        page0.len() >= 2,
        "page 0 must contain merged cell and following cell lines"
    );
    let first_para_id = page0[0].paragraph;
    let second_para_id = page0[1].paragraph;
    assert!(
        first_para_id < second_para_id,
        "vMerge cell paragraph ({first_para_id:?}) must remain before col-1 paragraph ({second_para_id:?}) in TextMap"
    );
    // Edit a cell in row 1 col 1 and verify both layout and TextMap match cold layout.
    let target = engine.source().paragraphs()[3];
    let _ = engine
        .edit(
            &[Edit::ReplaceText {
                range: EditRange::caret(EditPosition::new(target, 3, Affinity::After)),
                text: "X".to_owned(),
            }],
            (None, HistoryMode::New),
            (&fonts, &art),
        )
        .unwrap();
    let saved = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_matches_layout_of(&engine, &saved, &fonts, &art);
}

/// When a line is narrowed beside a page-0 wrap after wrap clearing pushes `y` past the page
/// foot and then `line_page()` moves it onto page 1, page 1's checkpoint is not resumed cold
/// across that prior-page wrap so incremental reflow matches cold layout bit-for-bit.
#[test]
fn moved_paragraph_after_page_wraps_reflows_matching_cold() {
    use crate::text_source::Affinity;
    use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};

    let fonts = test_fonts();
    let art = ArtPictures::default();
    // Near the bottom of page 0, anchor a `wrapTopAndBottom` band (whose clearing pushes `y` past
    // the body foot) together with a `wrapSquare` box below it so `clear_stacked_wraps` narrows
    // the following empty paragraph on page 0 right before `line_page()` moves it onto page 1.
    let anchor_box = |id: u32, name: &str, pos_v: u32, (cx, cy): (u32, u32), wrap: &str| {
        format!(
            r#"<w:r><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="{id}" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>{pos_v}</wp:posOffset></wp:positionV><wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/>{wrap}<wp:docPr id="{id}" name="{name}"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="CCCCCC"/></a:solidFill></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>"#
        )
    };
    let mut body = lines(0, 35);
    let band = anchor_box(
        5,
        "PushBand",
        300_000,
        (5_000_000, 3_600_000),
        "<wp:wrapTopAndBottom/>",
    );
    let square = anchor_box(
        6,
        "BelowSquare",
        3_800_000,
        (3_000_000, 800_000),
        r#"<wp:wrapSquare wrapText="right"/>"#,
    );
    let _ = write!(
        body,
        "<w:p>{band}{square}<w:r><w:t>Anchor</w:t></w:r></w:p><w:p/>"
    );
    body.push_str(&para("Page two body paragraph"));
    let settings = concat!(
        r#"<w:compat><w:compatSetting w:name="compatibilityMode" "#,
        r#"w:uri="http://schemas.microsoft.com/office/word" w:val="14"/></w:compat>"#,
    );
    let bytes = docx(&body)
        .plain_styles()
        .word_part(
            "rSettings",
            "settings",
            "settings.xml",
            "settings",
            settings,
        )
        .zip()
        .unwrap();
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    assert!(engine.pages().len() >= 2, "must flow onto page 1");
    assert!(
        !engine.checkpoints.to_vec()[1].resumable(),
        "page 1 checkpoint starting on a paragraph narrowed by page 0 wraps must not be resumable"
    );
    // Edit the body paragraph on page 1 and verify incremental reflow matches cold layout.
    let last_para = *engine.source().paragraphs().last().unwrap();
    let _ = engine
        .edit(
            &[Edit::ReplaceText {
                range: EditRange::caret(EditPosition::new(last_para, 4, Affinity::After)),
                text: "\nSplit line".to_owned(),
            }],
            (None, HistoryMode::New),
            (&fonts, &art),
        )
        .unwrap();
    let saved = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_matches_layout_of(&engine, &saved, &fonts, &art);
}

/// Pages of mirrored margins (`w:mirrorMargins`) whose left and right margins differ, numbered
/// from an even number: each page takes the side margins of its page number's side, also where
/// a reflow resumes from the page's checkpoint and where a typed letter lays out one paragraph
/// of the page alone, on pages that a paragraph moved to whole starts.
#[test]
fn a_page_of_mirrored_margins_keeps_its_side_in_a_reflow_and_a_typed_letter() {
    use crate::text_source::Affinity;
    use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};

    let fonts = test_fonts();
    let art = ArtPictures::default();
    let page = concat!(
        r#"<w:pgSz w:w="12240" w:h="15840"/>"#,
        r#"<w:pgMar w:top="1440" w:right="1134" w:bottom="1440" w:left="1701" w:header="720" w:footer="720" w:gutter="0"/>"#,
        r#"<w:pgNumType w:start="72"/>"#,
    );
    let bytes = docx(&format!("{}<w:sectPr>{page}</w:sectPr>", lines(0, 150)))
        .plain_styles()
        .word_part(
            "rSettings",
            "settings",
            "settings.xml",
            "settings",
            "<w:mirrorMargins/>",
        )
        .zip()
        .unwrap();
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    assert_matches_layout_of(&engine, &bytes, &fonts, &art);
    assert!(engine.pages().len() >= 3, "{} pages", engine.pages().len());
    assert_each_resume_lays_out_the_full_layout(&mut engine, "mirrored margins", (&fonts, &art));
    let on_second_page = engine
        .text_map()
        .page(1)
        .iter()
        .find(|line| line.story == TextStory::Body)
        .map(|line| line.paragraph)
        .unwrap();
    let paragraph = engine.source().paragraphs()[on_second_page + 1];
    let _ = engine
        .edit(
            &[Edit::ReplaceText {
                range: EditRange::caret(EditPosition::new(paragraph, 4, Affinity::After)),
                text: "x".to_owned(),
            }],
            (None, HistoryMode::New),
            (&fonts, &art),
        )
        .unwrap();
    let saved = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_matches_layout_of(&engine, &saved, &fonts, &art);
}

/// A document whose first section, under a header of eight lines, holds `first` and ends on
/// page 1 at a continuous break, and whose second section, under a header of one line, holds a
/// table of one row that goes on to page 2 and then 30 lines.
fn row_after_a_continuous_section(first: &str) -> Vec<u8> {
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#;
    let row = format!(
        concat!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="9360" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="9360"/></w:tblGrid>"#,
            r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="9360" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
        ),
        lines(100, 80)
    );
    let body = format!(
        concat!(
            "{first}",
            r#"<w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="h1"/>{page}</w:sectPr></w:pPr>"#,
            "<w:r><w:t>End of the first section.</w:t></w:r></w:p>",
            "{row}{after}",
            r#"<w:sectPr><w:headerReference w:type="default" r:id="h2"/><w:type w:val="continuous"/>{page}</w:sectPr>"#,
        ),
        first = first,
        page = page,
        row = row,
        after = lines(200, 30),
    );
    docx(&body)
        .plain_styles()
        .word_part("h1", "header", "header1.xml", "hdr", &lines(900, 8))
        .word_part(
            "h2",
            "header",
            "header2.xml",
            "hdr",
            &para("The running head"),
        )
        .zip()
        .unwrap()
}

/// A row that goes on to the page after the page on which its continuous section started goes
/// on below the header of its own section, and the whole layout, the streaming layout and the
/// editor's recorded layout and its reflow after an edit before the break lay it out alike.
#[test]
fn every_walk_goes_on_with_a_row_in_the_frame_of_its_continuous_section() {
    let fonts = test_fonts();
    let art = ArtPictures::default();
    let bytes = row_after_a_continuous_section(&lines(0, 2));
    let whole = cold_layout_of(&bytes, &fonts, &art);
    let first_body_line = |laid_out: &LaidOut, page: usize| {
        laid_out
            .text_map
            .page(page)
            .iter()
            .find(|line| line.story == TextStory::Body)
            .map(|line| line.top)
    };
    let (first, second) = (first_body_line(&whole, 0), first_body_line(&whole, 1));
    assert!(
        second < first,
        "the second page must start below the short header of the row's section: {second:?} against {first:?}"
    );
    for (what, budget) in [
        ("a pause after each block", (None, 1)),
        ("a pause after each page", (Some(1), usize::MAX)),
    ] {
        let stream = streamed(&bytes, (&fonts, &art), budget);
        assert_same_layout(&stream, &whole, what);
    }
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    assert_matches_layout_of(&engine, &bytes, &fonts, &art);
    assert_each_resume_lays_out_the_full_layout(&mut engine, "the row's section", (&fonts, &art));

    let update = engine
        .update_paragraph(0, &long_paragraph(3), (&fonts, &art))
        .unwrap();
    assert!(!update.fast_path, "the edit must lay the pages out again");
    let edited = row_after_a_continuous_section(&format!("{}{}", long_paragraph(3), lines(1, 1)));
    assert_matches_layout_of(&engine, &edited, &fonts, &art);
}

/// Line numbers restarting per page (`w:restart="newPage"`) and running continuously
/// (`w:restart="continuous"`) must match cold layout when reflow resumes from a page checkpoint.
#[test]
fn line_numbers_match_cold_across_checkpoint_reflow() {
    use crate::text_source::Affinity;
    use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};

    let fonts = test_fonts();
    let art = ArtPictures::default();
    for restart in ["newPage", "continuous"] {
        let sect = format!(
            r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:lnNumType w:countBy="1" w:restart="{restart}"/></w:sectPr>"#
        );
        let bytes = docx(&format!("{}{sect}", lines(0, 120)))
            .plain_styles()
            .zip()
            .unwrap();
        let mut engine =
            EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None)
                .unwrap();
        assert!(
            engine.pages().len() >= 3,
            "{restart}: {} pages",
            engine.pages().len()
        );
        assert_each_resume_lays_out_the_full_layout(&mut engine, restart, (&fonts, &art));
        let on_second = engine
            .text_map()
            .page(1)
            .iter()
            .find(|line| line.story == TextStory::Body)
            .map(|line| line.paragraph)
            .unwrap();
        let para = engine.source().paragraphs()[on_second + 1];
        let _ = engine
            .edit(
                &[Edit::ReplaceText {
                    range: EditRange::caret(EditPosition::new(para, 4, Affinity::After)),
                    text: "\nInserted line".to_owned(),
                }],
                (None, HistoryMode::New),
                (&fonts, &art),
            )
            .unwrap();
        let _ = engine.finish_pending_reflow((&fonts, &art));
        let saved = engine
            .source()
            .write_package(&bytes, &Limits::default())
            .unwrap();
        assert_matches_layout_of(&engine, &saved, &fonts, &art);
    }
}

/// When an edit in an earlier section shifts a continuing section's starting page and reflow
/// converges inside the continuing section, downstream page numbers and continuing sections must
/// still match cold layout after settling stale page stamps.
#[test]
fn continuing_section_page_numbers_update_after_early_convergence() {
    use crate::text_source::Affinity;
    use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};

    let fonts = test_fonts();
    let art = ArtPictures::default();
    let footer = concat!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        r#"<w:r><w:t>1</w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
    );
    let page_geom = concat!(
        r#"<w:footerReference w:type="default" r:id="rFtr1"/>"#,
        r#"<w:pgSz w:w="12240" w:h="15840"/>"#,
        r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
    );
    let body = format!(
        "{}<w:p><w:pPr><w:sectPr>{page_geom}</w:sectPr></w:pPr><w:r><w:t>End S1</w:t></w:r></w:p>{}<w:p><w:pPr><w:sectPr>{page_geom}</w:sectPr></w:pPr><w:r><w:t>End S2</w:t></w:r></w:p>{}<w:sectPr>{page_geom}</w:sectPr>",
        lines(0, 45),
        lines(45, 110),
        lines(110, 150),
    );
    let bytes = docx(&body)
        .plain_styles()
        .word_part("rFtr1", "footer", "footer1.xml", "ftr", footer)
        .zip()
        .unwrap();
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    let orig_pages = engine.pages().len();
    assert!(orig_pages >= 4, "{orig_pages} pages");
    // Insert enough paragraphs in section 1 to push section 2 forward by a page.
    let target = engine.source().paragraphs()[40];
    let mut extra = String::new();
    for i in 0..55 {
        let _ = write!(extra, "\nAdded line {i:02}");
    }
    let _ = engine
        .edit(
            &[Edit::ReplaceText {
                range: EditRange::caret(EditPosition::new(target, 4, Affinity::After)),
                text: extra,
            }],
            (None, HistoryMode::New),
            (&fonts, &art),
        )
        .unwrap();
    let _ = engine.finish_pending_reflow((&fonts, &art));
    assert!(engine.pages().len() > orig_pages);
    let saved = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_matches_layout_of(&engine, &saved, &fonts, &art);
}

/// A fitted header/footer text box (`mso-fit-shape-to-text:t`) holding a `PAGE` field sizes its
/// width from the first page of its section (`story_fit_page`). When a checkpoint-resumed reflow
/// starts on page >= 10 of that section and crosses into a following section (`adopt`), the
/// resumed section's origin must stay intact so `stamp_reflow_pages` fits the text box to the
/// 1-digit first page number rather than the 2-digit resumed page number.
#[test]
fn fitted_footer_page_box_keeps_section_origin_across_section_break_reflow() {
    use crate::text_source::Affinity;
    use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};

    let fonts = test_fonts();
    let art = ArtPictures::default();
    let footer = concat!(
        r#"<w:p><w:r><w:pict>"#,
        r#"<v:shape id="Box1" style="position:absolute;margin-left:100pt;margin-top:0;width:2in;height:1in;mso-wrap-style:none" filled="f" stroked="f">"#,
        r#"<v:textbox style="mso-fit-shape-to-text:t" inset="0,0,0,0"><w:txbxContent>"#,
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        r#"<w:r><w:t>1</w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        r#"</w:txbxContent></v:textbox></v:shape>"#,
        r#"</w:pict></w:r></w:p>"#,
    );
    let s1 = concat!(
        r#"<w:footerReference w:type="default" r:id="rFtr1"/>"#,
        r#"<w:pgSz w:w="12240" w:h="15840"/>"#,
        r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
    );
    let s2 = concat!(
        r#"<w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/>"#,
        r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
    );
    // 11 pages in section 1 (page numbers 1..11) + 2 pages in section 2.
    let mut body = String::new();
    for p in 0..11 {
        let br = if p > 0 {
            r"<w:pPr><w:pageBreakBefore/></w:pPr>"
        } else {
            ""
        };
        let _ = write!(
            body,
            r"<w:p>{br}<w:r><w:t>Section one page {p:02} line one</w:t></w:r></w:p>"
        );
        let _ = write!(
            body,
            r"<w:p><w:r><w:t>Section one page {p:02} line two</w:t></w:r></w:p>"
        );
    }
    let _ = write!(
        body,
        r"<w:p><w:pPr><w:sectPr>{s1}</w:sectPr></w:pPr><w:r><w:t>End of section one</w:t></w:r></w:p>"
    );
    body.push_str(&lines(0, 60));
    let _ = write!(body, r"<w:sectPr>{s2}</w:sectPr>");

    let bytes = docx(&body)
        .plain_styles()
        .word_part("rFtr1", "footer", "footer1.xml", "ftr", footer)
        .zip()
        .unwrap();
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    assert!(engine.pages().len() >= 12, "{} pages", engine.pages().len());
    // Split a paragraph on page 10 (0-based, page number 11, 2 digits) right before section 2.
    let on_page_10 = engine
        .text_map()
        .page(10)
        .iter()
        .find(|line| line.story == TextStory::Body)
        .map(|line| line.paragraph)
        .unwrap();
    let para = engine.source().paragraphs()[on_page_10];
    let _ = engine
        .edit(
            &[Edit::ReplaceText {
                range: EditRange::caret(EditPosition::new(para, 6, Affinity::After)),
                text: "\nSplit before section break".to_owned(),
            }],
            (None, HistoryMode::New),
            (&fonts, &art),
        )
        .unwrap();
    let _ = engine.finish_pending_reflow((&fonts, &art));
    let saved = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_matches_layout_of(&engine, &saved, &fonts, &art);
}

/// Resuming a checkpoint in a later section with `w:vAlign="center"` restores `page_align`, and
/// consecutive bordered paragraphs across a page break match cold layout on reflow.
#[test]
fn checkpoint_reflow_preserves_vertical_alignment_and_border_groups() {
    use crate::text_source::Affinity;
    use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};

    let fonts = test_fonts();
    let art = ArtPictures::default();
    let s1 = concat!(
        r#"<w:pgSz w:w="12240" w:h="15840"/>"#,
        r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#,
    );
    let s2 = concat!(
        r#"<w:pgSz w:w="12240" w:h="15840"/>"#,
        r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>"#,
        r#"<w:vAlign w:val="center"/>"#,
    );
    let mut bordered = String::new();
    for i in 0..70 {
        let _ = write!(
            bordered,
            r#"<w:p><w:pPr><w:pBdr><w:top w:val="single" w:sz="6" w:space="4" w:color="000000"/><w:bottom w:val="single" w:sz="6" w:space="4" w:color="000000"/><w:between w:val="single" w:sz="4" w:space="2" w:color="666666"/></w:pBdr></w:pPr><w:r><w:t>Bordered paragraph {i:02}</w:t></w:r></w:p>"#
        );
    }
    let body = format!(
        "{bordered}<w:p><w:pPr><w:sectPr>{s1}</w:sectPr></w:pPr><w:r><w:t>Section one end</w:t></w:r></w:p><w:p><w:r><w:t>Centered page one</w:t></w:r></w:p><w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>Centered page two</w:t></w:r></w:p><w:sectPr>{s2}</w:sectPr>"
    );
    let bytes = docx(&body).plain_styles().zip().unwrap();
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    assert!(engine.pages().len() >= 4, "{} pages", engine.pages().len());
    assert_each_resume_lays_out_the_full_layout(&mut engine, "valign and borders", (&fonts, &art));
    let last_para = *engine.source().paragraphs().last().unwrap();
    let _ = engine
        .edit(
            &[Edit::ReplaceText {
                range: EditRange::caret(EditPosition::new(last_para, 4, Affinity::After)),
                text: "\nSecond centered line".to_owned(),
            }],
            (None, HistoryMode::New),
            (&fonts, &art),
        )
        .unwrap();
    let saved = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_matches_layout_of(&engine, &saved, &fonts, &art);
}

/// Typing into and backspacing out of an empty continuous-section-end list paragraph toggles
/// `continuous_end` visibility (height 0 <-> 1 line) as well as list counting; `try_fast_paragraph`
/// must report `HeightChanged` rather than masking the height change as `NumberingChanged`, and
/// incremental layout must match cold layout after both edits.
#[test]
fn typing_into_empty_continuous_section_end_list_item_bails_out_on_height() {
    use crate::text_source::Affinity;
    use crate::transaction::{Edit, EditPosition, EditRange, HistoryMode};

    let fonts = test_fonts();
    let art = ArtPictures::default();
    let numbering = concat!(
        r#"<w:abstractNum w:abstractNumId="0">"#,
        r#"<w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:lvlJc w:val="left"/>"#,
        r#"<w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum>"#,
        r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
    );
    let page = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#;
    let body = format!(
        concat!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>First item</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr><w:sectPr><w:type w:val="continuous"/>{page}</w:sectPr></w:pPr></w:p>"#,
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Following item</w:t></w:r></w:p>"#,
            r#"<w:sectPr><w:type w:val="continuous"/>{page}</w:sectPr>"#,
        ),
        page = page,
    );
    let bytes = docx(&body)
        .plain_styles()
        .word_part("num", "numbering", "numbering.xml", "numbering", numbering)
        .zip()
        .unwrap();
    let mut engine =
        EditableLayoutEngine::open_bytes(&bytes, Options::default(), (&fonts, &art), None).unwrap();
    let empty_end_para = engine.source().paragraphs()[1];

    let (_, typed) = engine
        .edit(
            &[Edit::ReplaceText {
                range: EditRange::caret(EditPosition::new(empty_end_para, 0, Affinity::After)),
                text: "a".to_owned(),
            }],
            (None, HistoryMode::New),
            (&fonts, &art),
        )
        .unwrap();
    assert_eq!(
        typed.fast_path_bailout,
        Some(crate::FastPathBailout::HeightChanged),
        "typing into an empty continuous-section-end list paragraph changes its height (0 -> 1 line)"
    );
    let saved_after_type = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_matches_layout_of(&engine, &saved_after_type, &fonts, &art);

    let (_, backspaced) = engine
        .edit(
            &[Edit::ReplaceText {
                range: EditRange::new(
                    EditPosition::new(empty_end_para, 0, Affinity::After),
                    EditPosition::new(empty_end_para, 1, Affinity::After),
                ),
                text: String::new(),
            }],
            (None, HistoryMode::New),
            (&fonts, &art),
        )
        .unwrap();
    assert_eq!(
        backspaced.fast_path_bailout,
        Some(crate::FastPathBailout::HeightChanged),
        "backspacing back to empty restores continuous_end visibility (1 -> 0 lines)"
    );
    let saved_after_bs = engine
        .source()
        .write_package(&bytes, &Limits::default())
        .unwrap();
    assert_matches_layout_of(&engine, &saved_after_bs, &fonts, &art);
}
