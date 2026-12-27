//! The edit session of one document and its layout: an [`EditorSession`] whose source the
//! incremental [`EditableLayoutEngine`] owns ([`LayoutHost`]), so that the engine lays out each
//! transaction, undo and redo of the session as it commits. In a live room the layout host sits
//! in the room client of the room's shared document ([`SessionHost`]), and the other copies'
//! updates reach the source as transactions that the engine lays out the same way.
//!
//! F-Office owns 100% of document editing (`f-office-docs::editor` on the document's source),
//! layout (`f-office-docx`), and page pixels (`f-office-raster`). The session draws no page: the
//! viewport ([`crate::viewport::Viewport`]) takes the pages and the text that each layout
//! changed, and draws the pages that the viewer core asks for.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use f_office::transaction::{
    Affinity, BlockChange, ChangeSet, Commit, EditPosition, EditRange, Fragment, NodeKey, VersionId,
};
use f_office::{Address, Document, MarkupMode, OutlineEntry, Page, TextBlock, TextBlockKind};
use f_office_docs::editor::{LayoutHost, Selection};
use f_office_docs_collab::{CollabDoc, CollabError};
use f_office_docx::blank::{BlankDocument, PageSize};
use f_office_docx::{
    ArtPictures, DirtyPage, EditableLayoutEngine, IncrementalEditUpdate, Options, ReflowReason,
    ShownMap, StoryKey, StoryParagraph, TextLine, TextStory,
};
use f_office_fonts::FontDb;
use f_office_opc::{Limits, write_new_package};
use f_office_raster::Pixmap;
use f_office_units::Length;
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use smallvec::smallvec;
use web_time::Instant;

use crate::collab::SessionHost;
use crate::contract::{
    CommandOutcome, EditRefusal, EditingAccess, EditorCommand, EditorSession, SelectionFormat,
    SourceDocument, StoryOffset, TextPlace, TextRange,
};
use crate::export::PdfExportJob;
use crate::flat_text::FlatText;
use crate::perf::EditTiming;
use crate::work::{self, Counter};

/// The time that one idle slice of the tail reflow may take: it lays out a page at a time, at
/// least one page, and another only while the time spent and the time of the last page fit in
/// it, so that an input or a frame that comes during a slice waits for it at most.
pub const TAIL_SLICE_BUDGET: Duration = Duration::from_millis(6);

/// What the layouts of the document changed on one page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageChange {
    /// Only the changed band: the rows from `top` to `bottom` down from the page's top.
    Band { top: Length, bottom: Length },
    /// The whole page.
    Whole,
}

impl PageChange {
    /// The change of `dirty`, a page that a layout changed.
    fn of(dirty: &DirtyPage) -> Self {
        dirty
            .strip
            .map_or(Self::Whole, |(top, bottom)| Self::Band { top, bottom })
    }

    /// This change and `later` together: the band that holds both bands, or else the whole
    /// page.
    #[must_use]
    pub fn and(self, later: Self) -> Self {
        match (self, later) {
            (
                Self::Band { top, bottom },
                Self::Band {
                    top: later_top,
                    bottom: later_bottom,
                },
            ) => Self::Band {
                top: top.min(later_top),
                bottom: bottom.max(later_bottom),
            },
            _ => Self::Whole,
        }
    }
}

/// What the layouts since the viewport last took them changed in running story text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorySync {
    /// One splice of the paragraphs of the body's story text: the layout's paragraphs `taken`
    /// take the place of the `removed` paragraphs that the viewer holds from `taken.start`.
    /// Every paragraph whose text the layouts changed lies among them, and a change of the
    /// number of paragraphs is one of the paragraphs of the body's top level, so that the
    /// paragraphs of the top level after them move by it. The layouts may also have changed the
    /// text of paragraphs on their changed pages, such as a field that shows a page number.
    BodySplice { taken: Range<usize>, removed: usize },
    /// Full refresh of all running stories.
    Full,
    /// No running story's text changed, only the layout of pages, as after a layout that laid
    /// out no body block.
    Unchanged,
}

impl StorySync {
    /// This change and a `later` one together, in the numbering of the paragraphs after the
    /// later one: two splices make one when the later one keeps the number of paragraphs, from
    /// the first paragraph that either took through the last; otherwise the whole stories.
    fn and(self, later: Self) -> Self {
        match (self, later) {
            (Self::Unchanged, later) => later,
            (earlier, Self::Unchanged) => earlier,
            (
                Self::BodySplice { taken, removed },
                Self::BodySplice {
                    taken: next,
                    removed: count,
                },
            ) if next.len() == count => {
                let union = taken.start.min(next.start)..taken.end.max(next.end);
                // The later splice changed no count: the union holds as many more paragraphs of
                // the viewer as it holds more of the layout than the earlier splice took.
                let removed = (union.len() - taken.len()) + removed;
                Self::BodySplice {
                    taken: union,
                    removed,
                }
            }
            _ => Self::Full,
        }
    }
}

/// What the editor keeps of the story text of the body of the last layout, by which it maps the
/// places of the pages' text to positions of the document's source and back.
#[derive(Debug, Default)]
struct BodyText {
    /// For each paragraph of the source that a paragraph of the text shows, that paragraph's
    /// index in the text.
    places: HashMap<NodeKey, usize>,
    /// For the address of each paragraph of the text, its index in the text.
    by_address: HashMap<Address, usize>,
    /// The number of the paragraphs of the text.
    paragraphs: usize,
    /// The number of the paragraphs at the body's top level, outside its tables, which the text
    /// shows or not.
    top_paragraphs: usize,
}

impl BodyText {
    /// The body text of the layout of `engine`.
    fn of(engine: &EditableLayoutEngine) -> Self {
        work::count(Counter::BodyTextsBuilt, 1);
        let heads = engine
            .text_map()
            .story_heads_in(TextStory::Body, 0..usize::MAX);
        let source = engine.source();
        let mut text = Self {
            paragraphs: heads.len(),
            top_paragraphs: engine.top_paragraph_count(),
            ..Self::default()
        };
        for (index, head) in heads.iter().enumerate() {
            if let Some(key) = source.source_paragraph(head) {
                text.places.insert(key, index);
            }
            if let Some(address) = &head.address {
                text.by_address.insert(address.clone(), index);
            }
        }
        text
    }

    /// Incrementally refreshes `range` of body paragraphs (and updates total counts) after a tail
    /// reflow slice, avoiding scanning the whole document's text map on every idle slice.
    fn update_range(
        &mut self,
        engine: &EditableLayoutEngine,
        range: Range<usize>,
        total_paragraphs: usize,
        top_paragraphs: usize,
    ) {
        work::count(Counter::BodyTextsBuilt, 1);
        self.paragraphs = total_paragraphs;
        self.top_paragraphs = top_paragraphs;
        if range.is_empty() {
            return;
        }
        let heads = engine
            .text_map()
            .story_heads_in(TextStory::Body, range.clone());
        let source = engine.source();
        for (offset, head) in heads.iter().enumerate() {
            let index = range.start + offset;
            if let Some(key) = source.source_paragraph(head) {
                self.places.insert(key, index);
            }
            if let Some(address) = &head.address {
                self.by_address.insert(address.clone(), index);
            }
        }
    }
}

/// The body blocks that one layout laid out again, as the text blocks of the body give them.
#[derive(Debug, Default)]
struct LaidOut {
    /// The addresses of their paragraphs, those of the cells of their tables among them, in
    /// reading order.
    addresses: Vec<Address>,
    /// Whether one of their paragraphs is a heading of the outline: it has an outline level or
    /// the body's table of contents lists it.
    holds_heading: bool,
}

impl LaidOut {
    /// The blocks `laid_out` of the body of `engine`, reading only the laid-out slice.
    fn of_engine(engine: &EditableLayoutEngine, laid_out: &Range<usize>) -> Self {
        let mut out = Self::default();
        if laid_out.is_empty() {
            return out;
        }
        for text_block in engine.text_blocks_in(laid_out.clone()) {
            if matches!(text_block.kind, TextBlockKind::Paragraph { .. }) {
                out.addresses.push(text_block.address);
                out.holds_heading |=
                    text_block.outline_level.is_some() || text_block.toc_level.is_some();
            }
        }
        out
    }
}

