//! The font folders of a computer and the font files in them, for native builds.
//!
//! [`system_font_folders`] names the folders in which the operating system and its user install
//! fonts. A [`FontFiles`] walks folders, each with its subfolders, for the files that
//! [`FontDb::add_files`](crate::FontDb::add_files) takes, within named limits, and keeps what
//! it could not search as values for the caller's warnings.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::folder::is_font_file;

/// The deepest subfolder of a font folder that [`FontFiles::walk`] searches, counted from the
/// folder itself at 0. Font folders of systems nest a few levels; the limit ends a walk through
/// a loop of folders that links did not make.
pub const FOLDER_DEPTH_LIMIT: usize = 16;

/// The most font files that a [`FontFiles`] takes from all its walks. A system holds a few
/// thousand at most; the limit bounds the work of a folder that holds far more.
pub const FONT_FILE_LIMIT: usize = 50_000;

/// The font folders of the operating system that the program was built for, of the environment
/// variables that `var` gives, in the order in which their fonts are to be added: the user's
/// folders first, so that a font that the user added comes before the system's copy of it.
///
/// On macOS they are the user's `Library/Fonts`, `/Library/Fonts` and `/System/Library/Fonts`,
/// whose subfolder `Supplemental` holds most of the system's fonts. On Windows they are the
/// user's fonts under `LOCALAPPDATA` and the `Fonts` folder under `WINDIR`. On other systems
/// they are the freedesktop folders: `fonts` under `XDG_DATA_HOME` (or the user's
/// `.local/share`), the user's `.fonts`, `/usr/local/share/fonts` and `/usr/share/fonts`. A
/// folder of a variable that `var` lacks or gives empty is left out; a folder that does not
/// exist is not.
#[must_use]
pub fn system_font_folders(var: &dyn Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    System::CURRENT.font_folders(var)
}

/// The kinds of operating system whose font folders differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum System {
    MacOs,
    Windows,
    /// Linux and the other systems whose fonts lie in the freedesktop folders.
    Freedesktop,
}

impl System {
    /// The kind of the system that the program was built for.
    const CURRENT: Self = if cfg!(target_os = "macos") {
        Self::MacOs
    } else if cfg!(windows) {
        Self::Windows
    } else {
        Self::Freedesktop
    };

    /// The font folders of this kind of system ([`system_font_folders`]).
    fn font_folders(self, var: &dyn Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
        let home = folder_of(var, "HOME");
        let mut folders = Vec::new();
        match self {
            Self::MacOs => {
                folders.extend(home.map(|home| home.join("Library").join("Fonts")));
                folders.push(PathBuf::from("/Library/Fonts"));
                folders.push(PathBuf::from("/System/Library/Fonts"));
            }
            Self::Windows => {
                folders.extend(
                    folder_of(var, "LOCALAPPDATA")
                        .map(|local| local.join("Microsoft").join("Windows").join("Fonts")),
                );
                folders.extend(folder_of(var, "WINDIR").map(|windows| windows.join("Fonts")));
            }
            Self::Freedesktop => {
                let data = folder_of(var, "XDG_DATA_HOME")
                    .or_else(|| home.as_ref().map(|home| home.join(".local").join("share")));
                folders.extend(data.map(|data| data.join("fonts")));
                folders.extend(home.map(|home| home.join(".fonts")));
                folders.push(PathBuf::from("/usr/local/share/fonts"));
                folders.push(PathBuf::from("/usr/share/fonts"));
            }
        }
        folders
    }
}

/// The folder that the environment variable `name` names, of the variables that `var` gives, or
/// `None` when it is not set: a variable with an empty value counts as not set, so that no
/// folder of the list is relative.
fn folder_of(var: &dyn Fn(&str) -> Option<OsString>, name: &str) -> Option<PathBuf> {
    var(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// The font files that walks of font folders found, in the order of the walks and, in each
/// folder, of the names, with the parts of the folders that the walks could not search.
#[derive(Debug)]
#[non_exhaustive]
pub struct FontFiles {
    /// The files that have the extension of a font file ([`is_font_file`]), in the order found.
    pub files: Vec<PathBuf>,
    /// The parts of the folders that the walks did not search, in the order met.
    pub problems: Vec<FolderProblem>,
    /// The most files that the walks take: [`FONT_FILE_LIMIT`] but in tests.
    limit: usize,
}

impl Default for FontFiles {
    fn default() -> Self {
        Self::within(FONT_FILE_LIMIT)
    }
}

impl FontFiles {
    /// No files yet, of walks that take at most `limit` files.
    fn within(limit: usize) -> Self {
        Self {
            files: Vec::new(),
            problems: Vec::new(),
            limit,
        }
    }

    /// Adds the font files of `root` and its subfolders, depth first in the order of the names,
    /// down to [`FOLDER_DEPTH_LIMIT`] and up to [`FONT_FILE_LIMIT`] files of all walks. A link
    /// to a folder is not followed, so that no loop of links walks forever; a link to a file
    /// is a file.
    pub fn walk(&mut self, root: &Path) {
        let mut stack = vec![(root.to_owned(), 0)];
        let mut too_deep = false;
        while let Some((folder, depth)) = stack.pop() {
            let Ok(listing) = std::fs::read_dir(&folder) else {
                self.problems.push(FolderProblem::NotRead(folder));
                continue;
            };
            let mut entries: Vec<_> = listing.filter_map(Result::ok).collect();
            entries.sort_by_key(std::fs::DirEntry::file_name);
            let mut subfolders = Vec::new();
            for entry in entries {
                let path = entry.path();
                let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
                if is_folder {
                    if depth < FOLDER_DEPTH_LIMIT {
                        subfolders.push((path, depth + 1));
                    } else {
                        too_deep = true;
                    }
                } else if is_font_file(&path) && path.is_file() {
                    if self.files.len() >= self.limit {
                        self.note_full();
                        return;
                    }
                    self.files.push(path);
                }
            }
            // The stack takes the last first, so the subfolders go on in reverse.
            stack.extend(subfolders.into_iter().rev());
        }
        if too_deep {
            self.problems.push(FolderProblem::TooDeep(root.to_owned()));
        }
    }

    /// Notes once that the walks stopped at the limit of files.
    fn note_full(&mut self) {
        if !self.problems.contains(&FolderProblem::TooManyFiles) {
            self.problems.push(FolderProblem::TooManyFiles);
        }
    }
}

/// A part of the font folders that [`FontFiles::walk`] did not search.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FolderProblem {
    /// The folder, a walk's root or one of its subfolders, could not be read.
    NotRead(PathBuf),
    /// The walk's root has subfolders deeper than [`FOLDER_DEPTH_LIMIT`] levels, whose files
    /// were not searched.
    TooDeep(PathBuf),
    /// The walks reached [`FONT_FILE_LIMIT`] files, and took no more.
    TooManyFiles,
}

impl fmt::Display for FolderProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRead(folder) => {
                write!(f, "the font folder {} cannot be read", folder.display())
            }
            Self::TooDeep(root) => write!(
                f,
                "the font folder {} has subfolders deeper than {FOLDER_DEPTH_LIMIT} levels, \
                 whose fonts are not added",
                root.display()
            ),
            Self::TooManyFiles => write!(
                f,
                "the font folders hold more than {FONT_FILE_LIMIT} font files; the rest are not \
                 added"
            ),
        }
    }
}

#[cfg(test)]
mod tests;
