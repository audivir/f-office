//! The editor in a web page (`wasm32-unknown-unknown`): [`start_editor`] opens a document with
//! the editor chrome and the page's host, [`set_host_state`] changes the host,
//! [`document_docx`] gives the edited file, [`load_document`] opens a new version of the file in
//! place of the document, [`new_document_docx`] gives the file of a new document, and
//! [`run_command`] runs a command as its menu item does. For the live room,
//! [`set_remote_presences`] shows the other sessions of the document, [`local_presence`] gives the
//! reader's own, and [`jump_to_collaborator`] and [`set_following_collaborator`] go to a person.
//!
//! The editor holds no font: the page names the font files, which the editor fetches when it
//! starts. It runs on GPUI's single-threaded web platform, with or without `SharedArrayBuffer`.
//! It draws into the page's container element, such as the box below the page's own header, or
//! into the whole page when the page names none. Each key that the browser keeps for itself,
//! such as reload or the developer tools, goes to the browser before GPUI sees it.

#![cfg(target_family = "wasm")]

use std::cell::{Cell, RefCell};

use f_office_fonts::FontDb;
use gpui::{App, AppContext as _, ApplicationHandle, Modifiers, WindowHandle, WindowOptions};
use gpui_component::theme::Theme;
use js_sys::{Array, Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Element, EventTarget, HtmlElement, KeyboardEvent, Request, RequestInit, RequestMode, Response,
};

use crate::chrome::EditorShell;
use crate::chrome::browser_keys::{KeyHost, dom_keystroke, is_browser_reserved};
use crate::chrome::command::Command;
use crate::chrome::icons::IconAssets;
use crate::contract::EditorCommand;
use crate::doc::DocSession;
use crate::host::AppHost as _;
use crate::host::web::{
    WebHost, add_hosted_fonts, clear_hosted, hosted_apply_room_update, hosted_docx, hosted_follow,
    hosted_in_room, hosted_jump, hosted_local_presence, hosted_room_state_vector,
    hosted_take_room_update, keep_hosted, page_messages, page_theme, page_ui_font_bytes,
    page_ui_font_fallbacks, parse_byte_buffers, parse_messages, parse_string_list,
    replace_hosted_document, set_hosted_presences, start_unit, ui_font, update_host,
};
use crate::host::web_presence::{local_presence_object, presences_of, reduced_motion};
use crate::host::{font_families, hosted_view, open_document};
use crate::i18n::Catalog;
use crate::latency::web::EventStamps;
use crate::latency::{Disposition, LedgerSummary};
use crate::perf::{DrawMode, DrawTiming, PerfStats};
use crate::view::EditorSnapshot;

#[cfg(feature = "bench")]
mod room_bench;

/// Active capture-phase `keydown` guard registered on `document.body`; removed on [`Drop`].
struct KeyGuard {
    target: EventTarget,
    closure: Closure<dyn FnMut(KeyboardEvent)>,
}

impl Drop for KeyGuard {
    fn drop(&mut self) {
        let _ = self.target.remove_event_listener_with_callback_and_bool(
            "keydown",
            self.closure.as_ref().unchecked_ref(),
            true,
        );
    }
}

thread_local! {
    static APPLICATION: RefCell<Option<ApplicationHandle>> = const { RefCell::new(None) };
    /// The editor's window, whose chrome [`run_command`] runs commands in.
    static SHELL: RefCell<Option<WindowHandle<EditorShell>>> = const { RefCell::new(None) };
    /// The fonts that the page named, with their count of faces, for the files that it loads
    /// later.
    static PAGE_FONTS: RefCell<Option<(FontDb, usize)>> = const { RefCell::new(None) };
    /// The person's language when the editor started, which a new document's East Asian text
    /// takes.
    static PAGE_LOCALE: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The active browser-reserved-key listener, removed on [`destroy_editor`].
    static KEY_GUARD: RefCell<Option<KeyGuard>> = const { RefCell::new(None) };
    /// The listeners that stamp the browser's events for the input ledger, removed on
    /// [`destroy_editor`].
    static EVENT_STAMPS: RefCell<Option<EventStamps>> = const { RefCell::new(None) };
    /// The canvas element mounted into the host's container, removed on [`destroy_editor`].
    static MOUNTED_CANVAS: RefCell<Option<Element>> = const { RefCell::new(None) };
    /// Guards against concurrent overlapping [`start_editor`] calls while fonts/window initialize.
    static START_IN_FLIGHT: Cell<bool> = const { Cell::new(false) };
    /// The editor's last snapshot, which `window.__foffice_editor_state` shows.
    static SNAPSHOT: RefCell<Option<EditorSnapshot>> = const { RefCell::new(None) };
    /// The getter of `window.__foffice_editor_state`, defined with the first snapshot.
    static STATE_GETTER: RefCell<Option<Closure<dyn Fn() -> JsValue>>> =
        const { RefCell::new(None) };
}

/// Resets `START_IN_FLIGHT` on drop so early `?` returns never wedge future starts.
struct StartGuard;

impl StartGuard {
    fn acquire() -> Result<Self, JsValue> {
        START_IN_FLIGHT.with(|flag| {
            if flag.replace(true) {
                Err(JsValue::from_str("start_editor is already in progress"))
            } else {
                Ok(Self)
            }
        })
    }
}

impl Drop for StartGuard {
    fn drop(&mut self) {
        START_IN_FLIGHT.with(|flag| flag.set(false));
    }
}

/// Fetches a font URL lazily over HTTP and returns its raw TTF/OTF bytes.
async fn fetch_bytes(url: &str) -> Result<Vec<u8>, JsValue> {
    let window = web_sys::window().ok_or_else(|| JsValue::from_str("missing window"))?;
    let opts = RequestInit::new();
    opts.set_method("GET");
    opts.set_mode(RequestMode::Cors);
    let request = Request::new_with_str_and_init(url, &opts)?;
    let resp_value = JsFuture::from(window.fetch_with_request(&request)).await?;
    let resp: Response = resp_value.dyn_into()?;
    if !resp.ok() {
        return Err(JsValue::from_str(&format!(
            "font fetch failed ({}): {}",
            resp.status(),
            url
        )));
    }
    let buf = JsFuture::from(resp.array_buffer()?).await?;
    Ok(Uint8Array::new(&buf).to_vec())
}

