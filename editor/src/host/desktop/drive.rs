//! The desktop app's calls to the user's Drive on f-office.org, with the session of the account:
//! the items of a folder, one item, a Word file with the number of its version, a save of a new
//! version, the upload of a new file, and a rename.
//!
//! The site numbers the versions of a Word file: the file as it was uploaded is version 0, and
//! each later change, a save of the user's edits or an agent's edit, is one higher. A save names
//! the version on which the user made the edits, and the site refuses it when a newer change came
//! first, so that no save undoes a change that the app has not shown. The site also counts the
//! revisions of each item, which grow with each version that it keeps: a new revision of an open
//! file is how the app learns that someone else changed it.

use std::fmt;

use serde::Deserialize;

use super::auth::{
    self, AppOrigin, AuthError, Body, Reply, Request, SessionToken, parse_json, session_status,
};
use super::http::Method;
use super::ipc::CloudHandle;

/// The largest Word file that the app downloads from Drive.
pub const MAX_CLOUD_FILE_BYTES: usize = 32 * 1024 * 1024;

/// The largest list of a folder's items that the app reads.
const MAX_LIST_BYTES: usize = 8 * 1024 * 1024;

/// The largest answer about one item.
const MAX_ITEM_BYTES: usize = 256 * 1024;

/// The header of a save that names the version on which the user made the edits.
const BASE_SEQ_HEADER: &str = "X-Base-Seq";

/// The header of an upload that names the new file, percent-encoded.
const FILE_NAME_HEADER: &str = "X-File-Name";

/// The header of an upload that names the folder of the new file.
const PARENT_HEADER: &str = "X-Parent";

/// The version of a Word file as it was uploaded.
pub const FIRST_SEQ: u64 = 0;

/// What an item of the Drive is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveItemKind {
    /// A folder, which holds other items.
    Folder,
    /// A Word document, which the app opens.
    WordFile,
    /// A file of another kind, such as a PDF.
    OtherFile,
}

/// An item of the user's Drive, as the site describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriveItem {
    /// The item's handle, as in `f-office.org/docs/<handle>`.
    pub handle: CloudHandle,
    /// The item's name, such as `Plan.docx`.
    pub name: String,
    /// What the item is.
    pub kind: DriveItemKind,
    /// The number of the revision that the site keeps of the item.
    pub revision: u64,
    /// When the item last changed, as the site wrote it.
    pub updated_at: Option<String>,
}

/// An item as the site's JSON gives it.
#[derive(Deserialize)]
struct ItemAnswer {
    id: String,
    name: String,
    #[serde(rename = "type")]
    node_type: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    revision: u64,
    #[serde(default)]
    updated_at: Option<String>,
}

impl ItemAnswer {
    /// The item, or `None` when the site gave a handle of another form.
    fn item(self) -> Option<DriveItem> {
        let kind = match (self.node_type.as_str(), self.kind.as_deref()) {
            ("folder", _) => DriveItemKind::Folder,
            ("file", Some("word")) => DriveItemKind::WordFile,
            _ => DriveItemKind::OtherFile,
        };
        Some(DriveItem {
            handle: CloudHandle::parse(&self.id)?,
            name: self.name,
            kind,
            revision: self.revision,
            updated_at: self.updated_at,
        })
    }
}

/// The answer of `GET /api/files`.
#[derive(Deserialize)]
struct ListAnswer {
    files: Vec<ItemAnswer>,
}

/// The answer of a save: the file and the number of its new version.
#[derive(Deserialize)]
struct SaveAnswer {
    revision: u64,
    seq: u64,
}

/// A Word file of the user's Drive, downloaded.
#[derive(Clone, PartialEq, Eq)]
pub struct CloudFile {
    /// The file as the site describes it.
    pub item: DriveItem,
    /// The file's bytes.
    pub bytes: Vec<u8>,
    /// The number of the version that `bytes` are.
    pub seq: u64,
}

impl fmt::Debug for CloudFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloudFile")
            .field("item", &self.item)
            .field("bytes", &self.bytes.len())
            .field("seq", &self.seq)
            .finish()
    }
}

/// The version that a save made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedVersion {
    /// The number of the new version.
    pub seq: u64,
    /// The revision that the site keeps of the file after the save.
    pub revision: u64,
}

