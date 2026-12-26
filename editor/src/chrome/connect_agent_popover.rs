//! Compact top-right Connect Agent popover for the desktop app: one unified, agent-agnostic
//! 3-line instruction block with a Copy button and live connection status over the local Unix
//! domain socket (`agent.sock`), matching `f-office.org/docs` `ConnectPanel.tsx`.
//!
//! Opened from the top-right `Connect agent` / `N agent(s)` header button
//! (`HostAction::ConnectAgent`) when [`super::ChromeConfig::in_app_connect_agent_popover`] is
//! enabled. Web / embedded builds leave that flag off and continue forwarding `ConnectAgent` to
//! their JavaScript host.
//!
//! Anchored directly below the top-right header with no dark backdrop (matching
//! [`super::documents_panel`]), dismissing on `Escape`, outside click, close button, or toggling
//! the header button.

use gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_base::actions::Cancel;
use gpui_component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonRounded, ButtonVariants as _},
    input::{Escape, Textarea, TextareaState},
    scroll::ScrollableElement as _,
};

use super::dialogs;
use super::icons::Icon;
use super::{AgentPopoverInfo, ConnectedAgentInfo, EditorShell, PopoverFocus, surface, tagged};
use crate::i18n::{Catalog, MessageKey, t};
use crate::theme::{ChromeTheme, Token, size};

/// Preferred popover width in logical pixels (wide enough for the 3-paragraph MCP prompt
/// without cramped wrapping, clamped against narrow window viewports).
const POPOVER_WIDTH: f32 = 560.0;

/// Minimum popover width in logical pixels when clamping against very narrow windows.
const POPOVER_MIN_WIDTH: f32 = 240.0;

/// Maximum popover height in logical pixels.
const POPOVER_MAX_HEIGHT: f32 = 520.0;

/// Horizontal margin from the window edge when anchored under the top-right header CTA.
const POPOVER_EDGE_INSET: f32 = 12.0;

/// Computes the Connect Agent popover width clamped to the window viewport with horizontal edge
/// insets so it never overflows narrow windows.
#[must_use]
pub(super) fn popover_width_for(viewport_width: f32) -> f32 {
    let available = (viewport_width - 2.0 * POPOVER_EDGE_INSET).max(POPOVER_MIN_WIDTH);
    POPOVER_WIDTH.min(available)
}

/// First line of the unified copyable agent instruction block.
const INSTRUCTIONS_BEFORE: &str = "Add this local stdio MCP server, named f-office:";

/// Crisp green live status dot color (high-contrast in both Light and Dark themes).
pub(super) fn agent_live_dot_color(cx: &App) -> Hsla {
    if ChromeTheme::global(cx).dark {
        Token::solid(0x4ade80).hsla()
    } else {
        Token::solid(0x16a34a).hsla()
    }
}

/// State of the top-right Connect Agent popover.
pub(super) struct ConnectAgentPopoverState {
    popover: PopoverFocus,
    copied: bool,
    instructions_input: Option<Entity<TextareaState>>,
    synced_instructions: String,
}

impl ConnectAgentPopoverState {
    pub(super) fn new(cx: &mut Context<EditorShell>) -> Self {
        Self {
            popover: PopoverFocus::new(cx),
            copied: false,
            instructions_input: None,
            synced_instructions: String::new(),
        }
    }

    pub(super) const fn popover(&self) -> &PopoverFocus {
        &self.popover
    }
}

/// Shell-quotes `arg` for copyable POSIX commands when it contains whitespace or metacharacters.
pub(super) fn shell_quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._/:@+~".contains(&b))
    {
        return arg.to_owned();
    }
    let escaped = arg.replace('\'', "'\\''");
    format!("'{escaped}'")
}

/// Returns the trimmed, shell-quoted `foffice` executable token (`"foffice"` when empty).
fn quoted_foffice(foffice_cmd: &str) -> String {
    let exe = if foffice_cmd.trim().is_empty() {
        "foffice"
    } else {
        foffice_cmd.trim()
    };
    shell_quote(exe)
}

/// Formats the standalone `<foffice> mcp` line shown inside the instruction block.
#[must_use]
pub(super) fn mcp_command_line(foffice_cmd: &str) -> String {
    format!("{} mcp", quoted_foffice(foffice_cmd))
}

/// Formats the third line of the unified instruction block referencing `mcp --help` and `skill`.
#[must_use]
pub(super) fn instructions_after_line(foffice_cmd: &str) -> String {
    let cmd = quoted_foffice(foffice_cmd);
    format!(
        "Run `{cmd} mcp --help` or `{cmd} skill` if you need setup or usage instructions, then ask \
         me what document to work on."
    )
}