/// Interactive document session: an [`EditorSession`] on the source of the incremental
/// [`EditableLayoutEngine`] that lays out its document.
pub struct DocSession {
    session: EditorSession<SessionHost>,
    last_update: Option<IncrementalEditUpdate>,
    /// The pages that the layouts since the viewport last took them changed, with what they
    /// changed on each; none when no layout ran since.
    changed_pages: Option<BTreeMap<usize, PageChange>>,
    /// Accumulated running-story sync scope since the viewport last synced.
    pending_story_sync: Option<StorySync>,
    /// The headings of the outline, kept in step with the layouts.
    outline: Vec<OutlineEntry>,
    /// Whether the heading outline changed since the viewport last synced.
    outline_dirty: bool,
    /// Whether paragraphs waited for their layout after a layout since the outline was last
    /// built: meanwhile the outline keeps the pages of its headings, since a heading among the
    /// paragraphs that wait lies on no page, and it is built again once none waits.
    outline_waits: bool,
    /// Whether the laid-out document contains footnotes or endnotes.
    has_notes: bool,
    /// Why the engine could not lay out the last transaction of a command, which the session
    /// then refused, until a later transaction is laid out.
    layout_error: Option<String>,
    /// The body's story text of the last layout, as the session maps by it.
    body_text: BodyText,
    /// The body's text as one string of the current version of the source, which the
    /// platform's text input and the page's tests read.
    flat: Arc<FlatText>,
    pub last_layout_ms: f64,
    pub font_face_count: usize,
    /// How long the last writing of the document's file took, in milliseconds.
    last_serialize_ms: Cell<Option<f64>>,
    /// Why the document stopped following the live room's shared document, after which it must
    /// join the room again.
    room_failure: Option<String>,
}

impl DocSession {
    /// Default multi-paragraph sample content covering Latin and Japanese text.
    pub fn sample_paragraphs() -> Vec<String> {
        vec![
            "F-Office GPUI Phase 0 Feasibility Spike".to_owned(),
            "This page is laid out by f-office-docx and rasterized by f-office-raster into a GPUI RenderImage GPU texture.".to_owned(),
            "Click or drag across any line to test TextMap hit-testing, blinking caret, and EntityInputHandler typing.".to_owned(),
            "日本語入力テスト: F-Office GPUI エディタ".to_owned(),
        ]
    }

    /// Creates a new document session with caller-supplied fonts (never baked into the binary).
    pub fn new(fonts: FontDb, font_face_count: usize, paragraphs: Vec<String>) -> Result<Self> {
        let bytes = build_sample_docx(&paragraphs)?;
        Self::open_docx_bytes(fonts, font_face_count, &bytes, None)
    }

    /// Lays out the `.docx` file `bytes` and opens an [`EditorSession`] on the source of its
    /// layout, which keeps every part and node that no edit touches. With `first_shown_page`,
    /// the last page that the viewport shows first, the layout opens in steps where the document
    /// allows it (a **progressive open**): it lays out the pages through the page after it, and
    /// the paragraphs after them wait, on no page and out of the pages' text, for the idle slices
    /// of the view ([`Self::step_tail_reflow`]), which add their pages; the outline waits for
    /// them. Without it, the layout lays out the whole document. Every page counts as changed,
    /// for the viewport that takes them first.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be laid out, its source cannot be read, or its body
    /// holds no paragraph.
    pub fn open_docx_bytes(
        fonts: FontDb,
        font_face_count: usize,
        bytes: &[u8],
        first_shown_page: Option<usize>,
    ) -> Result<Self> {
        Self::open(fonts, font_face_count, bytes, first_shown_page, None)
    }

    /// Opens the document of a live room from `state`, an update or a snapshot of the room's
    /// shared document that holds all of it: lays out the document's first version as
    /// [`Self::open_docx_bytes`] does, joins the shared document ([`SessionHost::join`]), and
    /// lays out the edits that lead to its current version. From then on each edit of the
    /// session goes into the shared document, which [`Self::take_room_update`] hands over, and
    /// [`Self::apply_room_update`] takes the updates of the other copies.
    ///
    /// # Errors
    ///
    /// Returns an error when `state` is no shared document, its first version cannot be laid
    /// out, or the engine refuses an edit that leads to its current version.
    pub fn open_room(
        fonts: FontDb,
        font_face_count: usize,
        state: &[u8],
        first_shown_page: Option<usize>,
    ) -> Result<Self> {
        let room = CollabDoc::load(state)
            .map_err(|err| anyhow!("the room's document cannot be read: {err}"))?;
        let base = room
            .base_docx()
            .map_err(|err| anyhow!("the room's document holds no file: {err}"))?;
        Self::open(fonts, font_face_count, &base, first_shown_page, Some(room))
    }

    /// Lays out the `.docx` file `bytes` and opens an [`EditorSession`] on its source, alone or,
    /// with `room`, in the live room of the shared document `room`, whose first version `bytes`
    /// is.
    fn open(
        fonts: FontDb,
        font_face_count: usize,
        bytes: &[u8],
        first_shown_page: Option<usize>,
        room: Option<CollabDoc>,
    ) -> Result<Self> {
        let t0 = Instant::now();
        let mut options = editing_options();
        mark_loaded_fonts_installed(&fonts, &mut options.configuration);
        let art = ArtPictures::default();
        let engine =
            EditableLayoutEngine::open_bytes(bytes, options, (&fonts, &art), first_shown_page)
                .map_err(|err| anyhow!("f-office-docx initial layout failed: {err}"))?;
        let layout = LayoutHost::new(engine, fonts, art);
        let host = match room {
            None => SessionHost::Solo(Box::new(layout)),
            Some(room) => {
                let (mut host, _) = SessionHost::join(layout, room)
                    .map_err(|err| anyhow!("the room's document cannot be opened: {err}"))?;
                // The opening counts every page as changed, and the text as new.
                host.take_updates();
                host.take_changes();
                host
            }
        };
        let session = EditorSession::new(host, bytes.to_vec())
            .map_err(|err| anyhow!("the document cannot be edited: {err}"))?;
        let engine = session.host().engine();
        let total_pages = engine.pages().len();
        let has_notes = engine.text_map().has_story(TextStory::Footnotes)
            || engine.text_map().has_story(TextStory::Endnotes);
        let body_text = BodyText::of(engine);
        let blocks = engine.text_blocks();
        let outline = build_outline(engine, &blocks, &body_text);
        let flat = Arc::new(FlatText::of(session.source()));
        let outline_waits = engine.has_pending_tail_reflow();
        let opening = IncrementalEditUpdate {
            dirty_pages: (0..total_pages)
                .map(|page| DirtyPage { page, strip: None })
                .collect(),
            fast_path: false,
            reflowed_pages: total_pages,
            converged_early: false,
            deferred_fields_dirty: false,
            total_pages,
            laid_out_blocks: 0..engine.body_block_count(),
            fast_path_bailout: None,
            reflow_reason: Some(ReflowReason::Document),
            converged_after_pages: None,
        };
        let mut doc = Self {
            session,
            last_update: None,
            changed_pages: None,
            pending_story_sync: Some(StorySync::Full),
            outline,
            outline_dirty: true,
            outline_waits,
            has_notes,
            layout_error: None,
            body_text,
            flat,
            last_layout_ms: t0.elapsed().as_secs_f64() * 1000.0,
            font_face_count,
            last_serialize_ms: Cell::new(None),
            room_failure: None,
        };
        doc.record_changes(&opening);
        doc.last_update = Some(opening);
        Ok(doc)
    }

    /// The current version of the document's source.
    #[must_use]
    pub fn source(&self) -> &SourceDocument {
        self.session.source()
    }

    /// The pages, in order, that the layouts since the last call changed, with what they
    /// changed on each, which the viewport takes to show them; none when no layout ran since.
    /// Every page counts as changed whole after the opening.
    pub fn take_changed_pages(&mut self) -> Option<Vec<(usize, PageChange)>> {
        self.changed_pages
            .take()
            .map(|pages| pages.into_iter().collect())
    }

    /// Takes the accumulated running-story sync scope since the viewport last synced.
    pub fn take_story_sync(&mut self) -> StorySync {
        self.pending_story_sync.take().unwrap_or(StorySync::Full)
    }

