//! The editor's design tokens in light and dark, the same colors as the viewer's tokens of
//! `@f-office/docs-react`, and their place in the component kit's theme.
//!
//! The editor's window follows the theme that the user chose: Light, Dark, or System, which
//! follows the system's appearance and changes with it.

use gpui::{App, Global, Hsla, Rgba, WindowAppearance, px};
use gpui_component::theme::{Theme, ThemeMode as KitMode};

use crate::contract::ThemeMode;

/// One color token: an RGB color and its opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Token {
    rgb: u32,
    alpha: f32,
}

impl Token {
    /// An opaque color.
    pub const fn solid(rgb: u32) -> Token {
        Token { rgb, alpha: 1.0 }
    }

    /// A color with an opacity from 0 to 1.
    pub const fn translucent(rgb: u32, alpha: f32) -> Token {
        Token { rgb, alpha }
    }

    /// The color for GPUI.
    pub fn hsla(self) -> Hsla {
        let color = gpui::rgb(self.rgb);
        Rgba {
            a: self.alpha,
            ..color
        }
        .into()
    }
}

/// The colors of one theme, named as the viewer's tokens name them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// The window's background, around the pages.
    pub background: Token,
    /// Text and icons.
    pub foreground: Token,
    /// Raised surfaces: the header, the toolbar and the rulers' text column.
    pub card: Token,
    /// Menus and popovers.
    pub popover: Token,
    /// The main ink: primary buttons, the pressed state, links and focus.
    pub primary: Token,
    /// Text on the main ink.
    pub primary_foreground: Token,
    /// Quiet buttons.
    pub secondary: Token,
    /// Quiet surfaces: the rulers' margin zones.
    pub muted: Token,
    /// Secondary text: the rulers' numbers and the sync indicator.
    pub muted_foreground: Token,
    /// The hover of a control.
    pub accent: Token,
    /// Lines between rows and around controls.
    pub border: Token,
    /// The border of a text field.
    pub input: Token,
    /// The focus ring.
    pub ring: Token,
    /// A drop target.
    pub drop: Token,
    /// The line around a page.
    pub page_line: Token,
    /// An error.
    pub destructive: Token,
    /// The soft fill of an agent's state.
    pub agent_soft: Token,
    /// The line of an agent's state.
    pub agent_line: Token,
    /// The mark of an edit on the page.
    pub paper_edit: Token,
    /// The mark of a find match on the page.
    pub paper_match: Token,
    /// The mark of the current find match on the page.
    pub paper_match_current: Token,
    /// The fill of the mode button while Suggesting is on.
    pub suggesting: Token,
}

/// The light theme.
pub const LIGHT: Palette = Palette {
    background: Token::solid(0xfafaf9),
    foreground: Token::solid(0x0f0e0d),
    card: Token::solid(0xffffff),
    popover: Token::solid(0xffffff),
    primary: Token::solid(0x0f0e0d),
    primary_foreground: Token::solid(0xfafaf9),
    secondary: Token::solid(0xf1f0ef),
    muted: Token::solid(0xf1f0ef),
    muted_foreground: Token::solid(0x6a6967),
    accent: Token::translucent(0x0f0e0d, 0.07),
    border: Token::solid(0xdfdedc),
    input: Token::solid(0xdfdedc),
    ring: Token::solid(0x0f0e0d),
    drop: Token::solid(0xf4f3f2),
    page_line: Token::solid(0xdfdedc),
    destructive: Token::solid(0x991b1b),
    agent_soft: Token::translucent(0x0f0e0d, 0.10),
    agent_line: Token::translucent(0x0f0e0d, 0.32),
    paper_edit: Token::translucent(0xb23a22, 0.14),
    paper_match: Token::translucent(0xfde293, 0.75),
    paper_match_current: Token::translucent(0xf9ab00, 0.55),
    suggesting: Token::solid(0xd3e3fd),
};