/// Formats the unified 3-paragraph instruction block copied into any agent.
#[must_use]
pub(super) fn agent_instructions(foffice_cmd: &str) -> String {
    format!(
        "{INSTRUCTIONS_BEFORE}\n\n{}\n\n{}",
        mcp_command_line(foffice_cmd),
        instructions_after_line(foffice_cmd)
    )
}

/// Extracts a concise filename from a full path for compact activity status lines.
fn short_file_name(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
}

/// Formats a connected agent's live activity subtitle.
fn agent_activity_subtitle(agent: &ConnectedAgentInfo) -> SharedString {
    match (
        agent.active,
        agent.last_tool.as_deref(),
        agent.last_path.as_deref(),
    ) {
        (true, Some(tool), Some(path)) => {
            format!("Running {tool} · {}", short_file_name(path)).into()
        }
        (true, Some(tool), None) => format!("Running {tool}…").into(),
        (false, Some(tool), Some(path)) => {
            format!("Last: {tool} · {}", short_file_name(path)).into()
        }
        (false, Some(tool), None) => format!("Last: {tool}").into(),
        _ => "Connected".into(),
    }
}

impl EditorShell {
    /// Whether the in-app Connect Agent popover is currently open.
    #[must_use]
    pub fn connect_agent_popover_open(&self) -> bool {
        self.connect_agent_popover.popover.is_open()
    }