    /// Returns whether the heading outline may have changed since the viewport last synced and
    /// clears the dirty flag.
    pub fn take_outline_dirty(&mut self) -> bool {
        std::mem::replace(&mut self.outline_dirty, false)
    }

    /// Whether `story` has any laid-out lines in the engine's text map.
    #[must_use]
    pub fn has_story(&self, story: TextStory) -> bool {
        self.session.host().engine().text_map().has_story(story)
    }

    /// The number of the paragraphs of `story`, and the indices of its paragraphs from the first
    /// through the last that has a line on one of `pages`; none when no line of the story lies
    /// on them.
    #[must_use]
    pub fn story_paragraphs_on(
        &self,
        story: TextStory,
        pages: &[usize],
    ) -> (usize, Option<Range<usize>>) {
        self.session
            .host()
            .engine()
            .text_map()
            .story_paragraphs_on(story, pages)
    }

    /// The paragraphs of `story` at the indices `range`, each whole.
    #[must_use]
    pub fn story_paragraphs_in(
        &self,
        story: TextStory,
        range: Range<usize>,
    ) -> Vec<StoryParagraph> {
        self.session
            .host()
            .engine()
            .text_map()
            .story_paragraphs_in(story, range)
    }

    /// Whether the laid-out document holds footnotes or endnotes.
    #[must_use]
    pub const fn has_notes(&self) -> bool {
        self.has_notes
    }

    /// First laid-out 0-based page index of paragraph `paragraph` in `story`, if any.
    #[must_use]
    pub fn first_page_of_paragraph(&self, story: TextStory, paragraph: usize) -> Option<usize> {
        self.session
            .host()
            .engine()
            .text_map()
            .story_first_pages(story, &[paragraph])
            .pop()
            .flatten()
            .map(|(page, _)| page)
    }

    /// Why the engine could not lay out the last transaction of a command, which the session
    /// then refused, until a later transaction is laid out; the pages show the version before
    /// that transaction.
    #[must_use]
    pub fn layout_error(&self) -> Option<&str> {
        self.layout_error.as_deref()
    }

    /// Laid-out display-list [`Page`] at 0-based `idx` from [`EditableLayoutEngine`].
    pub fn engine_page(&self, idx: usize) -> Option<&Page> {
        self.session.host().engine().pages().get(idx)
    }

    /// Number of laid-out pages currently held by [`EditableLayoutEngine`].
    pub fn layout_pages_count(&self) -> usize {
        self.session.host().engine().pages().len()
    }

    /// Effective font database (caller fonts merged with any document-embedded fonts).
    pub fn fonts(&self) -> &FontDb {
        self.session.host().engine().fonts()
    }

    /// The headings of the outline, as `f_office::Document::outline` gives them, in the shape
    /// that `f_office_docs::Viewer::new` and `Viewer::sync_pages` take. While paragraphs wait for
    /// their layout ([`Self::pending_tail_page`]), it gives the pages of the headings before the
    /// edits that made them wait.
    pub fn outline(&self) -> Vec<OutlineEntry> {
        self.outline.clone()
    }

    /// Summary of the most recent incremental layout update (fast path vs checkpoint reflow).
    pub fn last_update(&self) -> Option<&IncrementalEditUpdate> {
        self.last_update.as_ref()
    }

    /// The timing of the last layout of the document, after a command or the opening.
    #[must_use]
    pub fn edit_timing(&self) -> Option<EditTiming> {
        let update = self.last_update.as_ref()?;
        Some(EditTiming {
            layout_ms: self.last_layout_ms,
            fast_path: update.fast_path,
            fast_path_bailout: update.fast_path_bailout,
            reflow_reason: update.reflow_reason,
            converged_after_pages: update.converged_after_pages,
            reflowed_pages: update.reflowed_pages,
            changed_pages: update.dirty_pages.len(),
            total_pages: update.total_pages,
        })
    }

    /// How long the last writing of the document's file took, in milliseconds; none before the
    /// first.
    #[must_use]
    pub fn last_serialize_ms(&self) -> Option<f64> {
        self.last_serialize_ms.get()
    }

    /// The editor session.
    pub const fn session(&self) -> &EditorSession<SessionHost> {
        &self.session
    }

    /// Sets what the person may do in the document, which limits the editing modes, and moves
    /// the mode into that limit ([`EditorSession::set_editing_access`]).
    pub fn set_editing_access(&mut self, access: EditingAccess) {
        self.session.set_editing_access(access);
    }

    /// Sets the name that the person's comments and tracked changes carry, none for no name
    /// ([`EditorSession::set_revision_author`]).
    pub fn set_revision_author(&mut self, author: Option<String>) {
        self.session.set_revision_author(author);
    }

    /// The place of the pages' text that shows `position` of the document's source, in the
    /// story text of the body of the last layout; none for a position of a paragraph that the
    /// text does not show.
    #[must_use]
    pub fn text_place_of(&self, position: EditPosition) -> Option<TextPlace> {
        let paragraph = self.body_paragraph_of(position.paragraph)?;
        place_in(paragraph, &self.paragraph_map(paragraph)?, position)
    }

    /// The ranges of the pages' text that show `ranges` of the document's source, in their
    /// order, each as [`Self::text_range_of`] gives it: none for a range that the text does not
    /// show. One map of each paragraph serves every end of the ranges in it.
    #[must_use]
    pub fn text_ranges_of(&self, ranges: &[EditRange]) -> Vec<Option<TextRange>> {
        let mut maps: HashMap<usize, Option<ShownMap>> = HashMap::new();
        let mut place = |position: EditPosition| {
            let paragraph = self.body_paragraph_of(position.paragraph)?;
            let map = maps
                .entry(paragraph)
                .or_insert_with(|| self.paragraph_map(paragraph))
                .as_ref()?;
            place_in(paragraph, map, position)
        };
        ranges
            .iter()
            .map(|range| TextRange::between(place(range.start)?, place(range.end)?))
            .collect()
    }

    /// The index in the body's story text of the last layout of the paragraph that shows the
    /// source's paragraph `paragraph`; none for a paragraph that the text does not show.
    #[must_use]
    pub fn body_paragraph_of(&self, paragraph: NodeKey) -> Option<usize> {
        self.body_text.places.get(&paragraph).copied()
    }

    /// The map between the text of the source's paragraph that the paragraph `index` of the
    /// body's story text shows and the text that the pages show of it.
    fn paragraph_map(&self, index: usize) -> Option<ShownMap> {
        let shown = self.shown_paragraph(index)?;
        work::count(Counter::ParagraphMapsBuilt, 1);
        self.source().shown_map(&shown.head, &shown.text)
    }

    /// The position of the document's source that `place` of the pages' text shows; none for a
    /// place of a story other than the body, or of a paragraph that the source does not hold,
    /// such as one that F-Office made itself.
    #[must_use]
    pub fn edit_position_of(&self, place: TextPlace) -> Option<EditPosition> {
        if place.story != TextStory::Body {
            return None;
        }
        let map = self.paragraph_map(place.at.paragraph)?;
        let affinity = if place.line_end {
            Affinity::Before
        } else {
            Affinity::After
        };
        Some(map.edit_position(place.at.offset, affinity))
    }

    /// The range of the pages' text that shows `range` of the document's source.
    #[must_use]
    pub fn text_range_of(&self, range: EditRange) -> Option<TextRange> {
        TextRange::between(
            self.text_place_of(range.start)?,
            self.text_place_of(range.end)?,
        )
    }

    /// The range of the pages' text that the input method's composition shows.
    #[must_use]
    pub fn ime_text_range(&self) -> Option<TextRange> {
        self.text_range_of(self.session.ime_composition()?.range)
    }

    /// The paragraph `index` of the body's story text, whole.
    fn shown_paragraph(&self, index: usize) -> Option<StoryParagraph> {
        self.story_paragraphs_in(TextStory::Body, index..index + 1)
            .pop()
    }

    /// Resolved [`SelectionFormat`] at the current caret or selection.
    pub fn selection_format(&self) -> SelectionFormat {
        self.session.selection_format()
    }

