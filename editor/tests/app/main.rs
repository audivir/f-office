//! The whole app drawn on Mesa's software Vulkan driver (Lavapipe): the editor chrome around the
//! hosted view of a document that the edit session builds, with its pages laid out and drawn, in
//! the states that a person meets first: light and dark at 1600 pixels, 1280 pixels, the
//! toolbar's overflow at 768 pixels, the find bar with its count, a dialog, a menu and the link
//! popover. Each picture goes to `app/` in Cargo's temporary folder of the tests, and the contact
//! sheet of them all to `app-contact-sheet.png` there (`editor/target/tmp/`).

#![cfg(not(target_family = "wasm"))]

#[path = "../common/documents.rs"]
mod documents;
#[path = "../chrome/headless.rs"]
mod headless;
mod sheet;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use documents::{built, typed};
use f_office_editor::chrome::command::Command;
use f_office_editor::chrome::command_table::TopMenu;
use f_office_editor::chrome::{ChromeConfig, ChromeState, EditorShell};
use f_office_editor::contract::{
    BuiltInStyle, DocHost, EditorCommand, HostAction, HostCapabilities, LineSpacing, SyncStatus,
    ThemeMode, UiDialog,
};
use f_office_editor::doc::load_native_system_fonts;
use f_office_editor::host::{AppHost, HostedView, font_families, hosted_view, open_document};
use f_office_editor::view::EditorView;
use f_office_fonts::FontDb;
use gpui::{
    AnyWindowHandle, AppContext as _, Entity, HeadlessAppContext, Keystroke, SharedString, Window,
    WindowHandle, px, size,
};
use headless::{app, capture, click};
use image::RgbaImage;
use sheet::{ContactSheet, Tile};

/// The height of every window, in logical pixels.
const HEIGHT: f32 = 900.0;

/// The document's paragraphs: a heading, a paragraph with 12 pt before it, 6 pt after it and
/// lines of 1.15, three bullets, and a paragraph that ends with a link.
const PARAGRAPHS: [&str; 6] = [
    "Quarterly plan",
    "This plan sets the goals of the next quarter. Each goal has an owner and a date, and the \
     team reads the plan every week.",
    "Ship the editor in the browser and on the desktop",
    "Measure every page against Word",
    "Write the plan of the next quarter",
    "Read the whole plan on ",
];

/// The text of the link at the end of the last paragraph.
const LINK_TEXT: &str = "the team's page";

/// The word that the find bar looks for.
const QUERY: &str = "plan";

/// The document, built through the edit session.
fn document() -> Vec<u8> {
    let [heading, body, first, second, third, last] = PARAGRAPHS;
    built(&[
        EditorCommand::ApplyStyle(BuiltInStyle::Heading(1)),
        typed(heading),
        EditorCommand::SplitParagraph,
        EditorCommand::ApplyStyle(BuiltInStyle::Normal),
        typed(body),
        EditorCommand::SetParagraphSpacing {
            line_spacing: Some(LineSpacing::Auto(276)),
            space_before_twips: Some(240),
            space_after_twips: Some(120),
        },
        EditorCommand::SplitParagraph,
        EditorCommand::ToggleBulletedList,
        typed(first),
        EditorCommand::SplitParagraph,
        typed(second),
        EditorCommand::SplitParagraph,
        typed(third),
        EditorCommand::SplitParagraph,
        EditorCommand::ToggleBulletedList,
        typed(last),
        EditorCommand::ApplyLink {
            url: "https://example.com/plan".to_owned(),
            text: Some(LINK_TEXT.to_owned()),
            tooltip: None,
        },
    ])
}

/// The offset in the body's text of `at` in paragraph `paragraph`, where each paragraph ends
/// with a line end.
fn offset(paragraph: usize, at: &str) -> usize {
    let before: usize = PARAGRAPHS[..paragraph]
        .iter()
        .map(|text| text.len() + 1)
        .sum();
    let within = PARAGRAPHS[paragraph]
        .find(at)
        .unwrap_or_else(|| panic!("paragraph {paragraph} holds {at:?}"));
    before + within
}

/// A host that offers every host action and has a person signed in, as the web app's host does,
/// with the chrome that its page chose.
struct SheetHost {
    chrome: ChromeConfig,
}