/// The dark theme.
pub const DARK: Palette = Palette {
    background: Token::solid(0x0f0e0d),
    foreground: Token::solid(0xfafaf9),
    card: Token::solid(0x1a1918),
    popover: Token::solid(0x1a1918),
    primary: Token::solid(0xfafaf9),
    primary_foreground: Token::solid(0x0f0e0d),
    secondary: Token::solid(0x242322),
    muted: Token::solid(0x242322),
    muted_foreground: Token::solid(0xa3a2a0),
    accent: Token::translucent(0xfafaf9, 0.09),
    border: Token::solid(0x32312f),
    input: Token::solid(0x32312f),
    ring: Token::solid(0xfafaf9),
    drop: Token::solid(0x1f1e1d),
    page_line: Token::solid(0x3c3b39),
    destructive: Token::solid(0xfca5a5),
    agent_soft: Token::translucent(0xfafaf9, 0.10),
    agent_line: Token::translucent(0xfafaf9, 0.32),
    paper_edit: Token::translucent(0xb23a22, 0.14),
    paper_match: Token::translucent(0xfde293, 0.75),
    paper_match_current: Token::translucent(0xf9ab00, 0.55),
    suggesting: Token::translucent(0xa8c7fa, 0.24),
};

/// Family name of the embedded 19-glyph Mac keycap symbol fallback font
/// (`editor/assets/fonts/kbd-symbols.ttf`, subsetted from JetBrains Mono Regular v2.304 under
/// SIL OFL 1.1 and renamed per OFL Section 3 so it never shadows any installed font).
pub const KBD_SYMBOLS_FONT_FAMILY: &str = "F-Office Kbd Symbols";

/// Raw TTF bytes (3,104 bytes) for [`KBD_SYMBOLS_FONT_FAMILY`], covering every macOS/iOS shortcut
/// symbol (`⌘ ⇧ ⌥ ⌃ ⌫ ⌦ ⎋ ⏎ ↩ ⇥ ␣ ← → ↑ ↓ ⇞ ⇟ ↖ ↘`) plus `'m'` (`U+006D`, required by GPUI's
/// `CosmicTextSystem::load_family` acceptance check). Registered only into GPUI's UI
/// `TextSystem`, never into `FontDb` or the document font picker.
pub const KBD_SYMBOLS_FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/kbd-symbols.ttf");

/// All 19 macOS/iOS shortcut keycap symbols carried by [`KBD_SYMBOLS_FONT_BYTES`].
pub const KBD_SYMBOL_CHARS: [char; 19] = [
    '⌘', '⇧', '⌥', '⌃', '⌫', '⌦', '⎋', '⏎', '↩', '⇥', '␣', '←', '→', '↑', '↓', '⇞', '⇟', '↖', '↘',
];

/// UI font fallback chain placing [`KBD_SYMBOLS_FONT_FAMILY`] behind the primary UI font so
/// GPUI resolves Mac keycap symbols cleanly on `wasm32` where no OS system fonts exist.
#[must_use]
pub fn ui_font_fallbacks() -> gpui::FontFallbacks {
    ui_font_fallbacks_with(&[])
}

/// UI font fallback chain placing any active script fallback families from [`crate::i18n::Catalog`]
/// ahead of [`KBD_SYMBOLS_FONT_FAMILY`].
#[must_use]
pub fn ui_font_fallbacks_for(cx: &App) -> gpui::FontFallbacks {
    ui_font_fallbacks_with(crate::i18n::Catalog::global(cx).ui_font_fallbacks())
}

/// Builds a UI font fallback chain with `extra` script fallback families ahead of
/// [`KBD_SYMBOLS_FONT_FAMILY`], deduplicating any repeated family name.
#[must_use]
pub fn ui_font_fallbacks_with(extra: &[String]) -> gpui::FontFallbacks {
    let mut fonts = Vec::with_capacity(extra.len() + 1);
    for family in extra {
        if !family.is_empty()
            && !family.eq_ignore_ascii_case(KBD_SYMBOLS_FONT_FAMILY)
            && !fonts.iter().any(|seen: &String| seen == family)
        {
            fonts.push(family.clone());
        }
    }
    fonts.push(KBD_SYMBOLS_FONT_FAMILY.to_owned());
    gpui::FontFallbacks::from_fonts(fonts)
}

/// Registers UI-only font buffers (for example lazy CJK, Thai, or Arabic UI fallback fonts) into
/// GPUI's `text_system()` ONLY. Never adds them to `FontDb` or the document font picker.
///
/// # Errors
///
/// Returns an error if GPUI's text system rejects the font bytes.
pub fn register_ui_fonts(
    cx: &gpui::App,
    fonts: Vec<std::borrow::Cow<'static, [u8]>>,
) -> anyhow::Result<()> {
    if fonts.is_empty() {
        return Ok(());
    }
    cx.text_system().add_fonts(fonts)
}

