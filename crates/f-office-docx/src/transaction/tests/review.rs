//! Tests of the review of the tracked changes that a range meets: a caret takes the whole
//! changes that touch its place, a range takes the part of each change that it holds and
//! splits the change at its ends, a range that passes the end of a paragraph takes the
//! change of its mark, and the changes of the properties of the runs, the paragraphs and the
//! rows that it meets go with it. The review is no tracked change, also while the document
//! tracks its changes.

use super::super::{
    Edit, EditPosition, EditRange, HistoryMode, SourceDocument, TrackedChange, TrackedChangeKind,
};
use super::package::{
    Applied, all_paragraphs, apply_checked, body, open, open_accepted, word_package,
};
use crate::testing::WordParts;
use crate::text_source::Affinity;

/// A paragraph whose text `bcd` is an insertion between the text `a` and `e`.
const INSERTED: &str = concat!(
    r#"<w:p><w:r><w:t>a</w:t></w:r>"#,
    r#"<w:ins w:id="1" w:author="Bob"><w:r><w:t>bcd</w:t></w:r></w:ins>"#,
    r#"<w:r><w:t>e</w:t></w:r></w:p>"#
);

/// A paragraph whose text `bcd` is a deletion between the text `a` and `e`.
const DELETED: &str = concat!(
    r#"<w:p><w:r><w:t>a</w:t></w:r>"#,
    r#"<w:del w:id="1" w:author="Bob"><w:r><w:delText>bcd</w:delText></w:r></w:del>"#,
    r#"<w:r><w:t>e</w:t></w:r></w:p>"#
);

/// A place in the text of the paragraph of a source: its index and the byte in its text.
type Place = (usize, usize);

/// The range from the place `start` to the place `end` of `source`.
fn range(source: &SourceDocument, start: Place, end: Place) -> EditRange {
    let paragraphs = all_paragraphs(source);
    EditRange::new(
        EditPosition::new(paragraphs[start.0], start.1, Affinity::After),
        EditPosition::new(paragraphs[end.0], end.1, Affinity::Before),
    )
}

/// The review (`accept`) of the tracked changes of the range from `start` to `end` of the
/// document whose body is `body`, checked as [`apply_checked`] checks it.
fn reviewed(body: &str, accept: bool, start: Place, end: Place) -> Applied {
    let original = word_package(body, |builder| builder);
    apply_checked(&original, |source| {
        let range = range(source, start, end);
        vec![if accept {
            Edit::AcceptRevisions { range }
        } else {
            Edit::RejectRevisions { range }
        }]
    })
}

/// The texts of the paragraphs of the source of `applied`.
fn texts(applied: &Applied) -> Vec<String> {
    all_paragraphs(&applied.source)
        .into_iter()
        .map(|paragraph| applied.source.text(paragraph).unwrap().text().to_owned())
        .collect()
}

/// The selection after the review of `applied`, as places of its paragraphs.
fn selection(applied: &Applied) -> (Place, Place) {
    let paragraphs = all_paragraphs(&applied.source);
    let place = |position: EditPosition| {
        let index = paragraphs
            .iter()
            .position(|paragraph| *paragraph == position.paragraph)
            .unwrap();
        (index, position.offset)
    };
    let selection = applied.commit.selection.unwrap();
    (place(selection.start), place(selection.end))
}

#[test]
fn a_caret_in_an_insertion_accepts_the_whole_insertion() {
    let applied = reviewed(INSERTED, true, (0, 2), (0, 2));
    let body = body(&applied.source);
    assert!(!body.contains("w:ins"), "{body}");
    assert_eq!(texts(&applied), ["abcde"]);
    assert_eq!(selection(&applied), ((0, 2), (0, 2)));
}

#[test]
fn a_caret_in_an_insertion_rejects_the_whole_insertion() {
    let applied = reviewed(INSERTED, false, (0, 2), (0, 2));
    let body = body(&applied.source);
    assert!(!body.contains("w:ins") && !body.contains("bcd"), "{body}");
    assert_eq!(texts(&applied), ["ae"]);
    assert_eq!(selection(&applied), ((0, 1), (0, 1)));
}