/// Keeps the latest editor snapshot for `window.__foffice_editor_state`, the editor's state for
/// the page's tests, whose getter makes the state's object from it each time the page reads it,
/// so that a render copies nothing to the page, such as the body's text.
pub fn publish_snapshot(snap: EditorSnapshot) {
    SNAPSHOT.with(|kept| *kept.borrow_mut() = Some(snap));
    STATE_GETTER.with(|getter| {
        if getter.borrow().is_some() {
            return;
        }
        let Some(window) = web_sys::window() else {
            return;
        };
        let get = Closure::<dyn Fn() -> JsValue>::new(|| {
            SNAPSHOT.with(|kept| {
                kept.borrow()
                    .as_ref()
                    .map_or(JsValue::UNDEFINED, |snap| state_object(snap).into())
            })
        });
        let descriptor = Object::new();
        let _ = Reflect::set(&descriptor, &"get".into(), get.as_ref());
        let _ = Reflect::set(&descriptor, &"configurable".into(), &JsValue::TRUE);
        Object::define_property(&window, &"__foffice_editor_state".into(), &descriptor);
        *getter.borrow_mut() = Some(get);
    });
}

/// The editor's state for the page's tests, of the snapshot `snap`.
fn state_object(snap: &EditorSnapshot) -> Object {
    let obj = Object::new();
    let text = snap.text.to_string();
    let _ = Reflect::set(&obj, &"text".into(), &JsValue::from_str(&text));
    let _ = Reflect::set(
        &obj,
        &"selectionStart".into(),
        &JsValue::from_f64(snap.selection.start as f64),
    );
    let _ = Reflect::set(
        &obj,
        &"selectionEnd".into(),
        &JsValue::from_f64(snap.selection.end as f64),
    );
    let _ = Reflect::set(
        &obj,
        &"composing".into(),
        &JsValue::from_bool(snap.marked_range.is_some()),
    );
    let _ = Reflect::set(&obj, &"zoom".into(), &JsValue::from_f64(snap.zoom as f64));
    let _ = Reflect::set(
        &obj,
        &"scrollY".into(),
        &JsValue::from_f64(snap.scroll_y as f64),
    );
    let _ = Reflect::set(
        &obj,
        &"pageCount".into(),
        &JsValue::from_f64(snap.page_count as f64),
    );
    let _ = Reflect::set(
        &obj,
        &"layoutWaits".into(),
        &JsValue::from_bool(snap.layout_waits),
    );
    let _ = Reflect::set(
        &obj,
        &"fontFaceCount".into(),
        &JsValue::from_f64(snap.font_face_count as f64),
    );
    let _ = Reflect::set(
        &obj,
        &"imeEventsSeen".into(),
        &JsValue::from_f64(snap.ime_events_seen as f64),
    );
    let _ = Reflect::set(
        &obj,
        &"lastLayoutMs".into(),
        &JsValue::from_f64(snap.last_layout_ms),
    );
    let _ = Reflect::set(
        &obj,
        &"lastRasterMs".into(),
        &JsValue::from_f64(snap.last_raster_ms),
    );
    if let Some([x, y, w, h]) = snap.last_ime_bounds {
        let arr = Array::new();
        arr.push(&JsValue::from_f64(x as f64));
        arr.push(&JsValue::from_f64(y as f64));
        arr.push(&JsValue::from_f64(w as f64));
        arr.push(&JsValue::from_f64(h as f64));
        let _ = Reflect::set(&obj, &"lastImeBounds".into(), &arr);
    }
    let _ = Reflect::set(&obj, &"perf".into(), &perf_object(&snap.perf));
    obj
}

/// The timings of `perf` as the object `perf` of the editor's state on the page: `lastEdit`,
/// `lastSerializeMs`, `draws`, the newest last, `counts`, the kept drawings of each mode, and the
/// raster worker's place, `rasterPlace`, and its start, `rasterStartMs` and `rasterLoadMs`.
fn perf_object(perf: &PerfStats) -> Object {
    let obj = Object::new();
    if let Some(edit) = perf.last_edit {
        let last = Object::new();
        set_number(&last, "layoutMs", edit.layout_ms);
        let _ = Reflect::set(
            &last,
            &"fastPath".into(),
            &JsValue::from_bool(edit.fast_path),
        );
        let reason = |text: Option<String>| text.map_or(JsValue::NULL, |text| text.into());
        let bailout = edit.fast_path_bailout.map(|bailout| bailout.to_string());
        let _ = Reflect::set(&last, &"fastPathBailout".into(), &reason(bailout));
        let reflow = edit.reflow_reason.map(|reflow| reflow.to_string());
        let _ = Reflect::set(&last, &"reflowReason".into(), &reason(reflow));
        let converged = edit.converged_after_pages;
        let _ = Reflect::set(
            &last,
            &"convergedAfterPages".into(),
            &converged.map_or(JsValue::NULL, |pages| JsValue::from_f64(pages as f64)),
        );
        set_number(&last, "reflowedPages", edit.reflowed_pages as f64);
        set_number(&last, "changedPages", edit.changed_pages as f64);
        set_number(&last, "totalPages", edit.total_pages as f64);
        let _ = Reflect::set(&obj, &"lastEdit".into(), &last);
    }
    if let Some(serialize_ms) = perf.last_serialize_ms {
        set_number(&obj, "lastSerializeMs", serialize_ms);
    }
    let draws = Array::new();
    for draw in &perf.draws {
        draws.push(&draw_object(draw));
    }
    let _ = Reflect::set(&obj, &"draws".into(), &draws);
    let counts = Object::new();
    for mode in [
        DrawMode::Band,
        DrawMode::ShiftBlit,
        DrawMode::Whole,
        DrawMode::Preview,
    ] {
        set_number(&counts, mode.name(), perf.count(mode) as f64);
    }
    let _ = Reflect::set(&obj, &"counts".into(), &counts);
    if let Some(place) = perf.raster_place {
        let _ = Reflect::set(
            &obj,
            &"rasterPlace".into(),
            &JsValue::from_str(place.name()),
        );
    }
    if let Some(start) = perf.raster_start {
        set_number(&obj, "rasterStartMs", start.ms);
        set_number(&obj, "rasterLoadMs", start.load_ms);
    }
    let _ = Reflect::set(&obj, &"latency".into(), &latency_object(&perf.latency));
    obj
}

