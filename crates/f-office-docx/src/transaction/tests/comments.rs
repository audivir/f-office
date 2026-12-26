//! Tests of the edits of comments: a new comment on a range, with the comments parts that the
//! edit makes; a reply in its thread; the resolved state of a thread, set and taken back; the
//! removal of a comment with its replies; a comment that a source holds without its entry of
//! the extended comments part; and the refusal of a comment without a revision author. Each
//! written package is read again as a new reader reads its comments.

use std::ops::Range;

use f_office_opc::{Limits, Package};

use super::super::{Edit, EditPosition, EditRange, HistoryMode, Refusal};
use super::package::{
    all_paragraphs, apply_checked_by, body, open, open_accepted, part_text, word_package,
};
use crate::comments::CommentInfo;
use crate::testing::WordParts;
use crate::text_source::Affinity;
use crate::{Options, read_unlaid};

/// The revision author of the tests' comments.
const AUTHOR: &str = "Alice";

/// The date of the tests' comments.
const DATE: &str = "2026-12-25T10:00:00Z";

/// A package of one paragraph of text, without comments.
fn plain() -> Vec<u8> {
    word_package("<w:p><w:r><w:t>Part one</w:t></w:r></w:p>", |builder| {
        builder
    })
}

/// The range of the bytes `bytes` of the first paragraph of `source`.
fn first_range(source: &super::super::SourceDocument, bytes: Range<usize>) -> EditRange {
    let paragraph = all_paragraphs(source)[0];
    EditRange::new(
        EditPosition::new(paragraph, bytes.start, Affinity::After),
        EditPosition::new(paragraph, bytes.end, Affinity::Before),
    )
}

/// The edit that adds a comment of `text` on the bytes `bytes` of the first paragraph.
fn comment_on(source: &super::super::SourceDocument, bytes: Range<usize>, text: &str) -> Edit {
    Edit::AddComment {
        range: first_range(source, bytes),
        text: text.to_owned(),
        date: Some(DATE.to_owned()),
    }
}

/// The package `original` after the edits that `edits` gives, by the revision author.
fn edited(
    original: &[u8],
    edits: impl FnOnce(&super::super::SourceDocument) -> Vec<Edit>,
) -> Vec<u8> {
    apply_checked_by(original, Some(AUTHOR), edits).bytes
}

/// The comments of the package `bytes`, as a new reader reads them.
fn read_comments(bytes: &[u8]) -> Vec<CommentInfo> {
    let package = Package::open(bytes, &Limits::default()).unwrap();
    read_unlaid(&package, &Options::default())
        .unwrap()
        .value
        .comments
}

/// The comment of the ID `id` among `comments`.
fn comment<'c>(comments: &'c [CommentInfo], id: &str) -> &'c CommentInfo {
    comments.iter().find(|comment| comment.id == id).unwrap()
}

/// The package of [`plain`] with a comment of "Check this" on its first word.
fn commented() -> Vec<u8> {
    edited(&plain(), |source| {
        vec![comment_on(source, 0..4, "Check this")]
    })
}

#[test]
fn a_new_comment_marks_its_range() {
    let source = open(&commented());
    assert!(
        body(&source).contains(concat!(
            r#"<w:commentRangeStart w:id="0"/><w:r><w:t>Part</w:t></w:r>"#,
            r#"<w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r>"#,
        )),
        "{}",
        body(&source)
    );
}

