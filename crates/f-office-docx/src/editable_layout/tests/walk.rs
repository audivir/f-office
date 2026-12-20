//! The one layout walk: the whole layout, the streaming layout that pauses after each block or
//! page, and the editor's recorded layout and its reflows lay out the same pages and the same
//! lines.

use std::fmt::Write as _;

use super::*;
use crate::testing::{WordParts as _, docx};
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
    let numbering = concat!(
        r#"<w:abstractNum w:abstractNumId="0">"#,
        r#"<w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/>"#,
        r#"<w:lvlText w:val="%1."/><w:lvlJc w:val="left"/>"#,
        r#"<w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl>"#,
        r#"</w:abstractNum>"#,
        r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
    );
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
    let exact_spaced = concat!(
        r#"<w:p><w:pPr><w:spacing w:before="22" w:after="0" w:line="300" w:lineRule="exact"/></w:pPr></w:p>"#
    );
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
    let styled = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="ListParagraph"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let build = |first: &str| {
        docx(&format!("{}{}", styled(first), styled("Second line")))
            .word_part("styles", "styles", "styles.xml", "styles", styles)
            .zip()
            .unwrap()
    };
    let before = build("First line");
    let mut engine =
        EditableLayoutEngine::open_bytes(&before, Options::default(), (&fonts, &art), None)
            .unwrap();
    let edited = styled("First linex");
    let update = engine.update_paragraph(0, &edited, (&fonts, &art)).unwrap();
    assert!(
        update.fast_path,
        "contextualSpacing edit must stay on fast path: {update:?}"
    );
    assert_matches_layout_of(&engine, &build("First linex"), &fonts, &art);
}
