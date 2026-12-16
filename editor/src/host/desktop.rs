//! The host of the desktop app: one DOCX file on disk, or a new document that has none yet, in
//! one window each.
//!
//! The F-Office icon, the Files button and File > Open open a file through the system's file
//! dialog, File > New opens a new document, the title renames the file on disk, Download saves the
//! document as a DOCX file and the exports write it as a PDF, DOCX, plain text or Markdown file
//! through the system's save dialog, Close closes the window, About says what F-Office is, and a
//! link opens in the system's browser. The header's storage indicator says that the file is local
//! and whether it has unsaved edits. The desktop app has no Share, agents, Print or trash yet, so
//! the chrome draws none of them.
//!
//! A save writes the DOCX file of the document's committed revision and stores it on the window's
//! file lane, a thread that stores the saves in their order; the file then holds that revision,
//! and an edit made meanwhile stays unsaved ([`ExportTracker`]). A PDF export lays out and writes
//! the whole document on the window's PDF lane, while the save dialog is open.
//!
//! A window starts in the unit of the system's locale for measurements ([`system_unit`]):
//! centimeters in most of the world, and inches in the United States, Liberia and Myanmar.

use std::future::{Future, ready};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use f_office_fonts::FontDb;
use gpui::{
    App, Context, Entity, PathPromptOptions, PromptLevel, SharedString, TaskExt as _,
    TitlebarOptions, Window, WindowOptions,
};

use super::message::strip_docx_extension;
use super::{AppHost, HostedView, font_families, log_error, open_document, open_editor_window};
use crate::contract::{
    DocHost, EditorCommand, HostAction, HostCapabilities, MeasurementUnit, SyncStatus,
};
use crate::export::{
    DocumentRevision, DocxExportJob, ExportLane, ExportOutcome, ExportTracker, PdfExportJob,
    outcome_of,
};
use crate::view::EditorView;

/// The number of the last new document of this run, which names it as Word does: Document1,
/// Document2 and so on.
static NEW_DOCUMENTS: AtomicUsize = AtomicUsize::new(0);

/// The variables of the system's locale that name its unit of measurement, in the order in which
/// POSIX reads them: the first that is set and not empty counts.
const LOCALE_VARIABLES: [&str; 3] = ["LC_ALL", "LC_MEASUREMENT", "LANG"];

/// The unit of the locale that the variables `variable` gives ([`LOCALE_VARIABLES`]), as
/// [`MeasurementUnit::from_locale`] reads it: inches when none is set, and for the `C` and
/// `POSIX` locales.
fn unit_of_locale_variables(variable: impl Fn(&str) -> Option<String>) -> MeasurementUnit {
    let locale = LOCALE_VARIABLES
        .iter()
        .find_map(|name| variable(name).filter(|value| !value.is_empty()))
        .unwrap_or_default();
    MeasurementUnit::from_locale(&locale)
}

/// The unit of the system's locale for measurements.
fn system_unit() -> MeasurementUnit {
    unit_of_locale_variables(|name| std::env::var(name).ok())
}

/// The host of one desktop window.
pub struct DesktopHost {
    title: String,
    /// The file that holds the document, none for a new document.
    path: Option<PathBuf>,
    /// The revisions of the document: the newest, the one that a save stores, and the one that
    /// the file holds.
    saves: ExportTracker,
    fonts: FontDb,
    face_count: usize,
    /// The thread that stores the document's file, one save after another.
    file_lane: ExportLane,
    /// The thread that makes the PDF exports.
    pdf_lane: ExportLane,
}

impl DesktopHost {
    /// The host of the file `path`, which holds the document at `revision`, or of a new document
    /// when it is none; `fonts`, of `face_count` faces, lay out the documents that its windows
    /// open.
    #[must_use]
    pub fn new(
        fonts: FontDb,
        face_count: usize,
        path: Option<PathBuf>,
        revision: DocumentRevision,
    ) -> DesktopHost {
        let title = path.as_deref().map_or_else(new_document_title, title_of);
        DesktopHost {
            title,
            path,
            saves: ExportTracker::opened(revision),
            fonts,
            face_count,
            file_lane: ExportLane::new("file-lane"),
            pdf_lane: ExportLane::new("pdf-lane"),
        }
    }

    /// Starts storing `file` at `path` on the file lane, after the saves before it, and gives its
    /// outcome when it ends.
    fn start_save(
        &mut self,
        file: DocxExportJob,
        path: PathBuf,
    ) -> impl Future<Output = ExportOutcome<()>> + use<> {
        let revision = file.revision;
        self.saves.save_started(revision);
        outcome_of(revision, self.file_lane.run(move || file.write_file(&path)))
    }

