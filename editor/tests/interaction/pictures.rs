//! A picture comes into the pages from Insert > Image, from a paste of a clipboard that holds a
//! picture and no text, and from a picture file dropped on the pages, where it goes to the drop's
//! point. It draws at once, and the file that the editor writes holds it when it opens again.

use std::io::Cursor;
use std::path::PathBuf;

use f_office_editor::contract::EditorCommand;
use f_office_editor::doc::{DocSession, load_native_system_fonts};
use f_office_editor::view::EditorView;
use gpui::{
    ClipboardItem, Entity, ExternalPaths, FileDropEvent, Image, ImageFormat, TestAppContext,
    VisualTestContext,
};
use smallvec::smallvec;

use crate::support::{caret_point, dispatch, open, place_caret, plain, secondary_key, text};

/// The character that stands for a picture in the body text.
const PICTURE: char = '\u{FFFC}';

/// A file of `format` of `width` by `height` pixels of one color.
fn picture(format: image::ImageFormat, width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    image::RgbaImage::from_pixel(width, height, image::Rgba([0x22, 0x66, 0xCC, 0xFF]))
        .write_to(&mut Cursor::new(&mut bytes), format)
        .expect("the test encodes its picture");
    bytes
}

/// The pictures that the first page of `doc` draws.
fn pictures_drawn(doc: &DocSession) -> usize {
    doc.engine_page(0)
        .expect("the first page")
        .items()
        .iter()
        .filter(|item| matches!(item, f_office_paint::Item::Image(_)))
        .count()
}

/// The pictures that the view's first page draws now.
fn pictures_shown(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> usize {
    view.read_with(cx, |view, _| pictures_drawn(view.doc()))
}

/// A file of the test's own in the system's folder for temporary files, written with `bytes`.
fn temporary_file(name: &str, bytes: &[u8]) -> PathBuf {
    let path = std::env::temp_dir().join(format!("f-office-editor-{}-{name}", std::process::id()));
    std::fs::write(&path, bytes).expect("the test writes its file");
    path
}

#[gpui::test]
fn insert_image_draws_png_and_gif_pictures_at_once_and_the_written_file_keeps_them(
    cx: &mut TestAppContext,
) {
    let (view, cx) = open(cx, &plain(&["Before", "After"]));
    place_caret(&view, cx, "Before".len());
    dispatch(
        &view,
        cx,
        EditorCommand::InsertImage {
            bytes: picture(image::ImageFormat::Png, 64, 48),
            filename: Some("chart.png".to_owned()),
        },
    );
    assert_eq!(text(&view, cx), format!("Before{PICTURE}\nAfter"));
    assert_eq!(pictures_shown(&view, cx), 1, "the picture draws at once");
    dispatch(
        &view,
        cx,
        EditorCommand::InsertImage {
            bytes: picture(image::ImageFormat::Gif, 48, 32),
            filename: Some("logo.gif".to_owned()),
        },
    );
    let edited = text(&view, cx);
    assert_eq!(edited, format!("Before{PICTURE}{PICTURE}\nAfter"));
    assert_eq!(pictures_shown(&view, cx), 2, "a GIF picture draws too");

    let bytes = view
        .read_with(cx, |view, _| view.doc().build_docx_bytes())
        .expect("the editor writes the document");
    let (fonts, face_count) = load_native_system_fonts();
    let reopened =
        DocSession::open_docx_bytes(fonts, face_count, &bytes, None).expect("the file opens again");
    assert_eq!(reopened.flat_text().to_string(), edited);
    assert_eq!(
        pictures_drawn(&reopened),
        2,
        "the written file holds both pictures"
    );
}

#[gpui::test]
fn a_paste_inserts_the_clipboard_s_picture_unless_the_clipboard_holds_text(
    cx: &mut TestAppContext,
) {
    let (view, cx) = open(cx, &plain(&["one", "two"]));
    place_caret(&view, cx, "one".len());
    let png = Image::from_bytes(ImageFormat::Png, picture(image::ImageFormat::Png, 32, 32));
    cx.write_to_clipboard(ClipboardItem::new_image(&png));
    // A paste without formatting pastes text only, and the clipboard holds none.
    cx.simulate_keystrokes(&secondary_key("secondary-shift-v"));
    assert_eq!(text(&view, cx), "one\ntwo");
    cx.simulate_keystrokes(&secondary_key("secondary-v"));
    assert_eq!(text(&view, cx), format!("one{PICTURE}\ntwo"));
    assert_eq!(pictures_shown(&view, cx), 1);

    // A clipboard with text of its own pastes the text, as Word does.
    cx.write_to_clipboard(ClipboardItem::new_string("text".to_owned()));
    cx.simulate_keystrokes(&secondary_key("secondary-v"));
    assert_eq!(text(&view, cx), format!("one{PICTURE}text\ntwo"));
    assert_eq!(pictures_shown(&view, cx), 1);
}

#[gpui::test]
fn a_dropped_picture_file_goes_to_the_drop_s_point_and_other_files_insert_nothing(
    cx: &mut TestAppContext,
) {
    let (view, cx) = open(cx, &plain(&["first line", "second line"]));
    let start = "first line\nsecond ".len();
    let at = caret_point(&view, cx, start);
    place_caret(&view, cx, 0);
    let document = temporary_file("notes.docx", b"PK not a picture");
    let png = temporary_file("drop.png", &picture(image::ImageFormat::Png, 40, 30));
    for path in [&document, &png] {
        cx.simulate_event(FileDropEvent::Entered {
            position: at,
            paths: ExternalPaths(smallvec![path.clone()]),
        });
        cx.simulate_event(FileDropEvent::Submit { position: at });
        cx.run_until_parked();
        if path == &document {
            assert_eq!(
                text(&view, cx),
                "first line\nsecond line",
                "a document inserts nothing"
            );
        }
    }
    assert_eq!(text(&view, cx), format!("first line\nsecond {PICTURE}line"));
    assert_eq!(pictures_shown(&view, cx), 1);
    for path in [document, png] {
        std::fs::remove_file(path).expect("the test removes its file");
    }
}
