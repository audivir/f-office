//! The host of the browser: the page's JavaScript gives the title, the save state, the connected
//! agents and which host actions it offers, and takes each host action through its callback,
//! where the React app opens its panels.
//!
//! The page passes its host as an object (`uiFont`, the family of the page's fonts in which the
//! editor draws its own controls, `title`, `sync` and `syncDetail`, `agents`, `capabilities`
//! with `share`, `connectAgent`, `openDocumentList`, `print` and `moveToTrash`, `theme`, `unit`,
//! `onAction`, and the callbacks `onDocumentChange`, `onSave`, `onFirstFrame`, `onFormatChange`,
//! `onChromeChange`, `onUnitChange`, `onError`, `onFontsNeeded`, `onPresenceChange` and
//! `onFollowChange`, which it may leave out) and
//! changes it later with the same names. The action callback gets each action as an object with
//! its `type` and its text fields, as [`super::message`] names them; Download, the four exports
//! (PDF, Word, plain text and Markdown) and Print also carry the file's `fileName` and its
//! `bytes`, which the view writes, the PDF for Print, and the
//! page's own menu items arrive as `{ type: "custom", id }`. Without the chrome's header, File >
//! Rename arrives as `{ type: "rename" }`, and the page puts the focus in its own title field.
//! `onDocumentChange` gets `{ revision }`, the document's new revision, after each edit, undo or
//! redo, and the page then asks for the edited file when it needs it ([`hosted_docx`]); `onSave`
//! gets the file to save (`fileName`, `bytes` and the `revision` that the file holds) when the
//! person saves, so that a page that saves in the background marks only that revision saved and
//! an edit made meanwhile unsaved; `onFirstFrame` is called once, when the editor
//! has drawn a page of the document; `onFormatChange` gets the selection's formatting
//! ([`super::message::format_fields`]) each time it changes; and `onChromeChange` gets
//! `{ compact }` ([`super::message::chrome_fields`]) each time the person hides or shows the
//! menus, so that the page's own header hides and shows with them. `onPresenceChange` gets the
//! reader's presence for the live room ([`super::web_presence::local_presence_object`]) each
//! time its selection or the first line of its view changes, at most once every
//! [`super::PRESENCE_SEND_MS`], and `onFollowChange` gets `{ actorId }`
//! ([`super::web_presence::following_object`]) each time follow mode starts or ends. `theme`
//! (`system`, `light` or `dark`) sets the editor's theme, as the page's own theme button does.
//!
//! The unit of the rulers and of the dialogs' lengths ([`MeasurementUnit`]) is the page's `unit`
//! (`in`, `cm` or `mm`) when it gives one. Without it, the editor starts in the unit of the
//! page's `locale`, a language tag such as `en-GB`, or else of the browser's first language
//! ([`start_unit`]). `onUnitChange` gets `{ unit }` ([`super::message::unit_fields`]) each time the
//! person chooses another unit, in View > Measurement units or in Page setup, and never for the
//! unit that the editor starts with or that the page sets: a page that keeps the person's choice,
//! as in `localStorage`, and gives it back as `unit` at the next start, keeps the unit of the
//! language until the person chooses one.
//!
//! The page's fields and dialogs lie beside the editor and take the keyboard from it. After the
//! rename, a page item and the actions that the page answers with a field, a dialog or a list of
//! its own (Open, the document list, Share, Connect agent, Move to trash and About), the editor
//! holds no focus, so that it does not take the keyboard back; the page gives it back with
//! `focus_editor` when the person is done, and a click in the document gives it back too.
//!
//! At the start only, the object may also hold `chrome` ([`chrome_config`]): which rows the
//! editor draws, the commands that it hides and the page's own menu items, and `locale`.

use std::cell::RefCell;
use std::rc::Rc;

use futures::channel::oneshot;
use gpui::{App, Context, Entity, SharedString, WeakEntity, Window};
use js_sys::{Array, Function, Object, Reflect, Uint8Array};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast as _, JsValue};
use web_sys::HtmlInputElement;

use super::message::{
    CUSTOM_TYPE, FormatValue, RENAME_TYPE, action_message, chrome_fields, format_fields,
    strip_docx_extension, sync_of_name_with_modified, unit_fields,
};
use super::web_presence::{following_object, local_presence_object};
use super::{AppHost, HostedView, log_error};
use crate::chrome::command::theme_of_name;
use crate::chrome::command_table::TopMenu;
use crate::chrome::measure::unit_of_name;
use crate::chrome::{ChromeConfig, CustomItem};
use crate::contract::{
    DocHost, EditingAccess, HostAction, HostCapabilities, MeasurementUnit, SelectionFormat,
    SyncStatus, ThemeMode,
};
use crate::doc::DocSession;
use crate::export::{DocumentRevision, DocxExportJob, PdfExportJob};
use crate::presence::{LocalPresence, Presence, Role};
use crate::view::EditorView;