#[test]
fn a_new_comment_writes_its_text_and_its_open_entry() {
    let bytes = commented();
    let comments = part_text(&bytes, "word/comments.xml").unwrap();
    assert!(
        comments.contains(concat!(
            r#"<w:comment w:id="0" w:author="Alice" w:date="2026-12-25T10:00:00Z">"#,
            r#"<w:p xmlns:w14=""#
        )),
        "{comments}"
    );
    assert!(
        comments.contains(
            "<w:r><w:annotationRef/></w:r><w:r><w:t>Check this</w:t></w:r></w:p></w:comment>"
        ),
        "{comments}"
    );
    let extended = part_text(&bytes, "word/commentsExtended.xml").unwrap();
    assert!(
        extended.contains(r#"<w15:commentEx w15:paraId=""#),
        "{extended}"
    );
    assert!(extended.contains(r#"w15:done="0"/>"#), "{extended}");
}

#[test]
fn a_new_comment_makes_the_types_of_the_comments_parts() {
    let types = part_text(&commented(), "[Content_Types].xml").unwrap();
    assert!(types.contains("wordprocessingml.comments+xml"), "{types}");
    assert!(
        types.contains("wordprocessingml.commentsExtended+xml"),
        "{types}"
    );
}

#[test]
fn a_reader_reads_a_new_comment() {
    let read = read_comments(&commented());
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].author, AUTHOR);
    assert_eq!(read[0].date.as_deref(), Some(DATE));
    assert_eq!(read[0].text, "Check this");
    assert_eq!(read[0].anchor_text.as_deref(), Some("Part"));
    assert_eq!(read[0].parent_id, None);
    assert!(!read[0].resolved);
}

#[test]
fn a_reply_goes_after_the_marks_of_its_comment_and_names_it_as_its_parent() {
    let commented = commented();
    let bytes = edited(&commented, |_| {
        vec![Edit::ReplyToComment {
            comment: "0".to_owned(),
            text: "Done".to_owned(),
            date: Some(DATE.to_owned()),
        }]
    });
    let source = open(&bytes);
    assert!(
        body(&source).contains(concat!(
            r#"<w:commentRangeStart w:id="0"/><w:commentRangeStart w:id="1"/>"#,
            r#"<w:r><w:t>Part</w:t></w:r><w:commentRangeEnd w:id="0"/><w:commentRangeEnd w:id="1"/>"#,
            r#"<w:r><w:commentReference w:id="0"/></w:r><w:r><w:commentReference w:id="1"/></w:r>"#,
        )),
        "{}",
        body(&source)
    );
    let read = read_comments(&bytes);
    assert_eq!(read.len(), 2);
    assert_eq!(comment(&read, "1").parent_id.as_deref(), Some("0"));
    assert_eq!(comment(&read, "1").text, "Done");
    assert_eq!(comment(&read, "1").anchor_text.as_deref(), Some("Part"));
}

#[test]
fn a_resolved_thread_can_be_opened_again() {
    let commented = commented();
    let resolved = edited(&commented, |_| {
        vec![Edit::ResolveComment {
            comment: "0".to_owned(),
            resolved: true,
        }]
    });
    assert!(read_comments(&resolved)[0].resolved);
    let extended = part_text(&resolved, "word/commentsExtended.xml").unwrap();
    assert!(extended.contains(r#"w15:done="1"/>"#), "{extended}");
    let reopened = edited(&resolved, |_| {
        vec![Edit::ResolveComment {
            comment: "0".to_owned(),
            resolved: false,
        }]
    });
    assert!(!read_comments(&reopened)[0].resolved);
}

#[test]
fn a_deleted_comment_takes_its_replies_and_their_marks_with_it() {
    let commented = edited(&plain(), |source| {
        vec![
            comment_on(source, 0..4, "Check this"),
            comment_on(source, 5..8, "Other"),
        ]
    });
    let replied = edited(&commented, |_| {
        vec![Edit::ReplyToComment {
            comment: "0".to_owned(),
            text: "Done".to_owned(),
            date: None,
        }]
    });
    assert_eq!(read_comments(&replied).len(), 3);
    let bytes = edited(&replied, |_| {
        vec![Edit::DeleteComment {
            comment: "0".to_owned(),
        }]
    });
    let read = read_comments(&bytes);
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].text, "Other");
    let main = body(&open(&bytes));
    assert!(!main.contains(r#"w:id="0""#), "{main}");
    assert!(!main.contains(r#"w:id="2""#), "{main}");
    assert!(
        main.contains(r#"<w:commentRangeStart w:id="1"/>"#),
        "{main}"
    );
    let extended = part_text(&bytes, "word/commentsExtended.xml").unwrap();
    assert_eq!(extended.matches("<w15:commentEx ").count(), 1, "{extended}");
}

#[test]
fn a_comment_without_its_entry_gets_one_and_a_paragraph_id_when_it_is_resolved() {
    let original = word_package(
        concat!(
            r#"<w:p><w:commentRangeStart w:id="5"/><w:r><w:t>Part one</w:t></w:r>"#,
            r#"<w:commentRangeEnd w:id="5"/><w:r><w:commentReference w:id="5"/></w:r></w:p>"#,
        ),
        |builder| {
            builder.word_part(
                "rIdComments",
                "comments",
                "comments.xml",
                "comments",
                r#"<w:comment w:id="5" w:author="Bob"><w:p><w:r><w:t>Old</w:t></w:r></w:p></w:comment>"#,
            )
        },
    );
    let bytes = edited(&original, |_| {
        vec![Edit::ResolveComment {
            comment: "5".to_owned(),
            resolved: true,
        }]
    });
    let comments = part_text(&bytes, "word/comments.xml").unwrap();
    assert!(comments.contains(r#"<w:p xmlns:w14=""#), "{comments}");
    let read = read_comments(&bytes);
    assert_eq!(read.len(), 1);
    assert!(read[0].resolved);
    assert_eq!(read[0].text, "Old");
}

#[test]
fn a_new_comment_needs_a_revision_author() {
    let mut source = open(&plain());
    let edit = comment_on(&source, 0..4, "Check this");
    assert_eq!(
        source.apply(&[edit], None, HistoryMode::New).unwrap_err(),
        Refusal::MissingRevisionAuthor
    );
}

#[test]
fn comment_edits_stay_untracked_while_the_writer_tracks_their_edits() {
    let mut source = open(&plain());
    source.set_revision_author(Some(AUTHOR.to_owned()));
    source.set_own_tracking(true);
    let edit = comment_on(&source, 0..4, "Check this");
    source.apply(&[edit], None, HistoryMode::New).unwrap();
    let main = body(&source);
    assert!(
        main.contains(r#"<w:commentRangeStart w:id="0"/>"#),
        "{main}"
    );
    assert!(!main.contains("<w:ins "), "{main}");
}

/// The package of [`commented`] with a reply of "Done" in its thread, which is resolved.
fn answered_and_resolved() -> Vec<u8> {
    edited(&commented(), |_| {
        vec![
            Edit::ReplyToComment {
                comment: "0".to_owned(),
                text: "Done".to_owned(),
                date: None,
            },
            Edit::ResolveComment {
                comment: "0".to_owned(),
                resolved: true,
            },
        ]
    })
}

#[test]
fn a_thread_lists_its_replies_and_its_state() {
    let source = open(&answered_and_resolved());
    let threads = source.comment_threads();
    assert_eq!(threads.len(), 1);
    let thread = &threads[0];
    assert_eq!(thread.comment.id, "0");
    assert_eq!(thread.comment.author, AUTHOR);
    assert_eq!(thread.comment.date.as_deref(), Some(DATE));
    assert_eq!(thread.comment.text, "Check this");
    let replies: Vec<(&str, &str)> = thread
        .replies
        .iter()
        .map(|reply| (reply.id.as_str(), reply.text.as_str()))
        .collect();
    assert_eq!(replies, [("1", "Done")]);
    assert!(thread.resolved);
}

#[test]
fn a_thread_takes_the_range_of_its_marks() {
    let source = open(&answered_and_resolved());
    let range = source.comment_threads()[0].range.unwrap();
    let paragraph = all_paragraphs(&source)[0];
    assert_eq!((range.start.paragraph, range.start.offset), (paragraph, 0));
    assert_eq!((range.end.paragraph, range.end.offset), (paragraph, 4));
}

#[test]
fn the_marks_of_a_comment_between_paragraphs_take_the_paragraphs_beside_them() {
    let original = word_package(
        concat!(
            r#"<w:commentRangeStart w:id="5"/><w:p><w:r><w:t>Part one</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>Two</w:t></w:r></w:p><w:commentRangeEnd w:id="5"/>"#,
            r#"<w:p><w:r><w:commentReference w:id="5"/></w:r></w:p>"#,
        ),
        |builder| {
            builder.word_part(
                "rIdComments",
                "comments",
                "comments.xml",
                "comments",
                r#"<w:comment w:id="5" w:author="Bob"><w:p><w:r><w:t>Old</w:t></w:r></w:p><w:p><w:r><w:t>More</w:t></w:r></w:p></w:comment>"#,
            )
        },
    );
    let source = open(&original);
    let threads = source.comment_threads();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].comment.text, "Old\nMore");
    assert!(!threads[0].resolved);
    let range = threads[0].range.unwrap();
    let paragraphs = all_paragraphs(&source);
    assert_eq!(
        (range.start.paragraph, range.start.offset),
        (paragraphs[0], 0)
    );
    assert_eq!((range.end.paragraph, range.end.offset), (paragraphs[1], 3));
}

#[test]
fn the_marks_of_a_comment_in_a_paragraph_that_a_deleted_mark_joins_to_the_next_take_the_next() {
    // In the view with every change accepted, the first paragraph's deleted mark gives its
    // text and the comment's marks to the second paragraph, which holds no mark of its own.
    let original = word_package(
        concat!(
            r#"<w:p><w:pPr><w:rPr><w:del w:id="1" w:author="Bob"/></w:rPr></w:pPr>"#,
            r#"<w:commentRangeStart w:id="5"/><w:r><w:t>ab</w:t></w:r>"#,
            r#"<w:commentRangeEnd w:id="5"/></w:p>"#,
            r#"<w:p><w:r><w:t>c</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>d</w:t></w:r></w:p>"#,
        ),
        |builder| {
            builder.word_part(
                "rIdComments",
                "comments",
                "comments.xml",
                "comments",
                r#"<w:comment w:id="5" w:author="Bob"><w:p><w:r><w:t>Old</w:t></w:r></w:p></w:comment>"#,
            )
        },
    );
    let source = open_accepted(&original);
    let range = source.comment_threads()[0].range.unwrap();
    let paragraphs = all_paragraphs(&source);
    assert_eq!(
        (range.start.paragraph, range.start.offset),
        (paragraphs[1], 0)
    );
    assert_eq!((range.end.paragraph, range.end.offset), (paragraphs[1], 2));
}
