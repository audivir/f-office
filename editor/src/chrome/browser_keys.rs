//! The keys that a browser keeps for itself, which the editor leaves to the browser on the web:
//! reload, the tabs and windows, the address bar, the developer tools, Downloads, and on a Mac
//! Hide and Quit.
//!
//! On the web the editor binds none of them, for its own commands and for the page's menu items,
//! so that its menus and the Keyboard shortcuts dialog show none of them, and the page hands each
//! of them to the browser before GPUI sees it ([`crate::web`]), so that no view, dialog or menu
//! item can cancel one. The desktop app, where no browser runs, keeps every key.

use gpui::{App, Keystroke, Modifiers, OperatingSystem};

/// The letters that a browser keeps with its main modifier, with or without Shift: reload and
/// hard reload, a new tab and the closed tab back, closing the tab or the window, and a new
/// window or a private one.
const TAB_AND_WINDOW_LETTERS: [&str; 4] = ["r", "t", "w", "n"];

/// Whether a browser keeps the keystroke for itself. Its main modifier is Cmd on a Mac and Ctrl
/// on Windows and Linux. It keeps:
///
/// - the main modifier with R, T, W or N, with or without Shift (reload, tabs and windows);
/// - the main modifier with a digit from 1 to 9 (go to a tab) or with L (the address bar);
/// - the main modifier with Shift and I, J or C, on a Mac also Cmd+Alt with I, J or C (the
///   developer tools), and F12 and F5 with any modifiers; Ctrl+Alt stays the editor's on
///   Windows and Linux, which report AltGr as Ctrl and Alt;
/// - Ctrl+Tab and Ctrl+Shift+Tab on every system (the next and the previous tab);
/// - Cmd+H and Cmd+Q on a Mac (hide and quit), and Ctrl+J on Windows and Linux (Downloads).
#[must_use]
pub fn is_browser_reserved(keystroke: &Keystroke, is_mac: bool) -> bool {
    let modifiers = &keystroke.modifiers;
    let key = keystroke.key.as_str();
    if matches!(key, "f5" | "f12") {
        return true;
    }
    if key == "tab" {
        return modifiers.control && !modifiers.alt && !modifiers.platform;
    }
    let main = if is_mac {
        modifiers.platform && !modifiers.control
    } else {
        modifiers.control && !modifiers.platform
    };
    if !main {
        return false;
    }
    let (shift, alt) = (modifiers.shift, modifiers.alt);
    if TAB_AND_WINDOW_LETTERS.contains(&key) {
        return !alt;
    }
    let digit = key.len() == 1 && key.bytes().all(|byte| (b'1'..=b'9').contains(&byte));
    match key {
        _ if digit => !shift && !alt,
        "l" => !shift && !alt,
        "i" | "j" | "c" if shift && !alt => true,
        // Windows and Linux report AltGr as Ctrl and Alt, which types letters such as ć.
        "i" | "j" | "c" if alt && !shift => is_mac,
        "h" | "q" => is_mac && !shift && !alt,
        "j" => !is_mac && !shift && !alt,
        _ => false,
    }
}

/// The keystroke of a browser's key event, from the place of its key on the keyboard (its
/// `code`, such as `KeyR`, `Digit1`, `Tab` or `F12`) where that place names a letter, a digit,
/// Tab or a function key, as a browser reads its own keys, else from the key's value; the
/// modifiers are the event's Ctrl, Alt, Shift and Meta.
#[must_use]
pub fn dom_keystroke(code: &str, key: &str, modifiers: Modifiers) -> Keystroke {
    let function = code
        .strip_prefix('F')
        .is_some_and(|number| number.parse::<u8>().is_ok());
    let key = if let Some(letter) = code.strip_prefix("Key") {
        letter.to_lowercase()
    } else if let Some(digit) = code.strip_prefix("Digit") {
        digit.to_owned()
    } else if code == "Tab" || function {
        code.to_lowercase()
    } else {
        key.to_lowercase()
    };
    Keystroke {
        modifiers,
        key,
        key_char: None,
    }
}