/// The input ledger's `summary` as the object `perf.latency` of the editor's state on the page:
/// `counts` of each disposition, `waiting`, `shown`, `coalescingRate`, `unpresented`, and
/// `lastPresented` with the last presented input's source, command and times in milliseconds.
fn latency_object(summary: &LedgerSummary) -> Object {
    let obj = Object::new();
    let counts = Object::new();
    for disposition in Disposition::ALL {
        set_number(
            &counts,
            disposition.name(),
            summary.count(disposition) as f64,
        );
    }
    let _ = Reflect::set(&obj, &"counts".into(), &counts);
    set_number(&obj, "waiting", summary.waiting as f64);
    set_number(&obj, "shown", summary.shown as f64);
    set_number(&obj, "coalescingRate", summary.coalescing_rate);
    set_number(&obj, "unpresented", summary.unpresented as f64);
    if let Some(record) = &summary.last_presented {
        let last = Object::new();
        let _ = Reflect::set(&last, &"source".into(), &JsValue::from_str(record.source));
        if let Some(command) = &record.command {
            let _ = Reflect::set(&last, &"command".into(), &JsValue::from_str(command));
        }
        if let Some(disposition) = record.disposition {
            let _ = Reflect::set(
                &last,
                &"disposition".into(),
                &JsValue::from_str(disposition.name()),
            );
        }
        set_number(&last, "inputAt", record.stamps.input_at);
        for (name, value) in [
            ("inputToCanvasUpdateMs", record.input_to_canvas_update_ms()),
            ("inputToVisibleFrameMs", record.input_to_visible_frame_ms()),
            ("workerRasterMs", record.worker_raster_ms),
        ] {
            if let Some(value) = value {
                set_number(&last, name, value);
            }
        }
        set_number(&last, "changedPages", record.required.len() as f64);
        let _ = Reflect::set(&obj, &"lastPresented".into(), &last);
    }
    obj
}

/// One drawing's timing as an object of the page's `perf.draws`.
fn draw_object(draw: &DrawTiming) -> Object {
    let obj = Object::new();
    set_number(&obj, "page", draw.page as f64);
    let _ = Reflect::set(&obj, &"mode".into(), &JsValue::from_str(draw.mode.name()));
    set_number(&obj, "dpi", f64::from(draw.dpi));
    set_number(&obj, "rasterMs", draw.raster_ms);
    set_number(&obj, "waitMs", draw.wait_ms);
    set_number(&obj, "takeMs", draw.take_ms);
    set_number(&obj, "regions", f64::from(draw.regions));
    set_number(&obj, "drawnRows", f64::from(draw.drawn_rows));
    set_number(&obj, "keptRows", f64::from(draw.kept_rows));
    set_number(&obj, "shiftRows", draw.shift_rows as f64);
    let _ = Reflect::set(&obj, &"place".into(), &JsValue::from_str(draw.place.name()));
    obj
}

/// Sets the field `name` of `obj` to the number `value`.
fn set_number(obj: &Object, name: &str, value: f64) {
    let _ = Reflect::set(obj, &name.into(), &JsValue::from_f64(value));
}

/// The element that the host's field `container` names, in which the editor draws; none when the
/// page leaves it out, and the editor then draws into the whole page.
fn page_container(host: &JsValue) -> Result<Option<HtmlElement>, JsValue> {
    let container = Reflect::get(host, &"container".into())?;
    if container.is_undefined() || container.is_null() {
        return Ok(None);
    }
    container
        .dyn_into::<HtmlElement>()
        .map(Some)
        .map_err(|_| JsValue::from_str("the host's container is not an element"))
}

/// The page's body.
fn page_body() -> Option<HtmlElement> {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.body())
}

/// The elements with the tag `tag`, such as `canvas`, that are children of the page's body now.
fn body_children(tag: &str) -> Vec<Element> {
    let Some(body) = page_body() else {
        return Vec::new();
    };
    let children = body.children();
    (0..children.length())
        .filter_map(|index| children.item(index))
        .filter(|child| child.tag_name().eq_ignore_ascii_case(tag))
        .collect()
}

/// Hands each key that the browser keeps for itself to the browser before GPUI sees it. GPUI
/// reads the keys from a text field of its own among the children of the page's body, which
/// `before` does not hold. This listener on the body runs before that field's own listener: for
/// a key that the browser keeps ([`is_browser_reserved`]), such as reload, a tab's key or the
/// developer tools, it stops the event on its way to the field and does not cancel it, so the
/// browser's own action runs and no view, dialog or menu item of the editor can cancel it.
fn guard_browser_keys(is_mac: bool, before: Vec<Element>) -> Result<KeyGuard, String> {
    let body = page_body().ok_or("the page has no body")?;
    let parent: Element = body.clone().into();
    let closure = Closure::<dyn FnMut(KeyboardEvent)>::new(move |event: KeyboardEvent| {
        let to_editor = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
            .is_some_and(|field| {
                field.tag_name().eq_ignore_ascii_case("textarea")
                    && field.parent_element().as_ref() == Some(&parent)
                    && !before.contains(&field)
            });
        let modifiers = Modifiers {
            control: event.ctrl_key(),
            alt: event.alt_key(),
            shift: event.shift_key(),
            platform: event.meta_key(),
            function: false,
        };
        let keystroke = dom_keystroke(&event.code(), &event.key(), modifiers);
        if to_editor && is_browser_reserved(&keystroke, is_mac) {
            event.stop_propagation();
        }
    });
    let target: EventTarget = body.into();
    target
        .add_event_listener_with_callback_and_bool(
            "keydown",
            closure.as_ref().unchecked_ref(),
            true,
        )
        .map_err(|error| format!("cannot listen for the browser's keys: {error:?}"))?;
    Ok(KeyGuard { target, closure })
}

