//! Tests of the source read and written as its blocks and the elements of its properties: the
//! blocks of the body and of a cell, a paragraph's text spans with their run properties, links
//! and objects, a table's grid, one property element set and removed in each owner, a table's
//! grid of columns and the cells of a row set, and an object inserted in a run of its own.

use super::super::{
    Block, BlockChange, Edit, EditPosition, EditRange, GridSlot, HistoryMode, NodeKey,
    PropertyElement, PropertyOwner, Refusal, VerticalMerge,
};
use super::{body, paragraphs, source};
use crate::LinkTarget;
use crate::text_source::Affinity;

/// A table of one row of two cells, whose second cell spans two columns of the grid.
const TABLE: &str = concat!(
    r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr>"#,
    r#"<w:tblGrid><w:gridCol w:w="1000"/><w:gridCol w:w="2000"/><w:gridCol w:w="3000"/></w:tblGrid>"#,
    r#"<w:tr><w:trPr><w:cantSplit/></w:trPr>"#,
    r#"<w:tc><w:tcPr><w:tcW w:w="1000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc>"#,
    r#"<w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p/><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc>"#,
    "</w:tr></w:tbl>",
);

/// Runs `edits` as one transaction of its own.
fn apply(
    source: &mut super::super::SourceDocument,
    edits: &[Edit],
) -> Result<super::super::Commit, Refusal> {
    source.apply(edits, None, HistoryMode::New)
}

/// The kind of each of `blocks`: `p` for a paragraph and `tbl` for a table.
fn kinds(blocks: &[Block]) -> Vec<&'static str> {
    blocks
        .iter()
        .map(|block| match block {
            Block::Paragraph(_) => "p",
            Block::Table(_) => "tbl",
        })
        .collect()
}

#[test]
fn the_blocks_of_the_body_and_of_a_cell_come_in_the_order_of_the_text() {
    let source = source(&format!(
        "<w:p><w:r><w:t>x</w:t></w:r></w:p>{TABLE}<w:sdt><w:sdtContent><w:p/></w:sdtContent></w:sdt>"
    ));
    let blocks = source.body_blocks();
    assert_eq!(kinds(&blocks), ["p", "tbl", "p"]);
    let Block::Table(table) = blocks[1] else {
        panic!("the second block is the table");
    };
    let elements = source.table_elements(table).unwrap();
    let cell = elements.rows[0].cells[1].cell;
    assert_eq!(kinds(&source.cell_blocks(cell).unwrap()), ["p", "p"]);
    assert_eq!(source.cell_blocks(table), Err(Refusal::NoSuchElement));
}

/// A paragraph of centered text with an italic mark: bold text of 14 points and a tab, a link to
/// a bookmark with a tip, and a page break.
const PARAGRAPH: &str = concat!(
    r#"<w:p><w:pPr><w:jc w:val="center"/><w:rPr><w:i/></w:rPr></w:pPr>"#,
    r#"<w:r><w:rPr><w:b/><w:sz w:val="28"/></w:rPr><w:t>ab</w:t><w:tab/></w:r>"#,
    r#"<w:hyperlink w:anchor="here" w:tooltip="tip"><w:r><w:t>cd</w:t></w:r></w:hyperlink>"#,
    r#"<w:r><w:br w:type="page"/></w:r></w:p>"#,
);

/// The elements of the first paragraph of the body `xml`.
fn first_paragraph_elements(xml: &str) -> super::super::ParagraphElements {
    let source = source(xml);
    let paragraph = paragraphs(source.main())[0];
    source.paragraph_elements(paragraph).unwrap()
}