/// The host of the editor in a web page.
pub struct WebHost {
    title: String,
    sync: SyncStatus,
    agents: usize,
    capabilities: HostCapabilities,
    chrome: ChromeConfig,
    on_action: Function,
    callbacks: PageCallbacks,
    /// The person's name, which their suggestions and comments record.
    author: Option<String>,
    /// What the person may do with the document, from their role in the file's room.
    access: EditingAccess,
}

/// The page's callbacks besides `onAction`, each of which it may leave out.
#[derive(Default)]
struct PageCallbacks {
    document_change: Option<Function>,
    save: Option<Function>,
    first_frame: Option<Function>,
    format_change: Option<Function>,
    chrome_change: Option<Function>,
    unit_change: Option<Function>,
    error: Option<Function>,
    fonts_needed: Option<Function>,
    presence_change: Option<Function>,
    follow_change: Option<Function>,
    collab_change: Option<Function>,
}

impl PageCallbacks {
    /// Takes the callbacks that `state` holds, and keeps the others.
    fn apply(&mut self, state: &JsValue) {
        for (name, slot) in [
            ("onDocumentChange", &mut self.document_change),
            ("onSave", &mut self.save),
            ("onFirstFrame", &mut self.first_frame),
            ("onFormatChange", &mut self.format_change),
            ("onChromeChange", &mut self.chrome_change),
            ("onUnitChange", &mut self.unit_change),
            ("onError", &mut self.error),
            ("onFontsNeeded", &mut self.fonts_needed),
            ("onPresenceChange", &mut self.presence_change),
            ("onFollowChange", &mut self.follow_change),
            ("onCollabChange", &mut self.collab_change),
        ] {
            if let Ok(callback) = field(state, name).dyn_into::<Function>() {
                *slot = Some(callback);
            }
        }
    }
}

/// Calls the page's callback `callback`, named `name`, with `argument`.
fn call(callback: &Function, name: &str, argument: &JsValue) -> Result<(), String> {
    callback
        .call1(&JsValue::NULL, argument)
        .map(drop)
        .map_err(|error| format!("the host's {name} failed: {error:?}"))
}

impl WebHost {
    /// The host that the page's object `options` describes.
    ///
    /// # Errors
    ///
    /// The page gave no `onAction` function, so no host action could reach it, or its `chrome`
    /// does not read ([`chrome_config`]).
    pub fn new(options: &JsValue) -> Result<WebHost, JsValue> {
        let chrome = chrome_config(options).map_err(|error| JsValue::from_str(&error))?;
        let on_action = Reflect::get(options, &"onAction".into())?
            .dyn_into::<Function>()
            .map_err(|_| JsValue::from_str("the host has no onAction function"))?;
        let mut host = WebHost {
            // Word's name of a new document, until the page gives a title.
            title: "Document1".to_owned(),
            sync: SyncStatus::Saved,
            agents: 0,
            capabilities: HostCapabilities {
                share: false,
                connect_agent: false,
                open_document_list: false,
                print: false,
                move_to_trash: false,
            },
            chrome,
            on_action,
            callbacks: PageCallbacks::default(),
            author: None,
            access: EditingAccess::Edit,
        };
        host.apply(options);
        Ok(host)
    }

    /// Takes the fields that `state` holds, and keeps the others.
    pub fn apply(&mut self, state: &JsValue) {
        if let Some(title) = field(state, "title").as_string() {
            self.title = title;
        }
        if let Some(name) = field(state, "sync").as_string() {
            let modified = field(state, "syncModified").as_bool().unwrap_or(false);
            match sync_of_name_with_modified(
                &name,
                field(state, "syncDetail").as_string(),
                modified,
            ) {
                Some(sync) => self.sync = sync,
                None => log_error(&format!("the host gave the unknown save state {name}")),
            }
        }
        if let Some(author) = field(state, "author").as_string() {
            let author = author.trim();
            self.author = (!author.is_empty()).then(|| author.to_owned());
        }
        if let Some(name) = field(state, "role").as_string() {
            match Role::parse(&name) {
                Some(role) => self.access = role.access(),
                None => log_error(&format!("the host gave the unknown role {name}")),
            }
        }
        if let Some(agents) = field(state, "agents").as_f64() {
            // A count of agents from the page, which is never negative or fractional.
            self.agents = agents.max(0.0) as usize;
        }
        self.callbacks.apply(state);
        let capabilities = field(state, "capabilities");
        if capabilities.is_object() {
            let current = self.capabilities;
            let offers = |name: &str, fallback: bool| {
                field(&capabilities, name).as_bool().unwrap_or(fallback)
            };
            self.capabilities = HostCapabilities {
                share: offers("share", current.share),
                connect_agent: offers("connectAgent", current.connect_agent),
                open_document_list: offers("openDocumentList", current.open_document_list),
                print: offers("print", current.print),
                move_to_trash: offers("moveToTrash", current.move_to_trash),
            };
        }
    }

