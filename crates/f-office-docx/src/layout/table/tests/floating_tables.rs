//! Floating tables in a table cell, floating tables that follow each other, and the text after a
//! floating table.

use f_office_units::Length;

use crate::layout::testing::{
    NORMAL, du, filler, find, find_all, lay_out, on_base_with, p, pass_with, passes_mode,
    passes_mode_on, table,
};
use crate::numbering::Numbering;
use crate::quirks::{FloatingBreakTop, FloatingTableBreaks};

/// A floating table 3000 twips wide that hangs on the text, with the attributes `placement`
/// of its `w:tblpPr` and one row for each of `labels`.
fn floating(placement: &str, labels: &[&str]) -> String {
    let properties =
        format!(r#"<w:tblpPr w:vertAnchor="text"{placement}/><w:tblW w:w="3000" w:type="dxa"/>"#);
    let cells: Vec<String> = labels.iter().map(|label| p(label)).collect();
    let rows: Vec<(&str, [&str; 1])> = cells.iter().map(|cell| ("", [cell.as_str()])).collect();
    let rows: Vec<(&str, &[&str])> = rows
        .iter()
        .map(|(props, cell)| (*props, &cell[..]))
        .collect();
    table(&properties, &[3000], &rows)
}

/// A table of one cell 9000 twips wide that holds `blocks`, and then the paragraph "z".
fn in_a_cell(blocks: &str) -> String {
    let outer = table(
        r#"<w:tblW w:w="9000" w:type="dxa"/>"#,
        &[9000],
        &[("", &[blocks])],
    );
    outer + &p("z")
}

const RIGHT: &str = r#" w:tblpXSpec="right""#;

#[test]
fn puts_two_floating_tables_of_a_cell_side_by_side() {
    // The second table stands at the cell's right edge on the baseline of the first, and the
    // row is as tall as with the first table alone.
    let both = floating("", &["l"]) + &floating(RIGHT, &["r"]) + &p("");
    let list = lay_out(&in_a_cell(&both), NORMAL, None);
    let (l, r) = (find(&list, 'l'), find(&list, 'r'));
    assert_eq!(l.2, r.2);
    assert!(r.1 - l.1 > 5000 * Length::UNITS_PER_TWIP);
    let alone = floating("", &["l"]) + &p("");
    let one = lay_out(&in_a_cell(&alone), NORMAL, None);
    assert_eq!(find(&list, 'z'), find(&one, 'z'));
    // An alignment down does nothing for a table that hangs on the text.
    let centered = floating("", &["l", "m", "n"])
        + &floating(r#" w:tblpXSpec="right" w:tblpYSpec="center""#, &["r"])
        + &p("");
    let list = lay_out(&in_a_cell(&centered), NORMAL, None);
    assert_eq!(find(&list, 'l').2, find(&list, 'r').2);
}

#[test]
fn floats_a_table_of_a_cell_that_hangs_on_the_text_down_whatever_its_anchor_across() {
    // Across from the margin, the table stands where its twin across from the text stands:
    // offset from the cell's text column, with the paragraph beside it. Across from the page, it
    // still floats beside the paragraph on the same baseline, anchored to the cell's inner box
    // (left of the text column by the cell's left margin).
    let blocks = |across: &str| {
        p("a") + &floating(&format!(r#"{across} w:tblpX="1440" w:tblpY="200""#), &["l"]) + &p("b")
    };
    let text = lay_out(&in_a_cell(&blocks("")), NORMAL, None);
    let (l, b) = (find(&text, 'l'), find(&text, 'b'));
    assert!(b.1 < l.1);
    let margin = lay_out(
        &in_a_cell(&blocks(r#" w:horzAnchor="margin""#)),
        NORMAL,
        None,
    );
    assert_eq!((find(&margin, 'l'), find(&margin, 'b')), (l, b));
    let page = lay_out(&in_a_cell(&blocks(r#" w:horzAnchor="page""#)), NORMAL, None);
    let pl = find(&page, 'l');
    assert_eq!((pl.0, pl.2, find(&page, 'b')), (l.0, l.2, b));
    assert!(pl.1 < l.1);
    // With a negative offset down it stays in the flow, below the paragraph before it.
    let raised = p("a") + &floating(r#" w:horzAnchor="margin" w:tblpY="-165""#, &["l"]) + &p("b");
    let list = lay_out(&in_a_cell(&raised), NORMAL, None);
    let (a, l, b) = (find(&list, 'a'), find(&list, 'l'), find(&list, 'b'));
    assert!(a.2 < l.2 && l.2 < b.2);
}

#[test]
fn anchors_a_page_floating_table_in_a_cell_to_the_cells_inner_box() {
    // In a cell with 240-twip side margins and 12-pt (sz=96, half = 120 twips) borders, a nested
    // floating table with horzAnchor="page" anchors to the cell's inner box (inside its borders,
    // ignoring the 240-twip side margins), sitting 120 twips left of horzAnchor="margin"/"text"
    // for tblpX and 120 twips right of horzAnchor="text" for tblpXSpec="right". Without outer
    // borders the shift is the full 240-twip side margin.
    let cell = |bdr: &str, inner: &str| {
        let mar = r#"<w:tblCellMar><w:left w:w="240" w:type="dxa"/><w:right w:w="240" w:type="dxa"/></w:tblCellMar>"#;
        table(&format!("{bdr}{mar}"), &[9000], &[("", &[inner])])
    };
    let placed_x = |bdr: &str, tblp: &str| {
        let body = cell(bdr, &(floating(tblp, &["l"]) + &p("b")));
        find(&lay_out(&body, NORMAL, None), 'l').1
    };
    let bdr = r#"<w:tblBorders><w:top w:val="single" w:sz="96"/><w:left w:val="single" w:sz="96"/><w:bottom w:val="single" w:sz="96"/><w:right w:val="single" w:sz="96"/></w:tblBorders>"#;
    let bordered_shift = 120 * Length::UNITS_PER_TWIP;
    let page_x = placed_x(bdr, r#" w:horzAnchor="page" w:tblpX="720" w:tblpY="0""#);
    let margin_x = placed_x(bdr, r#" w:horzAnchor="margin" w:tblpX="720" w:tblpY="0""#);
    let text_x = placed_x(bdr, r#" w:horzAnchor="text" w:tblpX="720" w:tblpY="0""#);
    assert_eq!((margin_x, text_x - page_x), (text_x, bordered_shift));
    let page_r = placed_x(
        bdr,
        r#" w:horzAnchor="page" w:tblpXSpec="right" w:tblpY="0""#,
    );
    let text_r = placed_x(
        bdr,
        r#" w:horzAnchor="text" w:tblpXSpec="right" w:tblpY="0""#,
    );
    assert_eq!(page_r - text_r, bordered_shift);
    let open_page = placed_x("", r#" w:horzAnchor="page" w:tblpX="720" w:tblpY="0""#);
    let open_text = placed_x("", r#" w:horzAnchor="text" w:tblpX="720" w:tblpY="0""#);
    assert_eq!(open_text - open_page, 240 * Length::UNITS_PER_TWIP);
}

#[test]
fn lays_out_a_table_of_a_cell_without_room_beside_it_as_a_table_in_the_flow() {
    // A page holds 64 lines. The row cannot split but is taller than the page, so it splits:
    // its first cell has 150 lines and its second 80, then a table as wide as the cell that
    // hangs on the text, and "b". The table leaves no room beside it, so it stays in the flow
    // of the cell and breaks between the row's parts as the same table without `w:tblpPr`.
    let inner = |placement: &str| {
        let rows: Vec<String> = (0..20).map(|_| p("l")).collect();
        let rows: Vec<(&str, [&str; 1])> = rows.iter().map(|cell| ("", [cell.as_str()])).collect();
        let rows: Vec<(&str, &[&str])> = rows
            .iter()
            .map(|(props, cell)| (*props, &cell[..]))
            .collect();
        table(
            &format!(r#"{placement}<w:tblW w:w="6000" w:type="dxa"/>"#),
            &[6000],
            &rows,
        )
    };
    let lay = |placement: &str| {
        let second = filler(80) + &inner(placement) + &p("b");
        let rows: &[(&str, &[&str])] = &[("<w:cantSplit/>", &[&(filler(149) + &p("a")), &second])];
        let body = table(r#"<w:tblW w:w="9360" w:type="dxa"/>"#, &[3000, 6360], rows);
        let target = on_base_with(|p| p.with_variant(FloatingTableBreaks::AcrossPages));
        pass_with(&body, (NORMAL, None), None, Numbering::default(), target).list
    };
    let flow = lay("");
    let placed = lay(r#"<w:tblpPr w:vertAnchor="text" w:horzAnchor="margin" w:tblpY="0"/>"#);
    assert_eq!(placed.pages().len(), flow.pages().len());
    assert_eq!(find(&placed, 'a'), find(&flow, 'a'));
    assert_eq!(find(&placed, 'b'), find(&flow, 'b'));
    assert_eq!(find_all(&placed, 'l'), find_all(&flow, 'l'));
}

#[test]
fn flows_the_text_of_a_cell_beside_its_floating_table_and_grows_the_row() {
    // The paragraph starts on the baseline of the table's first row, right of the table, and
    // the row holds the three rows of the table.
    let blocks = floating("", &["l", "m", "n"]) + &p("b");
    let list = lay_out(&in_a_cell(&blocks), NORMAL, None);
    let (l, n, b, z) = (
        find(&list, 'l'),
        find(&list, 'n'),
        find(&list, 'b'),
        find(&list, 'z'),
    );
    assert_eq!(l.2, b.2);
    assert!(b.1 - l.1 >= 2800 * Length::UNITS_PER_TWIP);
    assert!(z.2 > n.2);
    // A table as wide as the cell stays in the flow, and the paragraph stands below it.
    let wide = table(
        r#"<w:tblpPr w:vertAnchor="text"/><w:tblW w:w="9000" w:type="dxa"/>"#,
        &[9000],
        &[("", &[&p("l")])],
    );
    let list = lay_out(&in_a_cell(&(wide + &p("b"))), NORMAL, None);
    assert!(find(&list, 'b').2 > find(&list, 'l').2);
}

#[test]
fn joins_floating_tables_with_the_same_properties_into_one_table() {
    // Two floating tables that follow each other directly: the second goes on below the
    // first as its next row, in a cell and in the body.
    let two = floating("", &["l"]) + &floating("", &["r"]) + &p("");
    let one = floating("", &["l", "r"]) + &p("");
    for wrap in [in_a_cell, |blocks: &str| blocks.to_owned() + &p("z")] {
        let list = lay_out(&wrap(&two), NORMAL, None);
        let joined = lay_out(&wrap(&one), NORMAL, None);
        for ch in ['l', 'r', 'z'] {
            assert_eq!(find_all(&list, ch), find_all(&joined, ch));
        }
        assert!(find(&list, 'r').2 > find(&list, 'l').2);
    }
    // A table with another placement does not go on the first one.
    let apart = floating("", &["l"]) + &floating(RIGHT, &["r"]) + &p("");
    let list = lay_out(&apart, NORMAL, None);
    assert_eq!(find(&list, 'l').2, find(&list, 'r').2);
}

/// The paragraph "a" with 10 pt after.
fn spaced_a() -> String {
    r#"<w:p><w:pPr><w:spacing w:before="0" w:after="200"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#
        .to_owned()
}

#[test]
fn keeps_the_bottom_distance_below_a_table_on_the_text_without_room_beside_it() {
    // A table as wide as the text stays in the flow, and the paragraph after it starts
    // `w:bottomFromText` below its bottom, where a space before of that size would put it, to
    // a device unit.
    let lay = |bottom: u32, after: &str| {
        let wide = table(
            &format!(
                r#"<w:tblpPr w:bottomFromText="{bottom}" w:vertAnchor="text"/><w:tblW w:w="9360" w:type="dxa"/>"#
            ),
            &[9360],
            &[("", &[&p("l")])],
        );
        find(&lay_out(&(p("t") + &wide + after), NORMAL, None), 'b')
    };
    let spaced_b =
        r#"<w:p><w:pPr><w:spacing w:before="200"/></w:pPr><w:r><w:t>b</w:t></w:r></w:p>"#;
    let (kept, spaced) = (lay(200, &p("b")), lay(0, spaced_b));
    assert!(kept.2.abs_diff(spaced.2) <= 1, "{kept:?} {spaced:?}");
    assert!(kept.2 > lay(0, &p("b")).2);
}

#[test]
fn keeps_the_space_after_the_paragraph_before_a_table_with_room_beside_it() {
    // Beside a narrow floating table, the paragraph after it starts below the space after of
    // the paragraph before the table, as without the table.
    let with_table = lay_out(
        &(spaced_a() + &floating("", &["l"]) + &p("b")),
        NORMAL,
        None,
    );
    let without = lay_out(&(spaced_a() + &p("b")), NORMAL, None);
    assert_eq!(find(&with_table, 'b').2, find(&without, 'b').2);
}

fn spaced_p(ch: &str, before: u32, after: u32) -> String {
    format!(
        r#"<w:p><w:pPr><w:spacing w:before="{before}" w:after="{after}"/></w:pPr><w:r><w:t>{ch}</w:t></w:r></w:p>"#
    )
}

fn spaced_gap(after: u32) -> i64 {
    let list = lay_out(
        &(spaced_p("a", 0, after) + &spaced_p("b", 0, 0)),
        NORMAL,
        None,
    );
    find(&list, 'b').2 - find(&list, 'a').2
}

#[test]
fn consumes_space_after_before_a_narrow_floating_table_without_collapsing() {
    let (gap_120, gap_360, gap_480) = (spaced_gap(120), spaced_gap(360), spaced_gap(480));
    let delta = |body: &str| {
        let list = lay_out(body, NORMAL, None);
        let (a, l, b) = (find(&list, 'a').2, find(&list, 'l').2, find(&list, 'b').2);
        (l - a, b - a)
    };
    assert_eq!(
        delta(&(spaced_p("a", 0, 360) + &floating("", &["l"]) + &spaced_p("b", 120, 0))),
        (gap_360, gap_480)
    );
    assert_eq!(
        delta(&(spaced_p("a", 0, 120) + &floating("", &["l"]) + &spaced_p("b", 360, 0))),
        (gap_120, gap_480)
    );
    for anchor in [
        r#"<w:tblpPr w:vertAnchor="margin" w:tblpY="2880"/><w:tblW w:w="3000" w:type="dxa"/>"#,
        r#"<w:tblpPr w:vertAnchor="page" w:tblpY="4320"/><w:tblW w:w="3000" w:type="dxa"/>"#,
    ] {
        let tbl = table(anchor, &[3000], &[("", &[&p("l")])]);
        assert_eq!(
            delta(&(spaced_p("a", 0, 360) + &tbl + &spaced_p("b", 120, 0))).1,
            gap_480
        );
    }
    let cell = lay_out(
        &in_a_cell(&(spaced_p("a", 0, 360) + &floating("", &["l"]) + &spaced_p("b", 120, 0))),
        NORMAL,
        None,
    );
    let a = find(&cell, 'a').2;
    assert_eq!(
        (find(&cell, 'l').2 - a, find(&cell, 'b').2 - a),
        (gap_360, gap_480)
    );
}

#[test]
fn breaks_contextual_spacing_across_a_narrow_floating_table() {
    let styles = format!(
        r#"{NORMAL}<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Ctx"><w:name w:val="Ctx"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="120" w:after="360"/><w:contextualSpacing/></w:pPr></w:style>"#
    );
    let ctx_p = |ch: &str| {
        format!(r#"<w:p><w:pPr><w:pStyle w:val="Ctx"/></w:pPr><w:r><w:t>{ch}</w:t></w:r></w:p>"#)
    };
    let list = lay_out(
        &(ctx_p("a") + &floating("", &["l"]) + &ctx_p("b") + &ctx_p("c")),
        &styles,
        None,
    );
    let (a, b, c) = (find(&list, 'a').2, find(&list, 'b').2, find(&list, 'c').2);
    assert_eq!((b - a, c - b), (spaced_gap(480), spaced_gap(0)));
}

fn anchored_drawing(x_emu: i64, w_emu: i64, h_emu: i64, dist_b_emu: i64, wrap: &str) -> String {
    use crate::ns::{A, WP, WPS};
    format!(
        r#"<w:p><w:r><w:drawing><wp:anchor xmlns:wp="{WP}" distT="0" distB="{dist_b_emu}" distL="114300" distR="114300" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="margin"><wp:posOffset>{x_emu}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="{w_emu}" cy="{h_emu}"/><wp:effectExtent l="0" t="0" r="0" b="0"/>{wrap}<wp:docPr id="1" name="B"/><a:graphic xmlns:a="{A}"><a:graphicData><wps:wsp xmlns:wps="{WPS}"><wps:spPr><a:prstGeom prst="rect"/></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r><w:r><w:t>a</w:t></w:r></w:p>"#
    )
}

#[test]
fn inline_table_clears_or_wraps_beside_floating_drawings() {
    let sq = r#"<wp:wrapSquare wrapText="bothSides"/>"#;
    let none = "<wp:wrapNone/>";
    let wide_tbl = table("", &[9360], &[("", &[&p("t")])]);
    let narrow_tbl = table("", &[4000], &[("", &[&p("t")])]);

    // 1. Wide inline table overlapping a 40 pt wrapSquare box moves down below the box (+ distB).
    let base_none = lay_out(
        &(anchored_drawing(0, 1_524_000, 508_000, 0, none) + &wide_tbl),
        NORMAL,
        None,
    );
    let below_sq = lay_out(
        &(anchored_drawing(0, 1_524_000, 508_000, 0, sq) + &wide_tbl),
        NORMAL,
        None,
    );
    let below_sq_db = lay_out(
        &(anchored_drawing(0, 1_524_000, 508_000, 127_000, sq) + &wide_tbl),
        NORMAL,
        None,
    );
    let t_none = find(&base_none, 't');
    let t_sq = find(&below_sq, 't');
    let t_sq_db = find(&below_sq_db, 't');
    // 40 pt box vs 10 pt anchor line pushes table down 30 pt (~125 dots); +10 pt distB adds ~42 dots.
    assert_eq!(t_sq.1, t_none.1);
    assert!(
        (t_sq.2 - t_none.2 - 125).abs() <= 1,
        "{t_sq:?} vs {t_none:?}"
    );
    assert!(
        (t_sq_db.2 - t_sq.2 - 42).abs() <= 1,
        "{t_sq_db:?} vs {t_sq:?}"
    );

    // 2. Narrow inline table (200 pt) on the left does NOT move for a right-side wrapSquare box.
    let right_sq = lay_out(
        &(anchored_drawing(4_318_000, 1_524_000, 508_000, 0, sq) + &narrow_tbl),
        NORMAL,
        None,
    );
    let narrow_none = lay_out(
        &(anchored_drawing(0, 1_524_000, 508_000, 0, none) + &narrow_tbl),
        NORMAL,
        None,
    );
    assert_eq!(find(&right_sq, 't'), find(&narrow_none, 't'));

    // 3. Narrow inline table (200 pt) overlapping a left-side 120 pt wrapSquare box shifts right
    //    beside the box (same y, x shifted by 120 + 9 = 129 pt).
    let beside = lay_out(
        &(anchored_drawing(0, 1_524_000, 508_000, 0, sq) + &narrow_tbl),
        NORMAL,
        None,
    );
    let t_beside = find(&beside, 't');
    let t_narrow = find(&narrow_none, 't');
    assert_eq!(t_beside.2, t_narrow.2);
    assert!(t_beside.1 > t_narrow.1, "{t_beside:?} vs {t_narrow:?}");

    // 4. A wrap wholly in the left margin does not push a table with negative tblInd down.
    let neg_ind = table(
        r#"<w:tblInd w:w="-120" w:type="dxa"/>"#,
        &[9360],
        &[("", &[&p("t")])],
    );
    let margin_sq = lay_out(
        &(anchored_drawing(-635_000, 495_300, 508_000, 0, sq) + &neg_ind),
        NORMAL,
        None,
    );
    let margin_none = lay_out(
        &(anchored_drawing(-635_000, 495_300, 508_000, 0, none) + &neg_ind),
        NORMAL,
        None,
    );
    assert_eq!(find(&margin_sq, 't'), find(&margin_none, 't'));
}

#[test]
fn continuation_table_clears_header_wraps() {
    use crate::layout::testing::{du, lay_out_with_header};
    let sq = r#"<wp:wrapSquare wrapText="bothSides" distT="114300" distB="114300" distL="114300" distR="114300"/>"#;
    // Header at 36 pt with empty line + wrapSquare box from page y = 8 pt to 88 pt (+9 pt distB = 97 pt).
    let hdr = format!(
        r#"<w:p><w:r><w:drawing><wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" distT="114300" distB="114300" distL="114300" distR="114300" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="page"><wp:posOffset>228600</wp:posOffset></wp:positionH><wp:positionV relativeFrom="page"><wp:posOffset>101600</wp:posOffset></wp:positionV><wp:extent cx="1524000" cy="1016000"/><wp:effectExtent l="0" t="0" r="0" b="0"/>{sq}<wp:docPr id="1" name="H"/><wp:cNvGraphicFramePr/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:cNvSpPr/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1524000" cy="1016000"/></a:xfrm><a:prstGeom prst="rect"/></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>"#
    );
    let make_multi = |width_dxa: i64| {
        let cells: Vec<String> = (0..12)
            .map(|i| p(&char::from(b'a' + u8::try_from(i).unwrap()).to_string()))
            .collect();
        let rows: Vec<(&str, [&str; 1])> = cells
            .iter()
            .map(|c| {
                (
                    r#"<w:cantSplit/><w:trHeight w:val="1600" w:hRule="exact"/>"#,
                    [c.as_str()],
                )
            })
            .collect();
        let row_slices: Vec<(&str, &[&str])> =
            rows.iter().map(|(pr, c)| (*pr, c.as_slice())).collect();
        format!(
            r#"<w:p><w:pPr><w:spacing w:after="2000"/></w:pPr><w:r><w:t>I</w:t></w:r></w:p>{}"#,
            table("", &[width_dxa], &row_slices)
        )
    };
    let wide_tbl = make_multi(9360);
    let m14_none = lay_out_with_header(&wide_tbl, NORMAL, Some(14), None);
    let m14_hdr = lay_out_with_header(&wide_tbl, NORMAL, Some(14), Some(&hdr));
    let p2_none = find(&m14_none, 'l');
    let p2_hdr = find(&m14_hdr, 'l');
    // Wide continuation table on page 2 drops below the header wrapSquare.
    assert!(
        p2_hdr.0 >= 1 && p2_hdr.2 > p2_none.2 + du(300),
        "none={p2_none:?} hdr={p2_hdr:?}"
    );
    // Narrow continuation table on page 2 shifts right beside the wrapSquare in mode 14, but
    // keeps its horizontal place and drops below the wrapSquare in mode 15.
    let narrow_tbl = make_multi(4000);
    let n14 = find(
        &lay_out_with_header(&narrow_tbl, NORMAL, Some(14), Some(&hdr)),
        'l',
    );
    let n15 = find(
        &lay_out_with_header(&narrow_tbl, NORMAL, Some(15), Some(&hdr)),
        'l',
    );
    assert!(n14.1 > n15.1 + du(500), "n14={n14:?} n15={n15:?}");
    assert!(n15.2 > n14.2 + du(300), "n14={n14:?} n15={n15:?}");
}

#[test]
fn inline_table_clears_right_wraps_and_polygon_bounds() {
    let sq = r#"<wp:wrapSquare wrapText="bothSides"/>"#;
    let none = "<wp:wrapNone/>";
    let wide_tbl = table("", &[9360], &[("", &[&p("t")])]);

    // Right-aligned narrow table beside a right-side wrap stays at the same y inside [col_left, sq.left].
    let right_tbl = table(r#"<w:jc w:val="right"/>"#, &[4000], &[("", &[&p("t")])]);
    let rgt_sq = lay_out(
        &(anchored_drawing(4_318_000, 1_524_000, 508_000, 0, sq) + &right_tbl),
        NORMAL,
        None,
    );
    let rgt_none = lay_out(
        &(anchored_drawing(0, 1_524_000, 508_000, 0, none) + &right_tbl),
        NORMAL,
        None,
    );
    let t_rgt_sq = find(&rgt_sq, 't');
    let t_rgt_none = find(&rgt_none, 't');
    assert_eq!(t_rgt_sq.2, t_rgt_none.2);
    assert!(t_rgt_sq.1 < t_rgt_none.1, "{t_rgt_sq:?} vs {t_rgt_none:?}");

    // A wrapTight half-height polygon (0..30 pt inside a 120 pt box) does not push a table
    // starting below the polygon's bottom down to the box's bottom.
    let half_poly = r#"<wp:wrapTight wrapText="bothSides"><wp:wrapPolygon edited="0"><wp:start x="0" y="0"/><wp:lineTo x="0" y="5400"/><wp:lineTo x="21600" y="5400"/><wp:lineTo x="21600" y="0"/><wp:lineTo x="0" y="0"/></wp:wrapPolygon></wp:wrapTight>"#;
    let body_poly =
        anchored_drawing(0, 1_524_000, 1_524_000, 0, half_poly) + &p("b") + &p("c") + &wide_tbl;
    let body_ctrl =
        anchored_drawing(0, 1_524_000, 1_524_000, 0, none) + &p("b") + &p("c") + &wide_tbl;
    let t_poly = find(&lay_out(&body_poly, NORMAL, None), 't');
    let t_ctrl = find(&lay_out(&body_ctrl, NORMAL, None), 't');
    assert_eq!(t_poly.2, t_ctrl.2);
}

#[test]
fn places_fitting_paragraphs_above_a_full_width_text_anchored_floating_table() {
    let lay = |body: &str| {
        let target = on_base_with(|p| p.with_variant(FloatingTableBreaks::AcrossPages));
        pass_with(body, (NORMAL, None), None, Numbering::default(), target).list
    };
    let wide = |tblp_y: i32, top_from: u32, bottom_from: u32| {
        table(
            &format!(
                r#"<w:tblpPr w:vertAnchor="text" w:horzAnchor="margin" w:tblpX="0" w:tblpY="{tblp_y}" w:topFromText="{top_from}" w:bottomFromText="{bottom_from}"/><w:tblW w:w="9360" w:type="dxa"/>"#
            ),
            &[9360],
            &[("", &[&p("r")])],
        )
    };

    // 1. With 15 pt above (`tblpY=300`), 10 pt "a" fits above the table and "b" drops below it.
    let fit = lay(&(p("t") + &wide(300, 0, 0) + &p("a") + &p("b")));
    let (t, a, r, b) = (
        find(&fit, 't'),
        find(&fit, 'a'),
        find(&fit, 'r'),
        find(&fit, 'b'),
    );
    assert!(
        t.2 < a.2 && a.2 < r.2 && r.2 < b.2,
        "{t:?} {a:?} {r:?} {b:?}"
    );

    // 2. When `topFromText` leaves only 5 pt above, "a" drops below the table.
    let blocked = lay(&(p("t") + &wide(300, 200, 0) + &p("a")));
    assert!(find(&blocked, 'r').2 < find(&blocked, 'a').2);

    // 3. The paragraph before the table consumes its `after` above the table, so a following
    //    paragraph that drops below keeps its full `before` rather than collapsing against it.
    let b_before =
        r#"<w:p><w:pPr><w:spacing w:before="240"/></w:pPr><w:r><w:t>b</w:t></w:r></w:p>"#;
    let dropped_after = lay(&(spaced_a() + &wide(300, 0, 0) + b_before));
    let dropped_plain = lay(&(spaced_a() + &wide(300, 0, 0) + &p("b")));
    let r_after = find(&dropped_after, 'r');
    let b_after = find(&dropped_after, 'b');
    let b_plain = find(&dropped_plain, 'b');
    assert!(r_after.2 < b_after.2, "{r_after:?} {b_after:?}");
    assert!(
        b_after.2 > b_plain.2,
        "before kept below table: {b_after:?} vs {b_plain:?}"
    );

    // 4. Inside a table cell, a full-width floating table with room above behaves the same way.
    let inner = table(
        r#"<w:tblpPr w:vertAnchor="text" w:horzAnchor="text" w:tblpX="0" w:tblpY="300"/><w:tblW w:w="8784" w:type="dxa"/>"#,
        &[8784],
        &[("", &[&p("r")])],
    );
    let in_cell = lay(&in_a_cell(&(p("t") + &inner + &p("a") + &p("b"))));
    assert!(find(&in_cell, 'a').2 < find(&in_cell, 'r').2);
    assert!(find(&in_cell, 'r').2 < find(&in_cell, 'b').2);
}

#[test]
fn clears_and_stacks_tables_after_a_full_width_text_anchored_floating_table() {
    let lay = |body: &str| {
        let target = on_base_with(|p| p.with_variant(FloatingTableBreaks::AcrossPages));
        pass_with(body, (NORMAL, None), None, Numbering::default(), target).list
    };
    let wide = table(
        r#"<w:tblpPr w:vertAnchor="text" w:horzAnchor="margin" w:tblpX="0" w:tblpY="300"/><w:tblW w:w="9360" w:type="dxa"/>"#,
        &[9360],
        &[("", &[&p("r")])],
    );

    // A following inline table that is taller than the room above drops below the floating table.
    let tall_inline = table("", &[9360], &[("", &[&p("i")]), ("", &[&p("j")])]);
    let after_tall = lay(&(p("t") + &wide + &tall_inline));
    assert!(find(&after_tall, 'r').2 < find(&after_tall, 'i').2);

    // A second full-width floating table stacks below the first while text still fits above it.
    let second_wide = table(
        r#"<w:tblpPr w:vertAnchor="text" w:horzAnchor="margin" w:tblpX="0" w:tblpY="300"/><w:tblW w:w="9360" w:type="dxa"/>"#,
        &[4680, 4680],
        &[("", &[&p("s"), &p("")])],
    );
    let stacked = lay(&(p("t") + &wide + &second_wide + &p("a")));
    assert!(find(&stacked, 'a').2 < find(&stacked, 'r').2);
    assert!(find(&stacked, 'r').2 < find(&stacked, 's').2);
}

#[test]
fn mode_14_narrow_floating_table_keeps_its_part_of_the_flow_below_the_body_end() {
    let lay = |body: &str, top: FloatingBreakTop| {
        let target = on_base_with(|p| {
            p.with_variant(FloatingTableBreaks::AcrossPages)
                .with_variant(top)
        });
        pass_with(body, (NORMAL, Some(14)), None, Numbering::default(), target).list
    };
    let narrow = |tblp: &str| {
        table(
            &format!(
                r#"<w:tblpPr w:horzAnchor="margin" w:tblpXSpec="right" {tblp}/><w:tblW w:w="3000" w:type="dxa"/>"#
            ),
            &[3000],
            &[("", &[&p("a")]), ("", &[&p("b")]), ("", &[&p("c")])],
        )
    };
    let flow = FloatingBreakTop::FlowPartOnPage;
    // Body runs 1440..14400 twips; 63 lines reach 14040 twips (360 twips left).
    // With 200-twip rows: row "a" ends at 14240, row "b" starts at 14240 (< 14400) and ends at
    // 14440 (> 14400).
    let text = narrow(r#"w:vertAnchor="text" w:tblpY="0""#);
    let text_anchor = lay(&(filler(63) + &text + &p("z")), flow);
    assert_eq!(find(&text_anchor, 'a').0, 0);
    assert_eq!(find(&text_anchor, 'b').0, 1);
    assert_eq!(find(&text_anchor, 'z').0, 1);

    // Anchored to the page or the margin at the same place (14040 twips from the page, 12600
    // from the margin), the three rows fit in the flow below "t", so mode 14 keeps that part,
    // the whole table, at the table's top, below the body's end.
    let page = narrow(r#"w:vertAnchor="page" w:tblpY="14040""#);
    let margin = narrow(r#"w:vertAnchor="margin" w:tblpY="12600""#);
    for list in [
        lay(&(p("t") + &page + &p("z")), flow),
        lay(&(p("t") + &margin + &p("z")), flow),
    ] {
        assert_eq!((find(&list, 'b').0, find(&list, 'c').0), (0, 0));
    }
    // Rows that break below the offset by their bottoms move row "b" to the next page.
    let offset = lay(&(p("t") + &page + &p("z")), FloatingBreakTop::AtOffset);
    assert_eq!((find(&offset, 'a').0, find(&offset, 'b').0), (0, 1));
}

#[test]
fn page_anchored_floating_table_wraps_preceding_text_and_moves_on_overflow() {
    let full_width = table(
        r#"<w:tblpPr w:vertAnchor="page" w:horzAnchor="margin" w:tblpX="0" w:tblpY="2296"/><w:tblW w:w="9360" w:type="dxa"/>"#,
        &[9360],
        &[
            (r#"<w:trHeight w:val="400" w:hRule="exact"/>"#, &[&p("r")]),
            (r#"<w:trHeight w:val="400" w:hRule="exact"/>"#, &[&p("s")]),
            (r#"<w:trHeight w:val="400" w:hRule="exact"/>"#, &[&p("t")]),
        ],
    );

    // A 60 pt line starting at the 72 pt top margin reaches 132 pt > tblpY (114.8 pt), so it
    // collides with the table's early wrap and wraps below it on page 1.
    let tall_a = r#"<w:p><w:pPr><w:spacing w:line="1200" w:lineRule="exact"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#;
    let fits = passes_mode(&(String::from(tall_a) + &full_width + &p("z")), Some(14)).list;
    let (fits_a, fits_r, fits_t) = (find(&fits, 'a'), find(&fits, 'r'), find(&fits, 't'));
    assert_eq!((fits_r.0, fits_a.0, fits_a.2 > fits_t.2), (0, 0, true));

    // When pushing preceding text below the table overflows page 1, the table moves to page 2 at
    // its page-relative position while the preceding text stays untouched on page 1.
    let overflow = passes_mode(
        &(String::from(tall_a) + &filler(56) + &p("b") + &full_width + &p("z")),
        Some(14),
    )
    .list;
    let (ov_a, ov_b, ov_r, ov_z) = (
        find(&overflow, 'a'),
        find(&overflow, 'b'),
        find(&overflow, 'r'),
        find(&overflow, 'z'),
    );
    assert_eq!(
        (
            ov_a.0,
            ov_b.0,
            ov_a.2 < fits_a.2,
            ov_r.0,
            ov_r.2,
            ov_z.0,
            ov_z.2 < ov_r.2,
        ),
        (0, 0, true, 1, fits_r.2, 1, true),
    );
}

#[test]
fn turned_cell_in_page_anchored_floating_table_ignores_outer_wraps() {
    let turned_cell = format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="1000" w:type="dxa"/><w:textDirection w:val="btLr"/></w:tcPr>{}</w:tc>"#,
        p("v")
    );
    let upright_cell = format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="8000" w:type="dxa"/></w:tcPr>{}</w:tc>"#,
        p("u")
    );
    let floating = format!(
        r#"<w:tbl><w:tblPr><w:tblpPr w:vertAnchor="page" w:horzAnchor="margin" w:tblpX="0" w:tblpY="1440"/><w:tblW w:w="9000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="1000"/><w:gridCol w:w="8000"/></w:tblGrid><w:tr><w:trPr><w:trHeight w:val="1200" w:hRule="exact"/></w:trPr>{turned_cell}{upright_cell}</w:tr></w:tbl>"#
    );
    let list = passes_mode(&floating, Some(15)).list;
    let (v, u) = (find(&list, 'v'), find(&list, 'u'));
    assert_eq!((v.0, u.0, v.1 < u.1), (0, 0, true));
}

#[test]
fn negative_tblpy_table_in_cell_floats_and_wraps_earlier_lines() {
    let inner = |width: i64, h_anchor: &str, x: i64, y: i64| {
        table(
            &format!(
                r#"<w:tblpPr w:leftFromText="180" w:rightFromText="180" w:vertAnchor="text" w:horzAnchor="{h_anchor}" w:tblpX="{x}" w:tblpY="{y}"/><w:tblW w:w="{width}" w:type="dxa"/>"#
            ),
            &[width],
            &[("", &[&p("r")]), ("", &[&p("s")])],
        )
    };
    let outer = |cell1: &str| {
        table(
            r#"<w:tblW w:w="9000" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar>"#,
            &[9000],
            &[("", &[cell1]), ("", &[&p("z")])],
        )
    };

    // 1. Narrow negative-tblpY table floats right at tblpX and rises by tblpY while following
    //    text starts at the table's anchor rather than stacking below the table.
    let narrow = lay_out(
        &outer(&(p("a") + "<w:p/>" + &inner(2400, "page", 2000, -240) + &p("b"))),
        NORMAL,
        Some(15),
    );
    let inline = lay_out(
        &outer(
            &(p("a")
                + "<w:p/>"
                + &table(
                    r#"<w:tblW w:w="2400" w:type="dxa"/>"#,
                    &[2400],
                    &[("", &[&p("r")]), ("", &[&p("s")])],
                )
                + &p("b")),
        ),
        NORMAL,
        Some(15),
    );
    let (na, nr, nb) = (find(&narrow, 'a'), find(&narrow, 'r'), find(&narrow, 'b'));
    let (ir, ib) = (find(&inline, 'r'), find(&inline, 'b'));
    assert!(nr.1 > na.1, "narrow table shifts right: {nr:?} vs {na:?}");
    assert!(nr.2 < ir.2, "negative tblpY raises table: {nr:?} vs {ir:?}");
    assert!(
        nb.2 < ib.2,
        "following text stays at anchor instead of stacking below: {nb:?} vs {ib:?}"
    );

    // 2. Full-width negative-tblpY table pushes only overlapped preceding lines below the table.
    let wide = lay_out(
        &outer(&(p("a") + &p("b") + &inner(9000, "margin", 0, -165) + &p("c"))),
        NORMAL,
        Some(15),
    );
    let (wa, wb, wr, ws, wc) = (
        find(&wide, 'a'),
        find(&wide, 'b'),
        find(&wide, 'r'),
        find(&wide, 's'),
        find(&wide, 'c'),
    );
    assert!(
        wa.2 < wr.2 && wr.2 < ws.2 && ws.2 < wb.2 && wb.2 < wc.2,
        "only overlapped second paragraph moves below table: {wa:?} {wr:?} {ws:?} {wb:?} {wc:?}"
    );

    // 3. First block in cell with negative tblpY clamps at the cell's top.
    let first = lay_out(
        &outer(&(inner(2400, "page", 2000, -600) + &p("b"))),
        NORMAL,
        Some(15),
    );
    assert_eq!(find(&first, 'r').2, find(&first, 'b').2);
}

#[test]
fn floating_table_cells_ignore_outer_bands_while_keeping_cell_bands() {
    use crate::layout::testing::{AnchoredShape, du};

    let outer_band = AnchoredShape {
        across: ("page", 0),
        down: ("page", 120 * 12_700),
        size: (612 * 12_700, 60 * 12_700),
        wrap: "<wp:wrapTopAndBottom/>",
        outline: None,
        text: None,
    }
    .drawing();
    let cell_lines = p("a") + &p("b") + &p("c") + &p("d") + &p("e") + &p("f") + &p("g");
    let rows: &[(&str, &[&str])] = &[("", &[&cell_lines])];

    // 1. Floating tables (page-anchored and full-width text-anchored) ignore an outer body
    //    wrapTopAndBottom band, whereas an inline table clears it.
    let anchor = format!("<w:p><w:r>{outer_band}<w:t>x</w:t></w:r></w:p>");
    let page_float = format!(
        "{anchor}{}",
        table(
            r#"<w:tblpPr w:vertAnchor="page" w:horzAnchor="margin" w:tblpY="1440"/><w:tblW w:w="9000" w:type="dxa"/>"#,
            &[9000],
            rows,
        )
    );
    let text_float = format!(
        "{anchor}{}",
        table(
            r#"<w:tblpPr w:vertAnchor="text" w:horzAnchor="margin" w:tblpY="0"/><w:tblW w:w="9000" w:type="dxa"/>"#,
            &[9000],
            rows,
        )
    );
    let inline = format!(
        "{anchor}{}",
        table(r#"<w:tblW w:w="9000" w:type="dxa"/>"#, &[9000], rows)
    );

    for doc in [&page_float, &text_float] {
        let list = passes_mode(doc, Some(15)).list;
        let ys: Vec<i64> = ['a', 'b', 'c', 'd', 'e', 'f', 'g']
            .into_iter()
            .map(|ch| find(&list, ch).2)
            .collect();
        let step = ys[1] - ys[0];
        assert!(
            ys.windows(2).all(|w| (w[1] - w[0] - step).abs() <= 2),
            "floating table cell lines should stay evenly spaced across outer band: {ys:?}"
        );
    }
    let inline_list = passes_mode(&inline, Some(15)).list;
    assert!(
        find(&inline_list, 'g').2 > du(3600),
        "inline table pushes overlapping content past the 180 pt outer band"
    );

    // 2. A wrapTopAndBottom drawing anchored inside a floating table cell still pushes later
    //    lines of that cell below it.
    let inner_band = AnchoredShape {
        across: ("column", 0),
        down: ("paragraph", 20 * 12_700),
        size: (100 * 12_700, 40 * 12_700),
        wrap: "<wp:wrapTopAndBottom/>",
        outline: None,
        text: None,
    }
    .drawing();
    let inner_cell = format!("<w:p><w:r>{inner_band}<w:t>a</w:t></w:r></w:p>") + &p("b") + &p("c");
    let inner_rows: &[(&str, &[&str])] = &[("", &[&inner_cell])];
    let inner_float = table(
        r#"<w:tblpPr w:vertAnchor="page" w:horzAnchor="margin" w:tblpY="1440"/><w:tblW w:w="9000" w:type="dxa"/>"#,
        &[9000],
        inner_rows,
    );
    let inner_list = passes_mode(&inner_float, Some(15)).list;
    assert!(
        find(&inner_list, 'c').2 - find(&inner_list, 'a').2 > du(1000),
        "cell-internal wrapTopAndBottom still pushes lines in floating table cell"
    );
}

#[test]
fn floating_table_continuation_ignores_header_wrap() {
    use crate::layout::testing::{AnchoredShape, lay_out_with_header};

    // A floating table breaking onto page 2 ignores a header wrapTopAndBottom at the top of
    // page 2, starting at the page top margin.
    let hdr_band = AnchoredShape {
        across: ("page", 0),
        down: ("page", 72 * 12_700),
        size: (612 * 12_700, 60 * 12_700),
        wrap: "<wp:wrapTopAndBottom/>",
        outline: None,
        text: None,
    }
    .drawing();
    let hdr = format!("<w:p><w:r>{hdr_band}</w:r></w:p>");
    let tall_cells: Vec<String> = (0..12)
        .map(|i| p(&char::from(b'a' + u8::try_from(i).unwrap()).to_string()))
        .collect();
    let tall_rows: Vec<(&str, [&str; 1])> = tall_cells
        .iter()
        .map(|c| {
            (
                r#"<w:cantSplit/><w:trHeight w:val="1600" w:hRule="exact"/>"#,
                [c.as_str()],
            )
        })
        .collect();
    let tall_slices: Vec<(&str, &[&str])> = tall_rows
        .iter()
        .map(|(pr, c)| (*pr, c.as_slice()))
        .collect();
    let breaking_float = table(
        r#"<w:tblpPr w:vertAnchor="page" w:horzAnchor="margin" w:tblpY="1440"/><w:tblW w:w="9000" w:type="dxa"/>"#,
        &[9000],
        &tall_slices,
    );
    let no_hdr = lay_out_with_header(&breaking_float, NORMAL, Some(15), None);
    let with_hdr = lay_out_with_header(&breaking_float, NORMAL, Some(15), Some(&hdr));
    assert_eq!(find(&with_hdr, 'l'), find(&no_hdr, 'l'));
}

fn overflow_table(lead_twips: u32, width: i64, extra_tblp: &str) -> crate::layout::Pass {
    let lead = format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{lead_twips}" w:lineRule="exact"/></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#
    );
    let rows: &[(&str, &[&str])] = &[
        (
            r#"<w:trHeight w:val="432" w:hRule="atLeast"/>"#,
            &["<w:p><w:r><w:t>r</w:t></w:r></w:p>"],
        ),
        (
            r#"<w:trHeight w:val="432" w:hRule="atLeast"/>"#,
            &["<w:p><w:r><w:t>s</w:t></w:r></w:p>"],
        ),
    ];
    let tbl = table(
        &format!(
            r#"<w:tblpPr w:vertAnchor="text" w:horzAnchor="margin" w:tblpX="0" w:tblpY="300"{extra_tblp}/><w:tblW w:w="{width}" w:type="dxa"/>"#
        ),
        &[width],
        rows,
    );
    let body = format!("{lead}{tbl}{}{}", p("a"), p("b"));
    let target = on_base_with(|p| p.with_variant(FloatingTableBreaks::AcrossPages));
    pass_with(
        &body,
        (NORMAL, Some(15)),
        None,
        Numbering::default(),
        target,
    )
}

#[test]
fn whole_page_overflow_keeps_tblpy_and_above_room_for_full_width_floating_table() {
    // Row 0 overflows page 0 (8 pt or 18 pt left): table moves whole to page 1 at
    // column_top + tblpY, "a" fits above the table on page 1, and "b" drops below it.
    for lead in [12800, 12600] {
        let list = overflow_table(lead, 9360, "").list;
        let (a, r, s, b) = (
            find(&list, 'a'),
            find(&list, 'r'),
            find(&list, 's'),
            find(&list, 'b'),
        );
        assert_eq!((a.0, r.0, s.0, b.0), (1, 1, 1, 1));
        assert!(a.2 < r.2 && r.2 < s.2 && s.2 < b.2);
    }
    // Split control (48 pt left): row 0 fits on page 0, row 1 splits to page 1 at column_top
    // without tblpY, and "a" drops below row 1.
    let split = overflow_table(12000, 9360, "").list;
    let (r, s, a) = (find(&split, 'r'), find(&split, 's'), find(&split, 'a'));
    assert_eq!((r.0, s.0, a.0), (0, 1, 1));
    assert!(s.2 < a.2);
}

#[test]
fn whole_page_overflow_keeps_tblpy_for_narrow_floating_table() {
    let list = overflow_table(12800, 3000, r#" w:rightFromText="180""#).list;
    let (a, b, r, s) = (
        find(&list, 'a'),
        find(&list, 'b'),
        find(&list, 'r'),
        find(&list, 's'),
    );
    assert_eq!((a.0, b.0, r.0, s.0), (1, 1, 1, 1));
    assert!(a.2 < r.2 && a.1 < b.1 && b.2 < s.2);
}

#[test]
fn header_floating_tables_and_frames_use_section_page_margins() {
    use crate::layout::testing::lay_out_with_header;
    use crate::quirks::StoryMarginArea;

    // Default test section has pgMar top=1440 (72 pt), bottom=1440 (72 pt), header=720 (36 pt).
    let rows: &[(&str, &[&str])] = &[(
        r#"<w:trHeight w:val="720" w:hRule="exact"/>"#,
        &["<w:p><w:r><w:t>t</w:t></w:r></w:p>"],
    )];
    let top_tbl = table(
        r#"<w:tblpPr w:horzAnchor="margin" w:tblpX="3600" w:tblpY="0"/><w:tblW w:w="3000" w:type="dxa"/>"#,
        &[3000],
        rows,
    );
    let bottom_tbl = table(
        r#"<w:tblpPr w:horzAnchor="margin" w:tblpX="3600" w:vertAnchor="margin" w:tblpYSpec="bottom"/><w:tblW w:w="3000" w:type="dxa"/>"#,
        &[3000],
        rows,
    );
    let body = p("b");
    let plain = lay_out_with_header(&body, NORMAL, Some(15), Some(&top_tbl));
    // Margin-anchored header floating table aligns with the 72 pt top margin (same baseline as "b"),
    // not the 36 pt header distance.
    assert_eq!(find(&plain, 't').2, find(&plain, 'b').2);

    // Even when tall header text pushes the body down and StoryMarginArea::BodyArea is active,
    // header floating tables and frames stay at the section's un-pushed top margin.
    let tall: String = (0..6).map(|_| p("h")).collect();
    let frame = r#"<w:p><w:pPr><w:framePr w:w="3000" w:hAnchor="margin" w:x="3600" w:vAnchor="margin" w:y="0" w:wrap="around"/></w:pPr><w:r><w:t>f</w:t></w:r></w:p>"#;
    let target = on_base_with(|p| p.with_variant(StoryMarginArea::BodyArea));
    let tall_hdr = format!("{tall}{top_tbl}{frame}");
    let pass = pass_with(
        &body,
        (NORMAL, Some(15)),
        Some(&tall_hdr),
        Numbering::default(),
        target,
    );
    assert_eq!(find(&pass.list, 't').2, find(&plain, 'b').2);
    assert_eq!(find(&pass.list, 'f').2, find(&plain, 'b').2);
    assert!(find(&pass.list, 'b').2 > find(&pass.list, 't').2);

    // Bottom-aligned floating table in header uses real page height (792 - 72 - 36 = 684 pt,
    // which is 612 pt below the 72 pt top margin), not ENDLESS_STORY_HEIGHT.
    let bottom = lay_out_with_header(&body, NORMAL, Some(15), Some(&bottom_tbl));
    let bottom_y = find(&bottom, 't').2;
    assert_eq!(
        bottom_y - find(&plain, 'b').2,
        612 * Length::UNITS_PER_POINT / crate::grid::DOT
    );
}

#[test]
fn continuation_table_clears_page_anchored_floating_table_and_defers_on_overflow() {
    let exact_p = |ch: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:t>{ch}</w:t></w:r></w:p>"#
        )
    };
    let p1_cell = exact_p("a").repeat(45);
    let split_cell = format!("{}{}", exact_p("b").repeat(9), exact_p("c").repeat(15));
    let big_cell = exact_p("d").repeat(26);
    let float_tbl = table(
        r#"<w:tblpPr w:leftFromText="180" w:rightFromText="180" w:vertAnchor="page" w:horzAnchor="margin" w:tblpY="4000"/><w:tblW w:w="9360" w:type="dxa"/>"#,
        &[9360],
        &[(
            r#"<w:trHeight w:val="1600" w:hRule="exact"/>"#,
            &[&exact_p("f")],
        )],
    );

    // Fits below the floating table on page 2: the split row's continuation part ('c') clears
    // below 'f' (at 200..280 pt) while both stay on page 2.
    let fits_tbl = table(
        r#"<w:tblW w:w="9360" w:type="dxa"/>"#,
        &[9360],
        &[("", &[&p1_cell]), ("", &[&split_cell])],
    );
    let fits_body = format!("{fits_tbl}{}{float_tbl}{}", exact_p(""), exact_p("z"));
    for mode in [14, 15] {
        let list = passes_mode(&fits_body, Some(mode)).list;
        let (f, c, z) = (find(&list, 'f'), find(&list, 'c'), find(&list, 'z'));
        assert_eq!((f.0, c.0, z.0), (1, 1, 1), "mode {mode}");
        assert!(
            c.2 > f.2 && z.2 > c.2,
            "mode {mode}: c={c:?} f={f:?} z={z:?}"
        );
    }

    // Overflows page 2 if pushed below the floating table: 'c' and 'd' stay untouched at the top
    // of page 2 while the floating table ('f') and trailing text ('z') defer to page 3.
    let overflow_tbl = table(
        r#"<w:tblW w:w="9360" w:type="dxa"/>"#,
        &[9360],
        &[("", &[&p1_cell]), ("", &[&split_cell]), ("", &[&big_cell])],
    );
    let ov_body = format!("{overflow_tbl}{}{float_tbl}{}", exact_p(""), exact_p("z"));
    for mode in [14, 15] {
        let list = passes_mode(&ov_body, Some(mode)).list;
        let (f, c, d, z) = (
            find(&list, 'f'),
            find(&list, 'c'),
            find(&list, 'd'),
            find(&list, 'z'),
        );
        assert_eq!((c.0, d.0, f.0, z.0), (1, 1, 2, 2), "mode {mode}");
        assert!(
            c.2 < f.2 && z.2 < f.2,
            "mode {mode}: c={c:?} f={f:?} z={z:?}"
        );
    }
}

#[test]
fn pre_mode_15_floating_table_above_flow_caps_starting_page_rows() {
    // Letter page (792 pt, margins 72 pt -> body 72..720 pt).
    // 1. Two back-to-back page-anchored tables after a leading paragraph: T1 at 100..460 pt
    //    (18 rows * 20 pt) and T2 at 50..150 pt (5 rows * 20 pt). In mode 14, T2 pushing the
    //    leading paragraph below T1 leaves less than T1's height on page 1, so T1 breaks during
    //    pass 2 and T2 defers whole to page 2 at 50 pt while T1 stays whole on page 1.
    let make_rows = |n: usize, tag: char| -> String {
        use std::fmt::Write as _;
        let mut s = String::new();
        for i in 0..n {
            let text = if i == 0 { tag } else { 'x' };
            let _ = write!(
                s,
                r#"<w:tr><w:trPr><w:trHeight w:val="400" w:hRule="exact"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="9000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc></w:tr>"#
            );
        }
        s
    };
    let make_ftbl = |y_dxa: i32, rows: &str| -> String {
        format!(
            r#"<w:tbl><w:tblPr><w:tblpPr w:leftFromText="180" w:rightFromText="180" w:vertAnchor="page" w:horzAnchor="margin" w:tblpXSpec="center" w:tblpY="{y_dxa}"/><w:tblW w:w="9000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid>{rows}</w:tbl>"#
        )
    };
    let t1 = make_ftbl(2000, &make_rows(18, 'a'));
    let t2 = make_ftbl(1000, &make_rows(5, 'b'));
    let body = format!("{}{t1}{t2}{}", p("t"), p("z"));

    let lay = |mode: u32| {
        passes_mode_on(&body, Some(mode), || {
            on_base_with(|p| {
                p.with_variant(FloatingTableBreaks::AcrossPages)
                    .with_variant(FloatingBreakTop::FlowPartOnPage)
            })
        })
        .list
    };
    let mode14 = lay(14);
    let mode15 = lay(15);
    let (t14, a14, b14, z14) = (
        find(&mode14, 't'),
        find(&mode14, 'a'),
        find(&mode14, 'b'),
        find(&mode14, 'z'),
    );
    let (a15, b15, z15) = (find(&mode15, 'a'), find(&mode15, 'b'), find(&mode15, 'z'));
    assert_eq!(
        ((t14.0, a14.0, b14.0, z14.0), (a15.0, b15.0, z15.0)),
        ((0, 0, 1, 1), (0, 0, 0)),
        "mode 14 defers T2 to page 2 while mode 15 keeps both on page 1"
    );
    assert!(
        t14.2 < a14.2 && b14.2 < z14.2,
        "leading text stays above T1 on page 1 and trailing text sits below T2 on page 2"
    );
}

#[test]
fn aligned_floating_table_uses_max_right_border_overhang_across_all_rows() {
    use crate::layout::testing::x_du;
    let side = |tag: &str, sz: u32| {
        if sz == 0 {
            format!(r#"<w:{tag} w:val="nil"/>"#)
        } else {
            format!(r#"<w:{tag} w:val="single" w:sz="{sz}"/>"#)
        }
    };
    let build = |spec: Option<&str>, tbl_r: u32, r1_l: u32, r1_r: u32| {
        let pos = spec.map_or_else(
            || r#"<w:jc w:val="center"/>"#.to_owned(),
            |s| format!(r#"<w:tblpPr w:vertAnchor="margin" w:horzAnchor="margin" w:tblpXSpec="{s}" w:tblpY="400"/>"#),
        );
        let row = |ch: char, l: u32, r: u32| {
            format!(
                r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:tcBorders>{}{}</w:tcBorders></w:tcPr><w:p><w:r><w:t>{ch}</w:t></w:r></w:p></w:tc></w:tr>"#,
                side("left", l),
                side("right", r),
            )
        };
        format!(
            r#"<w:tbl><w:tblPr>{pos}<w:tblW w:w="4000" w:type="dxa"/><w:tblBorders>{}{}</w:tblBorders><w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="100" w:type="dxa"/><w:right w:w="100" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid>{}{}</w:tbl>"#,
            side("left", 4),
            side("right", tbl_r),
            row('a', 4, 4),
            row('b', r1_l, r1_r),
        )
    };
    let x_of = |spec, tbl_r, r1_l, r1_r, mode| {
        let list = lay_out(&build(spec, tbl_r, r1_l, r1_r), NORMAL, Some(mode));
        x_du(find(&list, 'a').1)
    };
    let base_ctr = x_of(Some("center"), 4, 4, 4, 15);
    let base_rgt = x_of(Some("right"), 4, 4, 4, 15);
    let base_inl = x_of(None, 4, 4, 4, 15);
    // Later row right=nil adds 15-twip reserve (vs row 0's 5 twips) -> -5 twips centered, -10 right.
    assert!(
        x_of(Some("center"), 4, 4, 0, 15) < base_ctr
            && x_of(Some("center"), 0, 4, 0, 15) < base_ctr
            && x_of(Some("right"), 4, 4, 0, 15) < base_rgt
            && x_of(Some("center"), 4, 4, 24, 15) < x_of(Some("center"), 4, 4, 0, 15)
    );
    // Later-row left border, inline centered tables, and mode 14 floating tables stay unchanged.
    assert_eq!(
        (
            x_of(Some("center"), 4, 24, 4, 15),
            x_of(None, 4, 4, 0, 15),
            x_of(None, 4, 4, 24, 15),
            x_of(Some("center"), 4, 4, 0, 14),
        ),
        (
            base_ctr,
            base_inl,
            base_inl,
            x_of(Some("center"), 4, 4, 4, 14),
        )
    );
}

/// The paragraph `before` when it is not empty, then a table of the body placed from the page,
/// 9000 twips wide, `down` twips below the page's top, of `count` rows of exactly 20 pt: "a" in
/// the first, "b" and "c" in the rows of `marks` and "x" in the others; then the paragraph "z".
/// Laid out in compatibility mode `mode` with floating tables that break across pages and the
/// first part `top` of such a table.
fn placed_rows(
    before: &str,
    (down, count, marks): (u32, usize, [usize; 2]),
    mode: u32,
    top: FloatingBreakTop,
) -> f_office_paint::DisplayList {
    placed_rows_of(9000, before, (down, count, marks), (mode, top))
}

/// The document of [`placed_rows`] with a table `width` twips wide.
fn placed_rows_of(
    width: u32,
    before: &str,
    (down, count, marks): (u32, usize, [usize; 2]),
    (mode, top): (u32, FloatingBreakTop),
) -> f_office_paint::DisplayList {
    use std::fmt::Write as _;
    let mut rows = String::new();
    for index in 0..count {
        let label = match index {
            0 => 'a',
            _ if index == marks[0] => 'b',
            _ if index == marks[1] => 'c',
            _ => 'x',
        };
        let _ = write!(
            rows,
            r#"<w:tr><w:trPr><w:trHeight w:val="400" w:hRule="exact"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{label}</w:t></w:r></w:p></w:tc></w:tr>"#
        );
    }
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblpPr w:vertAnchor="page" w:horzAnchor="margin" w:tblpY="{down}"/><w:tblW w:w="{width}" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="{width}"/></w:tblGrid>{rows}</w:tbl>"#
    );
    let first = if before.is_empty() {
        String::new()
    } else {
        p(before)
    };
    passes_mode_on(&(first + &table + &p("z")), Some(mode), || {
        on_base_with(|p| {
            p.with_variant(FloatingTableBreaks::AcrossPages)
                .with_variant(top)
        })
    })
    .list
}

/// The table of [`placed_rows`] `down` twips below the page's top, of 40 rows with "b" in the
/// 28th and "c" in the 29th, laid out in mode 15 with the first part `top`.
fn forty_rows(down: u32, top: FloatingBreakTop) -> f_office_paint::DisplayList {
    placed_rows("", (down, 40, [27, 28]), 15, top)
}

#[test]
fn starts_a_table_that_breaks_no_lower_than_where_its_part_in_the_flow_ends_at_the_page_edge() {
    // In the flow, from the body's top at 72 pt down to its end at 720 pt, the page holds 32
    // rows (640 pt) of the table, so the table starts no lower than 792 - 640 = 152 pt: 48 pt
    // above its offset of 200 pt, with 28 rows on its first page, two more than at its offset.
    let kept = forty_rows(4000, FloatingBreakTop::FlowPartOnPage);
    let offset = forty_rows(4000, FloatingBreakTop::AtOffset);
    let (a, b, c) = (find(&kept, 'a'), find(&kept, 'b'), find(&kept, 'c'));
    assert_eq!((a.0, b.0, c.0), (0, 0, 1));
    assert_eq!((find(&offset, 'a').0, find(&offset, 'b').0), (0, 1));
    assert_eq!((find(&offset, 'a').2 - a.2) * 540, (b.2 - a.2) * 48);
    assert_eq!(kept.pages().len(), offset.pages().len());
    // An offset above that place keeps the table at the offset.
    let high = forty_rows(2000, FloatingBreakTop::FlowPartOnPage);
    let at_offset = forty_rows(2000, FloatingBreakTop::AtOffset);
    assert_eq!(find_all(&high, 'x'), find_all(&at_offset, 'x'));
    assert_eq!(find(&high, 'a'), find(&at_offset, 'a'));
}

#[test]
fn ends_the_first_part_from_mode_15_where_the_flow_from_the_column_top_ends() {
    // From 18 pt the body holds 35 rows down to its end at 720 pt, but from the body's top at
    // 72 pt only 32: the first part holds those 32, and the 33rd row starts the next page.
    let flow = placed_rows(
        "",
        (360, 40, [31, 32]),
        15,
        FloatingBreakTop::FlowPartOnPage,
    );
    let offset = placed_rows("", (360, 40, [31, 32]), 15, FloatingBreakTop::AtOffset);
    assert_eq!(find(&flow, 'a'), find(&offset, 'a'));
    assert_eq!((find(&flow, 'b').0, find(&flow, 'c').0), (0, 1));
    assert_eq!((find(&offset, 'b').0, find(&offset, 'c').0), (0, 0));
}

#[test]
fn keeps_the_flow_part_below_the_body_end_before_mode_15() {
    // The body holds 32 rows from its top, which start at 152 pt, the page's height less
    // theirs, and end at the page's bottom edge. Before mode 15 the first part keeps all 32,
    // "b" in the 28th and "c" in the 32nd, below the body's end; from mode 15 it ends above it
    // with 28.
    let before = placed_rows(
        "",
        (4000, 40, [27, 31]),
        14,
        FloatingBreakTop::FlowPartOnPage,
    );
    let from = placed_rows(
        "",
        (4000, 40, [27, 31]),
        15,
        FloatingBreakTop::FlowPartOnPage,
    );
    let (a, a15) = (find(&before, 'a'), find(&from, 'a'));
    assert_eq!((a.0, a.2), (a15.0, a15.2));
    assert_eq!((find(&before, 'b').0, find(&before, 'c').0), (0, 0));
    assert_eq!((find(&from, 'b').0, find(&from, 'c').0), (0, 1));
    // The 32nd row lies below the body's end at 720 pt.
    let end = 720 * Length::UNITS_PER_POINT / crate::grid::DOT;
    assert!(find(&before, 'c').2 > end);
}

#[test]
fn breaks_the_later_parts_by_the_bottoms_of_their_rows_in_every_mode() {
    // Each page holds 32 rows from 72 to 712 pt: the 65th row, whose top lies above the body's
    // end at 720 pt and whose bottom lies below it, starts the third page in mode 14 as in 15.
    for mode in [14, 15] {
        let list = placed_rows(
            "",
            (1440, 80, [63, 64]),
            mode,
            FloatingBreakTop::FlowPartOnPage,
        );
        assert_eq!(
            (find(&list, 'b').0, find(&list, 'c').0),
            (1, 2),
            "mode {mode}"
        );
    }
}

#[test]
fn starts_a_table_above_its_place_in_the_flow_on_the_next_page_from_mode_15() {
    // The rows break in the flow below the line "t", and the table lies above that line: from
    // mode 15 it starts on the next page at its offset, below no line. Before mode 15, and where
    // the first part does not hold the flow's part, it stays on the page of "t".
    let next = placed_rows("t", (360, 40, [1, 2]), 15, FloatingBreakTop::FlowPartOnPage);
    let alone = placed_rows("", (360, 40, [1, 2]), 15, FloatingBreakTop::FlowPartOnPage);
    assert_eq!(find(&next, 't').0, 0);
    assert_eq!(
        find(&next, 'a'),
        (1, find(&alone, 'a').1, find(&alone, 'a').2)
    );
    let before = placed_rows("t", (360, 40, [1, 2]), 14, FloatingBreakTop::FlowPartOnPage);
    let offset = placed_rows("t", (360, 40, [1, 2]), 15, FloatingBreakTop::AtOffset);
    assert_eq!((find(&before, 'a').0, find(&offset, 'a').0), (0, 0));
}

#[test]
fn keeps_a_table_whose_rows_fit_in_the_flow_below_the_line_before_it() {
    // The 25 rows fit below the line "t": the table, as wide as the text, stays at 50 pt on the
    // page of "t", whose wrap moves "t" below the table, and the pass after does not move the
    // table for that.
    let rows = (1000, 25, [23, 24]);
    let list = placed_rows_of(9360, "t", rows, (15, FloatingBreakTop::FlowPartOnPage));
    let (a, c, t) = (find(&list, 'a'), find(&list, 'c'), find(&list, 't'));
    assert_eq!((a.0, c.0, t.0), (0, 0, 0));
    assert!(t.2 > c.2);
}

fn multi_col_floating_table(
    lead_paras: usize,
    tblp_attrs: &str,
    width: i64,
    row_count: usize,
    mode: u32,
) -> crate::layout::Pass {
    let lead: String = (0..lead_paras).map(|_| p("p")).collect();
    let mut row_cells = Vec::with_capacity(row_count);
    for i in 0..row_count {
        let ch = if i == 0 {
            "a"
        } else if i + 1 == row_count {
            "z"
        } else {
            "m"
        };
        row_cells.push(p(ch));
    }
    let rows: Vec<(&str, [&str; 1])> = row_cells
        .iter()
        .map(|c| {
            (
                r#"<w:trHeight w:val="600" w:hRule="atLeast"/>"#,
                [c.as_str()],
            )
        })
        .collect();
    let slices: Vec<(&str, &[&str])> = rows.iter().map(|(pr, c)| (*pr, c.as_slice())).collect();
    let tbl = table(
        &format!(r#"<w:tblpPr {tblp_attrs}/><w:tblW w:w="{width}" w:type="dxa"/>"#),
        &[width],
        &slices,
    );
    let sect = r#"<w:sectPr><w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/><w:cols w:num="2" w:space="720"/></w:sectPr>"#;
    let body = format!("{lead}{tbl}{}{sect}", p("k"));
    let target = on_base_with(|p| {
        p.with_variant(FloatingTableBreaks::AcrossPages)
            .with_variant(FloatingBreakTop::FlowPartOnPage)
    });
    pass_with(
        &body,
        (NORMAL, Some(mode)),
        None,
        Numbering::default(),
        target,
    )
}

#[test]
fn multi_column_page_anchored_floating_table_stays_whole_and_clamps_to_page() {
    // Page-anchored table in Col 2 anchored below its top in Col 1 stays whole on page 0 in
    // modes 11, 14, and 15 without splitting across columns or pages.
    let attrs = r#"w:leftFromText="140" w:rightFromText="140" w:vertAnchor="page" w:horzAnchor="page" w:tblpX="8280" w:tblpY="2000""#;
    for mode in [11, 14, 15] {
        let list = multi_col_floating_table(20, attrs, 6000, 12, mode).list;
        assert_eq!(list.pages().len(), 1, "mode {mode}");
        let (a, z, k) = (find(&list, 'a'), find(&list, 'z'), find(&list, 'k'));
        assert_eq!((a.0, z.0, k.0), (0, 0, 0), "mode {mode}");
        assert!(a.1 > k.1 && z.2 > a.2, "mode {mode}");
    }
    // Negative tblpY clamps up to 0, and a table taller than the page pulls up to 0 and stays on
    // page 0 without splitting.
    let neg = r#"w:vertAnchor="page" w:horzAnchor="page" w:tblpX="8280" w:tblpY="-200""#;
    let zero = r#"w:vertAnchor="page" w:horzAnchor="page" w:tblpX="8280" w:tblpY="0""#;
    let neg_list = multi_col_floating_table(2, neg, 4000, 8, 14).list;
    let zero_list = multi_col_floating_table(2, zero, 4000, 8, 14).list;
    assert_eq!(find(&neg_list, 'a').2, find(&zero_list, 'a').2);
    let tall = r#"w:vertAnchor="page" w:horzAnchor="page" w:tblpX="720" w:tblpY="2000""#;
    let tall_list = multi_col_floating_table(2, tall, 6000, 22, 15).list;
    assert_eq!(tall_list.pages().len(), 1);
    assert_eq!(find(&tall_list, 'a').2, find(&zero_list, 'a').2);
}

#[test]
fn multi_column_text_anchored_floating_table_moves_whole_to_next_column_or_page() {
    let narrow = r#"w:leftFromText="140" w:rightFromText="140" w:vertAnchor="text" w:horzAnchor="text" w:tblpX="0" w:tblpY="0""#;
    // Fits in a column (12 * 30 pt = 360 pt < 540 pt) but not below 18 lines in Col 1: moves whole
    // to Col 2 on page 0.
    let col2 = multi_col_floating_table(18, narrow, 4000, 12, 11).list;
    let (a, z, k) = (find(&col2, 'a'), find(&col2, 'z'), find(&col2, 'k'));
    assert_eq!(
        (
            col2.pages().len(),
            a.0,
            z.0,
            k.0,
            a.1 > 400 * Length::UNITS_PER_POINT / crate::grid::DOT,
            z.2 > a.2 && k.1 > a.1,
        ),
        (1, 0, 0, 0, true, true)
    );
    // Taller than a column (22 * 30 pt = 660 pt > 540 pt): moves whole to page 1 Col 1 (both
    // narrow and full-column-width in-flow).
    for width in [4000, 6800] {
        let p2 = multi_col_floating_table(2, narrow, width, 22, 11).list;
        let (a, z) = (find(&p2, 'a'), find(&p2, 'z'));
        assert_eq!((p2.pages().len(), a.0, z.0, z.2 > a.2), (2, 1, 1, true));
    }
}

#[test]
fn balanced_multi_column_text_anchored_floating_table_terminates() {
    let narrow = r#"w:leftFromText="140" w:rightFromText="140" w:vertAnchor="text" w:horzAnchor="text" w:tblpX="0" w:tblpY="0""#;
    let rows: Vec<(&str, [&str; 1])> = (0..6)
        .map(|_| {
            (
                r#"<w:trHeight w:val="600" w:hRule="atLeast"/>"#,
                ["<w:p><w:r><w:t>r</w:t></w:r></w:p>"],
            )
        })
        .collect();
    let slices: Vec<(&str, &[&str])> = rows.iter().map(|(pr, c)| (*pr, c.as_slice())).collect();
    let tbl = table(
        &format!(r#"<w:tblpPr {narrow}/><w:tblW w:w="4000" w:type="dxa"/>"#),
        &[4000],
        &slices,
    );
    let cols = r#"<w:sectPr><w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/><w:cols w:num="2" w:space="720"/></w:sectPr>"#;
    let cont = r#"<w:sectPr><w:type w:val="continuous"/><w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/><w:cols w:space="720"/></w:sectPr>"#;
    let lead: String = (0..10).map(|_| p("x")).collect();
    let body = format!(
        "{lead}{tbl}<w:p><w:pPr>{cols}</w:pPr><w:r><w:t>e</w:t></w:r></w:p><w:p><w:r><w:t>n</w:t></w:r></w:p>{cont}"
    );
    let target = on_base_with(|p| {
        p.with_variant(FloatingTableBreaks::AcrossPages)
            .with_variant(FloatingBreakTop::FlowPartOnPage)
    });
    let pass = pass_with(
        &body,
        (NORMAL, Some(15)),
        None,
        Numbering::default(),
        target,
    );
    assert_ne!(pass.list.pages().len(), 0);
}

/// A target whose floating tables break across pages, with the first part that their place in
/// the flow gives.
fn breaks_from_the_flow(p: &crate::profile::Profile) -> crate::profile::Profile {
    p.with_variant(FloatingTableBreaks::AcrossPages)
        .with_variant(FloatingBreakTop::FlowPartOnPage)
}

/// `lines` lines of 10 pt, a narrow floating table of `rows` rows of 20 pt, `a` first and `b`
/// last, placed by `tblp`, and the paragraph `z`.
fn two_column_body(lines: usize, tblp: &str, rows: usize) -> String {
    use std::fmt::Write as _;
    let mut content = String::new();
    for row in 1..=rows {
        let text = match row {
            1 => "a",
            row if row == rows => "b",
            _ => "x",
        };
        let _ = write!(
            content,
            r#"<w:tr><w:trPr><w:trHeight w:val="400" w:hRule="exact"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr>"#,
            p(text)
        );
    }
    format!(
        r#"{}<w:tbl><w:tblPr><w:tblpPr {tblp}/><w:tblW w:w="2000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>{content}</w:tbl>{}"#,
        filler(lines),
        p("z"),
    )
}

#[test]
fn mode_14_breaks_a_floating_table_high_on_the_page_after_the_rows_with_room_in_the_flow() {
    let lay = |body: &str| {
        let target = on_base_with(breaks_from_the_flow);
        pass_with(body, (NORMAL, Some(14)), None, Numbering::default(), target).list
    };
    let narrow = |tblp: &str| {
        table(
            &format!(
                r#"<w:tblpPr w:horzAnchor="margin" w:tblpXSpec="right" {tblp}/><w:tblW w:w="3000" w:type="dxa"/>"#
            ),
            &[3000],
            &[("", &[&p("a")]), ("", &[&p("b")]), ("", &[&p("c")])],
        )
    };
    // After 63 lines, only row "a" has room in the flow, and the table high on the page breaks
    // after it. After 64 lines none has, and the first row stays.
    for lines in [63, 64] {
        let high =
            lay(&(filler(lines) + &narrow(r#"w:vertAnchor="page" w:tblpY="2000""#) + &p("z")));
        assert_eq!(find(&high, 'a').0, 0, "{lines}");
        assert_eq!(find(&high, 'b').0, 1, "{lines}");
    }
}

#[test]
fn ends_the_first_part_above_a_row_that_ends_a_merged_cell_of_the_row_without_room() {
    let cell = |merge: &str, text: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="1500" w:type="dxa"/>{merge}</w:tcPr>{}</w:tc>"#,
            p(text)
        )
    };
    let start = cell(r#"<w:vMerge w:val="restart"/>"#, "a") + &cell("", "b");
    let end = cell("<w:vMerge/>", "") + &cell("", "c");
    let floating = format!(
        r#"<w:tbl><w:tblPr><w:tblpPr w:vertAnchor="page" w:horzAnchor="margin" w:tblpX="6000" w:tblpY="2000"/><w:tblW w:w="3000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="1500"/><w:gridCol w:w="1500"/></w:tblGrid><w:tr>{start}</w:tr><w:tr>{end}</w:tr></w:tbl>"#
    );
    let target = on_base_with(breaks_from_the_flow);
    // The 64 lines leave the first row no room, and it stays on page 1 in mode 14.
    let body = filler(64) + &floating + &p("z");
    let list = pass_with(
        &body,
        (NORMAL, Some(14)),
        None,
        Numbering::default(),
        target,
    )
    .list;
    assert_eq!(['b', 'c', 'z'].map(|name| find(&list, name).0), [0, 1, 1]);
}

#[test]
fn mode_15_moves_a_floating_table_without_room_below_its_place_in_the_flow_whole() {
    let lay = |lines: usize, top: usize| {
        let place = format!(r#" w:horzAnchor="margin" w:tblpX="6000" w:tblpY="{top}""#);
        let body = filler(lines)
            + &floating(&place, &["a", "b", "c"])
                .replace(r#"w:vertAnchor="text""#, r#"w:vertAnchor="page""#)
            + &p("z");
        let target = on_base_with(breaks_from_the_flow);
        let list = pass_with(
            &body,
            (NORMAL, Some(15)),
            None,
            Numbering::default(),
            target,
        )
        .list;
        ['a', 'b', 'c', 'z'].map(|name| find(&list, name).0)
    };
    // The body runs from 1440 to 14400 twips in lines and rows of 200 twips. After 61 lines the
    // table has room below its place in the flow and stays at its offset; after 62 it has not.
    assert_eq!(lay(61, 2000), [0; 4]);
    assert_eq!(lay(62, 2000), [1; 4]);
    // Below that place it breaks at the body's end instead, and where no row has room it moves.
    assert_eq!(lay(62, 13900), [0, 0, 1, 1]);
    assert_eq!(lay(5, 14300), [1, 2, 2, 2]);
    // With no line before it, its first row stays there.
    assert_eq!(lay(0, 14300), [0, 1, 1, 1]);
}

#[test]
fn aligns_the_part_of_a_floating_table_that_its_page_holds() {
    let lay = |align: &str, mode: u32| {
        let tblp = format!(
            r#"w:vertAnchor="page" w:horzAnchor="page" w:tblpX="7000" w:tblpYSpec="{align}""#
        );
        let body = two_column_body(0, &tblp, 40);
        let target = on_base_with(breaks_from_the_flow);
        pass_with(
            &body,
            (NORMAL, Some(mode)),
            None,
            Numbering::default(),
            target,
        )
        .list
    };
    for mode in [14, 15] {
        // The body of 648 pt holds 32 of the 40 rows of 20 pt: a part of 640 pt on a page of
        // 792 pt starts at 76 pt in the middle and at 152 pt at the bottom.
        let [top, center] = ["top", "center"].map(|align| find(&lay(align, mode), 'a'));
        assert_eq!((top.0, center.0), (0, 0), "mode {mode}");
        let down = center.2 - top.2;
        assert!((down - du(76 * 20)).abs() <= 1, "mode {mode}: {down}");
    }
    let bottom = find(&lay("bottom", 14), 'a');
    let down = bottom.2 - find(&lay("top", 14), 'a').2;
    assert!((down - du(152 * 20)).abs() <= 1, "{down}");
}

#[test]
fn starts_a_table_taller_than_its_columns_on_the_next_page_at_the_highest_at_its_top_edge() {
    let text = r#"w:vertAnchor="text" w:horzAnchor="text" w:tblpX="1" w:tblpY="1""#;
    let section = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:cols w:num="2" w:space="240"/></w:sectPr>"#;
    for mode in [14, 15] {
        let lay = |lines: usize| {
            let body = two_column_body(lines, text, 40) + section;
            let target = on_base_with(breaks_from_the_flow);
            pass_with(
                &body,
                (NORMAL, Some(mode)),
                None,
                Numbering::default(),
                target,
            )
            .list
        };
        // The table of 800 pt goes to page 2 below a line, and stays on page 1 without one.
        let (first, moved) = (lay(0), lay(5));
        let (a, b) = (find(&moved, 'a'), find(&moved, 'b'));
        assert_eq!((a.0, b.0, b.2 - a.2), (1, 1, du(39 * 400)), "mode {mode}");
        assert_eq!(
            (find(&first, 'a').0, find(&first, 'a').2),
            (0, a.2),
            "mode {mode}"
        );
        assert!(a.2 < du(1440), "above the body's top");
    }
}
