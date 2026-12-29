//! The review: the editing modes and the access that allows them, the person's typed text as a
//! suggestion in Suggesting, no change in Viewing, the acceptance and the rejection of the
//! listed changes, and the comment threads, each as the person's access allows.

use f_office::transaction::{CommentThread, EditRange, TrackedChange, TrackedChangeKind};

use super::*;

/// The person of the tests.
const PERSON: &str = "Ana";

/// A session on a paragraph of the text `Hello world`, whose text shows the tracked changes
/// inline as the editor's pages do, with the person's name set.
fn named_session() -> EditorSession {
    named_session_of("<w:p><w:r><w:t>Hello world</w:t></w:r></w:p>")
}

/// A session on the body `body`, whose text shows the tracked changes inline, with the
/// person's name set.
fn named_session_of(body: &str) -> EditorSession {
    let bytes = package(body, &[]);
    let mut options = f_office::Options::default();
    options.markup_mode = f_office::MarkupMode::AllMarkup;
    let source = f_office::PreparedDocument::open(&bytes, &options)
        .and_then(|prepared| prepared.source_document())
        .unwrap();
    let mut session = EditorSession::new(source, bytes).unwrap();
    session.set_revision_author(Some(PERSON.to_owned()));
    session
}

/// The kind, the author and the text of each tracked change of the session.
fn changes(session: &EditorSession) -> Vec<(TrackedChangeKind, String, String)> {
    session
        .tracked_changes()
        .into_iter()
        .map(|change| (change.kind, change.author, change.text))
        .collect()
}

#[test]
fn suggesting_turns_typed_text_into_a_suggestion_of_the_person() {
    let mut session = named_session();
    run(
        &mut session,
        EditorCommand::SetEditingMode(EditingMode::Suggesting),
    );
    assert_eq!(session.editing_mode(), EditingMode::Suggesting);
    select(&mut session, 0, 5, 5);
    type_text(&mut session, ",");
    assert_eq!(
        changes(&session),
        [(
            TrackedChangeKind::Insertion,
            PERSON.to_owned(),
            ",".to_owned()
        )]
    );
    run(
        &mut session,
        EditorCommand::SetEditingMode(EditingMode::Editing),
    );
    select(&mut session, 0, 0, 0);
    type_text(&mut session, "Oh ");
    assert_eq!(changes(&session).len(), 1, "Editing types plain text");
    assert!(
        !main_xml(&session).contains("trackRevisions"),
        "{}",
        main_xml(&session)
    );
}

#[test]
fn the_access_limits_the_modes_and_a_new_access_starts_in_its_first_mode() {
    let mut session = named_session();
    session.set_editing_access(EditingAccess::Comment);
    assert_eq!(session.editing_mode(), EditingMode::Suggesting);
    assert_eq!(
        session.dispatch(EditorCommand::SetEditingMode(EditingMode::Editing)),
        Err(EditRefusal::NotAllowed)
    );
    run(
        &mut session,
        EditorCommand::SetEditingMode(EditingMode::Viewing),
    );
    session.set_editing_access(EditingAccess::View);
    assert_eq!(session.editing_mode(), EditingMode::Viewing);
    assert_eq!(
        session.dispatch(EditorCommand::SetEditingMode(EditingMode::Suggesting)),
        Err(EditRefusal::NotAllowed)
    );
    session.set_editing_access(EditingAccess::Comment);
    assert_eq!(session.editing_mode(), EditingMode::Suggesting);
    session.set_editing_access(EditingAccess::Edit);
    assert_eq!(session.editing_mode(), EditingMode::Editing);
    run(
        &mut session,
        EditorCommand::SetEditingMode(EditingMode::Viewing),
    );
    session.set_editing_access(EditingAccess::Edit);
    assert_eq!(
        session.editing_mode(),
        EditingMode::Viewing,
        "the same access keeps the chosen mode"
    );
}