/// The status of an answer about one item: the site has no such item for the user, or keeps it
/// from them, for 403, 404 and 410.
fn item_status(status: u16) -> Result<(), AuthError> {
    match status {
        403 | 404 | 410 => Err(AuthError::FileUnavailable),
        status => session_status(status),
    }
}

/// The item of an answer.
fn item_of(reply: &Reply) -> Result<DriveItem, AuthError> {
    let answer: ItemAnswer = parse_json(reply)?;
    answer
        .item()
        .ok_or_else(|| AuthError::BadAnswer("an item's handle has another form".to_owned()))
}

/// The items of the folder `parent` of the user's Drive at `origin`, or of the Drive's top
/// folder when it is `None` (`GET /api/files?parent=<handle>`), as the site orders them.
///
/// # Errors
///
/// Returns [`AuthError::SessionEnded`], [`AuthError::FileUnavailable`] for a folder that the
/// user does not have, and the network and answer errors of the call.
pub fn list_folder(
    origin: &AppOrigin,
    token: &SessionToken,
    parent: Option<&CloudHandle>,
) -> Result<Vec<DriveItem>, AuthError> {
    let path = match parent {
        Some(folder) => format!("/api/files?parent={}", folder.as_str()),
        None => "/api/files".to_owned(),
    };
    let reply = auth::send(&Request::new(
        Method::GET,
        origin.url(&path),
        Some(token),
        MAX_LIST_BYTES,
    ))?;
    item_status(reply.status)?;
    let answer: ListAnswer = parse_json(&reply)?;
    Ok(answer
        .files
        .into_iter()
        .filter_map(ItemAnswer::item)
        .collect())
}

/// The item `handle` of the user's Drive at `origin` (`GET /api/files/<handle>`).
///
/// # Errors
///
/// Returns [`AuthError::SessionEnded`], [`AuthError::FileUnavailable`], and the network and
/// answer errors of the call.
pub fn fetch_item(
    origin: &AppOrigin,
    token: &SessionToken,
    handle: &CloudHandle,
) -> Result<DriveItem, AuthError> {
    let reply = auth::send(&Request::new(
        Method::GET,
        origin.url(&format!("/api/files/{}", handle.as_str())),
        Some(token),
        MAX_ITEM_BYTES,
    ))?;
    item_status(reply.status)?;
    item_of(&reply)
}

/// Downloads the Word document `handle` of the user's Drive at `origin` with the number of its
/// version (`GET /api/files/<handle>` and `GET /api/files/<handle>/content`).
///
/// # Errors
///
/// Returns [`AuthError::SessionEnded`], [`AuthError::FileUnavailable`] when the site has no such
/// file for the user, [`AuthError::NotWordFile`] for an item of another kind, and the network and
/// answer errors of the calls.
pub fn fetch_cloud_file(
    origin: &AppOrigin,
    token: &SessionToken,
    handle: &CloudHandle,
) -> Result<CloudFile, AuthError> {
    let item = fetch_item(origin, token, handle)?;
    if item.kind != DriveItemKind::WordFile {
        return Err(AuthError::NotWordFile);
    }
    let content = auth::send(&Request::new(
        Method::GET,
        origin.url(&format!("/api/files/{}/content", handle.as_str())),
        Some(token),
        MAX_CLOUD_FILE_BYTES,
    ))?;
    item_status(content.status)?;
    let seq = content
        .seq
        .ok_or_else(|| AuthError::BadAnswer("the file came without its version".to_owned()))?;
    Ok(CloudFile {
        item,
        bytes: content.body,
        seq,
    })
}

/// Saves `bytes` as the next version of the Word document `handle` of the user's Drive at
/// `origin`, made on its version `base_seq` (`PUT /api/files/<handle>/content`).
///
/// # Errors
///
/// Returns [`AuthError::Conflict`] when a newer change of the file came first,
/// [`AuthError::SessionEnded`], [`AuthError::FileUnavailable`], and the network and answer errors
/// of the call.
pub fn save_cloud_file(
    origin: &AppOrigin,
    token: &SessionToken,
    handle: &CloudHandle,
    bytes: &[u8],
    base_seq: u64,
) -> Result<SavedVersion, AuthError> {
    let request = Request::new(
        Method::PUT,
        origin.url(&format!("/api/files/{}/content", handle.as_str())),
        Some(token),
        MAX_ITEM_BYTES,
    )
    .header(BASE_SEQ_HEADER, base_seq.to_string())
    .body(Body::Docx(bytes));
    let reply = auth::send(&request)?;
    if reply.status == 409 {
        return Err(AuthError::Conflict);
    }
    item_status(reply.status)?;
    let answer: SaveAnswer = parse_json(&reply)?;
    Ok(SavedVersion {
        seq: answer.seq,
        revision: answer.revision,
    })
}