    /// Hears that a save ended: the file then holds its revision, if it was stored.
    fn finish_save(&mut self, outcome: &ExportOutcome<()>) {
        self.saves
            .save_finished(outcome.revision, outcome.result.is_ok());
        if let Err(error) = &outcome.result {
            log_error(&format!("the document was not saved: {error}"));
        }
    }

    /// The file that holds the document, none for a new document.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Renames the document's file on disk to `title` with the `.docx` extension, in its folder;
    /// a new document only takes the title. Rejects empty names, `.`/`..`, and path separators.
    fn rename(&mut self, title: &str) {
        let Some(stem) = sanitize_title(title) else {
            log_error(&format!("cannot rename the file to invalid name {title:?}"));
            return;
        };
        let Some(path) = self.path.clone() else {
            self.title = stem;
            return;
        };
        let renamed = path.with_file_name(format!("{stem}.docx"));
        match std::fs::rename(&path, &renamed) {
            Ok(()) => {
                self.title = stem;
                self.path = Some(renamed);
            }
            Err(error) => log_error(&format!("cannot rename the file: {error}")),
        }
    }

    /// Suggested filename for `extension`, stripping any redundant trailing `.docx` from the title.
    fn suggested_file_name(&self, extension: &str) -> String {
        format!("{}.{extension}", strip_docx_extension(&self.title))
    }

    /// The folder that the save dialog starts in: the document's folder, else the home folder.
    fn folder(&self) -> PathBuf {
        self.path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_default()
    }
}

/// Opens the DOCX file `path`, or a new document when it is none, in a new window of `cx`;
/// `fonts`, of `face_count` faces, lay out the document.
pub fn open_window(fonts: &FontDb, face_count: usize, path: Option<PathBuf>, cx: &mut App) {
    let bytes = match path.as_deref().map(std::fs::read) {
        Some(Ok(bytes)) => bytes,
        Some(Err(error)) => return log_error(&format!("cannot read the file: {error}")),
        None => match f_office::blank_document(&f_office::BlankDocument::default()) {
            Ok(bytes) => bytes,
            Err(error) => return log_error(&format!("cannot make a new document: {error}")),
        },
    };
    let (mut doc, viewport) = match open_document(&bytes, fonts.clone(), face_count) {
        Ok(opened) => opened,
        Err(error) => return log_error(&format!("cannot open the document: {error:#}")),
    };
    if let Err(refusal) = doc.dispatch(EditorCommand::SetMeasurementUnit(system_unit())) {
        log_error(&format!("the view refused the system's unit: {refusal:?}"));
    }
    let revision = DocumentRevision::of(doc.session());
    let host = DesktopHost::new(fonts.clone(), face_count, path, revision);
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from(host.title.clone())),
            ..TitlebarOptions::default()
        }),
        ..WindowOptions::default()
    };
    open_editor_window(doc, viewport, host, font_families(fonts), options, cx)
        .detach_and_log_err(cx);
}

/// Sanitizes a document title for use as a local file stem: trims whitespace, strips any trailing
/// `.docx` extension, and rejects empty names, `.`/`..`, NUL bytes, or path separators.
fn sanitize_title(title: &str) -> Option<String> {
    let stem = strip_docx_extension(title.trim());
    if stem.is_empty() || stem == "." || stem == ".." || stem.contains(['/', '\\', '\0']) {
        return None;
    }
    Some(stem.to_owned())
}

/// The title of a file: its name without the extension.
fn title_of(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The title of the next new document.
fn new_document_title() -> String {
    let number = NEW_DOCUMENTS.fetch_add(1, Ordering::Relaxed) + 1;
    format!("Document{number}")
}

impl DocHost for DesktopHost {
    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities {
            share: false,
            connect_agent: false,
            open_document_list: true,
            print: false,
            move_to_trash: false,
        }
    }

    fn document_title(&self) -> &str {
        &self.title
    }

    fn sync_status(&self) -> SyncStatus {
        SyncStatus::Local {
            path: self.path.as_deref().map(|path| path.display().to_string()),
            modified: self.saves.is_dirty(),
        }
    }

    fn send_action(&mut self, action: HostAction) {
        // The chrome offers no action that `carry_out` leaves.
        log_error(&format!("the desktop app does not carry out {action:?}"));
    }

    /// Writes `bytes`, which the caller wrote from the newest revision that the host heard of, to
    /// the file at once. The app's own saves store a revision in the background instead
    /// ([`AppHost::save_document`]).
    fn save_docx(&mut self, bytes: &[u8]) -> Result<(), String> {
        let path = self.path.as_deref().ok_or("the document has no file yet")?;
        std::fs::write(path, bytes).map_err(|error| error.to_string())?;
        self.saves.save_finished(self.saves.latest(), true);
        Ok(())
    }
}

