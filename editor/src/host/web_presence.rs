//! The live room's presence in a web page. The page gives the other sessions of the document as
//! a list of plain objects ([`presences_of`]), and gets the reader's own session as one
//! ([`local_presence_object`]) through its `onPresenceChange` callback.
//!
//! Each presence is an object with `sessionId`, `actorId`, `displayName`, `colorRgb` (the
//! person's color as the number `0xRRGGBB`, which the room gives at the join), `role` (`owner`,
//! `editor`, `commenter` or `viewer`) and `inactiveMs` (the milliseconds since the session's last
//! action), and it may hold `email`, `avatarUrl`, `isAgent`, `selection`, `viewTop` and
//! `viewTopCursor`. A selection is `{ anchor, focus, focusLineEnd, anchorCursor, focusCursor }`.
//! Its `anchor` and `focus` and the `viewTop` are byte offsets of the body's flat text, which
//! another editor of the same version gave in its own presence and which the page passes on
//! unchanged. `focusLineEnd`, which may be left out for false, says that at a wrap the caret is at
//! the end of the line before. `anchorCursor`, `focusCursor` and `viewTopCursor`, each of which
//! may be left out or `null`, are the **shared positions** of the same places in the live room's
//! shared document, in standard base64, which the other editor gave beside the offsets: the view
//! draws a place where its shared position names it in its own copy of the shared document. A
//! shared position that is not a text is an error, as a wrong field is; a text that is no shared
//! position, such as one of more than 256 characters, leaves the place its offset alone, so that
//! an editor of an older version still shows the caret.

use js_sys::{Array, Object};
use wasm_bindgen::{JsCast as _, JsValue};

use super::web::{field, set};
use crate::presence::{ActorKind, LocalPresence, Presence, Role, SharedPosition, SharedSelection};

/// The largest whole number that a JavaScript number holds exactly, 2^53 - 1.
const LARGEST_EXACT_NUMBER: f64 = 9_007_199_254_740_991.0;

/// The largest color, white.
const LARGEST_COLOR: f64 = 16_777_215.0;

/// The presences of the page's list `value`.
///
/// # Errors
///
/// `value` is not a list, or one of its presences does not read: a field is missing or has the
/// wrong type, the role is unknown, or a number is out of its range.
pub fn presences_of(value: &JsValue) -> Result<Vec<Presence>, String> {
    let list = value
        .dyn_ref::<Array>()
        .ok_or("the presences are not a list")?;
    list.iter()
        .enumerate()
        .map(|(index, item)| {
            presence_of(&item).map_err(|error| format!("presence {index}: {error}"))
        })
        .collect()
}

/// One presence of the page's list.
fn presence_of(item: &JsValue) -> Result<Presence, String> {
    if !item.is_object() {
        return Err("it is not an object".to_owned());
    }
    let role_name = text(item, "role")?;
    let role = Role::parse(&role_name).ok_or_else(|| format!("the role {role_name} is unknown"))?;
    let color = number(item, "colorRgb")?;
    if !(color.fract() == 0.0 && (0.0..=LARGEST_COLOR).contains(&color)) {
        return Err(format!("colorRgb {color} is not a color 0xRRGGBB"));
    }
    let inactive_ms = number(item, "inactiveMs")?;
    if !(inactive_ms.is_finite() && inactive_ms >= 0.0) {
        return Err(format!("inactiveMs {inactive_ms} is not a time"));
    }
    let kind = match field(item, "isAgent").as_bool() {
        Some(true) => ActorKind::Agent,
        _ => ActorKind::Person,
    };
    let view_top = offset_of(&field(item, "viewTop"), "viewTop")?;
    Ok(Presence {
        session_id: text(item, "sessionId")?,
        actor_id: text(item, "actorId")?,
        display_name: text(item, "displayName")?,
        email: field(item, "email").as_string(),
        avatar_url: field(item, "avatarUrl").as_string(),
        // A whole number from 0 to 0xFFFFFF, as checked above.
        color_rgb: color as u32,
        role,
        kind,
        selection: selection_of(&field(item, "selection"))?,
        view_top,
        view_top_cursor: view_top.and(cursor_of(&field(item, "viewTopCursor"), "viewTopCursor")?),
        inactive_ms,
    })
}

