//! The visual tests of the editor's canvas (Layer 3 of the editor plan). Each scene, a scripted
//! state of the editor view, is drawn offscreen by GPUI's headless renderer, Mesa's software
//! Vulkan (Lavapipe) on Linux, and compared with its golden image in `tests/golden/`. Every
//! scene's picture and the contact sheet of them all go to `visual/` in Cargo's temporary folder
//! of the tests, `target/tmp/visual/`.
//!
//! A scene without a golden image, or one that differs from it, fails the test. With
//! `F_OFFICE_EDITOR_GOLDEN=write` each scene's picture becomes its golden image: read the
//! contact sheet before committing them.

mod compare;
#[path = "../common/documents.rs"]
mod documents;
mod drawings;
mod painter;
mod scenes;
mod sheet;

use std::path::{Path, PathBuf};

use compare::{LARGEST_SAME_DIFFERENCE, Verdict};
use painter::Painter;
use scenes::Scene;
use sheet::{ContactSheet, Tile};

/// The variable that makes each scene's picture its golden image, when it says `write`.
const WRITE_GOLDEN: &str = "F_OFFICE_EDITOR_GOLDEN";

/// The folder of the golden images.
fn golden_folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// The folder of the pictures of a run and the contact sheet.
fn picture_folder() -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("visual");
    std::fs::create_dir_all(&folder).expect("the folder of the pictures");
    folder
}

/// The verdict of `picture`, the picture of `scene`: a comparison with its golden image, or the
/// golden image written from it.
fn judge(scene: &Scene, picture: &image::RgbaImage, write: bool) -> Verdict {
    let folder = golden_folder();
    let path = folder.join(format!("{}.png", scene.name));
    if write {
        std::fs::create_dir_all(&folder).expect("the folder of the golden images");
        picture.save(&path).expect("the golden image is written");
        return Verdict::Written;
    }
    if !path.exists() {
        return Verdict::New;
    }
    let golden = image::open(&path)
        .expect("the golden image reads as a PNG")
        .to_rgba8();
    compare::verdict(picture, &golden)
}

#[test]
fn scenes_match_their_golden_images() {
    let write = std::env::var(WRITE_GOLDEN).is_ok_and(|value| value == "write");
    let pictures = picture_folder();
    let mut painter = Painter::new();
    let mut tiles = Vec::new();
    let mut failures = Vec::new();
    for scene in scenes::all() {
        let picture = painter.scene(&scene);
        picture
            .save(pictures.join(format!("{}.png", scene.name)))
            .expect("the scene's picture is written");
        let verdict = judge(&scene, &picture, write);
        if verdict.fails() {
            failures.push(format!("{}: {}", scene.name, verdict.words()));
        }
        tiles.push(Tile::new(&scene, &picture, &verdict));
    }
    let sheet = ContactSheet::new(tiles);
    let sheet_path = pictures.join("contact-sheet.png");
    painter
        .view(sheet.size(), move || sheet)
        .save(&sheet_path)
        .expect("the contact sheet is written");
    assert!(
        failures.is_empty(),
        "scenes that differ from their golden images:\n{}\nRead the contact sheet {}; when the \
         change is wanted, run the test again with {WRITE_GOLDEN}=write and commit the golden \
         images.",
        failures.join("\n"),
        sheet_path.display()
    );
}

/// The window shows each page's drawing pixel for pixel, across the borders of its strips:
/// whole drawings at 100%, 150% and 50%, and a drawing whose typed line was redrawn and whose
/// other rows are crops of the earlier drawing's strips. Only the caret paints over the pages.
#[test]
fn pages_show_their_drawings_pixel_for_pixel() {
    let mut painter = Painter::new();
    let mut failures = Vec::new();
    for scene in scenes::drawn() {
        let (picture, shown) = painter.scene_and_drawings(&scene);
        assert!(!shown.pages.is_empty(), "{}: a page is drawn", scene.name);
        if scene.name == "typed-letter" {
            let page = &shown.pages[0];
            assert!(
                page.strips > page.images,
                "{}: the page shows crops of the earlier drawing ({} strips of {} images)",
                scene.name,
                page.strips,
                page.images
            );
        }
        failures.extend(
            shown
                .differences(&picture)
                .into_iter()
                .map(|line| format!("{}: {line}", scene.name)),
        );
    }
    assert!(
        failures.is_empty(),
        "pages that differ from their drawings:\n{}",
        failures.join("\n")
    );
}

/// The comparison's limit tells a caret one character away from a picture of the same scene,
/// and a second picture of the same scene is the same to the pixel.
#[test]
fn a_caret_one_character_away_is_a_change() {
    let mut painter = Painter::new();
    let caret = |at: usize| Scene {
        name: "caret",
        shows: "",
        document: || documents::built(&[documents::typed("The quick brown fox")]),
        act: match at {
            4 => |view, _, cx| view.set_selection(4, 4, cx),
            _ => |view, _, cx| view.set_selection(5, 5, cx),
        },
        menu: false,
    };
    let first = painter.scene(&caret(4));
    let again = painter.scene(&caret(4));
    let moved = painter.scene(&caret(5));
    assert_eq!(
        first, again,
        "the renderer draws a scene the same each time"
    );
    let (largest, _) = compare::differences(&first, &moved);
    println!("largest difference of a caret one character away: {largest:.4}");
    assert!(
        largest > 2.0 * LARGEST_SAME_DIFFERENCE,
        "a caret one character away differs by {largest:.4}, too close to the limit"
    );
}