/// What About says on the desktop.
const ABOUT: &str = "F-Office edits DOCX files and draws their pages as Word lays them out. \
                     The files that you open stay on this computer.";

impl DesktopHost {
    /// Writes an export of the document, the `bytes` that it makes, to the file that the
    /// system's save dialog gives, named by the title and `extension`; the dialog opens while the
    /// export is made.
    fn export(
        &self,
        bytes: impl Future<Output = Result<Vec<u8>, String>> + 'static,
        extension: &'static str,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let suggested = self.suggested_file_name(extension);
        let target = cx.prompt_for_new_path(&self.folder(), Some(&suggested));
        cx.spawn(async move |_, _| {
            let Ok(Ok(Some(path))) = target.await else {
                return;
            };
            let written = bytes
                .await
                .and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()));
            if let Err(error) = written {
                log_error(&format!("cannot export the {extension} file: {error}"));
            }
        })
        .detach();
    }

    /// Saves the document's committed revision to its file `path` on the file lane, and marks
    /// the revision saved when the file is stored.
    fn save_to(
        &mut self,
        view: &Entity<EditorView>,
        path: PathBuf,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let file = match DocxExportJob::capture(view.read(cx).session()) {
            Ok(file) => file,
            Err(error) => return log_error(&format!("the document was not saved: {error}")),
        };
        let saved = self.start_save(file, path);
        cx.spawn(async move |this, cx| {
            let outcome = saved.await;
            this.update(cx, |hosted, cx| {
                hosted.host_mut().finish_save(&outcome);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Prompts for a target `.docx` path and saves the document's committed revision of the
    /// moment there, switching this window's active file to the saved path (matching Word's Save
    /// As and Ctrl+S on a new document).
    fn save_as(
        &self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) {
        let file = DocxExportJob::capture(view.read(cx).session());
        let suggested = self.suggested_file_name("docx");
        let target = cx.prompt_for_new_path(&self.folder(), Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else {
                return;
            };
            let file = match file {
                Ok(file) => file,
                Err(error) => return log_error(&format!("cannot save the file: {error}")),
            };
            let target = path.clone();
            let Ok(saved) = this.update(cx, |hosted, _| hosted.host_mut().start_save(file, target))
            else {
                return;
            };
            let outcome = saved.await;
            this.update_in(cx, |hosted, window, cx| {
                let host = hosted.host_mut();
                if outcome.result.is_ok() {
                    // Word's Save As goes on in the new file.
                    host.title = title_of(&path);
                    host.path = Some(path);
                    window.set_window_title(&host.title);
                }
                host.finish_save(&outcome);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl AppHost for DesktopHost {
    fn document_changed(&mut self, revision: DocumentRevision) {
        self.saves.edited(revision);
    }

    fn save_document(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool {
        match self.path.clone() {
            Some(path) => self.save_to(view, path, cx),
            None => self.save_as(view, window, cx),
        }
        true
    }

    fn pick_image(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(SharedString::new_static("Insert image")),
        });
        let view = view.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = view.update_in(cx, |view, window, cx| {
                view.insert_picture_path(&path, window, cx);
            });
        })
        .detach();
        true
    }

    fn carry_out(
        &mut self,
        action: &HostAction,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool {
        match action {
            HostAction::OpenUrl { url } => cx.open_url(url),
            HostAction::NewDocument => open_window(&self.fonts, self.face_count, None, cx),
            HostAction::OpenFile | HostAction::OpenDocumentList => {
                let picked = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: true,
                    prompt: Some(SharedString::new_static("Open")),
                });
                cx.spawn(async move |this, cx| {
                    let Ok(Ok(Some(paths))) = picked.await else {
                        return;
                    };
                    this.update(cx, |hosted, cx| {
                        let host = hosted.host();
                        for path in paths {
                            open_window(&host.fonts, host.face_count, Some(path), cx);
                        }
                    })
                    .ok();
                })
                .detach();
            }
            HostAction::RenameDocument { title } => {
                self.rename(title);
                window.set_window_title(&self.title);
            }
            HostAction::DownloadDocx | HostAction::ExportDocx => {
                self.save_as(view, window, cx);
            }
            HostAction::ExportPdf => match PdfExportJob::capture(view.read(cx).doc()) {
                Ok(job) => {
                    let revision = job.revision();
                    let made = outcome_of(revision, self.pdf_lane.run(move || job.run()));
                    let pdf = async move { made.await.result.map_err(|error| error.to_string()) };
                    self.export(pdf, "pdf", cx);
                }
                Err(error) => log_error(&format!("cannot export the pdf file: {error}")),
            },
            HostAction::ExportText => {
                let text = view.read(cx).doc().write_text();
                self.export(ready(text.map_err(|error| format!("{error:#}"))), "txt", cx);
            }
            HostAction::ExportMarkdown => {
                let markdown = view.read(cx).doc().write_markdown();
                let markdown = markdown.map_err(|error| format!("{error:#}"));
                self.export(ready(markdown), "md", cx);
            }
            HostAction::CloseDocument => window.remove_window(),
            HostAction::About => {
                let answer = window.prompt(PromptLevel::Info, "F-Office", Some(ABOUT), &["OK"], cx);
                // The prompt shows while its answer is awaited; OK is its only answer.
                cx.spawn(async move |_, _| {
                    let _ = answer.await;
                })
                .detach();
            }
            HostAction::Share
            | HostAction::ConnectAgent
            | HostAction::Print
            | HostAction::MoveToTrash => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use futures::executor::block_on;

    use super::{DesktopHost, sanitize_title, title_of, unit_of_locale_variables};
    use crate::contract::{DocHost, HostActionKind, MeasurementUnit, SyncStatus};
    use crate::export::{DocumentRevision, DocxExportJob};
    use crate::host::AppHost as _;

    #[test]
    fn a_window_starts_in_the_unit_of_the_first_locale_variable_that_is_set() {
        let unit = |variables: &[(&str, &str)]| {
            unit_of_locale_variables(|name| {
                variables
                    .iter()
                    .find(|(each, _)| *each == name)
                    .map(|(_, value)| (*value).to_owned())
            })
        };
        assert_eq!(unit(&[]), MeasurementUnit::Inches);
        assert_eq!(
            unit(&[("LANG", "de_DE.UTF-8")]),
            MeasurementUnit::Centimeters
        );
        assert_eq!(unit(&[("LANG", "en_US.UTF-8")]), MeasurementUnit::Inches);
        assert_eq!(
            unit(&[("LANG", "en_US.UTF-8"), ("LC_MEASUREMENT", "en_GB.UTF-8")]),
            MeasurementUnit::Centimeters
        );
        assert_eq!(
            unit(&[("LC_MEASUREMENT", "en_GB.UTF-8"), ("LC_ALL", "en_US.UTF-8")]),
            MeasurementUnit::Inches
        );
        assert_eq!(
            unit(&[("LC_ALL", ""), ("LANG", "tr_TR.UTF-8")]),
            MeasurementUnit::Centimeters
        );
        assert_eq!(unit(&[("LANG", "C.UTF-8")]), MeasurementUnit::Inches);
    }

    #[test]
    fn a_file_titles_its_document_and_a_new_document_counts_up() {
        assert_eq!(
            title_of(Path::new("/tmp/Quarterly plan.docx")),
            "Quarterly plan"
        );
        let first = DesktopHost::new(f_office_fonts::FontDb::new(), 0, None, DocumentRevision(0));
        let second = DesktopHost::new(f_office_fonts::FontDb::new(), 0, None, DocumentRevision(0));
        let first_number: usize = first.document_title()["Document".len()..]
            .parse()
            .expect("a number");
        assert!(first.document_title().starts_with("Document"));
        assert_eq!(
            second.document_title(),
            format!("Document{}", first_number + 1)
        );
    }

    #[test]
    fn the_desktop_draws_no_share_agents_print_or_trash() {
        let host = DesktopHost::new(
            f_office_fonts::FontDb::new(),
            0,
            Some("/tmp/Quarterly plan.docx".into()),
            DocumentRevision(0),
        );
        assert_eq!(host.document_title(), "Quarterly plan");
        let capabilities = host.capabilities();
        for kind in [
            HostActionKind::Share,
            HostActionKind::ConnectAgent,
            HostActionKind::Print,
            HostActionKind::MoveToTrash,
        ] {
            assert!(!capabilities.supports(kind), "{kind:?}");
        }
        assert!(capabilities.supports(HostActionKind::OpenDocumentList));
    }

    /// A file of the desktop is local, never in a cloud: an edit marks it modified, and a save to
    /// its file clears the mark.
    #[test]
    fn a_desktop_file_is_local_and_modified_until_saved() {
        let path =
            std::env::temp_dir().join(format!("f-office-editor-local-{}.docx", std::process::id()));
        let mut host = DesktopHost::new(
            f_office_fonts::FontDb::new(),
            0,
            Some(path.clone()),
            DocumentRevision(0),
        );
        let local = |modified| SyncStatus::Local {
            path: Some(path.display().to_string()),
            modified,
        };
        assert_eq!(host.sync_status(), local(false));
        host.document_changed(DocumentRevision(1));
        assert_eq!(host.sync_status(), local(true));
        host.save_docx(b"docx").expect("the file saves");
        assert_eq!(host.sync_status(), local(false));
        std::fs::remove_file(&path).expect("the test's file goes");
        let new = DesktopHost::new(f_office_fonts::FontDb::new(), 0, None, DocumentRevision(0));
        assert_eq!(
            new.sync_status(),
            SyncStatus::Local {
                path: None,
                modified: false
            }
        );
    }

    /// A save stores its revision on the file lane; an edit made before the save ends stays
    /// unsaved, and a save that fails leaves the document unsaved.
    #[test]
    fn a_desktop_save_marks_only_its_own_revision_saved() {
        let path = std::env::temp_dir().join(format!(
            "f-office-editor-background-save-{}.docx",
            std::process::id()
        ));
        let mut host = DesktopHost::new(
            f_office_fonts::FontDb::new(),
            0,
            Some(path.clone()),
            DocumentRevision(0),
        );
        let local = |modified| SyncStatus::Local {
            path: Some(path.display().to_string()),
            modified,
        };
        host.document_changed(DocumentRevision(1));
        let file = DocxExportJob {
            revision: DocumentRevision(1),
            bytes: b"revision 1".to_vec(),
        };
        let saved = host.start_save(file, path.clone());
        host.document_changed(DocumentRevision(2));
        host.finish_save(&block_on(saved));
        assert_eq!(std::fs::read(&path).expect("the file"), b"revision 1");
        assert_eq!(host.sync_status(), local(true));

        let file = DocxExportJob {
            revision: DocumentRevision(2),
            bytes: b"revision 2".to_vec(),
        };
        let saved = host.start_save(file, path.clone());
        host.finish_save(&block_on(saved));
        assert_eq!(host.sync_status(), local(false));

        host.document_changed(DocumentRevision(3));
        let file = DocxExportJob {
            revision: DocumentRevision(3),
            bytes: b"revision 3".to_vec(),
        };
        let nowhere = path.with_extension("missing").join("file.docx");
        let failed = host.start_save(file, nowhere);
        host.finish_save(&block_on(failed));
        assert_eq!(host.sync_status(), local(true));
        assert_eq!(std::fs::read(&path).expect("the file"), b"revision 2");
        std::fs::remove_file(&path).expect("the test's file goes");
    }

    #[test]
    fn rename_rejects_path_traversal_and_avoids_doubled_docx_extension() {
        assert_eq!(
            sanitize_title("Quarterly.docx"),
            Some("Quarterly".to_owned())
        );
        assert_eq!(sanitize_title("  Plan.DOCX  "), Some("Plan".to_owned()));
        assert_eq!(sanitize_title("../escape"), None);
        assert_eq!(sanitize_title("sub/dir"), None);
        assert_eq!(sanitize_title(r"sub\dir"), None);
        assert_eq!(sanitize_title(".."), None);
        assert_eq!(sanitize_title("."), None);
        assert_eq!(sanitize_title("   "), None);

        let dir =
            std::env::temp_dir().join(format!("f-office-editor-rename-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let original = dir.join("Before.docx");
        std::fs::write(&original, b"docx").expect("write original");
        let mut host = DesktopHost::new(
            f_office_fonts::FontDb::new(),
            0,
            Some(original.clone()),
            DocumentRevision(0),
        );
        assert_eq!(host.suggested_file_name("pdf"), "Before.pdf");
        host.title = "Before.docx".to_owned();
        assert_eq!(host.suggested_file_name("docx"), "Before.docx");

        // Unsafe rename leaves path and title unchanged.
        host.rename("../escaped");
        assert_eq!(host.path(), Some(original.as_path()));
        assert!(original.exists());

        // Safe rename with redundant .docx suffix strips it and renames once.
        host.rename("After.docx");
        let expected = dir.join("After.docx");
        assert_eq!(host.document_title(), "After");
        assert_eq!(host.path(), Some(expected.as_path()));
        assert!(expected.exists());
        assert!(!original.exists());
        let _ = std::fs::remove_file(&expected);
        let _ = std::fs::remove_dir(&dir);
    }
}