    /// Dispatches a typed [`EditorCommand`] through the [`EditorSession`], whose transactions the
    /// engine lays out as they commit, then lays out the paragraphs that wait through the
    /// selection when the view scrolls to its focus ([`EditorSession::focus_scroll`]). A
    /// transaction that the engine cannot lay out changes nothing: the session
    /// refuses the command, and [`Self::layout_error`] says why.
    pub fn dispatch(
        &mut self,
        cmd: EditorCommand,
    ) -> std::result::Result<CommandOutcome, EditRefusal> {
        let t0 = Instant::now();
        let before = self.source().version();
        let taken = self.session.dispatch(cmd);
        // A font that waited for its face through a composition goes to its text after it.
        let gave = self.session.give_waiting_fonts();
        self.take_session_layout(before, t0);
        for refusal in [taken.as_ref().err(), gave.as_ref().err()] {
            if let Some(EditRefusal::Host(reason)) = refusal {
                self.layout_error = Some(reason.clone());
            }
        }
        let outcome = taken?;
        if self.session.focus_scroll() {
            self.lay_out_selection();
        }
        Ok(outcome)
    }

    /// Whether the document is in a live room.
    #[must_use]
    pub fn in_room(&self) -> bool {
        self.session.host().room().is_some()
    }

    /// What the document's copy of the live room's shared document holds, as a state vector:
    /// that of an empty document when the document is in no room.
    #[must_use]
    pub fn room_state_vector(&self) -> Vec<u8> {
        self.session
            .host()
            .room()
            .map_or_else(CollabDoc::empty_state_vector, |room| {
                room.doc().export_state_vector()
            })
    }

    /// Whether the session made operations in the live room that it has not handed over
    /// ([`Self::take_room_update`]).
    #[must_use]
    pub fn room_update_waits(&self) -> bool {
        self.session
            .host()
            .room()
            .is_some_and(|room| room.doc().has_new_operations())
    }

    /// The session's operations in the live room since the last take, as one update for the
    /// room: the person's edits, undos and redos; none when it made none, or when the document
    /// is in no room.
    ///
    /// # Errors
    ///
    /// Returns an error when the document no longer follows the shared document and must join
    /// the room again, or the shared document cannot write the update.
    pub fn take_room_update(&mut self) -> Result<Option<Vec<u8>>> {
        self.check_room()?;
        let Some(room) = self.session.host_mut().room_mut() else {
            return Ok(None);
        };
        room.take_update()
            .map_err(|err| anyhow!("the room's update cannot be written: {err}"))
    }

    /// Takes the update `update` of another copy of the live room into the document: the
    /// engine lays out the paragraphs that it changes, the session's places and its selection
    /// stay at their text, and the session's undo history keeps only the person's own steps.
    /// An update that comes while the input method composes waits for the composition's end.
    /// Gives whether the document changed.
    ///
    /// # Errors
    ///
    /// Returns an error when the document is in no live room, `update` is no update of its
    /// shared document, or the document no longer follows the shared document and must join
    /// the room again.
    pub fn apply_room_update(&mut self, update: &[u8]) -> Result<bool> {
        self.check_room()?;
        let t0 = Instant::now();
        let before = self.source().version();
        let room = self
            .session
            .host_mut()
            .room_mut()
            .context("the document is in no live room")?;
        let taken = room.apply_update(update);
        let Some(commit) = self.room_step(taken)? else {
            return Ok(false);
        };
        self.session.follow_host_commit(&commit);
        self.take_session_layout(before, t0);
        Ok(true)
    }

    /// The **shared position** of `position` in the live room's shared document
    /// ([`f_office_docs_collab::CollabHost::encode_position`]): the bytes that name the
    /// character beside the place in every copy, the one before it for a place on the side
    /// before it and else the one after it, so that text that others type at the place goes on
    /// the place's other side, as it does in the document's own session. None when the document
    /// is in no room, no longer follows the room's shared document, or the place is in a
    /// paragraph that the shared document does not hold.
    #[must_use]
    pub fn encode_position(&self, position: EditPosition) -> Option<Vec<u8>> {
        if self.room_failure.is_some() {
            return None;
        }
        self.session.host().room()?.encode_position(position).ok()
    }

    /// The position of the document's source that the shared position `shared` names now
    /// ([`f_office_docs_collab::CollabHost::resolve_position`]), the place of its character
    /// when that is deleted. None when the document is in no room or no longer follows the
    /// room's shared document, when `shared` is no shared position, and when the document's copy
    /// does not hold its character, as before the update that wrote it came.
    #[must_use]
    pub fn resolve_position(&self, shared: &[u8]) -> Option<EditPosition> {
        if self.room_failure.is_some() {
            return None;
        }
        self.session
            .host()
            .room()?
            .resolve_position(shared)
            .ok()
            .flatten()
    }

    /// Fails when the document no longer follows the live room's shared document.
    fn check_room(&self) -> Result<()> {
        match &self.room_failure {
            Some(reason) => Err(anyhow!(
                "the document must join the room again, since {reason}"
            )),
            None => Ok(()),
        }
    }

    /// The commit of a step of the room client, `taken`. A failure after the shared document
    /// took an update leaves the source behind it, so that the document must join the room
    /// again; bytes that are no update change nothing.
    fn room_step(&mut self, taken: Result<Option<Commit>, CollabError>) -> Result<Option<Commit>> {
        taken.map_err(|err| {
            if err != CollabError::Malformed {
                self.room_failure = Some(err.to_string());
            }
            anyhow!("the room's update cannot be taken: {err}")
        })
    }

    /// Makes the source hold the updates of the live room that waited for the end of a
    /// composition, once the input method composes no more ([`f_office_docs_collab::CollabHost::release_held`]).
    fn release_room_updates(&mut self) {
        let Some(room) = self.session.host_mut().room_mut() else {
            return;
        };
        if !room.holds_updates() {
            return;
        }
        let released = room.release_held();
        match self.room_step(released) {
            Ok(Some(commit)) => self.session.follow_host_commit(&commit),
            Ok(None) => {}
            Err(err) => self.layout_error = Some(format!("{err:#}")),
        }
    }

    /// Takes the layout of the transactions that the session committed since the version
    /// `before`, which the engine laid out as they committed, from the time `t0` on, with the
    /// updates of the live room that waited for the end of a composition.
    fn take_session_layout(&mut self, before: VersionId, t0: Instant) {
        self.release_room_updates();
        let updates = self.session.host_mut().take_updates();
        let changes = self.session.host_mut().take_changes();
        if let Some(flat) = self.flat.followed(before, self.session.source(), &changes) {
            self.flat = Arc::new(flat);
        }
        if !updates.is_empty() {
            self.last_layout_ms = t0.elapsed().as_secs_f64() * 1000.0;
            self.layout_error = None;
            // The first update reads the text after every commit of the command, so it takes
            // what they all changed.
            for (index, update) in updates.into_iter().enumerate() {
                let changed: &[Arc<ChangeSet>] = if index == 0 { &changes } else { &[] };
                self.take_layout(update, true, changed);
            }
        }
    }

    /// Sets the last page that the viewport shows, so that the layout after an edit lays out the
    /// pages through the page after it at once, and the paragraphs after them wait for
    /// [`Self::step_tail_reflow`] or [`Self::reflow_through_page`].
    pub fn set_viewport_horizon(&mut self, last_visible_page: Option<usize>) {
        let (engine, _) = self.session.host_mut().engine_mut();
        engine.set_viewport_horizon(last_visible_page);
    }

    /// The first page whose layout waits, if any: the pages from it on show the layout from
    /// before the edits of the paragraphs that wait.
    #[must_use]
    pub fn pending_tail_page(&self) -> Option<usize> {
        self.session.host().engine().pending_tail_page()
    }

    /// Whether pages wait for their headers and footers to show the page number and the page
    /// count that they now have, after a layout that added, removed or moved pages; the idle
    /// slices ([`Self::step_tail_reflow`]) lay them out again once no paragraph waits.
    #[must_use]
    pub fn has_stale_page_stamps(&self) -> bool {
        self.session.host().engine().has_stale_page_stamps()
    }

    /// Whether the layout of pages waits: paragraphs that wait ([`Self::pending_tail_page`]), or
    /// pages whose headers and footers wait for their page number and page count
    /// ([`Self::has_stale_page_stamps`]), which the idle slices lay out.
    #[must_use]
    pub fn layout_waits(&self) -> bool {
        self.pending_tail_page().is_some() || self.has_stale_page_stamps()
    }

