//! The sum of the text edge of a cell in a row with cell spacing (`SpacedCellEdge`).

use crate::layout::testing::{find, p, pass_with, table};
use crate::numbering::Numbering;
use crate::quirks::SpacedCellEdge;

/// A table indented by `indent` twips, with single lines of 4 eighths (10 twips) and left and
/// right cell margins of 108 twips: a row without spacing whose first cell holds `a`, then a row
/// with its own spacing of 120 twips whose first cell holds `b`.
fn body(indent: i64) -> String {
    let props = format!(
        concat!(
            r#"<w:tblW w:w="9000" w:type="dxa"/><w:tblInd w:w="{}" w:type="dxa"/>"#,
            r#"<w:tblBorders><w:top w:val="single" w:sz="4"/><w:left w:val="single" w:sz="4"/>"#,
            r#"<w:bottom w:val="single" w:sz="4"/><w:right w:val="single" w:sz="4"/>"#,
            r#"<w:insideH w:val="single" w:sz="4"/><w:insideV w:val="single" w:sz="4"/>"#,
            r#"</w:tblBorders><w:tblCellMar><w:left w:w="108" w:type="dxa"/>"#,
            r#"<w:right w:w="108" w:type="dxa"/></w:tblCellMar>"#
        ),
        indent
    );
    let cell = |text: &str| {
        format!(
            r#"<w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{}"#,
            p(text)
        )
    };
    let (a, b, rest) = (cell("a"), cell("b"), cell("c"));
    table(
        &props,
        &[3000, 3000, 3000],
        &[
            ("", &[a.as_str(), rest.as_str(), rest.as_str()]),
            (
                r#"<w:tblCellSpacing w:w="120" w:type="dxa"/>"#,
                &[b.as_str(), rest.as_str(), rest.as_str()],
            ),
        ],
    )
}

/// The x in units of `a` and of `b` in the table of `indent` in mode 15, under `edge`.
fn starts(indent: i64, edge: SpacedCellEdge) -> (i64, i64) {
    let profile = crate::profile::Profile::of(crate::Target::default())
        .unwrap()
        .with_variant(edge);
    let pass = pass_with(
        &body(indent),
        ("", Some(15)),
        None,
        Numbering::default(),
        (profile.device(), profile.quirks()),
    );
    (find(&pass.list, 'a').1, find(&pass.list, 'b').1)
}

#[test]
fn takes_the_text_edge_of_a_spaced_cell_as_one_length() {
    // A length of t twips is t * 3276.8 units of 1/65536 pt, so it rounds by +0.2, +0.4, -0.4,
    // -0.2 or 0 units for t mod 5 = 1, 2, 3, 4 or 0, and a text edge exactly half a dot past a
    // whole dot falls right when its parts' roundings sum to 0 or more. Over 60 indents one
    // twip apart, the spaced cell's edge lies on half a dot five times, at each class of its
    // length mod 60 twips (6, 18, 30, 42 and 54) once. With the margin of 108 twips, 3 mod 5, as
    // a part of its own, the sum falls left at two of them (6 and 42), where the edge as one
    // length rounds up and falls right; at the other three both fall on the same side. The
    // first cell of the row without spacing keeps its margin as a part of its own under both.
    let dot = crate::profile::Profile::of(crate::Target::default())
        .unwrap()
        .device_dot()
        .units();
    let mut moved = Vec::new();
    for indent in 0..60 {
        let part = starts(indent, SpacedCellEdge::MarginPart);
        let one = starts(indent, SpacedCellEdge::OneLength);
        assert_eq!(one.0, part.0, "the cell without spacing at indent {indent}");
        if one.1 != part.1 {
            assert_eq!(one.1 - part.1, dot, "the spaced cell at indent {indent}");
            moved.push(indent);
        }
    }
    assert_eq!(moved.len(), 2, "{moved:?}");
}