#[test]
fn viewing_changes_nothing_and_keeps_the_selection_and_the_copy() {
    let mut session = named_session();
    run(
        &mut session,
        EditorCommand::SetEditingMode(EditingMode::Viewing),
    );
    select(&mut session, 0, 0, 5);
    run(&mut session, EditorCommand::Copy);
    assert_eq!(
        session.dispatch(EditorCommand::InsertText("x".to_owned())),
        Err(EditRefusal::NotAllowed)
    );
    assert_eq!(
        session.dispatch(EditorCommand::ToggleBold),
        Err(EditRefusal::NotAllowed)
    );
    assert_eq!(
        session.dispatch(EditorCommand::AddComment {
            text: "Note".to_owned(),
            date: None,
        }),
        Err(EditRefusal::NotAllowed)
    );
    assert_eq!(
        session.dispatch(EditorCommand::OpenCommentDraft),
        Err(EditRefusal::NotAllowed)
    );
    assert_eq!(session.view_state().active_dialog, None);
    assert_eq!(text(&session), "Hello world");
    assert!(!session.can_undo());
}

#[test]
fn the_draft_of_a_comment_selects_the_word_that_it_will_mark() {
    let mut session = named_session();
    select(&mut session, 0, 8, 8);
    assert_eq!(
        session.dispatch(EditorCommand::OpenCommentDraft),
        Ok(CommandOutcome::SelectionChanged)
    );
    assert_eq!(
        session.view_state().active_dialog,
        Some(UiDialog::CommentDraft)
    );
    let range = session.selection_range();
    assert_eq!((range.start.offset, range.end.offset), (6, 11));
    assert!(!session.can_undo());
}

/// A session of [`named_session`] with a comment of "Which world?" on its second word, which
/// the command marks from a caret inside it, and the comment's ID.
fn commented_session() -> (EditorSession, String) {
    let mut session = named_session();
    select(&mut session, 0, 8, 8);
    run(
        &mut session,
        EditorCommand::AddComment {
            text: "Which world?".to_owned(),
            date: Some("2026-12-25T10:00:00Z".to_owned()),
        },
    );
    let id = session.comment_threads()[0].comment.id.clone();
    (session, id)
}

#[test]
fn a_comment_on_a_caret_marks_the_word_at_the_caret() {
    let (session, _) = commented_session();
    let threads = session.comment_threads();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].comment.author, PERSON);
    assert_eq!(threads[0].comment.text, "Which world?");
    let range = threads[0].range.unwrap();
    assert_eq!((range.start.offset, range.end.offset), (6, 11));
}

#[test]
fn a_comment_takes_a_reply_a_resolve_and_a_delete_that_undo_takes_back() {
    let (mut session, id) = commented_session();
    run(
        &mut session,
        EditorCommand::ReplyToComment {
            comment: id.clone(),
            text: "This one".to_owned(),
            date: None,
        },
    );
    run(
        &mut session,
        EditorCommand::ResolveComment {
            comment: id.clone(),
            resolved: true,
        },
    );
    let threads = session.comment_threads();
    assert_eq!(threads[0].replies.len(), 1);
    assert!(threads[0].resolved);
    run(&mut session, EditorCommand::DeleteComment(id));
    assert_eq!(session.comment_threads(), Vec::<CommentThread>::new());
    run(&mut session, EditorCommand::Undo);
    assert_eq!(session.comment_threads().len(), 1);
}

#[test]
fn a_listed_change_is_accepted_or_rejected_by_its_range() {
    let mut session = named_session();
    run(
        &mut session,
        EditorCommand::SetEditingMode(EditingMode::Suggesting),
    );
    select(&mut session, 0, 11, 11);
    type_text(&mut session, "!");
    select(&mut session, 0, 0, 5);
    run(&mut session, EditorCommand::DeleteSelection);
    let listed = session.tracked_changes();
    assert_eq!(listed.len(), 2, "{listed:?}");
    run(&mut session, EditorCommand::RejectChange(listed[0].range));
    let left = session.tracked_changes()[0].range;
    run(&mut session, EditorCommand::AcceptChange(left));
    assert_eq!(session.tracked_changes(), Vec::<TrackedChange>::new());
    assert_eq!(text(&session), "Hello world!");
}

