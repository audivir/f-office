//! The fonts of a command: the files of the `--fonts` folders first, then those of the
//! system's font folders, each folder with its subfolders, within named limits, then the open
//! fonts of the families that they lack, in a build that carries them.

use std::ffi::OsString;
use std::path::PathBuf;

use f_office::FontDatabase;
#[cfg(not(target_arch = "wasm32"))]
use f_office_fonts::{FolderProblem, FontFiles};

use crate::failure::{ErrorKind, Failure};
use crate::output::Notes;

/// The font folders of the system, in the order in which their fonts are added, of the
/// variables that `var` gives: the user's folders first, so that a font that the user added
/// comes before the system's copy of it ([`f_office_fonts::system_font_folders`]).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn system_folders(var: &dyn Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    f_office_fonts::system_font_folders(var)
}

/// A WebAssembly build has no font folders: its host gives the fonts of the layout.
#[cfg(target_arch = "wasm32")]
pub(crate) fn system_folders(_var: &dyn Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    Vec::new()
}

/// A WebAssembly build reads no font folder: its host gives the fonts of the layout.
///
/// # Errors
///
/// Always: a failure of [`ErrorKind::FontFolder`].
#[cfg(target_arch = "wasm32")]
pub(crate) fn load(
    _given: &[PathBuf],
    _system: &[PathBuf],
    _out: &mut dyn Notes,
) -> Result<FontDatabase, Failure> {
    Err(Failure::new(
        ErrorKind::FontFolder,
        "a WebAssembly build reads no font folder: its host gives the fonts of the layout",
    ))
}

/// The fonts of the `given` folders, then of the `system` folders, then the open fonts of the
/// families that they lack, with a warning on `out` for each file that does not load and for
/// each limit that a walk reached.
///
/// # Errors
///
/// When a given folder cannot be read, and when no font loads at all.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn load(
    given: &[PathBuf],
    system: &[PathBuf],
    out: &mut dyn Notes,
) -> Result<FontDatabase, Failure> {
    let mut walk = FontFiles::default();
    for folder in given {
        if let Err(error) = std::fs::read_dir(folder) {
            return Err(Failure::new(
                ErrorKind::FontFolder,
                format!(
                    "the font folder {} cannot be read: {error}: name a folder of font files \
                     with --fonts",
                    folder.display()
                ),
            ));
        }
        walk.walk(folder);
    }
    // A system folder that does not exist is one that this system does not have.
    for folder in system.iter().filter(|folder| folder.is_dir()) {
        walk.walk(folder);
    }
    for problem in &walk.problems {
        warn_of(problem, out);
    }
    let mut fonts = FontDatabase::new();
    let mut faces = 0;
    for file in &walk.files {
        match fonts.add_files(std::slice::from_ref(file)) {
            Ok(ids) => faces += ids.len(),
            Err(not_added) => out.warning("font-file-not-added", &not_added, 1),
        }
    }
    faces += open_fonts(&mut fonts, out);
    if faces == 0 {
        return Err(Failure::new(
            ErrorKind::NoFonts,
            "no font file loads from the font folders: pass --fonts DIR with the target's \
             fonts (ttf, otf, ttc or otc files)",
        ));
    }
    Ok(fonts)
}

/// Warns on `out` of a part of the font folders that the walk did not search.
#[cfg(not(target_arch = "wasm32"))]
fn warn_of(problem: &FolderProblem, out: &mut dyn Notes) {
    let (kind, advice) = match problem {
        FolderProblem::TooDeep(_) => ("font-folder-depth-limit", ""),
        FolderProblem::TooManyFiles => (
            "font-file-limit",
            ": pass --no-system-fonts and --fonts with fewer files",
        ),
        _ => ("font-folder-not-read", ""),
    };
    out.warning(kind, &format_args!("{problem}{advice}"), 1);
}

/// Adds to `fonts` the open fonts of this build whose families `fonts` lacks (such as Arimo CF and
/// Intos CF, which draw Arial and Aptos), and returns the number of faces that it added, with a
/// warning on `out` when they do not load.
#[cfg(feature = "open-fonts")]
fn open_fonts(fonts: &mut FontDatabase, out: &mut dyn Notes) -> usize {
    match f_office_fonts::open_fonts::add_missing(fonts) {
        Ok(added) => added.iter().map(|font| font.files.len()).sum(),
        Err(error) => {
            out.warning("open-fonts-not-added", &error, 1);
            0
        }
    }
}

/// A build without the open fonts adds none.
#[cfg(not(feature = "open-fonts"))]
fn open_fonts(_fonts: &mut FontDatabase, _out: &mut dyn Notes) -> usize {
    0
}