    /// Hands `message` to the page's callback.
    fn send(&self, message: &Object) {
        if let Err(error) = call(&self.on_action, "onAction", message) {
            log_error(&error);
        }
    }

    /// Reports a failed host operation to the console and, when present, the page's `onError`.
    fn report_error(&self, action: &HostAction, message: &str) {
        log_error(message);
        if let Some(callback) = &self.callbacks.error {
            let payload = Object::new();
            set(&payload, "action", &action_message(action).kind.into());
            set(&payload, "message", &message.into());
            if let Err(err) = call(callback, "onError", &payload) {
                log_error(&err);
            }
        }
    }

    /// Hands a Download, an export or a Print to the page, with the file's name and its bytes.
    fn send_file(&self, action: &HostAction, extension: &str, bytes: Result<Vec<u8>, String>) {
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(error) => {
                self.report_error(
                    action,
                    &format!("cannot write the {extension} file: {error}"),
                );
                return;
            }
        };
        let message = message_object(action);
        self.set_file(&message, extension, &bytes);
        self.send(&message);
    }

    /// Gives `object` the file's name, the title with `extension`, and its `bytes`.
    fn set_file(&self, object: &Object, extension: &str, bytes: &[u8]) {
        let stem = strip_docx_extension(&self.title);
        set(object, "fileName", &format!("{stem}.{extension}").into());
        set(object, "bytes", &Uint8Array::from(bytes));
    }
}

/// What the editor's chrome draws and offers: the field `chrome` of the page's object `options`,
/// all of it when the page gives none. The object's fields, each of which the page may leave out:
/// `header`, `menuBar`, `toolbar` and `ruler`, true to draw the row and false to leave it out;
/// `hide`, the ids of the commands that the chrome does not offer, such as `print`,
/// `align:justified` or the family `zoom`; and `customItems`, the page's own menu items, each
/// with its `id`, its `menu` by the menu's name (`file`, `edit`, `view`, `insert`, `format`,
/// `tools` or `help`), its `label` and, if it has one, its `shortcut` in the notation of the
/// command table's keys, such as `secondary-shift-m`.
///
/// # Errors
///
/// A field has the wrong type, or `hide` or `customItems` names what the editor refuses
/// ([`ChromeConfig::hide`], [`ChromeConfig::add_item`]).
pub fn chrome_config(options: &JsValue) -> Result<ChromeConfig, String> {
    let mut config = ChromeConfig::full();
    let chrome = field(options, "chrome");
    if chrome.is_undefined() || chrome.is_null() {
        return Ok(config);
    }
    if !chrome.is_object() {
        return Err("the host's chrome is not an object".to_owned());
    }
    for (name, row) in [
        ("header", &mut config.header),
        ("menuBar", &mut config.menu_bar),
        ("toolbar", &mut config.toolbar),
        ("ruler", &mut config.ruler),
        ("paperOnly", &mut config.paper_only),
    ] {
        let value = field(&chrome, name);
        if !value.is_undefined() {
            *row = value
                .as_bool()
                .ok_or_else(|| format!("the chrome's {name} is not true or false"))?;
        }
    }
    if config.paper_only {
        config.header = false;
        config.menu_bar = false;
        config.toolbar = false;
        config.ruler = false;
    }
    for id in list(&chrome, "hide")? {
        let id = id
            .as_string()
            .ok_or("an id of the chrome's hide is not a string")?;
        config.hide(&id)?;
    }
    for item in list(&chrome, "customItems")? {
        let text = |name: &str| field(&item, name).as_string();
        let id = text("id").ok_or("a menu item of the page has no id")?;
        let menu_name = text("menu").ok_or_else(|| format!("the menu item {id} names no menu"))?;
        let menu = TopMenu::from_name(&menu_name)
            .ok_or_else(|| format!("the menu item {id} names the unknown menu {menu_name}"))?;
        let label = text("label").ok_or_else(|| format!("the menu item {id} has no label"))?;
        config.add_item(CustomItem {
            id: id.into(),
            menu,
            top_group: None,
            label: label.into(),
            key: text("shortcut").map(SharedString::from),
        })?;
    }
    Ok(config)
}

/// The items of the list in the field `name` of `object`; none when the field is left out.
fn list(object: &JsValue, name: &str) -> Result<Vec<JsValue>, String> {
    let value = field(object, name);
    if value.is_undefined() {
        return Ok(Vec::new());
    }
    let items: Array = value
        .dyn_into()
        .map_err(|_| format!("the chrome's {name} is not a list"))?;
    Ok(items.iter().collect())
}

