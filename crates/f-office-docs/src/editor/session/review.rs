//! The review of a document: the switch of the editing mode, the acceptance and the rejection of
//! tracked changes, and the edits of comment threads, each as the person's access allows.

use f_office::transaction::{
    Affinity, CommentThread, Edit, EditPosition, EditRange, HistoryMode, TrackedChange,
};

use super::EditorSession;
use crate::editor::commands::{
    CommandOutcome, EditingAccess, EditingMode, EditorCommand, UiDialog,
};
use crate::editor::{EditRefusal, Selection, SourceHost};

/// Whether the commands of the review run `cmd`.
pub(super) const fn handles(cmd: &EditorCommand) -> bool {
    matches!(
        cmd,
        EditorCommand::SetEditingMode(_)
            | EditorCommand::AcceptChange(_)
            | EditorCommand::RejectChange(_)
            | EditorCommand::AddComment { .. }
            | EditorCommand::ReplyToComment { .. }
            | EditorCommand::ResolveComment { .. }
            | EditorCommand::DeleteComment(_)
            | EditorCommand::OpenCommentDraft
    )
}

impl<H: SourceHost> EditorSession<H> {
    pub(super) fn dispatch_review(
        &mut self,
        cmd: EditorCommand,
    ) -> Result<CommandOutcome, EditRefusal> {
        match cmd {
            EditorCommand::SetEditingMode(mode) => {
                if !self.editing_access.allows(mode) {
                    return Err(EditRefusal::NotAllowed);
                }
                self.switch_mode(mode);
                Ok(CommandOutcome::ViewUpdated)
            }
            EditorCommand::AcceptChange(range) => {
                if self.editing_access != EditingAccess::Edit {
                    return Err(EditRefusal::NotAllowed);
                }
                self.review(Edit::AcceptRevisions { range })
            }
            EditorCommand::RejectChange(range) => {
                if self.editing_access != EditingAccess::Edit && !self.all_own_changes(range) {
                    return Err(EditRefusal::NotAllowed);
                }
                self.review(Edit::RejectRevisions { range })
            }
            EditorCommand::AddComment { text, date } => {
                let range = self.comment_range()?;
                self.review(Edit::AddComment { range, text, date })
            }
            EditorCommand::ReplyToComment {
                comment,
                text,
                date,
            } => self.review(Edit::ReplyToComment {
                comment,
                text,
                date,
            }),
            EditorCommand::ResolveComment { comment, resolved } => {
                self.review(Edit::ResolveComment { comment, resolved })
            }
            EditorCommand::DeleteComment(comment) => {
                if self.editing_access != EditingAccess::Edit && !self.own_comment(&comment) {
                    return Err(EditRefusal::NotAllowed);
                }
                self.review(Edit::DeleteComment { comment })
            }
            EditorCommand::OpenCommentDraft => {
                let range = self.comment_range()?;
                self.document.selection = Selection::of(range);
                self.pending.clear();
                self.view_state.active_dialog = Some(UiDialog::CommentDraft);
                Ok(CommandOutcome::SelectionChanged)
            }
            _ => Ok(CommandOutcome::NoOp),
        }
    }

    /// Takes the editing mode `mode`: Suggesting tracks the person's own edits, and Viewing
    /// ends Format Painter, which would change the next selection.
    pub(super) fn switch_mode(&mut self, mode: EditingMode) {
        self.view_state.editing_mode = mode;
        self.document
            .host
            .set_own_tracking(mode == EditingMode::Suggesting);
        if mode == EditingMode::Viewing {
            self.view_state.paint_format_active = false;
        }
    }

    /// The comment threads of the current version, in the order of the comments part.
    #[must_use]
    pub fn comment_threads(&self) -> Vec<CommentThread> {
        self.source().comment_threads()
    }

    /// The tracked changes of the current version's body, in reading order.
    #[must_use]
    pub fn tracked_changes(&self) -> Vec<TrackedChange> {
        self.source().tracked_changes()
    }

    /// Runs the review edit `edit` as one new transaction, which keeps the selection where the
    /// transaction moves it.
    fn review(&mut self, edit: Edit) -> Result<CommandOutcome, EditRefusal> {
        self.commit(&[edit], HistoryMode::New)?;
        Ok(self.changed())
    }

    /// The text that a new comment marks: the selection, or the word at the caret, or the
    /// caret where no word touches it, as Word's New Comment marks it.
    fn comment_range(&self) -> Result<EditRange, EditRefusal> {
        let range = self.selection_range();
        if !super::is_empty(range) {
            return Ok(range);
        }
        let caret = self.document.selection.focus;
        let text = self.paragraph_text(caret.paragraph)?;
        let (left, right) = crate::editor::words::word_sides(&text, caret.offset);
        if !left && !right {
            return Ok(range);
        }
        let word = crate::editor::words::word_at(&text, caret.offset);
        Ok(EditRange::new(
            EditPosition::new(caret.paragraph, word.start, Affinity::After),
            EditPosition::new(caret.paragraph, word.end, Affinity::Before),
        ))
    }

    /// Whether the person wrote every tracked change that `range` meets.
    fn all_own_changes(&self, range: EditRange) -> bool {
        let Some(author) = self.source().revision_author() else {
            return false;
        };
        let source = self.source();
        source
            .tracked_changes()
            .iter()
            .filter(|change| {
                source.order(change.range.start, range.end).is_le()
                    && source.order(range.start, change.range.end).is_le()
            })
            .all(|change| change.author == author)
    }

    /// Whether the person wrote the comment `comment`.
    fn own_comment(&self, comment: &str) -> bool {
        let Some(author) = self.source().revision_author() else {
            return false;
        };
        self.source().comment_threads().iter().any(|thread| {
            std::iter::once(&thread.comment)
                .chain(&thread.replies)
                .any(|found| found.id == comment && found.author == author)
        })
    }
}