impl DocHost for SheetHost {
    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities::web()
    }

    fn document_title(&self) -> &str {
        "Quarterly plan"
    }

    fn sync_status(&self) -> SyncStatus {
        SyncStatus::Saved
    }

    fn connected_agent_count(&self) -> usize {
        1
    }

    fn send_action(&mut self, _: HostAction) {}

    fn save_docx(&mut self, _: &[u8]) -> Result<(), String> {
        Ok(())
    }
}

impl AppHost for SheetHost {
    fn chrome_config(&self) -> &ChromeConfig {
        &self.chrome
    }
}

/// A state of the app for the sheet.
struct AppState {
    /// The state's name, which also names its picture.
    name: &'static str,
    /// What the picture shows, for the sheet.
    shows: &'static str,
    /// The window's width, in logical pixels.
    width: f32,
    /// The theme of the chrome and the pages.
    theme: ThemeMode,
    /// Whether the chrome draws no header, as below the header of f-office.org's `/docs`.
    embedded: bool,
    /// Puts the app in the state, and says what the test checked of it.
    act: fn(&mut HeadlessAppContext, &OpenApp) -> String,
}

/// The app's window, with its chrome and the editor's view in it.
struct OpenApp {
    handle: AnyWindowHandle,
    shell: Entity<EditorShell>,
    view: Entity<EditorView>,
}

/// The fonts of the pages, which the system's open fonts give, loaded once.
struct PageFonts {
    fonts: FontDb,
    face_count: usize,
    families: Vec<SharedString>,
}

/// Every state, in the order of the sheet.
fn states() -> Vec<AppState> {
    vec![
        AppState {
            name: "light-1600",
            shows: "Light at 1600 pixels, words of the body selected",
            width: 1600.0,
            theme: ThemeMode::Light,
            embedded: false,
            act: select_goals,
        },
        AppState {
            name: "dark-1600",
            shows: "Dark at 1600 pixels, words of the body selected",
            width: 1600.0,
            theme: ThemeMode::Dark,
            embedded: false,
            act: select_goals,
        },
        AppState {
            name: "light-1280",
            shows: "1280 pixels, the caret in the link and its chip",
            width: 1280.0,
            theme: ThemeMode::Light,
            embedded: false,
            act: |cx, app| {
                let at = offset(5, "on ") + "on the ".len();
                select(cx, app, at, at);
                let state = state(cx, app);
                assert_eq!(
                    state.format.active_link_url.as_deref(),
                    Some("https://example.com/plan"),
                    "the caret is in the link"
                );
                "the chip shows the link's address".to_owned()
            },
        },
        AppState {
            name: "overflow-768",
            shows: "768 pixels, the toolbar's overflow open",
            width: 768.0,
            theme: ThemeMode::Light,
            embedded: false,
            act: |cx, app| {
                // The overflow button, in the toolbar's pill below the 64-pixel header.
                click(cx, app.handle, 617.0, 85.0);
                settle(cx, app.handle);
                let open = cx.read_entity(&app.shell, |shell, _| shell.overflow_open());
                assert!(open, "the click on the overflow button opens it");
                "the overflow is open".to_owned()
            },
        },
        AppState {
            name: "find-plan",
            shows: "The find bar, \"plan\" typed: the count, the first match selected",
            width: 1280.0,
            theme: ThemeMode::Light,
            embedded: false,
            act: |cx, app| {
                run(cx, app, EditorCommand::OpenFind);
                type_text(cx, app.handle, QUERY);
                let find = state(cx, app).find;
                let expected: usize = PARAGRAPHS
                    .iter()
                    .map(|text| text.to_lowercase().matches(QUERY).count())
                    .sum();
                assert_eq!(find.matches, expected, "every match of {QUERY:?}");
                assert_eq!(find.current, Some(0), "the first match is current");
                format!("1 of {} matches", find.matches)
            },
        },
        AppState {
            name: "custom-spacing",
            shows: "Custom spacing of the body: 1.15 lines, 12 pt before, 6 pt after",
            width: 1280.0,
            theme: ThemeMode::Light,
            embedded: false,
            act: |cx, app| {
                let at = offset(1, "goals");
                select(cx, app, at, at);
                let format = state(cx, app).format;
                assert_eq!(format.space_before_twips, Some(240));
                assert_eq!(format.space_after_twips, Some(120));
                run(cx, app, EditorCommand::OpenSpacing);
                let dialog = state(cx, app).view.active_dialog;
                assert_eq!(dialog, Some(UiDialog::CustomSpacing));
                "the dialog starts from the paragraph's spacing".to_owned()
            },
        },
        AppState {
            name: "format-menu",
            shows: "The Format menu open",
            width: 1280.0,
            theme: ThemeMode::Light,
            embedded: false,
            act: |cx, app| {
                let shell = &app.shell;
                cx.update_window(app.handle, |_, window, cx| {
                    shell.update(cx, |shell, cx| shell.open_menu(TopMenu::Format, window, cx));
                })
                .expect("the window opens the menu");
                settle(cx, app.handle);
                let open = cx.read_entity(shell, |shell, _| shell.open_menu_title());
                assert_eq!(open, Some(TopMenu::Format));
                "the menu is open".to_owned()
            },
        },
        AppState {
            name: "link-popover",
            shows: "Ctrl+K with the caret in \"editor\": the word selected, the popover below",
            width: 1280.0,
            theme: ThemeMode::Light,
            embedded: false,
            act: |cx, app| {
                let at = offset(2, "editor") + 2;
                select(cx, app, at, at);
                run(cx, app, EditorCommand::OpenLinkPopover);
                let state = state(cx, app);
                assert_eq!(state.view.active_dialog, Some(UiDialog::LinkPopover));
                assert!(state.has_selection, "the popover selects the word");
                assert_eq!(state.link_text, "editor");
                "the word is selected, and Text starts with it".to_owned()
            },
        },
        AppState {
            name: "embedded-1280",
            shows: "As f-office.org's /docs embeds it below its own header: the menu bar on top",
            width: 1280.0,
            theme: ThemeMode::Light,
            embedded: true,
            act: |cx, app| {
                let rename = cx.read_entity(&app.shell, |shell, cx| {
                    shell.available(&Command::Editor(EditorCommand::FocusTitle), cx)
                });
                assert!(rename, "Rename goes to the page's title field");
                select_goals(cx, app)
            },
        },
    ]
}