/// Uploads `bytes` as a new Word document named `name` into the folder `parent` of the user's
/// Drive at `origin`, or into its top folder when it is `None` (`POST /api/files`). The new file
/// is at its first version, [`FIRST_SEQ`].
///
/// # Errors
///
/// Returns [`AuthError::SessionEnded`], and the network and answer errors of the call.
pub fn upload_to_drive(
    origin: &AppOrigin,
    token: &SessionToken,
    name: &str,
    bytes: &[u8],
    parent: Option<&CloudHandle>,
) -> Result<DriveItem, AuthError> {
    let mut request = Request::new(
        Method::POST,
        origin.url("/api/files"),
        Some(token),
        MAX_ITEM_BYTES,
    )
    .header(FILE_NAME_HEADER, auth::percent_encode(name))
    .body(Body::Docx(bytes));
    if let Some(folder) = parent {
        request = request.header(PARENT_HEADER, folder.as_str().to_owned());
    }
    let reply = auth::send(&request)?;
    session_status(reply.status)?;
    item_of(&reply)
}

/// Renames the item `handle` of the user's Drive at `origin` to `name`
/// (`PATCH /api/nodes/<handle>`), and gives the item as the site keeps it after the change.
///
/// # Errors
///
/// Returns [`AuthError::SessionEnded`], [`AuthError::FileUnavailable`], and the network and
/// answer errors of the call.
pub fn rename_drive_item(
    origin: &AppOrigin,
    token: &SessionToken,
    handle: &CloudHandle,
    name: &str,
) -> Result<DriveItem, AuthError> {
    let body = serde_json::json!({ "name": name }).to_string();
    let request = Request::new(
        Method::PATCH,
        origin.url(&format!("/api/nodes/{}", handle.as_str())),
        Some(token),
        MAX_ITEM_BYTES,
    )
    .body(Body::Json(body));
    let reply = auth::send(&request)?;
    item_status(reply.status)?;
    item_of(&reply)
}

#[cfg(test)]
mod tests {
    use super::{
        DriveItemKind, FIRST_SEQ, fetch_cloud_file, fetch_item, list_folder, rename_drive_item,
        save_cloud_file, upload_to_drive,
    };
    use crate::host::desktop::auth::mock_site::MockSite;
    use crate::host::desktop::auth::{AuthError, DOCX_MIME};
    use crate::host::desktop::ipc::CloudHandle;

    fn handle(raw: &str) -> CloudHandle {
        CloudHandle::parse(raw).expect("a handle of 22 characters")
    }

    #[test]
    fn a_folder_lists_its_folders_and_files_by_handle_and_kind() {
        let site = MockSite::start();
        let (origin, token) = (site.origin(), site.session());
        site.add_folder("WorkWorkWorkWorkWork01", "Work", None);
        site.add_file("PlanPlanPlanPlanPlan01", "Plan.docx", DOCX_MIME, b"PK plan");
        site.add_file(
            "ScanScanScanScanScan01",
            "Scan.pdf",
            "application/pdf",
            b"%PDF",
        );
        site.add_docx_in(
            "NoteNoteNoteNoteNote01",
            "Note.docx",
            b"PK note",
            "WorkWorkWorkWorkWork01",
        );

        let top = list_folder(&origin, &token, None).expect("the top folder");
        let kinds: Vec<(&str, DriveItemKind)> = top
            .iter()
            .map(|item| (item.name.as_str(), item.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                ("Work", DriveItemKind::Folder),
                ("Plan.docx", DriveItemKind::WordFile),
                ("Scan.pdf", DriveItemKind::OtherFile),
            ]
        );
        let work = handle("WorkWorkWorkWorkWork01");
        let inside = list_folder(&origin, &token, Some(&work)).expect("the folder");
        assert_eq!(inside.len(), 1);
        assert_eq!(inside[0].handle, handle("NoteNoteNoteNoteNote01"));
        assert_eq!(
            list_folder(&origin, &token, Some(&handle("GoneGoneGoneGoneGone01"))),
            Err(AuthError::FileUnavailable)
        );
        site.end_sessions();
        assert_eq!(
            list_folder(&origin, &token, None),
            Err(AuthError::SessionEnded)
        );
    }