#[test]
fn a_paragraph_reads_as_its_text_with_the_elements_of_its_properties() {
    let elements = first_paragraph_elements(PARAGRAPH);
    assert_eq!(elements.text, "ab\tcd\n");
    assert_eq!(
        elements.properties,
        [PropertyElement::new("w:jc", r#"<w:jc w:val="center"/>"#)]
    );
    assert_eq!(elements.mark, [PropertyElement::new("w:i", "<w:i/>")]);
    let ranges: Vec<_> = elements
        .spans
        .iter()
        .map(|span| span.range.clone())
        .collect();
    assert_eq!(ranges, [0..2, 2..3, 3..5, 5..6]);
}

#[test]
fn a_paragraph_reads_as_its_spans_with_the_properties_of_their_runs() {
    let elements = first_paragraph_elements(PARAGRAPH);
    let bold = [
        PropertyElement::new("w:b", "<w:b/>"),
        PropertyElement::new("w:sz", r#"<w:sz w:val="28"/>"#),
    ];
    assert_eq!(
        [&elements.spans[0].run, &elements.spans[1].run],
        [&bold, &bold]
    );
    assert_eq!(elements.spans[1].object.as_deref(), Some("<w:tab/>"));
    let link = elements.spans[2].link.as_ref().unwrap();
    assert_eq!(
        (&link.target, link.tooltip.as_deref()),
        (&LinkTarget::Bookmark("here".to_owned()), Some("tip"))
    );
    assert_eq!(
        elements.spans[3].object.as_deref(),
        Some(r#"<w:br w:type="page"/>"#)
    );
    assert!(
        elements
            .spans
            .iter()
            .all(|span| !span.contained && !span.tracked)
    );
}

#[test]
fn a_table_reads_as_its_grid_and_the_elements_of_its_properties() {
    let source = source(&format!("{TABLE}<w:p/>"));
    let Block::Table(table) = source.body_blocks()[0] else {
        panic!("the first block is the table");
    };
    let elements = source.table_elements(table).unwrap();
    assert_eq!(elements.columns, [1000, 2000, 3000]);
    assert_eq!(
        elements.properties,
        [PropertyElement::new(
            "w:tblW",
            r#"<w:tblW w:w="0" w:type="auto"/>"#
        )]
    );
    let row = &elements.rows[0];
    assert_eq!(
        row.properties,
        [PropertyElement::new("w:cantSplit", "<w:cantSplit/>")]
    );
    assert_eq!(row.exceptions, Vec::<PropertyElement>::new());
    let places: Vec<_> = row
        .cells
        .iter()
        .map(|cell| (cell.start, cell.span))
        .collect();
    assert_eq!(places, [(0, 1), (1, 2)]);
    assert_eq!(
        row.cells[1].properties,
        Vec::<PropertyElement>::new(),
        "the span is the cell's own field"
    );
}

#[test]
fn a_property_element_takes_its_place_in_the_order_of_the_schema() {
    let mut source = source(
        r#"<w:p><w:r><w:rPr><w:b/><w:color w:val="FF0000"/></w:rPr><w:t>abc</w:t></w:r></w:p>"#,
    );
    let paragraph = paragraphs(source.main())[0];
    let range = EditRange::new(
        EditPosition::new(paragraph, 1, Affinity::After),
        EditPosition::new(paragraph, 2, Affinity::Before),
    );
    apply(
        &mut source,
        &[Edit::SetPropertyElement {
            owner: PropertyOwner::Runs(range),
            name: "w:i".to_owned(),
            xml: Some("<w:i/>".to_owned()),
        }],
    )
    .unwrap();
    assert_eq!(
        body(&source),
        concat!(
            r#"<w:p><w:r><w:rPr><w:b/><w:color w:val="FF0000"/></w:rPr><w:t>a</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:b/><w:i/><w:color w:val="FF0000"/></w:rPr><w:t>b</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:b/><w:color w:val="FF0000"/></w:rPr><w:t>c</w:t></w:r></w:p>"#,
        )
    );
    let color = r#"<w:color w:val="0000FF"/>"#;
    apply(
        &mut source,
        &[
            Edit::SetPropertyElement {
                owner: PropertyOwner::Mark(paragraph),
                name: "w:color".to_owned(),
                xml: Some(color.to_owned()),
            },
            Edit::SetPropertyElement {
                owner: PropertyOwner::Paragraph(paragraph),
                name: "w:jc".to_owned(),
                xml: Some(r#"<w:jc w:val="right"/>"#.to_owned()),
            },
        ],
    )
    .unwrap();
    let written = body(&source);
    assert!(written.starts_with(&format!(
        r#"<w:p><w:pPr><w:jc w:val="right"/><w:rPr>{color}</w:rPr></w:pPr>"#
    )));
    apply(
        &mut source,
        &[
            Edit::SetPropertyElement {
                owner: PropertyOwner::Mark(paragraph),
                name: "w:color".to_owned(),
                xml: None,
            },
            Edit::SetPropertyElement {
                owner: PropertyOwner::Paragraph(paragraph),
                name: "w:jc".to_owned(),
                xml: None,
            },
        ],
    )
    .unwrap();
    assert!(body(&source).starts_with(r"<w:p><w:r><w:rPr><w:b/>"));
}

#[test]
fn a_property_element_of_another_name_or_of_the_mark_in_a_paragraph_is_refused() {
    let mut source = source("<w:p><w:r><w:t>abc</w:t></w:r></w:p>");
    let paragraph = paragraphs(source.main())[0];
    let before = body(&source);
    let refused = [
        (
            "w:jc",
            r#"<w:ind w:left="1"/>"#,
            PropertyOwner::Paragraph(paragraph),
        ),
        ("w:rPr", "<w:rPr/>", PropertyOwner::Paragraph(paragraph)),
        (
            "w:jc",
            r#"<w:jc w:val="left"/><w:b/>"#,
            PropertyOwner::Paragraph(paragraph),
        ),
        ("jc", "<w:jc/>", PropertyOwner::Paragraph(paragraph)),
        ("q:jc", "<w:jc/>", PropertyOwner::Paragraph(paragraph)),
    ];
    for (name, markup, owner) in refused {
        let result = apply(
            &mut source,
            &[Edit::SetPropertyElement {
                owner,
                name: name.to_owned(),
                xml: Some(markup.to_owned()),
            }],
        );
        assert!(result.is_err(), "{name} {markup}");
    }
    assert_eq!(body(&source), before);
}

#[test]
fn the_properties_of_a_cell_a_row_and_a_table_change_one_element_each() {
    let mut source = source(&format!("{TABLE}<w:p/>"));
    let Block::Table(table) = source.body_blocks()[0] else {
        panic!("the first block is the table");
    };
    let elements = source.table_elements(table).unwrap();
    let (row, cell) = (elements.rows[0].row, elements.rows[0].cells[0].cell);
    let commit = apply(
        &mut source,
        &[
            Edit::SetPropertyElement {
                owner: PropertyOwner::Cell(cell),
                name: "w:vAlign".to_owned(),
                xml: Some(r#"<w:vAlign w:val="center"/>"#.to_owned()),
            },
            Edit::SetPropertyElement {
                owner: PropertyOwner::Row(row),
                name: "w:cantSplit".to_owned(),
                xml: None,
            },
            Edit::SetPropertyElement {
                owner: PropertyOwner::RowExceptions(row),
                name: "w:jc".to_owned(),
                xml: Some(r#"<w:jc w:val="center"/>"#.to_owned()),
            },
            Edit::SetPropertyElement {
                owner: PropertyOwner::Table(table),
                name: "w:tblStyle".to_owned(),
                xml: Some(r#"<w:tblStyle w:val="Grid"/>"#.to_owned()),
            },
            Edit::SetGridColumns {
                table,
                widths: vec![1500, 2000, 2500],
            },
        ],
    )
    .unwrap();
    assert!(
        commit
            .changes
            .blocks
            .contains(&BlockChange::Changed { node: table })
    );
    let elements = source.table_elements(table).unwrap();
    assert_eq!(elements.columns, [1500, 2000, 2500]);
    assert_eq!(
        elements.properties,
        [
            PropertyElement::new("w:tblStyle", r#"<w:tblStyle w:val="Grid"/>"#),
            PropertyElement::new("w:tblW", r#"<w:tblW w:w="0" w:type="auto"/>"#),
        ]
    );
    let row = &elements.rows[0];
    assert_eq!(row.properties, Vec::<PropertyElement>::new());
    assert_eq!(
        row.exceptions,
        [PropertyElement::new("w:jc", r#"<w:jc w:val="center"/>"#)]
    );
    assert_eq!(
        row.cells[0].properties,
        [
            PropertyElement::new("w:tcW", r#"<w:tcW w:w="1000" w:type="dxa"/>"#),
            PropertyElement::new("w:vAlign", r#"<w:vAlign w:val="center"/>"#),
        ]
    );
    assert_eq!(
        apply(
            &mut source,
            &[Edit::SetGridColumns {
                table,
                widths: Vec::new(),
            }],
        )
        .map(drop),
        Err(Refusal::InvalidValue)
    );
}

/// The table, its row and the row's two cells of the source of [`TABLE`] after a fourth column
/// of the grid and a new cell over the last two columns, with the first cell starting a vertical
/// merge and the second spanning one column.
fn grid_of_four_columns(
    source: &mut super::super::SourceDocument,
) -> (NodeKey, NodeKey, NodeKey, NodeKey) {
    let Block::Table(table) = source.body_blocks()[0] else {
        panic!("the first block is the table");
    };
    let elements = source.table_elements(table).unwrap();
    let row = elements.rows[0].row;
    let (first, second) = (
        elements.rows[0].cells[0].cell,
        elements.rows[0].cells[1].cell,
    );
    apply(
        source,
        &[
            Edit::SetGridColumns {
                table,
                widths: vec![1000, 2000, 3000, 500],
            },
            Edit::SetRowGrid {
                row,
                before: 0,
                cells: vec![
                    GridSlot::new(Some(first), 1, VerticalMerge::Restart),
                    GridSlot::new(Some(second), 1, VerticalMerge::None),
                    GridSlot::new(None, 2, VerticalMerge::None),
                ],
                after: 0,
            },
        ],
    )
    .unwrap();
    (table, row, first, second)
}

#[test]
fn a_row_grid_splits_and_adds_cells() {
    let mut source = source(&format!("{TABLE}<w:p/>"));
    let (table, _, _, second) = grid_of_four_columns(&mut source);
    let elements = source.table_elements(table).unwrap();
    assert_eq!(elements.columns, [1000, 2000, 3000, 500]);
    let places: Vec<_> = elements.rows[0]
        .cells
        .iter()
        .map(|cell| (cell.start, cell.span, cell.merge))
        .collect();
    assert_eq!(
        places,
        [
            (0, 1, VerticalMerge::Restart),
            (1, 1, VerticalMerge::None),
            (2, 2, VerticalMerge::None),
        ]
    );
    assert_eq!(
        elements.rows[0].cells[1].properties,
        Vec::<PropertyElement>::new()
    );
    assert_eq!(source.cell_blocks(second).unwrap().len(), 2);
    assert_eq!(
        source
            .cell_blocks(elements.rows[0].cells[2].cell)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_row_grid_merges_and_removes_cells_and_refuses_slots_that_do_not_fit() {
    let mut source = source(&format!("{TABLE}<w:p/>"));
    let (table, row, first, second) = grid_of_four_columns(&mut source);
    apply(
        &mut source,
        &[Edit::SetRowGrid {
            row,
            before: 1,
            cells: vec![GridSlot::new(Some(second), 2, VerticalMerge::None)],
            after: 1,
        }],
    )
    .unwrap();
    let elements = source.table_elements(table).unwrap();
    let only = &elements.rows[0];
    assert_eq!((only.before, only.after), (1, 1));
    let places: Vec<_> = only
        .cells
        .iter()
        .map(|cell| (cell.cell, cell.start, cell.span))
        .collect();
    assert_eq!(places, [(second, 1, 2)]);
    assert_eq!(source.cell_blocks(second).unwrap().len(), 2);
    let before = body(&source);
    let refused = [
        vec![GridSlot::new(Some(second), 1, VerticalMerge::None)],
        vec![
            GridSlot::new(Some(second), 1, VerticalMerge::None),
            GridSlot::new(Some(second), 1, VerticalMerge::None),
        ],
        vec![GridSlot::new(Some(first), 2, VerticalMerge::None)],
        vec![
            GridSlot::new(Some(second), 2, VerticalMerge::None),
            GridSlot::new(None, 0, VerticalMerge::None),
        ],
    ];
    for cells in refused {
        let result = apply(
            &mut source,
            &[Edit::SetRowGrid {
                row,
                before: 1,
                cells,
                after: 1,
            }],
        );
        assert_eq!(result.map(drop), Err(Refusal::InvalidValue));
    }
    assert_eq!(body(&source), before);
}

#[test]
fn an_object_goes_in_a_run_of_its_own_with_the_properties_of_its_place() {
    let mut source = source(r"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>ab</w:t></w:r></w:p>");
    let paragraph = paragraphs(source.main())[0];
    let commit = apply(
        &mut source,
        &[Edit::InsertObject {
            at: EditPosition::new(paragraph, 1, Affinity::Before),
            xml: r#"<w:br w:type="page"/>"#.to_owned(),
        }],
    )
    .unwrap();
    assert_eq!(
        body(&source),
        concat!(
            r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>a</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:b/></w:rPr><w:br w:type="page"/></w:r>"#,
            r#"<w:r><w:rPr><w:b/></w:rPr><w:t>b</w:t></w:r></w:p>"#,
        )
    );
    assert_eq!(
        commit.selection,
        Some(EditRange::caret(EditPosition::new(
            paragraph,
            2,
            Affinity::Before
        )))
    );
    for markup in [
        "<w:t>x</w:t>",
        "<w:rPr/>",
        "<w:bookmarkStart w:id=\"1\" w:name=\"k\"/>",
    ] {
        let result = apply(
            &mut source,
            &[Edit::InsertObject {
                at: EditPosition::new(paragraph, 0, Affinity::Before),
                xml: markup.to_owned(),
            }],
        );
        assert!(result.is_err(), "{markup}");
    }
}