#[test]
fn a_range_in_an_insertion_accepts_only_the_text_that_it_holds() {
    let applied = reviewed(INSERTED, true, (0, 2), (0, 3));
    let body = body(&applied.source);
    assert!(
        body.contains(concat!(
            r#"<w:ins w:id="1" w:author="Bob"><w:r><w:t>b</w:t></w:r></w:ins>"#,
            r#"<w:r><w:t>c</w:t></w:r>"#,
            r#"<w:ins w:id="3" w:author="Bob"><w:r><w:t>d</w:t></w:r></w:ins>"#,
        )),
        "{body}"
    );
    assert_eq!(texts(&applied), ["abcde"]);
    assert_eq!(selection(&applied), ((0, 2), (0, 3)));
}

#[test]
fn a_range_in_an_insertion_rejects_only_the_text_that_it_holds() {
    let applied = reviewed(INSERTED, false, (0, 2), (0, 3));
    let body = body(&applied.source);
    assert!(
        body.contains(concat!(
            r#"<w:ins w:id="1" w:author="Bob"><w:r><w:t>b</w:t></w:r></w:ins>"#,
            r#"<w:ins w:id="3" w:author="Bob"><w:r><w:t>d</w:t></w:r></w:ins>"#,
        )),
        "{body}"
    );
    assert_eq!(texts(&applied), ["abde"]);
    assert_eq!(selection(&applied), ((0, 2), (0, 2)));
}

#[test]
fn a_range_in_a_deletion_rejects_only_the_text_that_it_holds() {
    let applied = reviewed(DELETED, false, (0, 2), (0, 3));
    let body = body(&applied.source);
    assert!(
        body.contains(concat!(
            r#"<w:del w:id="1" w:author="Bob"><w:r><w:delText>b</w:delText></w:r></w:del>"#,
            r#"<w:r><w:t>c</w:t></w:r>"#,
            r#"<w:del w:id="3" w:author="Bob"><w:r><w:delText>d</w:delText></w:r></w:del>"#,
        )),
        "{body}"
    );
    assert_eq!(texts(&applied), ["abcde"]);
}

#[test]
fn a_range_in_a_deletion_accepts_only_the_text_that_it_holds() {
    let applied = reviewed(DELETED, true, (0, 2), (0, 3));
    let body = body(&applied.source);
    assert!(
        body.contains(concat!(
            r#"<w:del w:id="1" w:author="Bob"><w:r><w:delText>b</w:delText></w:r></w:del>"#,
            r#"<w:del w:id="3" w:author="Bob"><w:r><w:delText>d</w:delText></w:r></w:del>"#,
        )),
        "{body}"
    );
    assert_eq!(texts(&applied), ["abde"]);
}

#[test]
fn a_range_that_meets_no_tracked_change_changes_nothing() {
    let original = word_package(INSERTED, |builder| builder);
    let mut source = open(&original);
    let before = source.main().to_bytes();
    let range = range(&source, (0, 0), (0, 1));
    let commit = source
        .apply(&[Edit::AcceptRevisions { range }], None, HistoryMode::New)
        .unwrap();
    assert_eq!(source.main().to_bytes(), before);
    assert_eq!(commit.selection, Some(range));
}

/// Two paragraphs, the mark of the first marked `mark` (`ins` or `del`).
fn marked(mark: &str) -> String {
    format!(
        concat!(
            r#"<w:p><w:pPr><w:rPr><w:{mark} w:id="1" w:author="Bob"/></w:rPr></w:pPr>"#,
            r#"<w:r><w:t>one</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>two</w:t></w:r></w:p>"#
        ),
        mark = mark
    )
}

#[test]
fn a_range_past_an_inserted_mark_rejects_it_and_joins_the_paragraphs() {
    let applied = reviewed(&marked("ins"), false, (0, 1), (1, 1));
    let body = body(&applied.source);
    assert!(!body.contains("w:ins"), "{body}");
    assert_eq!(texts(&applied), ["onetwo"]);
    assert_eq!(selection(&applied), ((0, 1), (0, 4)));
}

#[test]
fn a_range_past_an_inserted_mark_accepts_it_and_keeps_the_paragraphs() {
    let applied = reviewed(&marked("ins"), true, (0, 1), (1, 1));
    let body = body(&applied.source);
    assert!(!body.contains("w:ins"), "{body}");
    assert_eq!(texts(&applied), ["one", "two"]);
    assert_eq!(selection(&applied), ((0, 1), (1, 1)));
}

#[test]
fn a_range_past_a_deleted_mark_accepts_it_and_joins_the_paragraphs() {
    let applied = reviewed(&marked("del"), true, (0, 1), (1, 1));
    let body = body(&applied.source);
    assert!(!body.contains("w:del"), "{body}");
    assert_eq!(texts(&applied), ["onetwo"]);
}