    /// Lays out the paragraphs that wait, and once none waits the pages whose headers and
    /// footers wait for their page number and page count, a page at a time for at most
    /// `budget`: at least one page, and another only while the time spent and the time of the
    /// last page fit in `budget`, such as [`TAIL_SLICE_BUDGET`] for an idle slice. It takes
    /// the body text and the outline of the pages once, after the last page.
    /// Returns how many pages it laid out, 0 when nothing waits. The pages that it changed wait
    /// for the viewport; the timing of the last edit stays.
    pub fn step_tail_reflow(&mut self, budget: Duration) -> usize {
        let start = Instant::now();
        let mut pages = 0;
        let mut laid: Option<(Range<usize>, bool)> = None;
        let mut dirty_pages = Vec::new();
        loop {
            let page_start = Instant::now();
            let (engine, resources) = self.session.host_mut().engine_mut();
            let Some(update) = engine.step_tail_reflow(1, resources) else {
                break;
            };
            pages += update.reflowed_pages.max(1);
            dirty_pages.extend(update.dirty_pages.iter().map(|dirty| dirty.page));
            self.record_changes(&update);
            laid = Some(match laid {
                Some((blocks, fast_path)) => (
                    blocks_of_both(blocks, &update.laid_out_blocks),
                    fast_path && update.fast_path,
                ),
                None => (update.laid_out_blocks, update.fast_path),
            });
            if start.elapsed() + page_start.elapsed() > budget {
                break;
            }
        }
        if let Some((blocks, fast_path)) = laid {
            self.take_text(&blocks, fast_path, &[], Some(&dirty_pages));
        }
        pages
    }

    /// Lays out the paragraphs that wait until every page through `page` shows the document,
    /// as before the viewport shows a page past those whose layout is done, and returns whether
    /// it laid out any.
    pub fn reflow_through_page(&mut self, page: usize) -> bool {
        let (engine, resources) = self.session.host_mut().engine_mut();
        let Some(update) = engine.reflow_through_page(page, resources) else {
            return false;
        };
        self.take_layout(update, false, &[]);
        true
    }

    /// Lays out the paragraphs that wait through the body blocks of the selection's ends, so
    /// that the caret and the selection lie on pages that show the document, as after a jump of
    /// the caret to the document's end.
    fn lay_out_selection(&mut self) {
        let selection = self.session.selection();
        let (engine, resources) = self.session.host_mut().engine_mut();
        if !engine.has_pending_tail_reflow() {
            return;
        }
        let last = [selection.anchor, selection.focus]
            .into_iter()
            .filter_map(|end| engine.body_block_of(end.paragraph))
            .max();
        if let Some(block) = last
            && let Some(update) = engine.reflow_through_block(block, resources)
        {
            self.take_layout(update, false, &[]);
        }
    }

    /// Flushes any deferred `NUMPAGES` / `PAGEREF` / `TOC` field updates (e.g., on idle or save),
    /// after it lays out the paragraphs that wait.
    pub fn flush_deferred_fields(&mut self) -> Result<()> {
        let t0 = Instant::now();
        let (engine, resources) = self.session.host_mut().engine_mut();
        if !engine.deferred_fields_dirty()
            && !engine.has_pending_tail_reflow()
            && !engine.has_stale_page_stamps()
        {
            return Ok(());
        }
        let update = engine
            .flush_deferred_fields(resources)
            .map_err(|err| anyhow!("deferred field flush failed: {err}"))?;
        self.last_layout_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.take_layout(update, true, &[]);
        Ok(())
    }

    /// Serializes the live [`EditorSession`] to a valid OOXML `.docx` package.
    pub fn build_docx_bytes(&self) -> Result<Vec<u8>> {
        let start = Instant::now();
        let bytes = self
            .session
            .to_docx_bytes()
            .map_err(|err| anyhow!("the document cannot be written: {err}"))?;
        self.last_serialize_ms
            .set(Some(start.elapsed().as_secs_f64() * 1000.0));
        Ok(bytes)
    }

    /// Writes the document as a PDF file, at once on this thread: the PDF export job of the
    /// session's committed revision ([`PdfExportJob`]), which lays out what the session writes,
    /// once, and writes its pages, with their links and the outline.
    ///
    /// # Errors
    ///
    /// Returns an error when the document cannot be written, laid out or written as a PDF.
    pub fn write_pdf(&self) -> Result<Vec<u8>> {
        Ok(PdfExportJob::capture(self)?.run().result?)
    }

    /// Writes the body text of the document as UTF-8 plain text, as the viewer's export does:
    /// paragraphs apart by an empty line and tables as rows of cells apart by tabs.
    ///
    /// # Errors
    ///
    /// Returns an error when the document cannot be written or laid out.
    pub fn write_text(&self) -> Result<Vec<u8>> {
        Ok(self.laid_out()?.to_plain_text().into_bytes())
    }

    /// Writes the body text of the document as UTF-8 Markdown, as the viewer's export does.
    ///
    /// # Errors
    ///
    /// Returns an error when the document cannot be written or laid out.
    pub fn write_markdown(&self) -> Result<Vec<u8>> {
        Ok(self.laid_out()?.to_markdown().into_bytes())
    }

    /// The family whose face draws the text that asks for the family `family`: `family` itself
    /// where the fonts hold a face of it that the target permits, else its stand-in, such as
    /// Arimo CF for Arial; none when no face draws it.
    pub fn drawing_family(&self, family: &str) -> Option<String> {
        self.session.host().engine().drawing_family(family)
    }

    /// The Compatifont family that draws `family` in its place where the fonts lack a face of
    /// `family` itself, whether or not they hold a face of that family yet, such as Tinos CF for
    /// Times New Roman; none when no Compatifont family draws it.
    #[must_use]
    pub fn stand_in_family(&self, family: &str) -> Option<String> {
        self.session.host().engine().stand_in_family(family)
    }

    /// Whether the loaded fonts already hold `family` itself or its direct Compatifont stand-in.
    #[must_use]
    pub fn has_face_or_stand_in(&self, family: &str) -> bool {
        self.session.host().engine().has_face_or_stand_in(family)
    }

    /// Font family names referenced by the current document that lack a loaded face or stand-in.
    #[must_use]
    pub fn missing_font_families(&self) -> Vec<String> {
        self.session.host().engine().missing_font_families()
    }

    /// Adds raw TTF/OTF font buffers into this session's font database and re-lays out the
    /// document when at least one face is added, marking all pages dirty for viewport redraw.
    ///
    /// # Errors
    ///
    /// Returns an error if re-laying out the document with the new fonts fails.
    pub fn add_font_bytes(&mut self, font_files: &[Vec<u8>]) -> Result<usize> {
        let fonts = self.session.host_mut().fonts_mut();
        let mut added_faces = 0usize;
        for bytes in font_files {
            if let Ok(added) = fonts.add_font(bytes.clone()) {
                added_faces += added.len();
            }
        }
        if added_faces == 0 {
            return Ok(0);
        }
        self.font_face_count += added_faces;
        let t0 = Instant::now();
        let (engine, resources) = self.session.host_mut().engine_mut();
        let update = engine
            .relayout_with_fonts(resources)
            .map_err(|err| anyhow!("re-layout after adding fonts failed: {err}"))?;
        self.last_layout_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.take_layout(update, true, &[]);
        // A font chosen before its face arrived goes to the East Asian characters of its text
        // now, when the face is East Asian, as Word gives it.
        let before = self.source().version();
        self.session.give_waiting_fonts().map_err(|refusal| {
            anyhow!("giving the arrived fonts to their text failed: {refusal}")
        })?;
        self.take_session_layout(before, Instant::now());
        Ok(added_faces)
    }

    /// Lays out what the session writes, once, with the session's fonts.
    fn laid_out(&self) -> Result<Document> {
        lay_out_file(&self.build_docx_bytes()?, self.session.host().fonts())
    }

    /// Takes the engine's `update` of a layout: its dirty pages, the change of the running
    /// stories' text, the outline and the body text that the session maps by; an `edit`'s
    /// update is the last update, whose timing the editor shows, and a layout of paragraphs that
    /// waited keeps the last edit's. `changes` are what the commits that it lays out changed in
    /// the source, none for a layout of paragraphs that waited.
    fn take_layout(
        &mut self,
        update: IncrementalEditUpdate,
        edit: bool,
        changes: &[Arc<ChangeSet>],
    ) {
        self.record_changes(&update);
        let tail_pages: Option<Vec<usize>> = (!edit && changes.is_empty())
            .then(|| update.dirty_pages.iter().map(|dirty| dirty.page).collect());
        self.take_text(
            &update.laid_out_blocks,
            update.fast_path,
            changes,
            tail_pages.as_deref(),
        );
        if edit {
            self.last_update = Some(update);
        }
    }