/// Moves the canvas that GPUI added to the page's body, the one that `before` does not hold,
/// into `container`. The canvas fills the container, GPUI sizes the window to the canvas, and
/// the pointer's places are the canvas's own, so a page's header above the container moves
/// nothing.
fn mount_canvas(container: &HtmlElement, before: &[Element]) -> Result<Element, String> {
    let canvas = body_children("canvas")
        .into_iter()
        .find(|canvas| !before.contains(canvas))
        .ok_or("the editor's canvas is not in the page")?;
    container.append_child(&canvas).map(drop).map_err(|error| {
        format!("cannot move the editor's canvas into the container: {error:?}")
    })?;
    Ok(canvas)
}

/// Tears down the running web editor instance: removes the capture-phase key listener and the
/// listeners that stamp the events, closes the GPUI window, detaches the mounted canvas element,
/// and clears module-level handles.
#[wasm_bindgen]
pub fn destroy_editor() {
    KEY_GUARD.with(|slot| {
        let _ = slot.borrow_mut().take();
    });
    EVENT_STAMPS.with(|slot| {
        let _ = slot.borrow_mut().take();
    });
    clear_hosted();
    let shell = SHELL.with(|slot| slot.borrow_mut().take());
    if let Some(shell) = shell {
        APPLICATION.with(|slot| {
            if let Some(app) = slot.borrow().as_ref() {
                app.update(|cx| {
                    let _ = shell.update(cx, |_, window, _| window.remove_window());
                });
            }
        });
    }
    MOUNTED_CANVAS.with(|slot| {
        if let Some(canvas) = slot.borrow_mut().take() {
            canvas.remove();
        }
    });
    PAGE_FONTS.with(|slot| {
        let _ = slot.borrow_mut().take();
    });
    APPLICATION.with(|slot| {
        let _ = slot.borrow_mut().take();
    });
}