/// Where the editor's keys run: the system, which reads the `secondary` modifier of a key as
/// Cmd on a Mac and as Ctrl elsewhere, and whether a browser that keeps its own keys runs the
/// editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyHost {
    /// The system that the editor runs on.
    pub os: OperatingSystem,
    /// Whether the editor runs in a browser.
    pub browser: bool,
}

#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Copy)]
pub(crate) struct TestKeyHost(pub KeyHost);

#[cfg(not(target_family = "wasm"))]
impl gpui::Global for TestKeyHost {}

/// Overrides [`KeyHost::current`] for the given GPUI `App` (for example to exercise macOS
/// native menus, `Cmd-*` bindings, and unified title bar layout on Linux CI).
#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn set_test_key_host(cx: &mut App, host: KeyHost) {
    cx.set_global(TestKeyHost(host));
}

/// Clears any [`set_test_key_host`] override on `cx`.
#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn clear_test_key_host(cx: &mut App) {
    if cx.has_global::<TestKeyHost>() {
        let _ = cx.remove_global::<TestKeyHost>();
    }
}

impl KeyHost {
    /// Where the editor runs now: in a browser in the WebAssembly build, else in the desktop app.
    #[must_use]
    pub fn current(cx: &App) -> KeyHost {
        #[cfg(not(target_family = "wasm"))]
        if let Some(overridden) = cx.try_global::<TestKeyHost>() {
            return overridden.0;
        }
        KeyHost {
            os: cx.platform_info().os,
            browser: cfg!(target_family = "wasm"),
        }
    }

    /// Whether the system is a Mac's, whose browsers keep Cmd's keys.
    #[must_use]
    pub fn is_mac(self) -> bool {
        matches!(self.os, OperatingSystem::Mac | OperatingSystem::Ios)
    }

    /// The keystrokes of a key in GPUI's notation, such as `secondary-shift-r`, read for the
    /// system; none when the key does not parse or the browser keeps its first keystroke.
    #[must_use]
    pub fn keystrokes(self, key: &str) -> Option<Vec<Keystroke>> {
        let keystrokes = key
            .split_whitespace()
            .map(|part| Keystroke::parse_with_os(part, self.os))
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        let first = keystrokes.first()?;
        let kept = self.browser && is_browser_reserved(first, self.is_mac());
        (!kept).then_some(keystrokes)
    }

    /// Whether the editor binds a key here: it parses and the browser does not keep it.
    #[must_use]
    pub fn editor_takes(self, key: &str) -> bool {
        self.keystrokes(key).is_some()
    }

    /// Whether this host offers a command row: desktop-only rows (such as Quit) are omitted in
    /// the browser.
    #[must_use]
    pub const fn offers_row(self, desktop_only: bool) -> bool {
        !desktop_only || !self.browser
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Keystroke, Modifiers, OperatingSystem};

    use super::{KeyHost, dom_keystroke, is_browser_reserved};
    use crate::chrome::command_table::{TopMenu, rows};

    fn reserved(key: &str, os: OperatingSystem) -> bool {
        Keystroke::parse_with_os(key, os)
            .is_ok_and(|keystroke| is_browser_reserved(&keystroke, os == OperatingSystem::Mac))
    }

