//! The fill of a paragraph and of a run whose own shading, or whose style's shading, gives no
//! fill over a style that fills it (`ShadingOverride`).

use f_office_paint::Item;

use crate::layout::testing::{NORMAL, on_base_with, pass_with};
use crate::numbering::Numbering;
use crate::quirks::ShadingOverride;

/// The shading of "No Color": clear, with an automatic color and fill.
const NO_COLOR: &str = r#"<w:shd w:val="clear" w:color="auto" w:fill="auto"/>"#;

/// The styles: `Silver`, a paragraph style with a solid silver shading; `SilverChild`, based on
/// it, with the shading of "No Color"; and `Orange`, a character style with an orange fill.
const STYLES: &str = r#"<w:style w:type="paragraph" w:styleId="Silver"><w:pPr><w:shd w:val="solid" w:color="C0C0C0" w:fill="D9D9D9"/></w:pPr></w:style><w:style w:type="paragraph" w:styleId="SilverChild"><w:basedOn w:val="Silver"/><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="auto"/></w:pPr></w:style><w:style w:type="character" w:styleId="Orange"><w:rPr><w:shd w:val="clear" w:color="auto" w:fill="F4B183"/></w:rPr></w:style>"#;

/// A paragraph of the style `style` with its own properties `own`.
fn paragraph(style: &str, own: &str, text: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:pStyle w:val="{style}"/>{own}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
    )
}

/// A paragraph with a run of the character style `Orange` with its own properties `own`.
fn orange_run(own: &str, text: &str) -> String {
    format!(
        r#"<w:p><w:r><w:rPr><w:rStyle w:val="Orange"/>{own}</w:rPr><w:t>{text}</w:t></w:r></w:p>"#
    )
}

/// The numbers of silver, white and orange fills on the first page of a paragraph of `Silver`
/// with the shading of "No Color", one with a clear shading of a red color over an automatic
/// fill and one with a `nil` shading, a paragraph of `SilverChild`, and a run of `Orange` with
/// the shading of "No Color" and one with a `nil` shading, with the variant `variant`.
fn fills(variant: ShadingOverride) -> (usize, usize, usize) {
    let body = [
        paragraph("Silver", NO_COLOR, "a"),
        paragraph(
            "Silver",
            r#"<w:shd w:val="clear" w:color="FF0000" w:fill="auto"/>"#,
            "b",
        ),
        paragraph("Silver", r#"<w:shd w:val="nil"/>"#, "c"),
        paragraph("SilverChild", "", "d"),
        orange_run(NO_COLOR, "e"),
        orange_run(r#"<w:shd w:val="nil"/>"#, "f"),
    ]
    .concat();
    let styles = format!("{NORMAL}{STYLES}");
    let target = on_base_with(|profile| profile.with_variant(variant));
    let list = pass_with(&body, (&styles, None), None, Numbering::default(), target).list;
    let colors: Vec<_> = list.pages()[0]
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Rect(r) => Some((r.color.r, r.color.g, r.color.b)),
            _ => None,
        })
        .collect();
    let count = |color| colors.iter().filter(|c| **c == color).count();
    (
        count((0xC0, 0xC0, 0xC0)),
        count((0xFF, 0xFF, 0xFF)),
        count((0xF4, 0xB1, 0x83)),
    )
}

#[test]
fn keeps_the_style_fill_under_a_shading_without_a_fill_where_only_fills_replace_it() {
    assert_eq!(fills(ShadingOverride::FillOnly), (4, 0, 2));
}

#[test]
fn lets_a_shading_without_a_fill_replace_the_style_fill_on_a_target_that_does() {
    // "No Color" leaves its paragraph, the paragraph of the style based on the silver one and
    // its run unfilled, the red color over an automatic fill fills its paragraph white, and the
    // `nil` shadings keep the styles' fills.
    assert_eq!(fills(ShadingOverride::AnyShading), (1, 1, 1));
}