/// Starts the editor in the page: fetches the fonts at `font_urls` concurrently (the editor holds
/// no font), opens the DOCX file `docx`, or a new document when the page gives none, and puts the
/// editor chrome around it with the page's host `host`, which [`crate::host::web`] describes.
///
/// Resolves only after fonts are registered, the canvas is mounted, the browser key guard is
/// attached, and `open_window` has completed (so [`run_command`], [`page_state`], [`go_to_page`],
/// and [`focus_editor`] are immediately callable). Rejects cleanly on any initialization failure.
///
/// # Errors
///
/// The host has no `onAction` function or no `uiFont`, its `container` is not an element, its
/// `chrome`, `theme`, `unit` or `locale` does not read, no font that the page gave has the family
/// that `uiFont` names, the document cannot be read or laid out, or GPUI window/renderer startup
/// fails.
#[wasm_bindgen]
pub async fn start_editor(
    font_urls: Vec<String>,
    host: JsValue,
    docx: Option<Vec<u8>>,
) -> Result<(), JsValue> {
    console_error_panic_hook::set_once();
    let _start_guard = StartGuard::acquire()?;
    if APPLICATION.with(|slot| slot.borrow().is_some()) {
        destroy_editor();
    }
    gpui_platform::web_init();
    let chrome_font = ui_font(&host)?;
    let container = page_container(&host)?;
    let theme = page_theme(&host).map_err(|error| JsValue::from_str(&error))?;
    let unit = start_unit(&host).map_err(|error| JsValue::from_str(&error))?;
    let locale = crate::host::web::page_locale(&host).map_err(|error| JsValue::from_str(&error))?;
    let messages = page_messages(&host).map_err(|error| JsValue::from_str(&error))?;
    let ui_font_fallbacks =
        page_ui_font_fallbacks(&host).map_err(|error| JsValue::from_str(&error))?;
    let ui_font_bytes = page_ui_font_bytes(&host).map_err(|error| JsValue::from_str(&error))?;
    let catalog = Catalog::new(
        if locale.is_empty() {
            "en".to_owned()
        } else {
            locale.clone()
        },
        messages,
        ui_font_fallbacks,
    );
    PAGE_LOCALE.with(|slot| *slot.borrow_mut() = Some(locale));
    let host = WebHost::new(&host)?;

    let mut fonts = FontDb::new();
    let mut face_count = 0usize;
    let mut gpui_font_bytes: Vec<std::borrow::Cow<'static, [u8]>> = Vec::new();
    let fetched = futures::future::join_all(
        font_urls
            .iter()
            .map(|url| async move { (url.as_str(), fetch_bytes(url).await) }),
    )
    .await;
    for (url, result) in fetched {
        match result {
            Ok(bytes) => {
                if let Ok(added) = fonts.add_font(bytes.clone()) {
                    face_count += added.len();
                }
                gpui_font_bytes.push(std::borrow::Cow::Owned(bytes));
            }
            Err(error) => {
                web_sys::console::warn_1(&JsValue::from_str(&format!(
                    "F-Office editor: skipped font {url}: {error:?}"
                )));
            }
        }
    }

    let bytes = match docx {
        Some(bytes) => bytes,
        None => blank_docx()?,
    };
    let has_chrome_font = fonts
        .faces()
        .any(|(_, face)| face.family.eq_ignore_ascii_case(chrome_font.as_ref()));
    if !has_chrome_font {
        return Err(JsValue::from_str(&format!(
            "no font that the page gave has the family {chrome_font}, which uiFont names"
        )));
    }
    let families = font_families(&fonts);
    PAGE_FONTS.with(|slot| *slot.borrow_mut() = Some((fonts.clone(), face_count)));
    let (mut doc, mut viewport) = open_document(&bytes, fonts, face_count)
        .map_err(|err| JsValue::from_str(&format!("{err:#}")))?;
    if host.chrome_config().paper_only {
        viewport.set_paper_only(true);
    }
    // The unit is the view's before the host hears of it, so that the page hears only the
    // person's own choices.
    doc.dispatch(EditorCommand::SetMeasurementUnit(unit))
        .map_err(|refusal| JsValue::from_str(&format!("the unit was refused: {refusal:?}")))?;

    let mut editor_slot = Some((doc, viewport, host, families));
    let mut font_slot = Some((gpui_font_bytes, chrome_font, ui_font_bytes, catalog));
    let before = body_children("canvas");
    let mut fields_before = Some(body_children("textarea"));
    let (ready_tx, ready_rx) = futures::channel::oneshot::channel::<Result<(), String>>();
    let mut ready_tx = Some(ready_tx);
    let handle = gpui_platform::single_threaded_web()
        .with_assets(IconAssets)
        .run_embedded(move |cx| {
            let mut fail = |msg: String| {
                web_sys::console::error_1(&msg.clone().into());
                push_error(&msg);
                if let Some(tx) = ready_tx.take() {
                    let _ = tx.send(Err(msg));
                }
            };
            // The kit looks for the system's fonts when it starts. The page has none, and while
            // GPUI holds no font the kit changes nothing.
            gpui_component::init(cx);
            let Some((mut chrome_fonts, chrome_font, ui_font_bytes, catalog)) = font_slot.take()
            else {
                fail("editor initialization ran twice".to_owned());
                return;
            };
            Catalog::set(cx, catalog);
            // Register script-specific UI fallback fonts and the embedded 19-glyph Mac keycap
            // symbol fallback into GPUI's UI text system ONLY (never into FontDb or the
            // document font picker).
            chrome_fonts.extend(ui_font_bytes.into_iter().map(std::borrow::Cow::Owned));
            chrome_fonts.push(std::borrow::Cow::Borrowed(
                crate::theme::KBD_SYMBOLS_FONT_BYTES,
            ));
            if let Err(err) = cx.text_system().add_fonts(chrome_fonts) {
                fail(format!("cannot add the page's fonts: {err:#}"));
                return;
            }
            Theme::update(cx, |theme| {
                theme.font_family = chrome_font.clone();
                theme.mono_font_family = chrome_font;
            });
            let Some((doc, viewport, host, families)) = editor_slot.take() else {
                fail("editor state missing during startup".to_owned());
                return;
            };
            // GPUI made its canvas in the page's body before it called this function.
            if let Some(container) = &container {
                match mount_canvas(container, &before) {
                    Ok(canvas) => {
                        MOUNTED_CANVAS.with(|slot| *slot.borrow_mut() = Some(canvas));
                    }
                    Err(error) => {
                        fail(error);
                        return;
                    }
                }
            }
            // GPUI makes its text field with the window, after this guard.
            let fields = fields_before.take().unwrap_or_default();
            match guard_browser_keys(KeyHost::current(cx).is_mac(), fields) {
                Ok(guard) => {
                    KEY_GUARD.with(|slot| *slot.borrow_mut() = Some(guard));
                }
                Err(error) => {
                    fail(error);
                    return;
                }
            }
            match EventStamps::listen() {
                Ok(stamps) => {
                    EVENT_STAMPS.with(|slot| *slot.borrow_mut() = Some(stamps));
                }
                Err(error) => {
                    fail(error);
                    return;
                }
            }
            let tx = ready_tx.take();
            let task = cx.open_window(WindowOptions::default(), move |window, cx| {
                let hosted = hosted_view(doc, viewport, host, families, window, cx);
                if let Some(theme) = theme {
                    hosted.update(cx, |hosted, cx| hosted.set_theme(theme, cx));
                }
                keep_hosted(&hosted);
                cx.new(|cx| EditorShell::new(hosted, window, cx))
            });
            cx.spawn(async move |_cx| match task.await {
                Ok(shell) => {
                    SHELL.with(|slot| *slot.borrow_mut() = Some(shell));
                    if let Some(tx) = tx {
                        let _ = tx.send(Ok(()));
                    }
                }
                Err(err) => {
                    let msg = format!("open_window failed: {err:#}");
                    web_sys::console::error_1(&msg.clone().into());
                    push_error(&msg);
                    if let Some(tx) = tx {
                        let _ = tx.send(Err(msg));
                    }
                }
            })
            .detach();
        });

    APPLICATION.with(|slot| *slot.borrow_mut() = Some(handle));
    match ready_rx.await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(msg)) => {
            destroy_editor();
            Err(JsValue::from_str(&msg))
        }
        Err(_) => {
            destroy_editor();
            Err(JsValue::from_str(
                "editor startup aborted before window opened",
            ))
        }
    }
}

/// Changes the page's host: the fields that `state` holds, by the names that [`start_editor`]
/// takes, such as a new title or save state; the others stay.
///
/// The change waits until the editor's current event is done, so that the page may call it from
/// its `onAction` callback.
#[wasm_bindgen]
pub fn set_host_state(state: JsValue) {
    wasm_bindgen_futures::spawn_local(async move {
        APPLICATION.with(|slot| match slot.borrow().as_ref() {
            Some(app) => app.update(|cx| update_host(&state, cx)),
            None => push_error("set_host_state: the editor has not started"),
        });
    });
}

/// The DOCX file of the document as the person has edited it, for the page to save, share or
/// download.
///
/// It waits until the editor's current event is done, so that the page may call it from its
/// callbacks.
///
/// # Errors
///
/// The editor has not started, or the file cannot be written.
#[wasm_bindgen]
pub async fn document_docx() -> Result<Uint8Array, JsValue> {
    after_current_event().await?;
    let bytes = with_application(hosted_docx)?;
    Ok(Uint8Array::from(bytes.as_slice()))
}

/// The DOCX file of a new document, F-Office's blank document, which the page opens for New, as
/// its own file, before the editor starts or in place of the editor's document. It needs no
/// started editor.
///
/// # Errors
///
/// The blank document cannot be written.
#[wasm_bindgen]
pub fn new_document_docx() -> Result<Uint8Array, JsValue> {
    let bytes = blank_docx()?;
    Ok(Uint8Array::from(bytes.as_slice()))
}