/// The theme that the page's object `state` sets in its field `theme`, if it sets one.
///
/// # Errors
///
/// The field names no theme.
pub fn page_theme(state: &JsValue) -> Result<Option<ThemeMode>, String> {
    let value = field(state, "theme");
    if value.is_undefined() {
        return Ok(None);
    }
    let name = value.as_string().unwrap_or_default();
    theme_of_name(&name)
        .map(Some)
        .ok_or_else(|| format!("the host gave the unknown theme {name}"))
}

/// The unit that the page's object `state` sets in its field `unit` (`in`, `cm` or `mm`), if it
/// sets one.
///
/// # Errors
///
/// The field names no unit.
pub fn page_unit(state: &JsValue) -> Result<Option<MeasurementUnit>, String> {
    let value = field(state, "unit");
    if value.is_undefined() {
        return Ok(None);
    }
    let name = value.as_string().unwrap_or_default();
    unit_of_name(&name)
        .map(Some)
        .ok_or_else(|| format!("the host gave the unknown unit {name}"))
}

/// The unit that the editor starts with: the page's `unit`; else the unit of the page's
/// `locale`, a language tag such as `en-GB`; else the unit of the browser's first language
/// (`navigator.languages`, or `navigator.language`). Inches when no language is known, as
/// [`MeasurementUnit::from_locale`] reads it.
///
/// # Errors
///
/// The page's `unit` names no unit, or its `locale` is not text.
pub fn start_unit(state: &JsValue) -> Result<MeasurementUnit, String> {
    if let Some(unit) = page_unit(state)? {
        return Ok(unit);
    }
    Ok(MeasurementUnit::from_locale(&page_locale(state)?))
}

/// The person's language: the page's `locale`, a language tag such as `ja-JP`, or else the
/// browser's first language; empty when no language is known.
///
/// # Errors
///
/// The page's `locale` is not text.
pub fn page_locale(state: &JsValue) -> Result<String, String> {
    let locale = field(state, "locale");
    if locale.is_undefined() {
        Ok(browser_language().unwrap_or_default())
    } else {
        locale
            .as_string()
            .ok_or_else(|| "the host gave a locale that is not text".to_owned())
    }
}

/// The browser's first language, as `navigator.languages` orders them, or `navigator.language`.
pub fn browser_language() -> Option<String> {
    let navigator = web_sys::window()?.navigator();
    navigator
        .languages()
        .get(0)
        .as_string()
        .or_else(|| navigator.language())
}

/// Parses a localized message catalog passed from JS as either a flat `Record<string, string>`
/// object or a flat JSON string; `undefined` / `null` means no overrides (English fallback).
///
/// # Errors
///
/// Returns an error if the value is neither `undefined`/`null`, a flat JSON object string, nor
/// a plain JS object whose values are strings.
pub fn parse_messages(value: &JsValue) -> Result<Vec<(String, String)>, String> {
    if value.is_undefined() || value.is_null() {
        return Ok(Vec::new());
    }
    if let Some(json) = value.as_string() {
        return crate::flat_json::parse_flat_json_object(&json)
            .map_err(|err| format!("the host's messages JSON is invalid: {err}"));
    }
    if !value.is_object() || Array::is_array(value) {
        return Err("the host's messages must be a plain object or JSON string".to_owned());
    }
    let object: &Object = value.unchecked_ref();
    let entries = Object::entries(object);
    let mut out = Vec::with_capacity(entries.length() as usize);
    for entry in entries.iter() {
        let pair: Array = entry
            .dyn_into()
            .map_err(|_| "malformed messages entry".to_owned())?;
        let key = pair
            .get(0)
            .as_string()
            .ok_or_else(|| "a messages key is not a string".to_owned())?;
        let text = pair
            .get(1)
            .as_string()
            .ok_or_else(|| format!("the messages value for {key} is not a string"))?;
        out.push((key, text));
    }
    Ok(out)
}

/// Parses an optional JS string array (e.g. `uiFontFallbacks`); `undefined` / `null` is empty.
///
/// # Errors
///
/// Returns an error if the value is not an array of strings.
pub fn parse_string_list(value: &JsValue, name: &str) -> Result<Vec<String>, String> {
    if value.is_undefined() || value.is_null() {
        return Ok(Vec::new());
    }
    let array: Array = value
        .clone()
        .dyn_into()
        .map_err(|_| format!("the host's {name} must be an array of strings"))?;
    let mut out = Vec::with_capacity(array.length() as usize);
    for item in array.iter() {
        let text = item
            .as_string()
            .ok_or_else(|| format!("an item of {name} is not a string"))?;
        out.push(text);
    }
    Ok(out)
}

