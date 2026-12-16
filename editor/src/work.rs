//! The work counters of the editor's view and of its saves (**Work counter**), on the current
//! thread: the bytes of text that the view built again from the source, the maps of paragraphs
//! that it built between the source's text and the pages' text, the body texts that it built
//! from the layout's text, its renders, the images that it
//! handed the window to draw, the picture files that it sent to the raster worker, and the bytes
//! of the files that saves wrote. They count only
//! in a build with the feature `work-counters`, which also turns on the counters of the layout,
//! of packages and of XML, and which the tests that bound the work of an edit in the view turn
//! on; in every other build each count is a no-op.

/// The work of the editor's view and of its saves on the current thread since it started.
#[cfg(feature = "work-counters")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewWork {
    /// The bytes of text that the view built again: the text of each paragraph that its flat
    /// text read from the source, and the whole text each time that it was joined.
    pub text_bytes_rebuilt: u64,
    /// The maps between the text of a paragraph of the source and the text that the pages show
    /// of it ([`f_office_docx::ShownMap`]) that the view built, each of which reads the
    /// paragraph's text from the source: to map a place of the source to the pages' text, or
    /// back.
    pub paragraph_maps_built: u64,
    /// The body texts by which the view maps places of the pages' text to the source that it
    /// built, each from the heads of every paragraph of the layout's body: one at the open, one
    /// after each layout of an edit, and one after each idle slice, for all its pages.
    pub body_texts_built: u64,
    /// The renders of the editor's view.
    pub render_passes: u64,
    /// The images that the view handed the window to draw: the strips and previews of the
    /// pages' drawings and the page ink, each an upload of a texture.
    pub canvases_uploaded: u64,
    /// The picture files that the view sent to the raster worker with its requests, which the
    /// worker keeps, so that each file goes once.
    pub picture_files_sent: u64,
    /// The bytes of the DOCX files that saves wrote.
    pub save_bytes_written: u64,
}

#[cfg(feature = "work-counters")]
thread_local! {
    static VIEW_WORK: std::cell::Cell<ViewWork> = const {
        std::cell::Cell::new(ViewWork {
            text_bytes_rebuilt: 0,
            paragraph_maps_built: 0,
            body_texts_built: 0,
            render_passes: 0,
            canvases_uploaded: 0,
            picture_files_sent: 0,
            save_bytes_written: 0,
        })
    };
}

/// The work of the editor's view and of its saves on the current thread so far.
#[cfg(feature = "work-counters")]
#[must_use]
pub fn view_work() -> ViewWork {
    VIEW_WORK.with(std::cell::Cell::get)
}

/// What one count adds to: one counter of the view's work, a field of `ViewWork` in a build that
/// counts.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Counter {
    TextBytesRebuilt,
    ParagraphMapsBuilt,
    BodyTextsBuilt,
    RenderPasses,
    CanvasesUploaded,
    PictureFilesSent,
    SaveBytesWritten,
}

/// Adds `amount` to `counter`.
#[inline]
pub(crate) fn count(counter: Counter, amount: usize) {
    #[cfg(feature = "work-counters")]
    VIEW_WORK.with(|cell| {
        let mut work = cell.get();
        let total = match counter {
            Counter::TextBytesRebuilt => &mut work.text_bytes_rebuilt,
            Counter::ParagraphMapsBuilt => &mut work.paragraph_maps_built,
            Counter::BodyTextsBuilt => &mut work.body_texts_built,
            Counter::RenderPasses => &mut work.render_passes,
            Counter::CanvasesUploaded => &mut work.canvases_uploaded,
            Counter::PictureFilesSent => &mut work.picture_files_sent,
            Counter::SaveBytesWritten => &mut work.save_bytes_written,
        };
        *total = total.saturating_add(u64::try_from(amount).unwrap_or(u64::MAX));
        cell.set(work);
    });
    #[cfg(not(feature = "work-counters"))]
    let _ = (counter, amount);
}