/// F-Office's blank document as a DOCX file, which the editor opens once, as any other file.
/// Its East Asian text takes the language and the font of the person's language when that is
/// Japanese, Chinese or Korean ([`f_office::EastAsianDefaults::of_tag`]), as a new document of
/// Word set up for that language does: the page's `locale` when the editor started, or else
/// the browser's first language.
fn blank_docx() -> Result<Vec<u8>, JsValue> {
    let locale = PAGE_LOCALE
        .with(|slot| slot.borrow().clone())
        .or_else(crate::host::web::browser_language)
        .unwrap_or_default();
    let mut options = f_office::BlankDocument::default();
    options.east_asian = f_office::EastAsianDefaults::of_tag(&locale);
    f_office::blank_document(&options)
        .map_err(|err| JsValue::from_str(&format!("cannot make a new document: {err}")))
}

/// Returns the deduplicated list of font family names needed by `docx` (in layout priority
/// order) so a host page can preload document fonts alongside `WARM_FAMILIES` before calling
/// [`start_editor`].
///
/// # Errors
///
/// Returns an error if `docx` is not a readable OOXML package.
#[wasm_bindgen]
pub fn document_font_needs(docx: &[u8]) -> Result<Array, JsValue> {
    let package = f_office_opc::Package::open(docx, &f_office_opc::Limits::default())
        .map_err(|err| JsValue::from_str(&format!("cannot open docx package: {err}")))?;
    let prepared = f_office_docx::PreparedDocx::open(package, &f_office_docx::Options::default())
        .map_err(|err| JsValue::from_str(&format!("cannot scan docx fonts: {err}")))?;
    let mut seen = std::collections::BTreeSet::new();
    let out = Array::new();
    for (asked, tried, _) in prepared.font_needs() {
        let name = asked.or_else(|| tried.into_iter().next());
        if let Some(name) = name
            && !name.is_empty()
            && seen.insert(name.to_ascii_lowercase())
        {
            out.push(&JsValue::from_str(&name));
        }
    }
    Ok(out)
}

/// Adds raw TTF/OTF font buffers (`Uint8Array[]`) into the running editor's font database,
/// re-lays out the open document, and updates the toolbar's stand-in font label (for example
/// `Georgia [missing]` -> `Georgia [Gelasio CF]`). Returns the number of newly added faces.
///
/// # Errors
///
/// The editor has not started, `files` contains a non-`Uint8Array` element, or re-layout fails.
#[wasm_bindgen]
pub async fn add_fonts(files: Array) -> Result<usize, JsValue> {
    after_current_event().await?;
    let mut buffers = Vec::with_capacity(files.length() as usize);
    for item in files.iter() {
        let array: Uint8Array = item
            .dyn_into()
            .map_err(|_| JsValue::from_str("add_fonts expects an array of Uint8Array buffers"))?;
        buffers.push(array.to_vec());
    }
    let added = with_application(|cx| add_hosted_fonts(&buffers, cx))?;
    if added > 0 {
        PAGE_FONTS.with(|slot| {
            if let Some((db, face_count)) = slot.borrow_mut().as_mut() {
                for bytes in &buffers {
                    if let Ok(faces) = db.add_font(bytes.clone()) {
                        *face_count += faces.len();
                    }
                }
            }
        });
    }
    Ok(added)
}

/// Opens the DOCX file `docx` in place of the document, as when another writer, such as an
/// agent, changed the page's file: the view keeps its zoom, scroll position, settings and
/// focus, and the selection keeps its place in the text. The page's change callback is not
/// called, because the file is the page's own.
///
/// It waits until the editor's current event is done, so that the page may call it from its
/// callbacks.
///
/// # Errors
///
/// The editor has not started, or the file cannot be read or laid out.
#[wasm_bindgen]
pub async fn load_document(docx: Vec<u8>) -> Result<(), JsValue> {
    // The open's input of the input ledger begins when the page gives the bytes.
    let opened_at = crate::latency::now_ms();
    after_current_event().await?;
    let (fonts, face_count) = PAGE_FONTS
        .with(|slot| slot.borrow().clone())
        .ok_or_else(|| JsValue::from_str("the editor has not started"))?;
    let doc = DocSession::open_docx_bytes(fonts, face_count, &docx, Some(0))
        .map_err(|err| JsValue::from_str(&format!("{err:#}")))?;
    with_application(|cx| replace_hosted_document(doc, opened_at, cx))
}

/// Runs the command whose id is `id` as its menu item or key does: a command of the editor's
/// command table, such as `bold`, `align:center` or `print`, or the page's own menu item. The
/// focus goes back to the document, as after a menu item.
///
/// It waits until the editor's current event is done, so that the page may call it from its
/// callbacks.
///
/// # Errors
///
/// The editor has not started, no command has the id, or the editor does not offer the command
/// now, because the page hid it or its host does not support it.
#[wasm_bindgen]
pub async fn run_command(id: String) -> Result<(), JsValue> {
    after_current_event().await?;
    let shell = SHELL
        .with(|slot| *slot.borrow())
        .ok_or_else(|| JsValue::from_str("the editor has not started"))?;
    with_application(|cx| {
        shell
            .update(cx, |shell, window, cx| {
                let command = shell
                    .command_with_id(&id)
                    .ok_or_else(|| format!("no command of the editor has the id {id}"))?;
                if !shell.available(&command, cx) {
                    return Err(format!("the editor does not offer the command {id}"));
                }
                shell.run(command, window, cx);
                Ok(())
            })
            .map_err(|error| format!("the editor's window is closed: {error:#}"))?
    })
}

/// Returns the current 0-based page index and total page count (`{ page, pageCount }`) of the
/// running editor so host features such as Compare with Word and MCP `tab.focus` stay in sync.
///
/// # Errors
///
/// The editor has not started or its window is closed.
#[wasm_bindgen]
pub async fn page_state() -> Result<JsValue, JsValue> {
    after_current_event().await?;
    let shell = SHELL
        .with(|slot| *slot.borrow())
        .ok_or_else(|| JsValue::from_str("the editor has not started"))?;
    let (current, count) = with_application(|cx| {
        shell
            .read_with(cx, |shell, cx| {
                let pages = shell.state(cx).pages;
                (pages.current, pages.count)
            })
            .map_err(|error| format!("the editor's window is closed: {error:#}"))
    })?;
    let obj = Object::new();
    let _ = Reflect::set(&obj, &"page".into(), &JsValue::from_f64(current as f64));
    let _ = Reflect::set(&obj, &"pageCount".into(), &JsValue::from_f64(count as f64));
    Ok(obj.into())
}