    /// Takes the change of the running stories' text, the outline and the body text that the
    /// session maps by, after layouts that laid out the body blocks `laid_out_blocks`, all on
    /// the fast path when `fast_path`. `changes` are what the commits that they lay out changed
    /// in the source; `tail_pages` holds the dirty pages when this is an incremental tail-reflow
    /// step rather than an edit or whole-document relayout.
    fn take_text(
        &mut self,
        laid_out_blocks: &Range<usize>,
        fast_path: bool,
        changes: &[Arc<ChangeSet>],
        tail_pages: Option<&[usize]>,
    ) {
        let engine = self.session.host().engine();
        let before = (self.body_text.paragraphs, self.body_text.top_paragraphs);
        let after_paragraphs = engine.text_map().story_paragraph_count(TextStory::Body);
        let after_top = engine.top_paragraph_count();
        let fast_keeps_body_text = fast_path
            && after_paragraphs == before.0
            && after_top == before.1
            && !changes.is_empty()
            && changes.iter().all(|change| {
                change.story != StoryKey::Body
                    || (!change.text.is_empty()
                        && change
                            .blocks
                            .iter()
                            .all(|block| matches!(block, BlockChange::Changed { .. }))
                        && change
                            .text
                            .iter()
                            .all(|text| self.body_text.places.contains_key(&text.paragraph)))
            });
        if fast_keeps_body_text {
            // Fast-path text edits never add, remove, or reorder paragraphs.
        } else if let Some(dirty_pages) = tail_pages
            && after_paragraphs >= before.0
            && after_top == before.1
        {
            let on_dirty = engine
                .text_map()
                .story_paragraphs_on(TextStory::Body, dirty_pages)
                .1;
            let range = if after_paragraphs > before.0 {
                match on_dirty {
                    Some(on) => on.start.min(before.0)..after_paragraphs,
                    None => before.0..after_paragraphs,
                }
            } else {
                on_dirty.unwrap_or(0..0)
            };
            self.body_text
                .update_range(engine, range, after_paragraphs, after_top);
        } else {
            self.body_text = BodyText::of(engine);
        }
        let laid_out = LaidOut::of_engine(engine, laid_out_blocks);
        let edited = if fast_keeps_body_text {
            changes
                .iter()
                .filter(|change| change.story == StoryKey::Body)
                .flat_map(|change| &change.text)
                .filter_map(|text| self.body_text.places.get(&text.paragraph).copied())
                .collect()
        } else {
            self.edited_paragraphs(changes)
        };
        let sync = self.story_sync(&laid_out, before, &edited);
        self.pending_story_sync = Some(match self.pending_story_sync.take() {
            Some(earlier) => earlier.and(sync),
            None => sync,
        });
        if !fast_path {
            let engine = self.session.host().engine();
            self.has_notes = engine.text_map().has_story(TextStory::Footnotes)
                || engine.text_map().has_story(TextStory::Endnotes);
        }
        let kept = fast_path && before.0 == self.body_text.paragraphs;
        self.refresh_outline(&laid_out, kept);
    }

    /// The indices in the body text of the paragraphs that `changes` changed or added in the
    /// body: each paragraph that they name, and the paragraphs of each other element that they
    /// name, such as a table's row.
    fn edited_paragraphs(&self, changes: &[Arc<ChangeSet>]) -> Vec<usize> {
        let mut containers = Vec::new();
        let mut edited = Vec::new();
        for change in changes
            .iter()
            .filter(|change| change.story == StoryKey::Body)
        {
            let nodes = change
                .blocks
                .iter()
                .filter_map(|block| match *block {
                    BlockChange::Removed { .. } => None,
                    kept => Some(kept.node()),
                })
                .chain(change.text.iter().map(|text| text.paragraph));
            for node in nodes {
                match self.body_text.places.get(&node) {
                    Some(&index) => edited.push(index),
                    None => containers.push(node),
                }
            }
        }
        if containers.is_empty() {
            return edited;
        }
        let source = self.source();
        let part = source.main();
        for paragraph in source.paragraphs() {
            let Some(&index) = self.body_text.places.get(&paragraph) else {
                continue;
            };
            let mut node = Some(paragraph);
            while let Some(here) = node {
                if containers.contains(&here) {
                    edited.push(index);
                    break;
                }
                node = part.parent(here);
            }
        }
        edited
    }

    /// The change of the body's story text of a layout that laid out `laid_out`, from the body
    /// text before it, `before`: its number of paragraphs and of those at the body's top level.
    /// One splice from the first through the last paragraph that the edit changed or added,
    /// `edited`, whose removed paragraphs lie among them; without such paragraphs, one splice
    /// from the first through the last paragraph that it laid out, when a change of the number
    /// of paragraphs is one of the top level; otherwise the whole stories. The viewport also
    /// takes every paragraph on a page that the layout changed.
    fn story_sync(
        &self,
        laid_out: &LaidOut,
        before: (usize, usize),
        edited: &[usize],
    ) -> StorySync {
        let after = (self.body_text.paragraphs, self.body_text.top_paragraphs);
        let grew = |(before, after): (usize, usize)| {
            i128::try_from(after).unwrap_or(i128::MAX) - i128::try_from(before).unwrap_or(0)
        };
        let change = grew((before.0, after.0));
        if let (Some(&first), Some(&last)) = (edited.iter().min(), edited.iter().max()) {
            return splice(first..last + 1, change);
        }
        if change != 0 && change != grew((before.1, after.1)) {
            return StorySync::Full;
        }
        let shown: Vec<usize> = laid_out
            .addresses
            .iter()
            .filter_map(|address| self.body_text.by_address.get(address).copied())
            .collect();
        let (Some(&first), Some(&last)) = (shown.iter().min(), shown.iter().max()) else {
            return if change == 0 {
                StorySync::Unchanged
            } else {
                StorySync::Full
            };
        };
        splice(first..last + 1, change)
    }

    /// Builds the outline again after a layout that laid out `laid_out`, unless paragraphs wait for
    /// their layout, or the layout `kept` the pages and the number of paragraphs and laid out no
    /// heading of the outline before or after it.
    fn refresh_outline(&mut self, laid_out: &LaidOut, kept: bool) {
        let engine = self.session.host().engine();
        if engine.has_pending_tail_reflow() {
            self.outline_waits = true;
            return;
        }
        let touches_heading = laid_out.holds_heading
            || self
                .outline
                .iter()
                .any(|heading| laid_out.addresses.contains(&heading.address));
        if kept && !touches_heading && !self.outline_waits {
            return;
        }
        self.outline_waits = false;
        let blocks = engine.text_blocks();
        let outline = build_outline(engine, &blocks, &self.body_text);
        if outline != self.outline {
            self.outline = outline;
            self.outline_dirty = true;
        }
    }

    /// Records the dirty pages of a layout's update, with what it changed on each, among the
    /// pages that the viewport has yet to take.
    fn record_changes(&mut self, update: &IncrementalEditUpdate) {
        let changed = self.changed_pages.get_or_insert_default();
        for dirty in &update.dirty_pages {
            let change = PageChange::of(dirty);
            changed
                .entry(dirty.page)
                .and_modify(|earlier| *earlier = earlier.and(change))
                .or_insert(change);
        }
    }

    /// Page sizes `(width_pt, height_pt)` matching `f_office_docs::Viewer::new` / `sync_pages`.
    pub fn page_sizes(&self) -> Vec<(f64, f64)> {
        self.session
            .host()
            .engine()
            .pages()
            .iter()
            .map(|p| (p.width().points_f64(), p.height().points_f64()))
            .collect()
    }

    /// The text map lines of each 0-based page of `pages`, in the shape that
    /// `Viewer::set_page_text` takes, from one read of each story on them.
    pub fn text_maps(&self, pages: &[usize]) -> Vec<Vec<TextLine>> {
        self.session.host().engine().text_map().pages(pages)
    }

