//! The change bars beside the lines, with the records of earlier properties in the definitions.

use f_office_opc::{Limits, Package};
use f_office_paint::Item;
use f_office_units::Length;

use crate::revisions::MarkupMode;
use crate::testing::{self, WordParts as _};

/// The attributes of the records of earlier properties of the tests below.
const RECORD: &str = r#"w:id="1" w:author="Author A" w:date="2026-01-02T03:04:00Z""#;

/// The change bars on the first page of a document of one paragraph whose styles part holds
/// `styles`, and whose paragraph takes the first level of the list `numbering` when it is
/// there, read with the markup `mode`: the rectangles as wide as a change bar, which nothing
/// else on that page draws.
fn change_bars(styles: &str, numbering: Option<&str>, mode: MarkupMode) -> usize {
    let list = if numbering.is_some() {
        r#"<w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>"#
    } else {
        ""
    };
    let body = format!(
        r#"<w:p>{list}<w:r><w:t>one</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#
    );
    let mut builder =
        testing::docx(&body).word_part("s1", "styles", "styles.xml", "styles", styles);
    if let Some(numbering) = numbering {
        builder = builder.word_part("n1", "numbering", "numbering.xml", "numbering", numbering);
    }
    let bytes = builder.zip().unwrap();
    let package = Package::open(&bytes, &Limits::default()).unwrap();
    let options = crate::Options {
        markup_mode: mode,
        ..crate::Options::default()
    };
    let pages = crate::layout(
        &package,
        (&crate::layout::testing::Fake, &crate::ArtPictures::new()),
        &options,
    )
    .unwrap()
    .value;
    let width = Length::from_units(crate::params::CHANGE_BAR_WIDTH * crate::grid::DOT);
    pages.pages()[0]
        .items()
        .iter()
        .filter(|item| matches!(item, Item::Rect(rect) if rect.width == width))
        .count()
}

#[test]
fn a_print_without_markup_takes_the_changes_of_the_styles_and_the_list_levels() {
    // The run properties of `Normal` and of a list's first level, each with a record of its
    // earlier properties.
    let normal = format!(
        r#"<w:docDefaults><w:rPrDefault/><w:pPrDefault/></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:rPr><w:sz w:val="22"/><w:rPrChange {RECORD}><w:rPr><w:sz w:val="24"/></w:rPr></w:rPrChange></w:rPr></w:style>"#
    );
    let level = format!(
        r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:rPr><w:b/><w:rPrChange {RECORD}><w:rPr/></w:rPrChange></w:rPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#
    );
    let cases = [
        (normal.as_str(), None),
        (testing::PLAIN_STYLES, Some(level.as_str())),
    ];
    for (styles, numbering) in cases {
        assert_eq!(
            change_bars(styles, numbering, MarkupMode::NoMarkup),
            0,
            "{numbering:?}"
        );
        assert_eq!(
            change_bars(styles, numbering, MarkupMode::AllMarkup),
            1,
            "{numbering:?}"
        );
    }
}