/// Parses an optional JS `Uint8Array[]` list (e.g. `uiFontBytes`); `undefined` / `null` is empty.
///
/// # Errors
///
/// Returns an error if the value is not an array of `Uint8Array` buffers.
pub fn parse_byte_buffers(value: &JsValue, name: &str) -> Result<Vec<Vec<u8>>, String> {
    if value.is_undefined() || value.is_null() {
        return Ok(Vec::new());
    }
    let array: Array = value
        .clone()
        .dyn_into()
        .map_err(|_| format!("the host's {name} must be an array of Uint8Array buffers"))?;
    let mut out = Vec::with_capacity(array.length() as usize);
    for item in array.iter() {
        let bytes: Uint8Array = item
            .dyn_into()
            .map_err(|_| format!("an item of {name} is not a Uint8Array"))?;
        out.push(bytes.to_vec());
    }
    Ok(out)
}

/// Optional localized message overrides from `options.messages`.
///
/// # Errors
///
/// See [`parse_messages`].
pub fn page_messages(options: &JsValue) -> Result<Vec<(String, String)>, String> {
    parse_messages(&field(options, "messages"))
}

/// Optional script-specific UI fallback font families from `options.uiFontFallbacks`.
///
/// # Errors
///
/// See [`parse_string_list`].
pub fn page_ui_font_fallbacks(options: &JsValue) -> Result<Vec<String>, String> {
    parse_string_list(&field(options, "uiFontFallbacks"), "uiFontFallbacks")
}

/// Optional script-specific UI fallback font bytes from `options.uiFontBytes`.
///
/// # Errors
///
/// See [`parse_byte_buffers`].
pub fn page_ui_font_bytes(options: &JsValue) -> Result<Vec<Vec<u8>>, String> {
    parse_byte_buffers(&field(options, "uiFontBytes"), "uiFontBytes")
}

/// The selection's formatting as the object that the page's `onFormatChange` gets.
fn format_object(format: &SelectionFormat) -> Object {
    let object = Object::new();
    for (name, value) in format_fields(format) {
        let value = match value {
            FormatValue::Flag(flag) => JsValue::from_bool(flag),
            FormatValue::Number(number) => JsValue::from_f64(number),
            FormatValue::Text(text) => JsValue::from_str(&text),
            FormatValue::None => JsValue::NULL,
        };
        set(&object, name, &value);
    }
    object
}

/// The family in which the editor draws its own controls: the field `uiFont` of the page's object
/// `options`. A page has no system font, so it names one of the families of its own fonts.
///
/// # Errors
///
/// The page names no `uiFont`.
pub fn ui_font(options: &JsValue) -> Result<SharedString, JsValue> {
    field(options, "uiFont")
        .as_string()
        .map(SharedString::from)
        .ok_or_else(|| JsValue::from_str("the host names no uiFont for the editor's controls"))
}

