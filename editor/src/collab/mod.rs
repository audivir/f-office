//! The editor's document in a live room. The source host of the document's session
//! ([`SessionHost`]) is the layout host alone for a document that one person edits, and the room
//! client of the shared document around the layout host ([`CollabHost`]) for a document in a
//! live room. In a room each edit of the person goes into the shared document, the updates of
//! the other copies reach the source as transactions outside the session's history, which the
//! layout engine lays out as they commit, so that only the paragraphs that they change are
//! laid out again, and an undo takes back only the person's own edits.

use std::sync::Arc;

use f_office::transaction::{ChangeSet, Commit, Edit, EditRange, HistoryMode, SourceDocument};
use f_office::{ArtPictures, EditableLayoutEngine, FontDatabase, IncrementalEditUpdate};
use f_office_docs::editor::{EditRefusal, LayoutHost, SourceHost};
use f_office_docs_collab::{CollabDoc, CollabError, CollabHost};

/// The source host of the editor's document: the layout host, alone or in a live room.
#[derive(Debug)]
pub enum SessionHost {
    /// A document that one person edits.
    Solo(Box<LayoutHost>),
    /// A document in a live room.
    Room(Box<CollabHost<LayoutHost>>),
}

impl SessionHost {
    /// The host of a document in a live room: the room client of `doc` around `host`, whose
    /// source is the first version of `doc` as it was read, and the commit that makes the
    /// source hold the current version of `doc`, if that differs ([`CollabHost::join`]).
    ///
    /// # Errors
    ///
    /// The source is not the first version of `doc`, or the engine refuses an edit that leads
    /// to the current version.
    pub fn join(host: LayoutHost, doc: CollabDoc) -> Result<(Self, Option<Commit>), CollabError> {
        let (room, commit) = CollabHost::join(host, doc)?;
        Ok((Self::Room(Box::new(room)), commit))
    }

    /// The layout host.
    #[must_use]
    pub fn layout(&self) -> &LayoutHost {
        match self {
            Self::Solo(host) => host,
            Self::Room(room) => room.host(),
        }
    }

    /// The layout host, for the layout's own work; a transaction made through it does not
    /// reach the live room.
    pub fn layout_mut(&mut self) -> &mut LayoutHost {
        match self {
            Self::Solo(host) => host,
            Self::Room(room) => room.host_mut(),
        }
    }

    /// The room client, when the document is in a live room.
    #[must_use]
    pub fn room(&self) -> Option<&CollabHost<LayoutHost>> {
        match self {
            Self::Solo(_) => None,
            Self::Room(room) => Some(room),
        }
    }

    /// The room client, when the document is in a live room.
    pub fn room_mut(&mut self) -> Option<&mut CollabHost<LayoutHost>> {
        match self {
            Self::Solo(_) => None,
            Self::Room(room) => Some(room),
        }
    }

    /// The layout engine ([`LayoutHost::engine`]).
    #[must_use]
    pub fn engine(&self) -> &EditableLayoutEngine {
        self.layout().engine()
    }

    /// The layout engine with its fonts and art pictures ([`LayoutHost::engine_mut`]).
    pub fn engine_mut(&mut self) -> (&mut EditableLayoutEngine, (&FontDatabase, &ArtPictures)) {
        self.layout_mut().engine_mut()
    }

    /// The fonts that the engine lays out with ([`LayoutHost::fonts`]).
    #[must_use]
    pub fn fonts(&self) -> &FontDatabase {
        self.layout().fonts()
    }

    /// The fonts that the engine lays out with, to add faces to ([`LayoutHost::fonts_mut`]).
    pub fn fonts_mut(&mut self) -> &mut FontDatabase {
        self.layout_mut().fonts_mut()
    }

    /// Takes the engine's updates of the pages ([`LayoutHost::take_updates`]).
    pub fn take_updates(&mut self) -> Vec<IncrementalEditUpdate> {
        self.layout_mut().take_updates()
    }

    /// Takes what the commits changed ([`LayoutHost::take_changes`]).
    pub fn take_changes(&mut self) -> Vec<Arc<ChangeSet>> {
        self.layout_mut().take_changes()
    }
}

impl SourceHost for SessionHost {
    type Failure = EditRefusal;

    fn source(&self) -> &SourceDocument {
        self.layout().source()
    }

    fn east_asian_family(&self, family: &str) -> Option<bool> {
        self.layout().east_asian_family(family)
    }

    fn apply(
        &mut self,
        edits: &[Edit],
        selection: Option<EditRange>,
        mode: HistoryMode,
    ) -> Result<Commit, EditRefusal> {
        match self {
            Self::Solo(host) => host.apply(edits, selection, mode).map_err(Into::into),
            Self::Room(room) => room.apply(edits, selection, mode).map_err(Into::into),
        }
    }

    fn undo(&mut self) -> Result<Option<Commit>, EditRefusal> {
        match self {
            Self::Solo(host) => host.undo().map_err(Into::into),
            Self::Room(room) => room.undo().map_err(Into::into),
        }
    }

    fn redo(&mut self) -> Result<Option<Commit>, EditRefusal> {
        match self {
            Self::Solo(host) => host.redo().map_err(Into::into),
            Self::Room(room) => room.redo().map_err(Into::into),
        }
    }

    fn compose(&mut self, edits: &[Edit]) -> Result<Commit, EditRefusal> {
        match self {
            Self::Solo(host) => host.compose(edits).map_err(Into::into),
            Self::Room(room) => room.compose(edits).map_err(Into::into),
        }
    }

    fn end_composition(&mut self) -> Result<Option<Commit>, EditRefusal> {
        match self {
            Self::Solo(host) => host.end_composition().map_err(Into::into),
            Self::Room(room) => room.end_composition().map_err(Into::into),
        }
    }

    fn set_revision_author(&mut self, author: Option<String>) {
        match self {
            Self::Solo(host) => host.set_revision_author(author),
            Self::Room(room) => room.set_revision_author(author),
        }
    }

    fn set_own_tracking(&mut self, on: bool) {
        match self {
            Self::Solo(host) => host.set_own_tracking(on),
            Self::Room(room) => room.set_own_tracking(on),
        }
    }

    fn can_undo(&self) -> bool {
        match self {
            Self::Solo(host) => host.can_undo(),
            Self::Room(room) => room.can_undo(),
        }
    }

    fn can_redo(&self) -> bool {
        match self {
            Self::Solo(host) => host.can_redo(),
            Self::Room(room) => room.can_redo(),
        }
    }
}