    /// Opens the top-right Connect Agent popover, closing menus and any competing top-right
    /// popover so `Escape` dismisses it cleanly.
    pub fn open_connect_agent_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_bar.close();
        self.close_toolbar_popups(cx);
        if self.documents_panel.popover().is_open() {
            self.close_documents_panel(window, cx);
        }
        if self.account_popover_open() {
            self.close_account_popover(window, cx);
        }
        self.connect_agent_popover.copied = false;
        self.connect_agent_popover.popover.open = true;
        self.connect_agent_popover.popover.focus.focus(window, cx);
        self.bars.notify_header(cx);
        cx.notify();
    }

    /// Closes the top-right Connect Agent popover and restores keyboard focus to the document.
    pub fn close_connect_agent_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.connect_agent_popover.popover.open {
            return;
        }
        self.connect_agent_popover.popover.open = false;
        self.connect_agent_popover.copied = false;
        self.focus_document(window, cx);
        cx.notify();
    }

    fn copy_agent_instructions(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.connect_agent_popover.copied = true;
        cx.notify();
    }

    /// Ensures the read-only selectable instructions textarea exists and matches `full_text`.
    fn sync_instructions_input(
        &mut self,
        full_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some(input) = self.connect_agent_popover.instructions_input.clone() {
            if self.connect_agent_popover.synced_instructions != full_text {
                input.update(cx, |state, cx| {
                    state.set_value(full_text.to_owned(), window, cx);
                });
                self.connect_agent_popover.synced_instructions = full_text.to_owned();
            }
            return input;
        }
        let text = full_text.to_owned();
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .soft_wrap(true)
                .auto_grow(6, 14)
                .default_value(text.clone())
        });
        self.connect_agent_popover.instructions_input = Some(input.clone());
        self.connect_agent_popover.synced_instructions = text;
        input
    }

    /// Renders the top-right anchored Connect Agent popover when open (transparent click-catcher
    /// outside, no dark backdrop).
    pub(super) fn render_connect_agent_popover(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let rtl = Catalog::global(cx).is_rtl();
        let info: AgentPopoverInfo = (self.target.agent_popover_info)(cx);
        let top_offset = if self.config().unified_titlebar {
            size::UNIFIED_TITLEBAR + 4.0
        } else {
            size::HEADER + 4.0
        };
        let popover_width = popover_width_for(f32::from(window.viewport_size().width));

        let header = self.render_agent_popover_header(rtl, cx);
        let instructions_section =
            self.render_instructions_section(info.mcp_executable.as_ref(), rtl, window, cx);
        let mut body = div()
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .px_3()
            .py_3()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(instructions_section)
            .child(self.render_connection_status(&info.agents, rtl, cx));

        if !info.agents.is_empty() {
            body = body.child(self.render_connected_agents_section(&info.agents, rtl, cx));
        }

        let card = surface(cx)
            .id("connect-agent-popover")
            .debug_selector(|| "connect-agent-popover".to_owned())
            .absolute()
            .top(px(top_offset))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .key_context(dialogs::CONTEXT)
            .track_focus(&self.connect_agent_popover.popover.focus)
            .on_action(cx.listener(|shell, _: &Escape, window, cx| {
                shell.close_connect_agent_popover(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                shell.close_connect_agent_popover(window, cx);
            }))
            .w(px(popover_width))
            .max_h(px(POPOVER_MAX_HEIGHT))
            .rounded(px(12.0))
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .text_color(palette.foreground.hsla())
            .text_size(px(size::TEXT))
            .child(header)
            .child(body);

        let card = if rtl {
            card.left(px(POPOVER_EDGE_INSET))
        } else {
            card.right(px(POPOVER_EDGE_INSET))
        };

        div()
            .id("connect-agent-backdrop")
            .debug_selector(|| "connect-agent-backdrop".to_owned())
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|shell, _, window, cx| {
                    shell.close_connect_agent_popover(window, cx);
                }),
            )
            .child(card)
            .into_any_element()
    }

    fn render_agent_popover_header(&self, rtl: bool, cx: &mut Context<Self>) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let title = div()
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(14.0))
            .child(t(cx, MessageKey::EditorHeaderConnectAgentTooltip));

        let close_btn = tagged(
            "connect-agent-close",
            Button::new("connect-agent-close")
                .ghost()
                .p_0()
                .size(px(26.0))
                .rounded(ButtonRounded::Size(px(6.0)))
                .tooltip(t(cx, MessageKey::CommonClose))
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.close_connect_agent_popover(window, cx);
                }))
                .child(Icon::Close.element(14.0, palette.muted_foreground.hsla())),
        );

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(palette.border.hsla());
        if rtl {
            header.flex_row_reverse().child(title).child(close_btn)
        } else {
            header.flex_row().child(title).child(close_btn)
        }
    }

    fn render_instructions_section(
        &mut self,
        executable: &str,
        rtl: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let full_text = agent_instructions(executable);
        let instructions_input = self.sync_instructions_input(&full_text, window, cx);
        let copied = self.connect_agent_popover.copied;
        let mono_font = cx.theme().mono_font_family.clone();

        let subtitle = div()
            .text_size(px(12.5))
            .text_color(palette.muted_foreground.hsla())
            .child("Copy this into your agent.");

        let snippet_box = div()
            .debug_selector(|| "agent-instructions-snippet".to_owned())
            .px(px(10.0))
            .py(px(9.0))
            .rounded(px(8.0))
            .bg(palette.muted.hsla())
            .border_1()
            .border_color(palette.border.hsla())
            .child(
                Textarea::new(&instructions_input)
                    .readonly(true)
                    .appearance(false)
                    .bordered(false)
                    .small()
                    .w_full()
                    .font_family(mono_font)
                    .text_size(px(12.0))
                    .text_color(palette.foreground.hsla()),
            );

        let copy_btn = tagged(
            "agent-copy-instructions",
            Button::new("agent-copy-instructions")
                .primary()
                .small()
                .h(px(28.0))
                .px(px(12.0))
                .rounded(ButtonRounded::Size(px(7.0)))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.copy_agent_instructions(full_text.clone(), cx);
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .child(
                            if copied { Icon::Check } else { Icon::Copy }
                                .element(13.0, palette.primary_foreground.hsla()),
                        )
                        .child(if copied {
                            SharedString::from("Copied")
                        } else {
                            t(cx, MessageKey::CommonCopy)
                        }),
                ),
        );

        let action_row = div().flex().items_center().child(copy_btn);
        let action_row = if rtl {
            action_row.justify_start()
        } else {
            action_row.justify_end()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(subtitle)
            .child(snippet_box)
            .child(action_row)
    }

    fn render_connection_status(
        &self,
        agents: &[ConnectedAgentInfo],
        rtl: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let connected = !agents.is_empty();
        let dot_color = if connected {
            agent_live_dot_color(cx)
        } else {
            palette.muted_foreground.hsla().opacity(0.55)
        };
        let label = if connected {
            "Your agent is connected."
        } else {
            "Waiting for your agent to connect…"
        };

        let row = div()
            .debug_selector(|| "agent-connection-status".to_owned())
            .pt(px(8.0))
            .border_t_1()
            .border_color(palette.border.hsla())
            .flex()
            .items_center()
            .gap(px(7.0))
            .text_size(px(12.0))
            .text_color(if connected {
                palette.foreground.hsla()
            } else {
                palette.muted_foreground.hsla()
            });
        let row = if rtl {
            row.flex_row_reverse()
        } else {
            row.flex_row()
        };
        row.child(div().size(px(7.0)).flex_none().rounded_full().bg(dot_color))
            .child(label)
    }

    fn render_connected_agents_section(
        &self,
        agents: &[ConnectedAgentInfo],
        rtl: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let green = agent_live_dot_color(cx);

        let mut list = div()
            .debug_selector(|| "agent-popover-connected-list".to_owned())
            .flex()
            .flex_col()
            .gap(px(6.0));

        for (idx, agent) in agents.iter().enumerate() {
            let subtitle = agent_activity_subtitle(agent);
            let mut name_row = div().flex().items_center().gap(px(6.0));
            name_row = if rtl {
                name_row.flex_row_reverse()
            } else {
                name_row.flex_row()
            }
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13.0))
                    .child(agent.name.clone()),
            );
            if !agent.version.is_empty() {
                name_row = name_row.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(palette.muted_foreground.hsla())
                        .child(format!("v{}", agent.version)),
                );
            }

            let details = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(name_row)
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(if agent.active {
                            palette.primary.hsla()
                        } else {
                            palette.muted_foreground.hsla()
                        })
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(subtitle),
                );

            let row = div()
                .id(("connected-agent-row", idx))
                .debug_selector(move || format!("connected-agent-row-{idx}"))
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(8.0))
                .bg(palette.secondary.hsla().opacity(0.65))
                .border_1()
                .border_color(palette.border.hsla());
            let row = if rtl {
                row.flex_row_reverse()
            } else {
                row.flex_row()
            }
            .child(div().size(px(8.0)).flex_none().rounded_full().bg(green))
            .child(details);

            list = list.child(row);
        }

        list
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::{
        ConnectedAgentInfo, POPOVER_EDGE_INSET, POPOVER_MIN_WIDTH, POPOVER_WIDTH,
        agent_activity_subtitle, agent_instructions, mcp_command_line, popover_width_for,
        shell_quote,
    };

    #[test]
    fn popover_width_clamps_to_narrow_viewports_with_safe_minimum() {
        assert_eq!(popover_width_for(1280.0), POPOVER_WIDTH);
        assert_eq!(popover_width_for(600.0), POPOVER_WIDTH);
        assert_eq!(popover_width_for(400.0), 400.0 - 2.0 * POPOVER_EDGE_INSET);
        assert_eq!(popover_width_for(220.0), POPOVER_MIN_WIDTH);
    }

    #[test]
    fn instructions_format_cleanly_for_path_bundled_and_quoted_executables() {
        assert_eq!(
            agent_instructions("foffice"),
            "Add this local stdio MCP server, named f-office:\n\n\
             foffice mcp\n\n\
             Run `foffice mcp --help` or `foffice skill` if you need setup or usage instructions, \
             then ask me what document to work on."
        );
        assert_eq!(agent_instructions("   "), agent_instructions("foffice"));

        let bundled = "/Applications/F-Office.app/Contents/MacOS/foffice";
        assert_eq!(
            agent_instructions(bundled),
            "Add this local stdio MCP server, named f-office:\n\n\
             /Applications/F-Office.app/Contents/MacOS/foffice mcp\n\n\
             Run `/Applications/F-Office.app/Contents/MacOS/foffice mcp --help` or \
             `/Applications/F-Office.app/Contents/MacOS/foffice skill` if you need setup or usage \
             instructions, then ask me what document to work on."
        );

        let spaced = "/Applications/F Office.app/Contents/MacOS/foffice";
        assert_eq!(
            mcp_command_line(spaced),
            "'/Applications/F Office.app/Contents/MacOS/foffice' mcp"
        );
        assert_eq!(
            agent_instructions(spaced),
            "Add this local stdio MCP server, named f-office:\n\n\
             '/Applications/F Office.app/Contents/MacOS/foffice' mcp\n\n\
             Run `'/Applications/F Office.app/Contents/MacOS/foffice' mcp --help` or \
             `'/Applications/F Office.app/Contents/MacOS/foffice' skill` if you need setup or \
             usage instructions, then ask me what document to work on."
        );
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    }

    #[test]
    fn instructions_are_strictly_agent_agnostic() {
        let rendered = agent_instructions("foffice").to_ascii_lowercase();
        for brand in [
            "claude",
            "codex",
            "cursor",
            "chatgpt",
            "openai",
            "anthropic",
            "copilot",
        ] {
            assert!(
                !rendered.contains(brand),
                "unexpected agent brand `{brand}` in unified instructions: {rendered}"
            );
        }
    }

    #[test]
    fn activity_subtitle_reflects_running_and_completed_states() {
        let mut agent = ConnectedAgentInfo {
            agent_id: "mcp-1".into(),
            name: "local-agent".into(),
            version: "1.0.0".into(),
            pid: 42,
            last_tool: None,
            last_path: None,
            active: false,
        };
        assert_eq!(agent_activity_subtitle(&agent), "Connected");

        agent.active = true;
        agent.last_tool = Some("edit".into());
        agent.last_path = Some("/home/alice/docs/Contract.docx".into());
        assert_eq!(
            agent_activity_subtitle(&agent),
            "Running edit · Contract.docx"
        );

        agent.active = false;
        assert_eq!(
            agent_activity_subtitle(&agent),
            "Last: edit · Contract.docx"
        );
    }
}