/// Registers [`KBD_SYMBOLS_FONT_BYTES`] into GPUI's UI text system once (idempotent).
/// Never adds the font to `FontDb` or the document font picker.
///
/// # Errors
///
/// Returns an error if GPUI's text system rejects the embedded font bytes.
pub fn register_kbd_symbol_font(cx: &gpui::App) -> anyhow::Result<()> {
    if cx
        .text_system()
        .all_font_names()
        .iter()
        .any(|name| name == KBD_SYMBOLS_FONT_FAMILY)
    {
        return Ok(());
    }
    cx.text_system()
        .add_fonts(vec![std::borrow::Cow::Borrowed(KBD_SYMBOLS_FONT_BYTES)])
}

/// The sizes of the chrome, in logical pixels.
pub mod size {
    /// The radius of a card or a popover.
    pub const RADIUS: f32 = 12.0;
    /// The radius of a control.
    pub const RADIUS_CONTROL: f32 = 8.0;
    /// The height of the header row: f-office.org's title row and menu bar (from 6 to 56 pixels)
    /// with 2 pixels under the menu bar's row, so that the toolbar's pill starts 8 pixels under
    /// the menu bar's text. The 40-pixel mark and buttons lie in its middle, from 9 to 49 pixels.
    pub const HEADER: f32 = 58.0;
    /// The height of the unified desktop title bar row (traffic lights / window controls, compact
    /// mark, document title, Save/Print, local AutoSave toggle, Local pill, Files, Theme).
    pub const UNIFIED_TITLEBAR: f32 = 40.0;
    /// The side of the compact F-Office mark inside the unified desktop title bar.
    pub const UNIFIED_MARK: f32 = 22.0;
    /// The text size of the document title inside the unified desktop title bar.
    pub const UNIFIED_TITLE: f32 = 14.0;
    /// The height of the document title field inside the unified desktop title bar.
    pub const UNIFIED_TITLE_ROW: f32 = 26.0;
    /// The side of action icons inside the unified desktop title bar.
    pub const UNIFIED_ICON: f32 = 18.0;
    /// The side of the sync status icon inside the unified desktop title bar.
    pub const UNIFIED_SYNC_ICON: f32 = 16.0;
    /// The space between the slim Linux menu bar row and the toolbar pill below it.
    pub const UNIFIED_MENU_GAP: f32 = 4.0;
    /// The space at each end of the header and between its controls: that of f-office.org's
    /// header on a window wider than 640 pixels (`px-4`, `gap-3`).
    pub const HEADER_GAP: f32 = 12.0;
    /// The padding at each end of the header.
    pub const HEADER_PADDING: f32 = 16.0;
    /// The side of the header's round buttons, such as the theme button (`size-10`).
    pub const HEADER_BUTTON: f32 = 40.0;
    /// The side of the F-Office mark in its 40-pixel box (`size-10` with `p-1`).
    pub const MARK: f32 = 32.0;
    /// The side of the theme button's sun or moon (`size-5`).
    pub const HEADER_ICON: f32 = 20.0;
    /// The text size of the document's title (`text-lg`).
    pub const TITLE: f32 = 18.0;
    /// The height of the header's title row (`text-lg` with `py-0.5`).
    pub const TITLE_ROW: f32 = 28.0;
    /// The height of the menu bar's row under the title (`text-sm` with `py-0.5`).
    pub const MENU_ROW: f32 = 24.0;
    /// The height of the header's pill buttons and of the sync indicator (`h-9`).
    pub const PILL: f32 = 36.0;
    /// The height of the toolbar.
    pub const TOOLBAR: f32 = 40.0;
    /// The height of the horizontal ruler, and the width of the vertical ruler.
    pub const RULER: f32 = 24.0;
    /// The side of an icon button.
    pub const BUTTON: f32 = 28.0;
    /// The side of an icon.
    pub const ICON: f32 = 18.0;
    /// The text size of the controls.
    pub const TEXT: f32 = 14.0;
    /// The text size of the rulers' numbers.
    pub const TEXT_SMALL: f32 = 10.0;
}

/// The theme of the window: what the user chose, and whether the window is dark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChromeTheme {
    /// The user's choice.
    pub mode: ThemeMode,
    /// Whether the window draws the dark theme.
    pub dark: bool,
}

impl Global for ChromeTheme {}