/// Selects "goals of the next quarter" in the body.
fn select_goals(cx: &mut HeadlessAppContext, app: &OpenApp) -> String {
    let start = offset(1, "goals");
    let end = start + "goals of the next quarter".len();
    select(cx, app, start, end);
    let words = state(cx, app).words;
    let selected = words.selection.map(|count| count.words);
    assert_eq!(selected, Some(5), "five words are selected");
    format!(
        "{} of {} words selected",
        selected.unwrap_or_default(),
        words.document.words
    )
}

/// The system's open fonts, for the pages.
fn page_fonts() -> PageFonts {
    let (fonts, face_count) = load_native_system_fonts();
    assert!(face_count > 0, "the pages need the system's open fonts");
    let families = font_families(&fonts);
    PageFonts {
        fonts,
        face_count,
        families,
    }
}

/// Opens the app's window of the state's width on `docx`, as the app does, in the state's theme,
/// and without the chrome's header for an embedded state.
fn open_app(
    cx: &mut HeadlessAppContext,
    fonts: &PageFonts,
    docx: &[u8],
    app_state: &AppState,
) -> OpenApp {
    let (width, theme) = (app_state.width, app_state.theme);
    let mut chrome = ChromeConfig::full();
    chrome.header = !app_state.embedded;
    let (doc, viewport) = open_document(docx, fonts.fonts.clone(), fonts.face_count)
        .expect("the app opens the document");
    let families = fonts.families.clone();
    let slot: Rc<RefCell<Option<Entity<HostedView<SheetHost>>>>> = Rc::default();
    let kept = slot.clone();
    let window: WindowHandle<EditorShell> = cx
        .open_window(size(px(width), px(HEIGHT)), move |window, cx| {
            let hosted = hosted_view(doc, viewport, SheetHost { chrome }, families, window, cx);
            *kept.borrow_mut() = Some(hosted.clone());
            cx.new(|cx| EditorShell::new(hosted, window, cx))
        })
        .expect("a headless window opens");
    let handle: AnyWindowHandle = window.into();
    cx.simulate_window_scale_factor_change(handle, 1.0);
    let shell = window.entity(cx).expect("the window's view");
    let hosted = slot
        .borrow()
        .clone()
        .expect("the window made the hosted view");
    let view = cx.read_entity(&hosted, |hosted, _| hosted.view().clone());
    let app = OpenApp {
        handle,
        shell,
        view,
    };
    settle(cx, handle);
    run(cx, &app, EditorCommand::SetTheme(theme));
    app
}