    /// Story text paragraphs in the exact shape expected by `Viewer::set_story_text`.
    pub fn story_text(&self, story: TextStory) -> Vec<StoryParagraph> {
        self.session.host().engine().text_map().story(story)
    }

    /// The body's text as one string ([`FlatText`]): its paragraphs in reading order, those of
    /// its table cells among them, each after a line feed (`\n`) from the one before.
    #[must_use]
    pub fn flat_text(&self) -> &Arc<FlatText> {
        &self.flat
    }

    /// The position of the body's text at the UTF-8 byte `byte_offset` of [`Self::flat_text`];
    /// an offset past the text's end gives the end of its last paragraph.
    pub fn flat_offset_to_edit_position(&self, byte_offset: usize) -> Option<EditPosition> {
        self.flat.position(byte_offset)
    }

    /// The UTF-8 byte of [`Self::flat_text`] at the position `position` of the body's text.
    pub fn edit_position_to_flat_offset(&self, position: EditPosition) -> usize {
        self.flat.offset(position)
    }

    /// Replaces a UTF-8 byte range of [`Self::flat_text`] through the [`EditorSession`], whose
    /// transactions the engine lays out; returns the byte of the selection's focus after it.
    pub fn replace_byte_range(&mut self, range: Range<usize>, replacement: &str) -> Result<usize> {
        let len = self.flat.len();
        let start = range.start.min(len);
        let end = range.end.max(start).min(len);
        let start_pos = self
            .flat_offset_to_edit_position(start)
            .context("start position out of bounds")?;
        let end_pos = self
            .flat_offset_to_edit_position(end)
            .context("end position out of bounds")?;
        let selection = Selection::new(start_pos, end_pos);

        if replacement == "\n" {
            self.dispatch(EditorCommand::SetSelection(selection))
                .map_err(|err| anyhow!("selection update refused: {err}"))?;
            self.dispatch(EditorCommand::SplitParagraph)
                .map_err(|err| anyhow!("split paragraph refused: {err}"))?;
        } else if replacement.contains('\n') {
            self.dispatch(EditorCommand::SetSelection(selection))
                .map_err(|err| anyhow!("selection update refused: {err}"))?;
            self.dispatch(EditorCommand::PasteTextOnly(Fragment::plain(replacement)))
                .map_err(|err| anyhow!("multiline replace refused: {err}"))?;
        } else {
            self.dispatch(EditorCommand::ReplaceRange {
                range: EditRange::new(start_pos, end_pos),
                text: replacement.to_owned(),
            })
            .map_err(|err| anyhow!("replace range refused: {err}"))?;
        }
        Ok(self.edit_position_to_flat_offset(self.session.selection().focus))
    }
}

/// The splice of the body's story text that takes its paragraphs `taken` in place of as many
/// paragraphs as `taken` holds less `change`, the change of the number of its paragraphs; the
/// whole stories when that is fewer than none.
fn splice(taken: Range<usize>, change: i128) -> StorySync {
    let removed = i128::try_from(taken.len()).unwrap_or(i128::MAX) - change;
    match usize::try_from(removed) {
        Ok(removed) => StorySync::BodySplice { taken, removed },
        Err(_) => StorySync::Full,
    }
}

/// The body blocks from the first through the last of `earlier` and `later`, the blocks that
/// two layouts laid out, either of which may be none.
fn blocks_of_both(earlier: Range<usize>, later: &Range<usize>) -> Range<usize> {
    if earlier.is_empty() {
        return later.clone();
    }
    if later.is_empty() {
        return earlier;
    }
    earlier.start.min(later.start)..earlier.end.max(later.end)
}

/// The outline of the body whose text blocks are `blocks`, as `f_office::Document::outline`
/// gives it, with the pages of the headings' first lines in the layout of `engine`, whose body
/// text is `body_text`.
fn build_outline(
    engine: &EditableLayoutEngine,
    blocks: &[TextBlock],
    body_text: &BodyText,
) -> Vec<OutlineEntry> {
    OutlineEntry::of_blocks(blocks, |headings| {
        let indices: Vec<Option<usize>> = headings
            .iter()
            .map(|heading| body_text.by_address.get(&heading.address).copied())
            .collect();
        let shown: Vec<usize> = indices.iter().flatten().copied().collect();
        let mut pages = engine
            .text_map()
            .story_first_pages(TextStory::Body, &shown)
            .into_iter();
        indices
            .into_iter()
            .map(|index| index.and_then(|_| pages.next().flatten().map(|(page, _)| page)))
            .collect()
    })
}

/// The place of the pages' text that shows `position` of the document's source in the paragraph
/// `paragraph` of the body's story text, whose map is `map`; none for a position that the map's
/// paragraph does not hold.
fn place_in(paragraph: usize, map: &ShownMap, position: EditPosition) -> Option<TextPlace> {
    Some(TextPlace {
        story: TextStory::Body,
        at: StoryOffset {
            paragraph,
            offset: map.shown_offset(position)?,
        },
        line_end: false,
    })
}

/// Converts an RGBA8 `f_office_raster::Pixmap` into a BGRA8 GPUI `RenderImage`.
pub fn pixmap_to_render_image(pixmap: &Pixmap) -> Result<Arc<RenderImage>> {
    let mut bgra = pixmap.data().to_vec();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let image = RgbaImage::from_raw(pixmap.width(), pixmap.height(), bgra)
        .context("pixmap dimensions did not match BGRA buffer length")?;
    Ok(Arc::new(RenderImage::new(smallvec![Frame::new(image)])))
}

/// Builds a valid `.docx` ZIP package with the given paragraphs (first paragraph styled as Heading1,
/// subsequent paragraphs as Normal with explicit `Liberation Sans` + CJK fallback).
pub fn build_sample_docx(paragraphs: &[String]) -> Result<Vec<u8>> {
    let mut blank = BlankDocument::default();
    blank.page = PageSize::Letter;
    let parts = blank
        .parts()
        .map_err(|err| anyhow!("BlankDocument::parts failed: {err}"))?;

    let mut body_xml = String::new();
    for (idx, text) in paragraphs.iter().enumerate() {
        let escaped = xml_escape(text);
        if idx == 0 {
            body_xml.push_str(
                r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Liberation Sans" w:hAnsi="Liberation Sans" w:eastAsia="IPAPGothic"/><w:b/><w:sz w:val="36"/><w:color w:val="1A365D"/></w:rPr><w:t xml:space="preserve">"#,
            );
        } else {
            body_xml.push_str(
                r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Liberation Sans" w:hAnsi="Liberation Sans" w:eastAsia="Noto Sans CJK JP" w:cs="Liberation Sans"/><w:lang w:val="en-US" w:eastAsia="ja-JP"/><w:sz w:val="24"/></w:rPr><w:t xml:space="preserve">"#,
            );
        }
        body_xml.push_str(&escaped);
        body_xml.push_str("</w:t></w:r></w:p>");
    }

    let owned_parts: Vec<(&str, Vec<u8>)> = parts
        .into_iter()
        .map(|(name, content)| {
            if name == "word/document.xml" {
                let replaced = content.replacen("<w:p/>", &body_xml, 1);
                (name, replaced.into_bytes())
            } else {
                (name, content.into_bytes())
            }
        })
        .collect();
    let part_slices: Vec<(&str, &[u8])> = owned_parts
        .iter()
        .map(|(name, data)| (*name, data.as_slice()))
        .collect();

    write_new_package(&part_slices, &Limits::default())
        .map_err(|err| anyhow!("write_new_package failed: {err}"))
}

/// The bundled open-source sans-serif family (`Arimo CF`) compiled into native builds through
/// `f-office-fonts`, used for headless UI rendering and cross-platform tests without relying on
/// OS-specific font paths such as `/usr/share/fonts`.
#[cfg(not(target_family = "wasm"))]
pub const BUNDLED_UI_FONT_FAMILY: &str = "Arimo CF";

