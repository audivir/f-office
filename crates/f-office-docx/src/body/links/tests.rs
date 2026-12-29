use super::{Hyperlink, LinkTarget};

#[test]
fn reads_the_address_location_and_tooltip_of_a_hyperlink_field() {
    let link =
        Hyperlink::of_code(r#" HYPERLINK "https://example.com/a b" \l "part" \o "Go there" \n "#)
            .unwrap();
    assert_eq!(link.address.as_deref(), Some("https://example.com/a b"));
    assert_eq!(link.anchor.as_deref(), Some("part"));
    assert_eq!(link.tooltip.as_deref(), Some("Go there"));
    assert_eq!(
        link.target(),
        Some(LinkTarget::External(
            "https://example.com/a b#part".to_owned()
        ))
    );
    // The target frame takes its argument, which is no address.
    let framed = Hyperlink::of_code(r#"HYPERLINK \t "_blank" "https://example.com""#).unwrap();
    assert_eq!(
        framed.target(),
        Some(LinkTarget::External("https://example.com".to_owned()))
    );
}

#[test]
fn goes_to_the_bookmark_of_a_location_alone_and_of_a_linking_reference() {
    let location = Hyperlink::of_code(r#"HYPERLINK \l "_Toc12""#).unwrap();
    assert_eq!(
        location.target(),
        Some(LinkTarget::Bookmark("_Toc12".to_owned()))
    );
    let page = Hyperlink::of_code(r"PAGEREF _Toc12 \h").unwrap();
    assert_eq!(
        page.target(),
        Some(LinkTarget::Bookmark("_Toc12".to_owned()))
    );
    let text = Hyperlink::of_code(r"REF Figure1 \h \* MERGEFORMAT").unwrap();
    assert_eq!(
        text.target(),
        Some(LinkTarget::Bookmark("Figure1".to_owned()))
    );
    let note = Hyperlink::of_code(r"NOTEREF _Ref7 \h").unwrap();
    assert_eq!(
        note.target(),
        Some(LinkTarget::Bookmark("_Ref7".to_owned()))
    );
    assert_eq!(Hyperlink::of_code(r"NOTEREF _Ref7 \f"), None);
}

#[test]
fn takes_no_link_from_a_field_that_does_not_link() {
    assert_eq!(Hyperlink::of_code(r"PAGEREF _Toc12"), None);
    assert_eq!(Hyperlink::of_code(r"REF Figure1 \p"), None);
    assert_eq!(Hyperlink::of_code("PAGE"), None);
    // A hyperlink field that names nowhere is a link that goes nowhere.
    assert_eq!(Hyperlink::of_code("HYPERLINK").unwrap().target(), None);
}