/// Runs the window's tasks, then draws a frame after them: the first frame gives the viewport
/// its size, and the frame after it places and draws the pages.
fn settle(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(handle, |_, window, _| window.refresh())
        .expect("the window is open");
    cx.run_until_parked();
}

/// What the chrome shows.
fn state(cx: &mut HeadlessAppContext, app: &OpenApp) -> ChromeState {
    cx.read_entity(&app.shell, |shell, cx| shell.state(cx))
}

/// Runs an editor command as a menu item or a key does.
fn run(cx: &mut HeadlessAppContext, app: &OpenApp, command: EditorCommand) {
    let shell = &app.shell;
    cx.update_window(app.handle, |_, window: &mut Window, cx| {
        shell.update(cx, |shell, cx| {
            shell.run(Command::Editor(command), window, cx);
        });
    })
    .expect("the window runs the command");
    settle(cx, app.handle);
}

/// Selects from `anchor` to `focus`, offsets in the body's text, as a press and a drag do.
fn select(cx: &mut HeadlessAppContext, app: &OpenApp, anchor: usize, focus: usize) {
    let view = &app.view;
    cx.update_window(app.handle, |_, _, cx| {
        view.update(cx, |view, cx| view.set_selection(anchor, focus, cx));
    })
    .expect("the window is open");
    settle(cx, app.handle);
}

/// Types `text` into the focused field, one key at a time.
fn type_text(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, text: &'static str) {
    for (start, character) in text.char_indices() {
        let key = text
            .get(start..start + character.len_utf8())
            .expect("a character of the text");
        let keystroke = Keystroke::parse(key).expect("a key of one character");
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_keystroke(keystroke, cx);
        })
        .expect("the window takes the key");
        cx.run_until_parked();
    }
    settle(cx, handle);
}

/// The mean of the red, green and blue values of the band of rows from `top` to `bottom`.
fn brightness(image: &RgbaImage, top: u32, bottom: u32) -> f64 {
    let mut sum = 0u64;
    let mut count = 0u64;
    for y in top..bottom.min(image.height()) {
        for x in 0..image.width() {
            let [r, g, b, _] = image.get_pixel(x, y).0;
            sum += u64::from(r) + u64::from(g) + u64::from(b);
            count += 3;
        }
    }
    sum as f64 / count.max(1) as f64
}

/// The folder of the pictures and the sheet: Cargo's temporary folder of the tests.
fn folder() -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).to_path_buf();
    std::fs::create_dir_all(folder.join("app")).expect("the folder of the pictures");
    folder
}

#[test]
fn the_whole_app_draws_its_states_and_their_contact_sheet() {
    let folder = folder();
    let docx = document();
    let fonts = page_fonts();
    let mut cx = app();
    let mut tiles = Vec::new();
    let mut header_brightness = Vec::new();
    for app_state in states() {
        let open = open_app(&mut cx, &fonts, &docx, &app_state);
        let checked = (app_state.act)(&mut cx, &open);
        settle(&mut cx, open.handle);
        let picture = capture(&mut cx, open.handle);
        let path = folder.join("app").join(format!("{}.png", app_state.name));
        picture.save(&path).expect("the picture saves");
        if app_state.width == 1600.0 {
            header_brightness.push((app_state.theme, brightness(&picture, 0, 120)));
        }
        tiles.push(Tile::new(
            app_state.name,
            app_state.shows,
            checked,
            &picture,
            path,
        ));
    }
    match header_brightness.as_slice() {
        [(ThemeMode::Light, light), (ThemeMode::Dark, dark)] => {
            assert!(
                dark < light,
                "the dark chrome is darker: {dark} against {light}"
            );
        }
        other => panic!("one light and one dark picture at 1600 pixels: {other:?}"),
    }

    let sheet = ContactSheet::new(tiles);
    let sheet_size = sheet.size();
    let window = cx
        .open_window(sheet_size, move |_, cx| cx.new(|_| sheet))
        .expect("a window for the sheet");
    let handle: AnyWindowHandle = window.into();
    cx.simulate_window_scale_factor_change(handle, 1.0);
    // The sheet loads the saved pictures as it draws, and draws again when they are in.
    settle(&mut cx, handle);
    let picture = capture(&mut cx, handle);
    let path = folder.join("app-contact-sheet.png");
    picture.save(&path).expect("the sheet saves");
}