#[test]
fn a_range_within_a_paragraph_leaves_the_change_of_its_mark() {
    let applied = reviewed(&marked("ins"), false, (0, 1), (0, 2));
    let body = body(&applied.source);
    assert!(
        body.contains(r#"<w:ins w:id="1" w:author="Bob"/>"#),
        "{body}"
    );
    assert_eq!(texts(&applied), ["one", "two"]);
}

#[test]
fn a_caret_at_the_end_of_a_paragraph_takes_the_change_of_its_mark() {
    let applied = reviewed(&marked("ins"), true, (0, 3), (0, 3));
    let body = body(&applied.source);
    assert!(!body.contains("w:ins"), "{body}");
    assert_eq!(texts(&applied), ["one", "two"]);
}

/// A paragraph whose run `abc` was made bold, with its properties before.
const BOLDED: &str = concat!(
    r#"<w:p><w:r><w:rPr><w:b/>"#,
    r#"<w:rPrChange w:id="1" w:author="Bob"><w:rPr/></w:rPrChange></w:rPr>"#,
    r#"<w:t>abc</w:t></w:r></w:p>"#
);

#[test]
fn a_range_in_a_run_rejects_the_change_of_the_properties_of_its_text_only() {
    let applied = reviewed(BOLDED, false, (0, 1), (0, 2));
    let body = body(&applied.source);
    assert!(
        body.contains(concat!(
            r#"<w:r><w:rPr><w:b/><w:rPrChange w:id="1" w:author="Bob"><w:rPr/></w:rPrChange></w:rPr><w:t>a</w:t></w:r>"#,
            r#"<w:r><w:rPr></w:rPr><w:t>b</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:b/><w:rPrChange w:id="3" w:author="Bob"><w:rPr/></w:rPrChange></w:rPr><w:t>c</w:t></w:r>"#,
        )),
        "{body}"
    );
    assert_eq!(texts(&applied), ["abc"]);
}

#[test]
fn a_caret_in_a_paragraph_takes_the_change_of_its_properties() {
    let changed = concat!(
        r#"<w:p><w:pPr><w:jc w:val="center"/>"#,
        r#"<w:pPrChange w:id="1" w:author="Bob"><w:pPr/></w:pPrChange></w:pPr>"#,
        r#"<w:r><w:t>one</w:t></w:r></w:p>"#
    );
    let applied = reviewed(changed, false, (0, 1), (0, 1));
    let body = body(&applied.source);
    assert!(
        !body.contains("pPrChange") && !body.contains("w:jc"),
        "{body}"
    );
}

#[test]
fn a_range_in_an_inserted_row_rejects_the_row() {
    let table = concat!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>kept</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:trPr><w:ins w:id="1" w:author="Bob"/></w:trPr>"#,
        r#"<w:tc><w:p><w:ins w:id="2" w:author="Bob"><w:r><w:t>new</w:t></w:r></w:ins></w:p></w:tc></w:tr>"#,
        r#"</w:tbl><w:p/>"#
    );
    let applied = reviewed(table, false, (1, 1), (1, 1));
    let body = body(&applied.source);
    assert!(!body.contains("w:ins") && !body.contains("new"), "{body}");
    assert_eq!(texts(&applied), ["kept", ""]);
}

#[test]
fn a_review_is_no_tracked_change_and_needs_no_author() {
    let original = word_package(INSERTED, |builder| {
        builder.word_part(
            "rIdSettings",
            "settings",
            "settings.xml",
            "settings",
            "<w:trackRevisions/>",
        )
    });
    let mut source = open(&original);
    assert!(source.tracks_revisions());
    let range = range(&source, (0, 0), (0, 5));
    source
        .apply(&[Edit::AcceptRevisions { range }], None, HistoryMode::New)
        .unwrap();
    let body = body(&source);
    assert!(!body.contains("w:ins") && !body.contains("w:del"), "{body}");
}

/// A body of an insertion and a deletion by Bob side by side in one paragraph, and a run whose
/// properties Carol changed in the next.
const LISTED: &str = concat!(
    r#"<w:p><w:r><w:t>a</w:t></w:r>"#,
    r#"<w:ins w:id="1" w:author="Bob" w:date="2026-12-25T10:00:00Z"><w:r><w:t>bcd</w:t></w:r></w:ins>"#,
    r#"<w:del w:id="2" w:author="Bob"><w:r><w:delText>xy</w:delText></w:r></w:del>"#,
    r#"<w:r><w:t>e</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:rPr><w:b/><w:rPrChange w:id="3" w:author="Carol"><w:rPr/></w:rPrChange></w:rPr>"#,
    r#"<w:t>f</w:t></w:r></w:p>"#
);