/// The selection `{ anchor, focus, focusLineEnd, anchorCursor, focusCursor }`, or none for
/// `null` or a missing field.
fn selection_of(value: &JsValue) -> Result<Option<SharedSelection>, String> {
    if value.is_null() || value.is_undefined() {
        return Ok(None);
    }
    let anchor = offset_of(&field(value, "anchor"), "selection.anchor")?;
    let focus = offset_of(&field(value, "focus"), "selection.focus")?;
    let line_end = field(value, "focusLineEnd");
    let focus_line_end = if line_end.is_null() || line_end.is_undefined() {
        false
    } else {
        line_end
            .as_bool()
            .ok_or("selection.focusLineEnd is not true or false")?
    };
    let anchor_cursor = cursor_of(&field(value, "anchorCursor"), "selection.anchorCursor")?;
    let focus_cursor = cursor_of(&field(value, "focusCursor"), "selection.focusCursor")?;
    match (anchor, focus) {
        (Some(anchor), Some(focus)) => Ok(Some(SharedSelection {
            anchor,
            focus,
            focus_line_end,
            anchor_cursor,
            focus_cursor,
        })),
        _ => Err("the selection needs its anchor and its focus".to_owned()),
    }
}

/// The shared position `value`, a text in standard base64, or none for `null`, a missing field
/// and a text that is no shared position ([`SharedPosition::from_base64`]).
fn cursor_of(value: &JsValue, name: &str) -> Result<Option<SharedPosition>, String> {
    if value.is_null() || value.is_undefined() {
        return Ok(None);
    }
    let text = value
        .as_string()
        .ok_or_else(|| format!("{name} is not a text"))?;
    Ok(SharedPosition::from_base64(&text))
}

/// The shared position `value`, or none for `null` or a missing field.
fn offset_of(value: &JsValue, name: &str) -> Result<Option<usize>, String> {
    if value.is_null() || value.is_undefined() {
        return Ok(None);
    }
    let offset = value
        .as_f64()
        .ok_or_else(|| format!("{name} is not a number"))?;
    if !(offset.fract() == 0.0 && (0.0..=LARGEST_EXACT_NUMBER).contains(&offset)) {
        return Err(format!("{name} {offset} is not a place of the text"));
    }
    // A whole number from 0 to 2^53 - 1, as checked above.
    Ok(Some(offset as usize))
}

/// The text field `name` of `object`.
fn text(object: &JsValue, name: &str) -> Result<String, String> {
    field(object, name)
        .as_string()
        .ok_or_else(|| format!("{name} is not a text"))
}

/// The number field `name` of `object`.
fn number(object: &JsValue, name: &str) -> Result<f64, String> {
    field(object, name)
        .as_f64()
        .ok_or_else(|| format!("{name} is not a number"))
}

/// The reader's presence as the object of `onPresenceChange`: `{ selection, viewTop,
/// viewTopCursor }`, each `null` when the reader's session has none, with the shared positions
/// of the selection's ends, `null` where the session has none, in the selection.
#[must_use]
pub fn local_presence_object(presence: &LocalPresence) -> Object {
    let object = Object::new();
    let selection = presence
        .selection
        .as_ref()
        .map_or(JsValue::NULL, |selection| {
            let value = Object::new();
            set(&value, "anchor", &offset_value(selection.anchor));
            set(&value, "focus", &offset_value(selection.focus));
            set(
                &value,
                "focusLineEnd",
                &JsValue::from_bool(selection.focus_line_end),
            );
            set(
                &value,
                "anchorCursor",
                &cursor_value(selection.anchor_cursor.as_ref()),
            );
            set(
                &value,
                "focusCursor",
                &cursor_value(selection.focus_cursor.as_ref()),
            );
            value.into()
        });
    set(&object, "selection", &selection);
    set(
        &object,
        "viewTop",
        &presence.view_top.map_or(JsValue::NULL, offset_value),
    );
    set(
        &object,
        "viewTopCursor",
        &cursor_value(presence.view_top_cursor.as_ref()),
    );
    object
}

/// A shared position as its standard base64, `null` for none.
fn cursor_value(shared: Option<&SharedPosition>) -> JsValue {
    shared.map_or(JsValue::NULL, |shared| {
        JsValue::from_str(&shared.to_base64())
    })
}

/// The object of `onFollowChange`: `{ actorId }`, `null` when follow mode ended.
#[must_use]
pub fn following_object(actor_id: Option<&str>) -> Object {
    let object = Object::new();
    set(
        &object,
        "actorId",
        &actor_id.map_or(JsValue::NULL, JsValue::from_str),
    );
    object
}

/// A shared position as a JavaScript number, which holds every offset of a text that a page
/// can hold.
fn offset_value(offset: usize) -> JsValue {
    JsValue::from_f64(offset as f64)
}

/// Whether the person asked the system for less motion, so that the flags show and go at once.
#[must_use]
pub fn reduced_motion() -> bool {
    web_sys::window()
        .and_then(|window| {
            window
                .match_media("(prefers-reduced-motion: reduce)")
                .ok()
                .flatten()
        })
        .is_some_and(|query| query.matches())
}