    #[test]
    fn the_browser_keeps_its_keys_on_a_mac_and_elsewhere() {
        use OperatingSystem::{Mac, Windows};
        for os in [Mac, Windows] {
            for key in [
                "secondary-r",
                "secondary-shift-r",
                "secondary-t",
                "secondary-shift-t",
                "secondary-w",
                "secondary-shift-w",
                "secondary-n",
                "secondary-shift-n",
                "secondary-1",
                "secondary-9",
                "secondary-l",
                "secondary-shift-i",
                "secondary-shift-j",
                "secondary-shift-c",
                "ctrl-tab",
                "ctrl-shift-tab",
                "f5",
                "shift-f5",
                "f12",
            ] {
                assert!(reserved(key, os), "{key} is the browser's on {os:?}");
            }
            for key in [
                "secondary-b",
                "secondary-shift-l",
                "secondary-shift-e",
                "secondary-alt-1",
                "secondary-0",
                "secondary-shift-7",
                "alt-shift-f",
                "tab",
                "shift-tab",
                "f7",
            ] {
                assert!(!reserved(key, os), "{key} is the editor's on {os:?}");
            }
        }
        assert!(reserved("cmd-alt-i", Mac) && reserved("cmd-alt-j", Mac));
        assert!(!reserved("ctrl-alt-c", Windows), "AltGr+C types a letter");
        assert!(reserved("cmd-h", Mac) && reserved("cmd-q", Mac));
        assert!(!reserved("ctrl-h", Windows) && !reserved("ctrl-q", Windows));
        assert!(reserved("ctrl-j", Windows) && !reserved("cmd-j", Mac));
        assert!(
            !reserved("ctrl-r", Mac),
            "Ctrl+R is no browser key on a Mac"
        );
        assert!(
            !reserved("cmd-r", Windows),
            "the Windows key is no browser key"
        );
    }

    #[test]
    fn a_key_event_reads_as_the_browser_reads_its_keys() {
        let ctrl_shift = Modifiers {
            control: true,
            shift: true,
            ..Modifiers::default()
        };
        let reload = dom_keystroke("KeyR", "R", ctrl_shift);
        assert_eq!(reload.key, "r");
        assert!(is_browser_reserved(&reload, false));
        assert_eq!(dom_keystroke("Digit1", "&", Modifiers::control()).key, "1");
        assert_eq!(dom_keystroke("F12", "F12", Modifiers::default()).key, "f12");
        assert_eq!(dom_keystroke("Tab", "Tab", Modifiers::control()).key, "tab");
        assert_eq!(dom_keystroke("Slash", "/", Modifiers::control()).key, "/");
        assert_eq!(dom_keystroke("Fn", "Fn", Modifiers::default()).key, "fn");
    }

    /// No key that the web binds, of a command or of a menu, is a key of the browser, on a Mac
    /// and elsewhere; the built-in keys that the web leaves to the browser are these alone.
    #[test]
    fn no_key_of_the_web_editor_is_the_browsers() {
        for (os, left) in [
            (
                OperatingSystem::Windows,
                &[
                    "secondary-shift-c",
                    "secondary-shift-j",
                    "secondary-shift-r",
                ][..],
            ),
            (
                OperatingSystem::Mac,
                &[
                    "secondary-alt-c",
                    "secondary-h",
                    "secondary-shift-c",
                    "secondary-shift-j",
                    "secondary-shift-r",
                ][..],
            ),
        ] {
            let web = KeyHost { os, browser: true };
            let desktop = KeyHost { os, browser: false };
            let keys = rows()
                .iter()
                .filter(|row| web.offers_row(row.desktop_only))
                .flat_map(|row| row.keys.iter().copied())
                .chain(TopMenu::ALL.iter().map(|menu| menu.key()));
            let mut dropped = Vec::new();
            for key in keys {
                assert!(desktop.editor_takes(key), "the desktop app binds {key}");
                match web.keystrokes(key) {
                    Some(keystrokes) => {
                        for keystroke in &keystrokes {
                            assert!(
                                !is_browser_reserved(keystroke, web.is_mac()),
                                "{key} on {os:?}"
                            );
                        }
                    }
                    None => dropped.push(key),
                }
            }
            for row in rows().iter().filter(|row| row.desktop_only) {
                assert!(desktop.offers_row(row.desktop_only));
                assert!(!web.offers_row(row.desktop_only));
                for key in row.keys {
                    assert!(desktop.editor_takes(key), "desktop binds {key}");
                }
            }
            dropped.sort_unstable();
            assert_eq!(dropped, left, "the keys that the web leaves on {os:?}");
        }
    }
}