/// Scrolls the running editor to the 0-based page index `page` (for host/MCP `tab.focus`).
///
/// # Errors
///
/// The editor has not started or its window is closed.
#[wasm_bindgen]
pub async fn go_to_page(page: usize) -> Result<(), JsValue> {
    after_current_event().await?;
    let shell = SHELL
        .with(|slot| *slot.borrow())
        .ok_or_else(|| JsValue::from_str("the editor has not started"))?;
    with_application(|cx| {
        shell
            .update(cx, |shell, window, cx| {
                shell.run(Command::Editor(EditorCommand::GoToPage(page)), window, cx);
            })
            .map_err(|error| format!("the editor's window is closed: {error:#}"))
    })
}

/// Inserts a PNG, JPEG, GIF, WebP or SVG image directly at the current selection in the running
/// editor.
///
/// # Errors
///
/// The editor has not started, its window is closed, or the image bytes are invalid/unsupported.
#[wasm_bindgen]
pub async fn insert_image(bytes: Vec<u8>, filename: Option<String>) -> Result<(), JsValue> {
    after_current_event().await?;
    let shell = SHELL
        .with(|slot| *slot.borrow())
        .ok_or_else(|| JsValue::from_str("the editor has not started"))?;
    with_application(|cx| {
        shell
            .update(cx, |shell, window, cx| {
                shell.run(
                    Command::Editor(EditorCommand::InsertImage { bytes, filename }),
                    window,
                    cx,
                );
            })
            .map_err(|error| format!("the editor's window is closed: {error:#}"))
    })
}

/// Restores keyboard focus to the running editor document (for host dialogs/header menus closing).
///
/// # Errors
///
/// The editor has not started or its window is closed.
#[wasm_bindgen]
pub async fn focus_editor() -> Result<(), JsValue> {
    after_current_event().await?;
    let shell = SHELL
        .with(|slot| *slot.borrow())
        .ok_or_else(|| JsValue::from_str("the editor has not started"))?;
    with_application(|cx| {
        shell
            .update(cx, |shell, window, cx| {
                shell.focus_document(window, cx);
            })
            .map_err(|error| format!("the editor's window is closed: {error:#}"))
    })
}

/// Shows the other sessions of the document, in place of the list before: the page's list of
/// presences ([`crate::host::web_presence`]) as the live room gives them, the reader's own
/// session left out. Each editor or commenter shows a caret, a selection and a name flag, and
/// each person an avatar in the header; the flags show and go at once when the system asks for
/// less motion.
///
/// It waits until the editor's current event is done, so that the page may call it from its
/// callbacks.
///
/// # Errors
///
/// The editor has not started, or the list does not read; the view then keeps the list before.
#[wasm_bindgen]
pub async fn set_remote_presences(presences: JsValue) -> Result<(), JsValue> {
    after_current_event().await?;
    let list = presences_of(&presences).map_err(|error| JsValue::from_str(&error))?;
    let fades = !reduced_motion();
    with_application(|cx| set_hosted_presences(list, fades, cx))
}

/// What the reader's session shares with the live room now, as `onPresenceChange` gives it:
/// `{ selection, viewTop, viewTopCursor }`.
///
/// # Errors
///
/// The editor has not started.
#[wasm_bindgen]
pub async fn local_presence() -> Result<JsValue, JsValue> {
    after_current_event().await?;
    let presence = with_application(hosted_local_presence)?;
    Ok(local_presence_object(&presence).into())
}

/// Jumps to the person `actor_id`, as a click on their avatar does: their caret one third down
/// the view, unless it is in view, or for a viewer the top of their view. Resolves to whether
/// the view had a place to go to.
///
/// # Errors
///
/// The editor has not started.
#[wasm_bindgen]
pub async fn jump_to_collaborator(actor_id: String) -> Result<bool, JsValue> {
    after_current_event().await?;
    with_application(|cx| hosted_jump(&actor_id, cx))
}

/// Follows the person `actor_id`, as their card's Follow button does, or ends follow mode with
/// `null`. Resolves to whether follow mode changed; `onFollowChange` hears each change.
///
/// # Errors
///
/// The editor has not started.
#[wasm_bindgen]
pub async fn set_following_collaborator(actor_id: Option<String>) -> Result<bool, JsValue> {
    after_current_event().await?;
    with_application(|cx| hosted_follow(actor_id.as_deref(), cx))
}

/// What the editor's document holds of the live room's shared document, as a state vector: that
/// of an empty document before [`collab_join`] and after [`collab_leave`].
///
/// # Errors
///
/// The editor has not started.
#[wasm_bindgen]
pub async fn collab_state_vector() -> Result<Uint8Array, JsValue> {
    after_current_event().await?;
    let vector = with_application(hosted_room_state_vector)?;
    Ok(Uint8Array::from(vector.as_slice()))
}

/// Makes the live room's document of the update `state`, which holds all of the room's shared
/// document, the editor's document, and drops what the editor did not hand over before: the
/// view keeps its zoom, scroll position, settings and focus, and the selection keeps its place
/// in the text, as [`load_document`] does. From then on each edit of the person goes into the
/// shared document, `onCollabChange` says when [`collab_take_update`] has operations to give,
/// and [`collab_apply_update`] takes the other copies' updates.
///
/// # Errors
///
/// The editor has not started, or `state` is no shared document whose file the editor can lay
/// out.
#[wasm_bindgen]
pub async fn collab_join(state: Vec<u8>) -> Result<(), JsValue> {
    let opened_at = crate::latency::now_ms();
    after_current_event().await?;
    let (fonts, face_count) = PAGE_FONTS
        .with(|slot| slot.borrow().clone())
        .ok_or_else(|| JsValue::from_str("the editor has not started"))?;
    let doc = DocSession::open_room(fonts, face_count, &state, Some(0))
        .map_err(|err| JsValue::from_str(&format!("{err:#}")))?;
    with_application(|cx| replace_hosted_document(doc, opened_at, cx))
}