/// The field `name` of the page's object `object`; undefined when it has none.
pub(super) fn field(object: &JsValue, name: &str) -> JsValue {
    Reflect::get(object, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

/// Sets the field `name` of `object`, which a plain object always takes.
pub(super) fn set(object: &Object, name: &str, value: &JsValue) {
    if Reflect::set(object, &name.into(), value).is_err() {
        log_error(&format!("cannot set the field {name}"));
    }
}

/// A host action as the object that the page's callback gets.
fn message_object(action: &HostAction) -> Object {
    let message = action_message(action);
    let object = Object::new();
    set(&object, "type", &message.kind.into());
    for (name, text) in message.fields {
        set(&object, name, &text.into());
    }
    object
}

impl DocHost for WebHost {
    fn capabilities(&self) -> HostCapabilities {
        self.capabilities
    }

    fn document_title(&self) -> &str {
        &self.title
    }

    fn sync_status(&self) -> SyncStatus {
        self.sync.clone()
    }

    fn connected_agent_count(&self) -> usize {
        self.agents
    }

    fn send_action(&mut self, action: HostAction) {
        // Word shows a new title at once; the page saves it.
        if let HostAction::RenameDocument { title } = &action {
            title.clone_into(&mut self.title);
        }
        self.send(&message_object(&action));
    }

    fn save_docx(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.call_save(bytes, None)
    }
}

impl WebHost {
    /// Hands the page's `onSave` the DOCX file `bytes`, with the `revision` that it holds when
    /// it is known.
    fn call_save(&self, bytes: &[u8], revision: Option<DocumentRevision>) -> Result<(), String> {
        let callback = self
            .callbacks
            .save
            .as_ref()
            .ok_or("the page gave no onSave")?;
        let file = Object::new();
        self.set_file(&file, "docx", bytes);
        if let Some(DocumentRevision(revision)) = revision {
            set(&file, "revision", &JsValue::from_f64(revision as f64));
        }
        call(callback, "onSave", &file)
    }
}

impl AppHost for WebHost {
    fn editing_access(&self) -> EditingAccess {
        self.access
    }

    fn revision_author(&self, _: &App) -> Option<String> {
        self.author.clone()
    }

    fn carry_out(
        &mut self,
        action: &HostAction,
        view: &Entity<EditorView>,
        _: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool {
        match action {
            HostAction::DownloadDocx | HostAction::ExportDocx => {
                let file = DocxExportJob::capture(view.read(cx).session());
                let bytes = file.map(|file| file.bytes);
                self.send_file(action, "docx", bytes.map_err(|error| error.to_string()));
            }
            HostAction::ExportPdf | HostAction::Print => {
                // The page's thread runs the PDF job until an export Worker takes its request.
                let pdf =
                    PdfExportJob::capture(view.read(cx).doc()).and_then(|job| job.run().result);
                self.send_file(action, "pdf", pdf.map_err(|error| error.to_string()));
            }
            HostAction::ExportText => {
                let text = view.read(cx).doc().write_text();
                self.send_file(action, "txt", text.map_err(|error| format!("{error:#}")));
            }
            HostAction::ExportMarkdown => {
                let markdown = view.read(cx).doc().write_markdown();
                self.send_file(action, "md", markdown.map_err(|error| format!("{error:#}")));
            }
            _ => return false,
        }
        true
    }

    fn document_changed(&mut self, revision: DocumentRevision) {
        let Some(callback) = &self.callbacks.document_change else {
            return;
        };
        let change = Object::new();
        set(&change, "revision", &JsValue::from_f64(revision.0 as f64));
        if let Err(error) = call(callback, "onDocumentChange", &change) {
            log_error(&error);
        }
    }

    fn save_file(&mut self, file: DocxExportJob) -> Result<(), String> {
        self.call_save(&file.bytes, Some(file.revision))
    }

    fn pick_image(
        &mut self,
        view: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<HostedView<Self>>,
    ) -> bool {
        let Some(picker) = open_web_image_picker() else {
            return false;
        };
        let view = view.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Some(file) = picker.finish().await else {
                return;
            };
            let filename = Some(file.name());
            let _ = view.update_in(cx, |view, window, cx| {
                view.insert_picture_file(file, filename, window, cx);
            });
        })
        .detach();
        true
    }

    fn first_frame(&mut self) {
        if let Some(callback) = &self.callbacks.first_frame
            && let Err(error) = call(callback, "onFirstFrame", &JsValue::UNDEFINED)
        {
            log_error(&error);
        }
    }

    fn chrome_config(&self) -> &ChromeConfig {
        &self.chrome
    }

    fn run_custom(&mut self, id: &str) {
        let message = Object::new();
        set(&message, "type", &CUSTOM_TYPE.into());
        set(&message, "id", &id.into());
        self.send(&message);
    }

    fn start_rename(&mut self) {
        let message = Object::new();
        set(&message, "type", &RENAME_TYPE.into());
        self.send(&message);
    }

    fn chrome_changed(&mut self, compact: bool) {
        let Some(callback) = &self.callbacks.chrome_change else {
            return;
        };
        let object = Object::new();
        for (name, value) in chrome_fields(compact) {
            set(&object, name, &JsValue::from_bool(value));
        }
        if let Err(error) = call(callback, "onChromeChange", &object) {
            log_error(&error);
        }
    }

    fn unit_changed(&mut self, unit: MeasurementUnit) {
        let Some(callback) = &self.callbacks.unit_change else {
            return;
        };
        let object = Object::new();
        for (name, value) in unit_fields(unit) {
            set(&object, name, &JsValue::from_str(value));
        }
        if let Err(error) = call(callback, "onUnitChange", &object) {
            log_error(&error);
        }
    }

    fn shares_the_keyboard(&self) -> bool {
        true
    }

    fn hears_format(&self) -> bool {
        self.callbacks.format_change.is_some()
    }

    fn format_changed(&mut self, format: &SelectionFormat) {
        if let Some(callback) = &self.callbacks.format_change
            && let Err(error) = call(callback, "onFormatChange", &format_object(format))
        {
            log_error(&error);
        }
    }

    fn hears_fonts_needed(&self) -> bool {
        self.callbacks.fonts_needed.is_some()
    }

    fn fonts_needed(&mut self, families: &[String]) {
        let Some(callback) = &self.callbacks.fonts_needed else {
            return;
        };
        let list = Array::new();
        for family in families {
            list.push(&JsValue::from_str(family));
        }
        if let Err(error) = call(callback, "onFontsNeeded", &list) {
            log_error(&error);
        }
    }

    fn hears_presence(&self) -> bool {
        self.callbacks.presence_change.is_some()
    }

    fn presence_changed(&mut self, presence: &LocalPresence) {
        if let Some(callback) = &self.callbacks.presence_change
            && let Err(error) = call(
                callback,
                "onPresenceChange",
                &local_presence_object(presence),
            )
        {
            log_error(&error);
        }
    }

    fn following_changed(&mut self, actor_id: Option<&str>) {
        if let Some(callback) = &self.callbacks.follow_change
            && let Err(error) = call(callback, "onFollowChange", &following_object(actor_id))
        {
            log_error(&error);
        }
    }

    fn collab_changed(&mut self) {
        if let Some(callback) = &self.callbacks.collab_change
            && let Err(error) = call(callback, "onCollabChange", &JsValue::UNDEFINED)
        {
            log_error(&error);
        }
    }
}

/// Live browser `<input type="file">` picker holding its event listeners until resolved.
struct WebImagePicker {
    input: HtmlInputElement,
    on_change: Closure<dyn FnMut()>,
    on_cancel: Closure<dyn FnMut()>,
    rx: oneshot::Receiver<Option<web_sys::File>>,
}

impl WebImagePicker {
    async fn finish(self) -> Option<web_sys::File> {
        let selected = self.rx.await.ok().flatten();
        let _ = self
            .input
            .remove_event_listener_with_callback("change", self.on_change.as_ref().unchecked_ref());
        let _ = self
            .input
            .remove_event_listener_with_callback("cancel", self.on_cancel.as_ref().unchecked_ref());
        self.input.remove();
        selected
    }
}

/// Creates a hidden `<input type="file">` that accepts the picture files that the editor inserts
/// ([`crate::pictures::accept_list`]) and opens the browser file picker.
fn open_web_image_picker() -> Option<WebImagePicker> {
    let document = web_sys::window()?.document()?;
    let input: HtmlInputElement = document.create_element("input").ok()?.dyn_into().ok()?;
    input.set_type("file");
    input.set_accept(&crate::pictures::accept_list());
    let _ = input.set_attribute("style", "display:none");
    if let Some(body) = document.body() {
        let _ = body.append_child(&input);
    }

    let (tx, rx) = oneshot::channel::<Option<web_sys::File>>();
    let sender = Rc::new(RefCell::new(Some(tx)));
    let change_sender = Rc::clone(&sender);
    let change_input = input.clone();
    let on_change = Closure::<dyn FnMut()>::new(move || {
        let file = change_input.files().and_then(|files| files.item(0));
        if let Some(tx) = change_sender.borrow_mut().take() {
            let _ = tx.send(file);
        }
    });
    let cancel_sender = Rc::clone(&sender);
    let on_cancel = Closure::<dyn FnMut()>::new(move || {
        if let Some(tx) = cancel_sender.borrow_mut().take() {
            let _ = tx.send(None);
        }
    });
    let _ = input.add_event_listener_with_callback("change", on_change.as_ref().unchecked_ref());
    let _ = input.add_event_listener_with_callback("cancel", on_cancel.as_ref().unchecked_ref());
    input.click();
    Some(WebImagePicker {
        input,
        on_change,
        on_cancel,
        rx,
    })
}

thread_local! {
    /// The hosted view of the page's editor, which [`update_host`] changes.
    static HOSTED: RefCell<Option<WeakEntity<HostedView<WebHost>>>> = const { RefCell::new(None) };
}

/// Keeps `hosted` as the page's editor, whose host [`update_host`] changes.
pub fn keep_hosted(hosted: &Entity<HostedView<WebHost>>) {
    HOSTED.with(|slot| *slot.borrow_mut() = Some(hosted.downgrade()));
}

/// Drops the stored hosted-view handle during teardown or re-initialization.
pub fn clear_hosted() {
    HOSTED.with(|slot| *slot.borrow_mut() = None);
}

/// The page's editor, once it has started.
fn hosted() -> Result<Entity<HostedView<WebHost>>, String> {
    HOSTED
        .with(|slot| slot.borrow().as_ref().and_then(WeakEntity::upgrade))
        .ok_or_else(|| "the editor has not started".to_owned())
}

/// Gives the page's editor the fields of `state`, and its theme and unit, and redraws the chrome.
pub fn update_host(state: &JsValue, cx: &mut App) {
    let hosted = match hosted() {
        Ok(hosted) => hosted,
        Err(error) => return log_error(&error),
    };
    let theme = page_theme(state).unwrap_or_else(|error| {
        log_error(&error);
        None
    });
    let unit = page_unit(state).unwrap_or_else(|error| {
        log_error(&error);
        None
    });
    hosted.update(cx, |hosted, cx| {
        hosted.host_mut().apply(state);
        hosted.take_person(cx);
        if let Some(theme) = theme {
            hosted.set_theme(theme, cx);
        }
        if let Some(unit) = unit {
            hosted.set_unit(unit, cx);
        }
        cx.notify();
    });
}

/// The DOCX file of the page's editor, as the person has edited it.
///
/// # Errors
///
/// The editor has not started, or the file cannot be written.
pub fn hosted_docx(cx: &mut App) -> Result<Vec<u8>, String> {
    let hosted = hosted()?;
    let view = hosted.read(cx).view();
    view.read(cx)
        .session()
        .to_docx_bytes()
        .map_err(|error| error.to_string())
}

/// Puts the edit session `doc` in place of the page editor's document, whose bytes the page
/// gave at `opened_at` on the input ledger's clock ([`HostedView::replace_document`]).
///
/// # Errors
///
/// The editor has not started.
pub fn replace_hosted_document(
    doc: DocSession,
    opened_at: f64,
    cx: &mut App,
) -> Result<(), String> {
    let hosted = hosted()?;
    hosted.update(cx, |hosted, cx| hosted.replace_document(doc, opened_at, cx));
    Ok(())
}

/// What the page editor's document holds of the live room's shared document, as a state vector
/// ([`DocSession::room_state_vector`]).
///
/// # Errors
///
/// The editor has not started.
pub fn hosted_room_state_vector(cx: &mut App) -> Result<Vec<u8>, String> {
    let view = hosted()?.read(cx).view().clone();
    Ok(view.read(cx).doc().room_state_vector())
}

/// Whether the page editor's document is in a live room ([`DocSession::in_room`]).
///
/// # Errors
///
/// The editor has not started.
pub fn hosted_in_room(cx: &mut App) -> Result<bool, String> {
    let view = hosted()?.read(cx).view().clone();
    Ok(view.read(cx).doc().in_room())
}

/// Takes the update `update` of another copy of the live room into the page editor's document
/// ([`EditorView::apply_room_update`]), and gives whether the document changed.
///
/// # Errors
///
/// The editor has not started, or the document cannot take the update.
pub fn hosted_apply_room_update(update: &[u8], cx: &mut App) -> Result<bool, String> {
    let view = hosted()?.read(cx).view().clone();
    view.update(cx, |view, cx| view.apply_room_update(update, cx))
        .map_err(|error| format!("{error:#}"))
}

/// The person's operations in the live room since the last take, as one update
/// ([`EditorView::take_room_update`]).
///
/// # Errors
///
/// The editor has not started, or the document cannot write the update.
pub fn hosted_take_room_update(cx: &mut App) -> Result<Option<Vec<u8>>, String> {
    let view = hosted()?.read(cx).view().clone();
    view.update(cx, |view, _| view.take_room_update())
        .map_err(|error| format!("{error:#}"))
}

/// Adds dynamically loaded font files to the page editor's open document and re-lays out its
/// pages ([`HostedView::add_fonts`]).
///
/// # Errors
///
/// The editor has not started, or re-laying out the document with the new fonts fails.
pub fn add_hosted_fonts(font_files: &[Vec<u8>], cx: &mut App) -> Result<usize, String> {
    let hosted = hosted()?;
    hosted
        .update(cx, |hosted, cx| hosted.add_fonts(font_files, cx))
        .map_err(|error| format!("{error:#}"))
}

/// Gives the page editor's view the other sessions of the document, in place of the last list
/// ([`EditorView::set_remote_presences`]); `fades` off shows and hides their flags at once.
///
/// # Errors
///
/// The editor has not started.
pub fn set_hosted_presences(list: Vec<Presence>, fades: bool, cx: &mut App) -> Result<(), String> {
    let view = hosted()?.read(cx).view().clone();
    view.update(cx, |view, cx| view.set_remote_presences(list, fades, cx));
    Ok(())
}

/// What the reader's session of the page's editor shares now ([`EditorView::local_presence`]).
///
/// # Errors
///
/// The editor has not started.
pub fn hosted_local_presence(cx: &mut App) -> Result<LocalPresence, String> {
    let view = hosted()?.read(cx).view().clone();
    Ok(view.read(cx).local_presence())
}

/// Jumps the page editor's view to the person `actor_id`
/// ([`EditorView::jump_to_collaborator`]), and returns whether it had a place to go to.
///
/// # Errors
///
/// The editor has not started.
pub fn hosted_jump(actor_id: &str, cx: &mut App) -> Result<bool, String> {
    let view = hosted()?.read(cx).view().clone();
    Ok(view.update(cx, |view, cx| view.jump_to_collaborator(actor_id, cx)))
}

/// Follows the person `actor_id` in the page editor's view, or stops following with none
/// ([`EditorView::set_following`]), and returns whether follow mode changed.
///
/// # Errors
///
/// The editor has not started.
pub fn hosted_follow(actor_id: Option<&str>, cx: &mut App) -> Result<bool, String> {
    let view = hosted()?.read(cx).view().clone();
    Ok(view.update(cx, |view, cx| view.set_following(actor_id, cx)))
}
