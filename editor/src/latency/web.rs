//! The time stamps of the browser's trusted events for the input ledger. Listeners of the window
//! in the capture phase keep the type and the time stamp of the input that the event whose
//! handlers run now belongs to ([`super::event_input`]), before GPUI's own listeners hand the
//! event to the editor's handlers, which run during the event. A timer of the event loop forgets
//! it after the event, so that a timer's or a frame's handler takes its own time.

use std::cell::{Cell, RefCell};

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{Event, EventTarget};

/// The types of the events that the listeners stamp.
const EVENTS: [&str; 14] = [
    "keydown",
    "keyup",
    "beforeinput",
    "input",
    "compositionstart",
    "compositionupdate",
    "compositionend",
    "paste",
    "cut",
    "pointerdown",
    "pointermove",
    "pointerup",
    "click",
    "wheel",
];

thread_local! {
    /// The input of the event whose handlers run now.
    static CURRENT: Cell<Option<(&'static str, f64)>> = const { Cell::new(None) };
    /// The time stamp of the `keydown` whose input goes on.
    static KEY_DOWN: Cell<Option<f64>> = const { Cell::new(None) };
    /// Whether the timer that forgets the event's input waits.
    static FORGET_DUE: Cell<bool> = const { Cell::new(false) };
    /// The timer's callback, made once.
    static FORGET: RefCell<Option<Closure<dyn FnMut()>>> = const { RefCell::new(None) };
}

/// The type and the time stamp of the input of the browser's trusted event whose handlers run
/// now, none between events.
#[must_use]
pub fn current_event() -> Option<(&'static str, f64)> {
    CURRENT.get()
}

/// A listener of the window for the events of one type.
type Listener = (&'static str, Closure<dyn FnMut(Event)>);

/// The listeners of the window that stamp the events; they go when it drops.
pub struct EventStamps {
    target: EventTarget,
    listeners: Vec<Listener>,
}

impl EventStamps {
    /// Listens to the window's events in the capture phase.
    ///
    /// # Errors
    ///
    /// The page has no window, or the window takes no listener.
    pub fn listen() -> Result<Self, String> {
        let window = web_sys::window().ok_or("the page has no window")?;
        let target: EventTarget = window.into();
        let mut stamps = Self {
            target,
            listeners: Vec::with_capacity(EVENTS.len()),
        };
        for kind in EVENTS {
            let closure = Closure::<dyn FnMut(Event)>::new(move |event: Event| stamp(kind, &event));
            stamps
                .target
                .add_event_listener_with_callback_and_bool(
                    kind,
                    closure.as_ref().unchecked_ref(),
                    true,
                )
                .map_err(|error| format!("cannot listen for the {kind} events: {error:?}"))?;
            stamps.listeners.push((kind, closure));
        }
        Ok(stamps)
    }
}

impl Drop for EventStamps {
    fn drop(&mut self) {
        for (kind, closure) in &self.listeners {
            let _ = self.target.remove_event_listener_with_callback_and_bool(
                kind,
                closure.as_ref().unchecked_ref(),
                true,
            );
        }
        CURRENT.set(None);
        KEY_DOWN.set(None);
    }
}

/// Keeps the input of the trusted event `event` of the type `kind`, until the timer after it.
fn stamp(kind: &'static str, event: &Event) {
    if !event.is_trusted() {
        return;
    }
    let mut key_down = KEY_DOWN.get();
    let input = super::event_input(kind, event.time_stamp(), &mut key_down);
    KEY_DOWN.set(key_down);
    CURRENT.set(input);
    forget_after_event();
}

/// Starts the timer that forgets the event's input, unless it waits already: a timer runs after
/// the event's handlers, in a task of its own.
fn forget_after_event() {
    if FORGET_DUE.replace(true) {
        return;
    }
    FORGET.with_borrow_mut(|forget| {
        let forget = forget.get_or_insert_with(|| {
            Closure::new(|| {
                FORGET_DUE.set(false);
                CURRENT.set(None);
            })
        });
        let started = web_sys::window()
            .map(|window| window.set_timeout_with_callback(forget.as_ref().unchecked_ref()));
        if !matches!(started, Some(Ok(_))) {
            FORGET_DUE.set(false);
        }
    });
}