#[test]
fn a_commenter_rejects_and_removes_only_what_they_wrote() {
    let mut session = named_session();
    select(&mut session, 0, 0, 5);
    run(
        &mut session,
        EditorCommand::AddComment {
            text: "Mine".to_owned(),
            date: None,
        },
    );
    session.set_revision_author(Some("Bo".to_owned()));
    select(&mut session, 0, 6, 11);
    run(
        &mut session,
        EditorCommand::AddComment {
            text: "Theirs".to_owned(),
            date: None,
        },
    );
    run(
        &mut session,
        EditorCommand::SetEditingMode(EditingMode::Suggesting),
    );
    select(&mut session, 0, 11, 11);
    type_text(&mut session, "?");
    session.set_revision_author(Some(PERSON.to_owned()));
    session.set_editing_access(EditingAccess::Comment);
    let theirs = session.tracked_changes()[0].range;
    assert_eq!(
        session.dispatch(EditorCommand::AcceptChange(theirs)),
        Err(EditRefusal::NotAllowed)
    );
    assert_eq!(
        session.dispatch(EditorCommand::RejectChange(theirs)),
        Err(EditRefusal::NotAllowed)
    );
    let ids: Vec<(String, String)> = session
        .comment_threads()
        .into_iter()
        .map(|thread| (thread.comment.author, thread.comment.id))
        .collect();
    let id_of = |author: &str| {
        ids.iter()
            .find(|(found, _)| found == author)
            .map(|(_, id)| id.clone())
            .unwrap()
    };
    assert_eq!(
        session.dispatch(EditorCommand::DeleteComment(id_of("Bo"))),
        Err(EditRefusal::NotAllowed)
    );
    run(&mut session, EditorCommand::DeleteComment(id_of(PERSON)));
    select(&mut session, 0, 0, 0);
    type_text(&mut session, "A ");
    let own = session.tracked_changes()[0].range;
    run(&mut session, EditorCommand::RejectChange(own));
    assert_eq!(session.comment_threads().len(), 1);
}

#[test]
fn a_commenter_cannot_reject_a_change_of_the_properties_of_another_person() {
    let stamp = r#"w:author="Bo" w:date="2026-12-01T00:00:00Z""#;
    let mut session = named_session_of(&format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblPrChange w:id="1" {stamp}><w:tblPr/></w:tblPrChange></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:jc w:val="center"/><w:pPrChange w:id="2" {stamp}><w:pPr/></w:pPrChange></w:pPr><w:r><w:t>Hello world</w:t></w:r></w:p>"#
    ));
    run(
        &mut session,
        EditorCommand::SetEditingMode(EditingMode::Suggesting),
    );
    select(&mut session, 0, 4, 4);
    type_text(&mut session, "!");
    session.set_editing_access(EditingAccess::Comment);
    let own = session.tracked_changes()[0].range;
    assert_eq!(
        session.dispatch(EditorCommand::RejectChange(own)),
        Err(EditRefusal::NotAllowed)
    );
    let theirs = EditRange::new(place(&session, 1, 0), place(&session, 1, 5));
    assert_eq!(
        session.dispatch(EditorCommand::RejectChange(theirs)),
        Err(EditRefusal::NotAllowed)
    );
    assert!(main_xml(&session).contains("w:pPrChange"));
    session.set_editing_access(EditingAccess::Edit);
    run(&mut session, EditorCommand::RejectChange(own));
    assert!(!main_xml(&session).contains("w:tblPrChange"));
    assert_eq!(text(&session), "Cell\nHello world");
}