impl ChromeTheme {
    /// The window's theme, or the light theme before any was applied.
    pub fn global(cx: &App) -> ChromeTheme {
        cx.try_global::<ChromeTheme>()
            .copied()
            .unwrap_or(ChromeTheme {
                mode: ThemeMode::System,
                dark: false,
            })
    }

    /// The palette of the window's theme.
    pub fn palette(cx: &App) -> &'static Palette {
        if ChromeTheme::global(cx).dark {
            &DARK
        } else {
            &LIGHT
        }
    }
}

/// Whether a theme choice draws dark on a system with the given appearance.
pub fn is_dark(mode: ThemeMode, appearance: WindowAppearance) -> bool {
    match mode {
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
        ThemeMode::System => match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => true,
            WindowAppearance::Light | WindowAppearance::VibrantLight => false,
        },
    }
}

/// Applies a theme choice: sets the component kit's theme to the editor's colors and sizes, and
/// keeps the choice for the chrome.
pub fn apply(mode: ThemeMode, appearance: WindowAppearance, cx: &mut App) {
    let dark = is_dark(mode, appearance);
    let palette = if dark { &DARK } else { &LIGHT };
    Theme::change(if dark { KitMode::Dark } else { KitMode::Light }, None, cx);
    Theme::update(cx, |theme| paint_kit(theme, palette));
    cx.set_global(ChromeTheme { mode, dark });
}

/// Writes a palette into the component kit's theme.
fn paint_kit(theme: &mut Theme, palette: &Palette) {
    let p = palette;
    let colors = &mut theme.colors;
    colors.background = p.background.hsla();
    colors.foreground = p.foreground.hsla();
    colors.border = p.border.hsla();
    colors.input = p.input.hsla();
    colors.ring = p.ring.hsla();
    colors.caret = p.primary.hsla();
    colors.selection = p.agent_line.hsla();
    colors.primary = p.primary.hsla();
    colors.primary_hover = p.primary.hsla().opacity(0.9);
    colors.primary_active = p.primary.hsla().opacity(0.8);
    colors.primary_foreground = p.primary_foreground.hsla();
    colors.secondary = p.secondary.hsla();
    colors.secondary_hover = p.accent.hsla();
    colors.secondary_active = p.agent_soft.hsla();
    colors.secondary_foreground = p.foreground.hsla();
    colors.muted = p.muted.hsla();
    colors.muted_foreground = p.muted_foreground.hsla();
    colors.accent = p.accent.hsla();
    colors.accent_foreground = p.foreground.hsla();
    colors.popover = p.popover.hsla();
    colors.popover_foreground = p.foreground.hsla();
    colors.list_active = p.agent_soft.hsla();
    colors.list_active_border = p.agent_line.hsla();
    colors.list_hover = p.accent.hsla();
    colors.link = p.primary.hsla();
    colors.link_hover = p.primary.hsla();
    colors.link_active = p.primary.hsla();
    colors.danger = p.destructive.hsla();
    colors.drop_target = p.drop.hsla();
    colors.title_bar = p.card.hsla();
    colors.title_bar_border = p.border.hsla();
    colors.button_primary = p.primary.hsla();
    colors.button_primary_hover = p.primary.hsla().opacity(0.9);
    colors.button_primary_active = p.primary.hsla().opacity(0.8);
    colors.button_primary_foreground = p.primary_foreground.hsla();
    theme.radius = px(size::RADIUS_CONTROL);
    theme.radius_lg = px(size::RADIUS);
    theme.font_size = px(size::TEXT);
}

#[cfg(test)]
mod tests {
    use super::{DARK, LIGHT, is_dark};
    use crate::contract::ThemeMode;
    use gpui::WindowAppearance;

    #[test]
    fn system_follows_the_appearance_and_the_others_do_not() {
        assert!(is_dark(ThemeMode::System, WindowAppearance::Dark));
        assert!(is_dark(ThemeMode::System, WindowAppearance::VibrantDark));
        assert!(!is_dark(ThemeMode::System, WindowAppearance::Light));
        assert!(!is_dark(ThemeMode::Light, WindowAppearance::Dark));
        assert!(is_dark(ThemeMode::Dark, WindowAppearance::Light));
    }

    #[test]
    fn the_tokens_are_those_of_the_viewer() {
        let light = LIGHT.primary.hsla();
        let dark = DARK.primary.hsla();
        assert_ne!(light, dark);
        let accent = LIGHT.accent.hsla();
        assert!((accent.a - 0.07).abs() < 1e-6);
    }
}
