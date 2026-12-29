//! Floating tables in a table cell whose place down counts from the page or the margin. Where the
//! target floats them from the top of the cell's text (`CellTableAnchors::CellTop`), such a table
//! stands its offset below that top, the cell's paragraphs that it covers move below it and the
//! paragraph after it rises into the room above it; elsewhere it stays in the cell's flow
//! (`CellTableAnchors::TextOnly`).

use crate::layout::testing::{base, find, lay_out_as, moves_between, p, table};
use crate::quirks::CellTableAnchors;

/// A floating table placed down from the page by `down` twips, `width` twips wide, with one row
/// that holds "i".
fn page_table(down: i64, width: i64) -> String {
    let properties = format!(
        r#"<w:tblpPr w:vertAnchor="page" w:horzAnchor="margin" w:tblpY="{down}"/><w:tblW w:w="{width}" w:type="dxa"/>"#
    );
    table(&properties, &[width], &[("", &[p("i").as_str()])])
}

/// A table at the top of the body of one cell of 4,000 twips that holds `blocks`, then the
/// body line "z".
fn in_a_cell(blocks: &str) -> String {
    table("", &[4000], &[("", &[blocks])]) + &p("z")
}

/// The baselines of "a" and of `ch`, in dots, in compatibility mode 15 with `variant`.
fn baselines(body: &str, variant: CellTableAnchors, ch: char) -> (i64, i64) {
    let list = lay_out_as(body, None, 15, variant);
    (find(&list, 'a').2, find(&list, ch).2)
}

/// The table stands its offset below the top of the cell's text, and the paragraph after it,
/// whose line fits in the room above it, stays right below the paragraph before it.
#[test]
fn puts_a_page_table_its_offset_below_the_cell_top() {
    let body = in_a_cell(&(p("a") + &page_table(600, 2000) + &p("b")));
    let (a, i) = baselines(&body, CellTableAnchors::CellTop, 'i');
    assert!((i - a - (base(600) - base(0))).abs() <= 1, "{}", i - a);
    let (_, b) = baselines(&body, CellTableAnchors::CellTop, 'b');
    let (flow_a, flow_i) = baselines(&body, CellTableAnchors::TextOnly, 'i');
    assert_eq!(b - a, flow_i - flow_a);
    assert!(b < i, "{b} {i}");
}

/// A table at the top of the cell's text covers the cell's first paragraph, which moves below
/// it, while the paragraph after the table keeps its place.
#[test]
fn moves_a_covered_paragraph_below_the_table() {
    let body = in_a_cell(&(p("a") + &page_table(0, 3784) + &p("c")));
    let variants = (CellTableAnchors::TextOnly, CellTableAnchors::CellTop);
    let moved = moves_between(&body, 15, variants, "aicz");
    let line = base(200) - base(0);
    let [(_, a), (_, i), (_, c), (_, z)] = moved[..] else {
        panic!("{moved:?}");
    };
    assert!((a - line).abs() <= 1, "{a}");
    assert!((i + line).abs() <= 1, "{i}");
    assert_eq!((c, z), (0, 0));
}

/// A negative offset puts the table at the top of the cell's text, above the paragraph that it
/// covers, as an offset of 0 does.
#[test]
fn keeps_a_table_with_a_negative_offset_at_the_cell_top() {
    let above = in_a_cell(&(p("a") + &page_table(-200, 3784)));
    let at_top = in_a_cell(&(p("a") + &page_table(0, 3784)));
    let variant = CellTableAnchors::CellTop;
    let (a, i) = baselines(&above, variant, 'i');
    assert!(i < a, "{i} {a}");
    assert_eq!((a, i), baselines(&at_top, variant, 'i'));
}
