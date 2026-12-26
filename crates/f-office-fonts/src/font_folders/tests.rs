//! Tests of the font folders of each kind of system and of the walk of font folders.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use super::{FOLDER_DEPTH_LIMIT, FolderProblem, FontFiles, System};

/// A tree of folders and files of one test's own, under the system's temporary folder, which
/// `Drop` removes.
struct Tree(PathBuf);

impl Tree {
    /// The tree with the files `files`, each named by its path in the tree.
    fn with_files(test: &str, files: &[&str]) -> Self {
        let root = std::env::temp_dir().join(format!(
            "f-office-font-folders-{test}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let tree = Self(root);
        for file in files {
            let path = tree.path(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"bytes that the walk does not read").unwrap();
        }
        tree
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.0.join(relative)
    }

    fn root(&self) -> &Path {
        &self.0
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The variables of `pairs`, as `std::env::var_os` would give them.
fn variables(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
    let pairs: Vec<(String, String)> = pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    move |name| {
        pairs
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| OsString::from(value))
    }
}

#[test]
fn finds_the_users_mac_fonts_before_the_systems() {
    let folders = System::MacOs.font_folders(&variables(&[("HOME", "/Users/u")]));
    let expected = [
        PathBuf::from("/Users/u").join("Library").join("Fonts"),
        PathBuf::from("/Library/Fonts"),
        PathBuf::from("/System/Library/Fonts"),
    ];
    assert_eq!(folders, expected);
    // Without a home folder, the system's folders stay.
    let folders = System::MacOs.font_folders(&variables(&[]));
    assert_eq!(folders, expected[1..]);
}

#[test]
fn finds_the_users_windows_fonts_before_the_windows_folders() {
    let local = r"C:\Users\u\AppData\Local";
    let windows = r"C:\Windows";
    let folders = System::Windows.font_folders(&variables(&[
        ("LOCALAPPDATA", local),
        ("WINDIR", windows),
        ("HOME", "/home/u"),
    ]));
    let expected = [
        PathBuf::from(local)
            .join("Microsoft")
            .join("Windows")
            .join("Fonts"),
        PathBuf::from(windows).join("Fonts"),
    ];
    assert_eq!(folders, expected);
    let folders = System::Windows.font_folders(&variables(&[("WINDIR", windows)]));
    assert_eq!(folders, expected[1..]);
}

#[test]
fn finds_the_users_freedesktop_folders_before_the_systems() {
    let home = PathBuf::from("/home/u");
    let folders = System::Freedesktop.font_folders(&variables(&[("HOME", "/home/u")]));
    let expected = [
        home.join(".local").join("share").join("fonts"),
        home.join(".fonts"),
        PathBuf::from("/usr/local/share/fonts"),
        PathBuf::from("/usr/share/fonts"),
    ];
    assert_eq!(folders, expected);
    // XDG_DATA_HOME takes the place of the user's .local/share.
    let folders = System::Freedesktop.font_folders(&variables(&[
        ("HOME", "/home/u"),
        ("XDG_DATA_HOME", "/data"),
    ]));
    assert_eq!(folders[0], PathBuf::from("/data").join("fonts"));
    assert_eq!(folders[1..], expected[1..]);
    let folders = System::Freedesktop.font_folders(&variables(&[]));
    assert_eq!(folders, expected[2..]);
    // An empty variable counts as one not set, so no folder is relative.
    let folders =
        System::Freedesktop.font_folders(&variables(&[("HOME", ""), ("XDG_DATA_HOME", "")]));
    assert_eq!(folders, expected[2..]);
}

#[test]
fn walks_each_folder_with_its_subfolders_in_the_order_of_the_names() {
    let tree = Tree::with_files(
        "order",
        &[
            "b.ttf",
            "A.TTC",
            "notes.txt",
            "Supplemental/Times New Roman.ttf",
            "Supplemental/deeper/c.otf",
            "z.otc",
        ],
    );
    let mut found = FontFiles::default();
    found.walk(tree.root());
    let expected = [
        "A.TTC",
        "b.ttf",
        "z.otc",
        "Supplemental/Times New Roman.ttf",
        "Supplemental/deeper/c.otf",
    ]
    .map(|file| tree.path(file));
    assert_eq!(found.files, expected);
    assert_eq!(found.problems, []);
}

#[test]
fn notes_a_folder_that_cannot_be_read_and_one_too_deep() {
    let deepest = (0..=FOLDER_DEPTH_LIMIT)
        .fold(PathBuf::new(), |path, level| path.join(format!("d{level}")))
        .join("hidden.ttf");
    let tree = Tree::with_files("deep", &["top.ttf", deepest.to_str().unwrap()]);
    let mut found = FontFiles::default();
    let missing = tree.path("missing");
    found.walk(&missing);
    found.walk(tree.root());
    assert_eq!(found.files, [tree.path("top.ttf")]);
    assert_eq!(
        found.problems,
        [
            FolderProblem::NotRead(missing),
            FolderProblem::TooDeep(tree.root().to_owned())
        ]
    );
    assert!(
        found.problems[1]
            .to_string()
            .contains(&format!("deeper than {FOLDER_DEPTH_LIMIT} levels"))
    );
}

#[test]
fn takes_no_file_past_the_limit_and_notes_it_once() {
    let tree = Tree::with_files("limit", &["a.ttf", "b.ttf", "c.ttf"]);
    let mut found = FontFiles::within(2);
    found.walk(tree.root());
    found.walk(tree.root());
    assert_eq!(found.files, [tree.path("a.ttf"), tree.path("b.ttf")]);
    assert_eq!(found.problems, [FolderProblem::TooManyFiles]);
}

#[cfg(unix)]
#[test]
fn follows_a_link_to_a_file_and_not_one_to_a_folder() {
    let tree = Tree::with_files("links", &["fonts/a.ttf", "elsewhere/b.ttf"]);
    std::os::unix::fs::symlink(tree.path("elsewhere"), tree.path("fonts/folder")).unwrap();
    std::os::unix::fs::symlink(tree.path("elsewhere/b.ttf"), tree.path("fonts/c.ttf")).unwrap();
    // A link to its own folder would loop if the walk followed it.
    std::os::unix::fs::symlink(tree.path("fonts"), tree.path("fonts/loop")).unwrap();
    let mut found = FontFiles::default();
    found.walk(&tree.path("fonts"));
    assert_eq!(
        found.files,
        [tree.path("fonts/a.ttf"), tree.path("fonts/c.ttf")]
    );
    assert_eq!(found.problems, []);
}