/// Takes the update `update` of another copy of the live room into the editor's document: only
/// the paragraphs that it changes are laid out again, the person's selection and the line at the
/// top of the view stay at their text, and an undo still takes back only the person's own edits.
///
/// # Errors
///
/// The editor has not started, its document is in no live room, `update` is no update of the
/// room's shared document, or the document must join the room again.
#[wasm_bindgen]
pub async fn collab_apply_update(update: Vec<u8>) -> Result<(), JsValue> {
    after_current_event().await?;
    with_application(|cx| hosted_apply_room_update(&update, cx)).map(drop)
}

/// Forgets the live room's shared document after its epoch ended: the editor shows the last
/// version of the document, which the person edits alone from then on, with an empty undo
/// history. Nothing happens for a document in no room.
///
/// # Errors
///
/// The editor has not started, or the last version cannot be written or laid out.
#[wasm_bindgen]
pub async fn collab_leave() -> Result<(), JsValue> {
    let opened_at = crate::latency::now_ms();
    after_current_event().await?;
    if !with_application(hosted_in_room)? {
        return Ok(());
    }
    let docx = with_application(hosted_docx)?;
    let (fonts, face_count) = PAGE_FONTS
        .with(|slot| slot.borrow().clone())
        .ok_or_else(|| JsValue::from_str("the editor has not started"))?;
    let doc = DocSession::open_docx_bytes(fonts, face_count, &docx, Some(0))
        .map_err(|err| JsValue::from_str(&format!("{err:#}")))?;
    with_application(|cx| replace_hosted_document(doc, opened_at, cx))
}

/// The person's operations in the live room since the last take, as one update, or `null` for
/// none; a document in no room gives `null`.
///
/// # Errors
///
/// The editor has not started, the document must join the room again, or the update cannot be
/// written.
#[wasm_bindgen]
pub async fn collab_take_update() -> Result<Option<Uint8Array>, JsValue> {
    after_current_event().await?;
    let update = with_application(hosted_take_room_update)?;
    Ok(update.map(|bytes| Uint8Array::from(bytes.as_slice())))
}

/// Switches the running editor chrome's UI language and message catalog live without reloading
/// the document or mutating its `w:lang` XML.
///
/// Any `ui_font_bytes` supplied for non-Latin UI scripts are registered into GPUI's UI text
/// system ONLY (never into the document `FontDb` or font picker).
///
/// # Errors
///
/// The editor has not started, its window is closed, one of the JS arguments has the wrong type,
/// or registering UI fallback font bytes fails.
#[wasm_bindgen]
pub async fn set_locale(
    locale: String,
    messages: JsValue,
    ui_font_fallbacks: JsValue,
    ui_font_bytes: JsValue,
) -> Result<(), JsValue> {
    after_current_event().await?;
    let parsed_messages = parse_messages(&messages).map_err(|error| JsValue::from_str(&error))?;
    let parsed_fallbacks = parse_string_list(&ui_font_fallbacks, "uiFontFallbacks")
        .map_err(|error| JsValue::from_str(&error))?;
    let parsed_font_bytes = parse_byte_buffers(&ui_font_bytes, "uiFontBytes")
        .map_err(|error| JsValue::from_str(&error))?;
    let shell = SHELL
        .with(|slot| *slot.borrow())
        .ok_or_else(|| JsValue::from_str("the editor has not started"))?;
    let tag = if locale.is_empty() {
        "en".to_owned()
    } else {
        locale
    };
    PAGE_LOCALE.with(|slot| *slot.borrow_mut() = Some(tag.clone()));
    let catalog = Catalog::new(tag, parsed_messages, parsed_fallbacks);
    with_application(|cx| {
        if !parsed_font_bytes.is_empty() {
            let ui_fonts: Vec<std::borrow::Cow<'static, [u8]>> = parsed_font_bytes
                .into_iter()
                .map(std::borrow::Cow::Owned)
                .collect();
            crate::theme::register_ui_fonts(cx, ui_fonts)
                .map_err(|err| format!("cannot add UI fallback fonts: {err:#}"))?;
        }
        Catalog::set(cx, catalog);
        shell
            .update(cx, |shell, window, cx| {
                shell.refresh_locale(window, cx);
            })
            .map_err(|error| format!("the editor's window is closed: {error:#}"))?;
        cx.refresh_windows();
        Ok(())
    })
}

/// CamelCase alias of [`set_locale`] for JavaScript hosts calling `setLocale(...)`.
///
/// # Errors
///
/// See [`set_locale`].
#[wasm_bindgen(js_name = "setLocale")]
pub async fn set_locale_js(
    locale: String,
    messages: JsValue,
    ui_font_fallbacks: JsValue,
    ui_font_bytes: JsValue,
) -> Result<(), JsValue> {
    set_locale(locale, messages, ui_font_fallbacks, ui_font_bytes).await
}

/// Waits until the call that is running now ends: a resolved promise goes on after it, so a
/// call from the page's callback runs after the editor's event that called the callback.
async fn after_current_event() -> Result<(), JsValue> {
    JsFuture::from(Promise::resolve(&JsValue::UNDEFINED))
        .await
        .map(drop)
}

/// Runs `f` with the editor's app, and gives its error to the page.
fn with_application<R>(f: impl FnOnce(&mut App) -> Result<R, String>) -> Result<R, JsValue> {
    APPLICATION.with(|slot| match slot.borrow().as_ref() {
        Some(app) => app.update(f).map_err(|error| JsValue::from_str(&error)),
        None => Err(JsValue::from_str("the editor has not started")),
    })
}

fn push_error(msg: &str) {
    if let Some(window) = web_sys::window()
        && let Ok(arr) = Reflect::get(&window, &"__foffice_editor_errors".into())
        && let Ok(arr) = arr.dyn_into::<Array>()
    {
        arr.push(&JsValue::from_str(msg));
    }
}