/// The kind, the author, the text and the range as places of each tracked change of `source`.
fn listed(source: &SourceDocument) -> Vec<(TrackedChangeKind, String, String, Place, Place)> {
    let paragraphs = all_paragraphs(source);
    let place = |position: EditPosition| {
        let index = paragraphs
            .iter()
            .position(|paragraph| *paragraph == position.paragraph)
            .unwrap();
        (index, position.offset)
    };
    source
        .tracked_changes()
        .into_iter()
        .map(|change| {
            (
                change.kind,
                change.author,
                change.text,
                place(change.range.start),
                place(change.range.end),
            )
        })
        .collect()
}

#[test]
fn the_tracked_changes_list_each_run_of_one_kind_by_one_author_in_reading_order() {
    let source = open(&word_package(LISTED, |builder| builder));
    assert_eq!(
        listed(&source),
        [
            (
                TrackedChangeKind::Insertion,
                "Bob".to_owned(),
                "bcd".to_owned(),
                (0, 1),
                (0, 4)
            ),
            (
                TrackedChangeKind::Deletion,
                "Bob".to_owned(),
                "xy".to_owned(),
                (0, 4),
                (0, 6)
            ),
            (
                TrackedChangeKind::Formatting,
                "Carol".to_owned(),
                "f".to_owned(),
                (1, 0),
                (1, 1)
            ),
        ]
    );
    assert_eq!(
        source.tracked_changes()[0].date.as_deref(),
        Some("2026-12-25T10:00:00Z")
    );
}

#[test]
fn the_range_of_a_listed_change_reviews_that_change_alone() {
    let original = word_package(LISTED, |builder| builder);
    let applied = apply_checked(&original, |source| {
        vec![Edit::RejectRevisions {
            range: source.tracked_changes()[1].range,
        }]
    });
    assert_eq!(texts(&applied), ["abcdxye", "f"]);
    let left: Vec<TrackedChangeKind> = applied
        .source
        .tracked_changes()
        .into_iter()
        .map(|change| change.kind)
        .collect();
    assert_eq!(
        left,
        [TrackedChangeKind::Insertion, TrackedChangeKind::Formatting]
    );
}

#[test]
fn an_inserted_mark_and_the_inserted_text_after_it_make_one_change() {
    let body = concat!(
        r#"<w:p><w:pPr><w:rPr><w:ins w:id="1" w:author="Bob"/></w:rPr></w:pPr>"#,
        r#"<w:r><w:t>old</w:t></w:r></w:p>"#,
        r#"<w:p><w:ins w:id="2" w:author="Bob"><w:r><w:t>new</w:t></w:r></w:ins></w:p>"#
    );
    let original = word_package(body, |builder| builder);
    let source = open(&original);
    assert_eq!(
        listed(&source),
        [(
            TrackedChangeKind::Insertion,
            "Bob".to_owned(),
            "\nnew".to_owned(),
            (0, 3),
            (1, 3)
        )]
    );
    let applied = apply_checked(&original, |source| {
        vec![Edit::AcceptRevisions {
            range: source.tracked_changes()[0].range,
        }]
    });
    assert_eq!(
        applied.source.tracked_changes(),
        Vec::<TrackedChange>::new()
    );
    assert_eq!(texts(&applied), ["old", "new"]);
}

#[test]
fn a_change_in_a_paragraph_that_a_deleted_mark_joins_to_the_next_lists_in_the_next() {
    // In the view with every change accepted, the first paragraph's deleted mark gives its
    // text to the second paragraph, which holds no change of its own.
    let body = concat!(
        r#"<w:p><w:pPr><w:rPr><w:del w:id="1" w:author="Bob"/></w:rPr></w:pPr>"#,
        r#"<w:r><w:t>a</w:t></w:r>"#,
        r#"<w:ins w:id="2" w:author="Bob"><w:r><w:t>bc</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p><w:r><w:t>d</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>e</w:t></w:r></w:p>"#
    );
    let source = open_accepted(&word_package(body, |builder| builder));
    assert_eq!(
        listed(&source),
        [(
            TrackedChangeKind::Insertion,
            "Bob".to_owned(),
            "bc".to_owned(),
            (1, 1),
            (1, 3)
        )]
    );
}