/// Returns the bundled Regular and Bold TrueType bytes of [`BUNDLED_UI_FONT_FAMILY`] compiled
/// into native builds through `f-office-fonts`.
#[cfg(not(target_family = "wasm"))]
#[must_use]
pub fn bundled_ui_font_faces() -> Vec<&'static [u8]> {
    let Some(arimo) = f_office_fonts::open_fonts::OpenFont::all()
        .into_iter()
        .find(|font| font.description.contains("family_name = \"Arimo CF\""))
    else {
        return Vec::new();
    };
    let mut regular = None;
    let mut bold = None;
    for file in arimo.files {
        let lower = file.name.to_ascii_lowercase();
        if lower.contains("regular") {
            regular = Some(file.bytes);
        } else if lower.contains("bold") && !lower.contains("italic") {
            bold = Some(file.bytes);
        }
    }
    regular.into_iter().chain(bold).collect()
}

/// Loads the fonts installed on the computer, from the operating system's font folders and the
/// user's ([`f_office_fonts::system_font_folders`]: on macOS `/System/Library/Fonts` with its
/// `Supplemental` folder, `/Library/Fonts` and the user's `Library/Fonts`; on Windows the
/// Windows and the user's font folders; on Linux the freedesktop folders), so that a document
/// names an installed font, such as Times New Roman, and gets it. The open fonts of Compatifont
/// then join for the families that the computer lacks, so that Word's fonts (Arial, Times New
/// Roman, Calibri, Cambria, Aptos, Georgia, Courier New and others) lay out with faces of their
/// widths. Strictly native-only (never compiled into WebAssembly).
#[cfg(not(target_family = "wasm"))]
pub fn load_native_system_fonts() -> (FontDb, usize) {
    let folders = f_office_fonts::system_font_folders(&|name| std::env::var_os(name));
    load_fonts_of_folders(&folders)
}

/// The font files besides the open fonts with which the editor's tests lay out
/// ([`load_test_fonts`]): a fixed set of open fonts of a Linux system, so that a test's pages do
/// not change with the fonts that the computer that runs it has installed.
#[cfg(all(not(target_family = "wasm"), any(test, feature = "testing")))]
const TEST_FONT_FILES: [&str; 5] = [
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
];

/// The fonts with which the editor's tests lay out, with the number of faces: the files of a fixed
/// set that the computer has, then the open fonts of the families that they lack. The app lays out
/// with the fonts installed on the computer instead ([`load_native_system_fonts`]). Only the tests
/// have it: the crate's own tests, and with the feature `testing` the integration tests. Strictly
/// native-only (never compiled into WebAssembly).
#[cfg(all(not(target_family = "wasm"), any(test, feature = "testing")))]
#[must_use]
pub fn load_test_fonts() -> (FontDb, usize) {
    let files: Vec<std::path::PathBuf> = TEST_FONT_FILES
        .iter()
        .map(std::path::PathBuf::from)
        .filter(|file| file.is_file())
        .collect();
    load_font_files(&files)
}

/// The fonts of the files of `folders`, each folder with its subfolders, then the open fonts of
/// the families that they lack, with the number of faces. A folder that does not exist is one that
/// this computer does not have, and a part of a folder that cannot be searched goes to the log.
#[cfg(not(target_family = "wasm"))]
fn load_fonts_of_folders(folders: &[std::path::PathBuf]) -> (FontDb, usize) {
    let mut found = f_office_fonts::FontFiles::default();
    for folder in folders.iter().filter(|folder| folder.is_dir()) {
        found.walk(folder);
    }
    for problem in &found.problems {
        crate::host::log_error(&problem.to_string());
    }
    load_font_files(&found.files)
}

/// The fonts of the font files `files`, in their order, then the open fonts of the families that
/// they lack, with the number of faces. Of each file, only the faces' names, style and metrics are
/// read here, and its bytes at the first choice of one of its faces ([`FontDb::add_files`]), so
/// that many large collections, such as a system's East Asian fonts, do not hold up the start. A
/// file that does not load goes to the log, and the other files still load.
#[cfg(not(target_family = "wasm"))]
fn load_font_files(files: &[std::path::PathBuf]) -> (FontDb, usize) {
    let mut db = FontDb::new();
    let mut faces = 0;
    for file in files {
        match db.add_files(std::slice::from_ref(file)) {
            Ok(added) => faces += added.len(),
            Err(not_added) => crate::host::log_error(&not_added.to_string()),
        }
    }
    match f_office_fonts::open_fonts::add_missing(&mut db) {
        Ok(added) => {
            faces += added.iter().map(|font| font.files.len()).sum::<usize>();
        }
        Err(error) => {
            crate::host::log_error(&format!(
                "could not load bundled Compatifont fallbacks: {error}"
            ));
        }
    }
    (db, faces)
}

/// Marks every font family loaded into the editor's `FontDb` as installed so documents naming
/// host or web-loaded open fonts (such as `Noto Sans CJK JP` or `Liberation Sans`) lay out with
/// those faces instead of treating them as missing under the default Word-for-Windows listing.
/// Lays out the whole DOCX file `docx`, once, with `fonts`, each of whose families counts as
/// installed. It reaches nothing of an edit session, so it runs on any thread.
///
/// # Errors
///
/// F-Office cannot lay out the file.
pub(crate) fn lay_out_file(docx: &[u8], fonts: &FontDb) -> Result<Document> {
    let mut options = f_office::Options::default();
    mark_loaded_fonts_installed(fonts, &mut options.configuration);
    Ok(Document::open(docx, fonts, &options)
        .map_err(|err| anyhow!("F-Office cannot lay out the document: {err}"))?
        .value)
}

/// The options with which the editor lays out a document that it edits: the target's defaults,
/// with every tracked change and comment drawn as Word's All Markup view draws them, so that the
/// person sees each suggestion, a deleted text too, as they make it. A whole-file layout for a
/// PDF or a print keeps the target's own markup.
#[must_use]
pub fn editing_options() -> Options {
    let mut options = Options::default();
    options.markup_mode = MarkupMode::AllMarkup;
    options
}

fn mark_loaded_fonts_installed(fonts: &FontDb, configuration: &mut f_office_docx::Configuration) {
    for (_, info) in fonts.faces() {
        configuration
            .fonts
            .installed
            .insert(info.family.clone(), true);
    }
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::PageChange;
    use f_office_units::Length;

    fn band(top: i64, bottom: i64) -> PageChange {
        PageChange::Band {
            top: Length::from_points(top).unwrap(),
            bottom: Length::from_points(bottom).unwrap(),
        }
    }

    #[test]
    fn two_bands_make_the_band_that_holds_both_and_a_whole_page_stays_whole() {
        assert_eq!(band(100, 120).and(band(300, 310)), band(100, 310));
        assert_eq!(band(300, 310).and(band(100, 120)), band(100, 310));
        assert_eq!(band(100, 120).and(PageChange::Whole), PageChange::Whole);
        assert_eq!(PageChange::Whole.and(band(100, 120)), PageChange::Whole);
    }

    /// The installed fonts load from each font folder with its subfolders, as macOS keeps most
    /// of its fonts in `/System/Library/Fonts/Supplemental`: an installed family takes the
    /// place of its open font, a file that does not load stops no other, and the open fonts
    /// join for the families that the folders lack.
    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn loads_the_installed_fonts_of_each_folder_and_its_subfolders() {
        use f_office_fonts::{FaceOrigin, FamilyName};

        let root = std::env::temp_dir().join(format!(
            "f-office-editor-installed-fonts-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let fonts_folder = root.join("Fonts");
        let supplemental = fonts_folder.join("Supplemental");
        std::fs::create_dir_all(&supplemental).unwrap();
        let arimo = super::bundled_ui_font_faces();
        std::fs::write(supplemental.join("Arimo CF.ttf"), arimo[0]).unwrap();
        std::fs::write(fonts_folder.join("broken.ttf"), b"not a font").unwrap();

        let (fonts, faces) = super::load_fonts_of_folders(&[root.join("missing"), fonts_folder]);
        let _ = std::fs::remove_dir_all(&root);

        let of_family = |family: &str| {
            fonts
                .faces()
                .filter(|(_, info)| FamilyName::new(info.family.as_str()).is(family))
                .map(|(id, _)| fonts.origin(id))
                .collect::<Vec<_>>()
        };
        assert_eq!(of_family("Arimo CF"), [Some(FaceOrigin::Caller)]);
        assert!(
            of_family("Tinos CF")
                .iter()
                .all(|origin| *origin == Some(FaceOrigin::BuiltIn))
        );
        assert!(!of_family("Tinos CF").is_empty());
        assert_eq!(faces, fonts.len());
    }
}