    #[test]
    fn a_save_takes_the_next_version_and_the_site_refuses_one_on_an_older_version() {
        let site = MockSite::start();
        let (origin, token) = (site.origin(), site.session());
        let plan = handle("PlanPlanPlanPlanPlan01");
        site.add_file(plan.as_str(), "Plan.docx", DOCX_MIME, b"PK first");

        let file = fetch_cloud_file(&origin, &token, &plan).expect("the file");
        assert_eq!(
            (file.bytes.as_slice(), file.seq),
            (&b"PK first"[..], FIRST_SEQ)
        );
        assert_eq!(file.item.revision, 1);

        // The bytes go as they are, binary ones too.
        let edited = b"PK\x03\x04\x00\xff edited \n\r\n".to_vec();
        let saved = save_cloud_file(&origin, &token, &plan, &edited, file.seq).expect("saved");
        assert_eq!((saved.seq, saved.revision), (1, 2));
        assert_eq!(site.file(plan.as_str()), Some((edited.clone(), 1)));
        assert!(site.heads().iter().any(|head| {
            head.starts_with("PUT /api/files/PlanPlanPlanPlanPlan01/content ")
                && head.to_ascii_lowercase().contains("x-base-seq: 0")
                && head.contains(DOCX_MIME)
        }));

        // Someone else saves version 2: a save on version 1 is refused and changes nothing.
        site.change_file(plan.as_str(), b"PK web edit");
        assert_eq!(
            fetch_item(&origin, &token, &plan).expect("item").revision,
            3
        );
        assert_eq!(
            save_cloud_file(&origin, &token, &plan, b"PK mine", saved.seq),
            Err(AuthError::Conflict)
        );
        assert_eq!(site.file(plan.as_str()), Some((b"PK web edit".to_vec(), 2)));
        let latest = fetch_cloud_file(&origin, &token, &plan).expect("the latest");
        assert_eq!(
            (latest.bytes.as_slice(), latest.seq),
            (&b"PK web edit"[..], 2)
        );
        for head in site.heads() {
            let line = head.lines().next().unwrap_or_default();
            assert!(!line.contains(token.expose()), "{line}");
        }
    }

    #[test]
    fn an_upload_makes_a_new_word_file_with_its_name_in_a_folder_and_a_rename_changes_it() {
        let site = MockSite::start();
        let (origin, token) = (site.origin(), site.session());
        site.add_folder("WorkWorkWorkWorkWork01", "Work", None);
        let name = "Q4 plan, draft #2 (ünïcode).docx";
        let top = upload_to_drive(&origin, &token, name, b"PK top", None).expect("uploaded");
        assert_eq!(
            (top.name.as_str(), top.kind),
            (name, DriveItemKind::WordFile)
        );
        assert_eq!(
            site.file(top.handle.as_str()),
            Some((b"PK top".to_vec(), FIRST_SEQ))
        );
        let work = handle("WorkWorkWorkWorkWork01");
        let inside =
            upload_to_drive(&origin, &token, "In.docx", b"PK in", Some(&work)).expect("uploaded");
        assert_eq!(
            site.names_in(Some(work.as_str())),
            [(inside.handle.as_str().to_owned(), "In.docx".to_owned())]
        );
        let renamed =
            rename_drive_item(&origin, &token, &inside.handle, "Out.docx").expect("renamed");
        assert_eq!(
            (renamed.handle, renamed.name.as_str()),
            (inside.handle, "Out.docx")
        );
        assert_eq!(
            rename_drive_item(&origin, &token, &handle("GoneGoneGoneGoneGone01"), "X.docx"),
            Err(AuthError::FileUnavailable)
        );
        site.end_sessions();
        assert_eq!(
            upload_to_drive(&origin, &token, "Late.docx", b"PK", None),
            Err(AuthError::SessionEnded)
        );
    }
}
