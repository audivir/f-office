//! Compact top-right Connect Agent popover for the desktop app: live connected MCP agents,
//! one-click MCP setup commands (Claude Code, Codex, Cursor / Claude Desktop), and a compact CLI
//! section with the open document's path.
//!
//! Opened from the top-right `Connect agent` / `N agent(s)` header button
//! (`HostAction::ConnectAgent`) when [`super::ChromeConfig::in_app_connect_agent_popover`] is
//! enabled. Web / embedded builds leave that flag off and continue forwarding `ConnectAgent` to
//! their JavaScript host.
//!
//! Anchored directly below the top-right header with no dark backdrop (matching
//! [`super::documents_panel`]), dismissing on `Escape`, outside click, or toggling the header
//! button.

use gpui::{
    AnyElement, App, ClipboardItem, Context, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, SharedString, Styled as _, Window, div, px,
};
use gpui_base::actions::Cancel;
use gpui_component::{
    Sizable as _,
    button::{Button, ButtonRounded, ButtonVariants as _},
    input::Escape,
    scroll::ScrollableElement as _,
};

use super::dialogs;
use super::icons::Icon;
use super::{AgentPopoverInfo, ConnectedAgentInfo, EditorShell, PopoverFocus, surface, tagged};
use crate::i18n::{Catalog, MessageKey, t};
use crate::theme::{ChromeTheme, Token, size};

/// Popover width in logical pixels (matches `documents_panel.rs`).
const POPOVER_WIDTH: f32 = 380.0;

/// Maximum popover height in logical pixels.
const POPOVER_MAX_HEIGHT: f32 = 520.0;

/// Horizontal margin from the window edge when anchored under the top-right header CTA.
const POPOVER_EDGE_INSET: f32 = 12.0;

/// Crisp green live status dot color (high-contrast in both Light and Dark themes).
pub(super) fn agent_live_dot_color(cx: &App) -> Hsla {
    if ChromeTheme::global(cx).dark {
        Token::solid(0x4ade80).hsla()
    } else {
        Token::solid(0x16a34a).hsla()
    }
}

/// Which MCP client setup tab is active inside the Connect Agent popover.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum AgentClientTab {
    #[default]
    ClaudeCode,
    Codex,
    JsonConfig,
}

/// Which copy button was most recently clicked so it shows a brief `Copied` confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CopiedTarget {
    McpSetup(AgentClientTab),
    CliCommand,
}

/// State of the top-right Connect Agent popover.
pub(super) struct ConnectAgentPopoverState {
    popover: PopoverFocus,
    tab: AgentClientTab,
    copied: Option<CopiedTarget>,
}

impl ConnectAgentPopoverState {
    pub(super) fn new(cx: &mut Context<EditorShell>) -> Self {
        Self {
            popover: PopoverFocus::new(cx),
            tab: AgentClientTab::ClaudeCode,
            copied: None,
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

/// Formats the MCP setup command or JSON snippet for `tab` pointing at `foffice_cmd`.
#[must_use]
pub(super) fn mcp_setup_snippet(tab: AgentClientTab, foffice_cmd: &str) -> String {
    let exe = if foffice_cmd.trim().is_empty() {
        "foffice"
    } else {
        foffice_cmd.trim()
    };
    match tab {
        AgentClientTab::ClaudeCode => {
            format!("claude mcp add f-office -- {} mcp", shell_quote(exe))
        }
        AgentClientTab::Codex => {
            format!("codex mcp add f-office -- {} mcp", shell_quote(exe))
        }
        AgentClientTab::JsonConfig => {
            let escaped = exe.replace('\\', "\\\\").replace('"', "\\\"");
            format!(
                "{{\n  \"mcpServers\": {{\n    \"f-office\": {{\n      \"command\": \"{escaped}\",\n      \"args\": [\"mcp\"]\n    }}\n  }}\n}}"
            )
        }
    }
}

/// Formats the copyable `foffice` CLI command for `foffice_cmd` and `current_file_path`.
#[must_use]
pub(super) fn cli_snippet(foffice_cmd: &str, current_file_path: Option<&str>) -> String {
    let exe = if foffice_cmd.trim().is_empty() {
        "foffice"
    } else {
        foffice_cmd.trim()
    };
    let quoted_exe = shell_quote(exe);
    match current_file_path.filter(|p| !p.trim().is_empty()) {
        Some(path) => format!("{quoted_exe} edit {} --help", shell_quote(path.trim())),
        None => format!("{quoted_exe} edit document.docx --help"),
    }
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
        self.connect_agent_popover.copied = None;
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
        self.connect_agent_popover.copied = None;
        self.focus_document(window, cx);
        cx.notify();
    }

    fn set_agent_client_tab(&mut self, tab: AgentClientTab, cx: &mut Context<Self>) {
        if self.connect_agent_popover.tab != tab {
            self.connect_agent_popover.tab = tab;
            if matches!(
                self.connect_agent_popover.copied,
                Some(CopiedTarget::McpSetup(_))
            ) {
                self.connect_agent_popover.copied = None;
            }
            cx.notify();
        }
    }

    fn copy_agent_snippet(&mut self, target: CopiedTarget, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.connect_agent_popover.copied = Some(target);
        cx.notify();
    }

    /// Renders the top-right anchored Connect Agent popover when open (transparent click-catcher
    /// outside, no dark backdrop).
    pub(super) fn render_connect_agent_popover(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = ChromeTheme::palette(cx);
        let rtl = Catalog::global(cx).is_rtl();
        let info: AgentPopoverInfo = (self.target.agent_popover_info)(cx);
        let tab = self.connect_agent_popover.tab;
        let top_offset = if self.config().unified_titlebar {
            size::UNIFIED_TITLEBAR + 4.0
        } else {
            size::HEADER + 4.0
        };

        let header = self.render_agent_popover_header(info.agents.len(), rtl, cx);
        let mut body = div()
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .px_3()
            .py_3()
            .flex()
            .flex_col()
            .gap(px(12.0));

        if !info.agents.is_empty() {
            body = body.child(self.render_connected_agents_section(&info.agents, rtl, cx));
        }

        body = body.child(self.render_mcp_setup_section(
            tab,
            info.mcp_executable.as_ref(),
            !info.agents.is_empty(),
            rtl,
            cx,
        ));
        body = body.child(self.render_cli_section(
            info.mcp_executable.as_ref(),
            info.current_file_path.as_deref(),
            rtl,
            cx,
        ));

        let footer = div()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(palette.border.hsla())
            .text_size(px(11.5))
            .text_color(palette.muted_foreground.hsla())
            .child("Works even when F-Office is closed. No background daemon; local user only.");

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
            .w(px(POPOVER_WIDTH))
            .max_h(px(POPOVER_MAX_HEIGHT))
            .rounded(px(12.0))
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .text_color(palette.foreground.hsla())
            .text_size(px(size::TEXT))
            .child(header)
            .child(body)
            .child(footer);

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

    fn render_agent_popover_header(
        &self,
        connected_count: usize,
        rtl: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let green = agent_live_dot_color(cx);
        let title_text = if connected_count > 0 {
            "Connected agents"
        } else {
            "Connect agent"
        };

        let mut title_row = div().flex().items_center().gap(px(8.0));
        title_row = if rtl {
            title_row.flex_row_reverse()
        } else {
            title_row.flex_row()
        }
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.0))
                .child(title_text),
        );

        if connected_count > 0 {
            let badge_text = format!("{connected_count} live");
            title_row = title_row.child(
                div()
                    .debug_selector(|| "agent-popover-live-badge".to_owned())
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .px(px(7.0))
                    .py(px(2.0))
                    .rounded_full()
                    .bg(green.opacity(0.14))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(green)
                    .child(div().size(px(6.0)).rounded_full().bg(green))
                    .child(badge_text),
            );
        }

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
            header.flex_row_reverse().child(title_row).child(close_btn)
        } else {
            header.flex_row().child(title_row).child(close_btn)
        }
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

    fn render_mcp_setup_section(
        &self,
        active_tab: AgentClientTab,
        executable: &str,
        has_connected: bool,
        rtl: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let snippet = mcp_setup_snippet(active_tab, executable);
        let copied = self.connect_agent_popover.copied == Some(CopiedTarget::McpSetup(active_tab));
        let heading = if has_connected {
            "Connect another agent (MCP)"
        } else {
            "MCP setup"
        };

        let make_tab = |id: &'static str,
                        selector: &'static str,
                        target: AgentClientTab,
                        label: &'static str| {
            let selected = active_tab == target;
            let btn = Button::new(id)
                .ghost()
                .small()
                .h(px(26.0))
                .px(px(8.0))
                .rounded(ButtonRounded::Size(px(6.0)))
                .text_size(px(12.0))
                .text_color(if selected {
                    palette.foreground.hsla()
                } else {
                    palette.muted_foreground.hsla()
                })
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.set_agent_client_tab(target, cx);
                }))
                .child(label);
            let btn = if selected {
                btn.bg(palette.secondary.hsla())
            } else {
                btn
            };
            tagged(selector, btn)
        };

        let mut tabs = div().flex().items_center().gap(px(4.0));
        tabs = if rtl {
            tabs.flex_row_reverse()
        } else {
            tabs.flex_row()
        }
        .child(make_tab(
            "agent-tab-claude",
            "agent-tab-claude",
            AgentClientTab::ClaudeCode,
            "Claude Code",
        ))
        .child(make_tab(
            "agent-tab-codex",
            "agent-tab-codex",
            AgentClientTab::Codex,
            "Codex",
        ))
        .child(make_tab(
            "agent-tab-json",
            "agent-tab-json",
            AgentClientTab::JsonConfig,
            "Cursor / Desktop",
        ));

        let snippet_for_copy = snippet.clone();
        let copy_btn = tagged(
            "agent-copy-mcp",
            Button::new("agent-copy-mcp")
                .primary()
                .small()
                .h(px(28.0))
                .px(px(10.0))
                .rounded(ButtonRounded::Size(px(7.0)))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.copy_agent_snippet(
                        CopiedTarget::McpSetup(active_tab),
                        snippet_for_copy.clone(),
                        cx,
                    );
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
                            SharedString::from("Copy setup")
                        }),
                ),
        );

        let code_box = div()
            .debug_selector(|| "agent-mcp-snippet".to_owned())
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .bg(palette.muted.hsla())
            .border_1()
            .border_color(palette.border.hsla())
            .text_size(px(11.5))
            .text_color(palette.foreground.hsla())
            .overflow_hidden()
            .child(snippet);

        let action_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(palette.muted_foreground.hsla())
                    .child(match active_tab {
                        AgentClientTab::ClaudeCode => "Run in terminal to add MCP server",
                        AgentClientTab::Codex => "Run in terminal to register with Codex",
                        AgentClientTab::JsonConfig => "Paste into mcpServers config",
                    }),
            )
            .child(copy_btn);

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(12.5))
                    .text_color(palette.muted_foreground.hsla())
                    .child(heading),
            )
            .child(tabs)
            .child(code_box)
            .child(action_row)
    }

    fn render_cli_section(
        &self,
        foffice_cmd: &str,
        current_file_path: Option<&str>,
        rtl: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let palette = ChromeTheme::palette(cx);
        let cmd = cli_snippet(foffice_cmd, current_file_path);
        let copied = self.connect_agent_popover.copied == Some(CopiedTarget::CliCommand);
        let cmd_for_copy = cmd.clone();

        let copy_btn = tagged(
            "agent-copy-cli",
            Button::new("agent-copy-cli")
                .ghost()
                .small()
                .h(px(24.0))
                .px(px(8.0))
                .rounded(ButtonRounded::Size(px(6.0)))
                .text_size(px(11.5))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.copy_agent_snippet(CopiedTarget::CliCommand, cmd_for_copy.clone(), cx);
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            if copied { Icon::Check } else { Icon::Copy }
                                .element(12.0, palette.muted_foreground.hsla()),
                        )
                        .child(if copied {
                            SharedString::from("Copied")
                        } else {
                            t(cx, MessageKey::CommonCopy)
                        }),
                ),
        );

        let top_row = div().flex().items_center().justify_between();
        let top_row = if rtl {
            top_row.flex_row_reverse()
        } else {
            top_row.flex_row()
        }
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.5))
                .text_color(palette.muted_foreground.hsla())
                .child("CLI"),
        )
        .child(copy_btn);

        let mut section = div()
            .pt(px(10.0))
            .border_t_1()
            .border_color(palette.border.hsla())
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(top_row)
            .child(
                div()
                    .debug_selector(|| "agent-cli-snippet".to_owned())
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(8.0))
                    .bg(palette.muted.hsla())
                    .border_1()
                    .border_color(palette.border.hsla())
                    .text_size(px(11.5))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(cmd),
            );

        if let Some(path) = current_file_path.filter(|p| !p.trim().is_empty()) {
            section = section.child(
                div()
                    .debug_selector(|| "agent-cli-file-path".to_owned())
                    .text_size(px(11.0))
                    .text_color(palette.muted_foreground.hsla())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(path.to_owned()),
            );
        } else {
            section = section.child(
                div()
                    .text_size(px(11.0))
                    .text_color(palette.muted_foreground.hsla())
                    .child("Save this document to copy its exact path for the CLI."),
            );
        }

        section
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::{
        AgentClientTab, ConnectedAgentInfo, agent_activity_subtitle, cli_snippet,
        mcp_setup_snippet, shell_quote,
    };

    #[test]
    fn mcp_and_cli_snippets_format_cleanly_with_and_without_spaces() {
        assert_eq!(
            mcp_setup_snippet(AgentClientTab::ClaudeCode, "foffice"),
            "claude mcp add f-office -- foffice mcp"
        );
        assert_eq!(
            mcp_setup_snippet(
                AgentClientTab::Codex,
                "/Applications/F Office.app/Contents/MacOS/foffice"
            ),
            "codex mcp add f-office -- '/Applications/F Office.app/Contents/MacOS/foffice' mcp"
        );
        let json = mcp_setup_snippet(
            AgentClientTab::JsonConfig,
            "/Applications/F-Office.app/Contents/MacOS/foffice",
        );
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON config");
        assert_eq!(
            parsed["mcpServers"]["f-office"]["command"],
            "/Applications/F-Office.app/Contents/MacOS/foffice"
        );
        assert_eq!(
            parsed["mcpServers"]["f-office"]["args"],
            serde_json::json!(["mcp"])
        );

        assert_eq!(
            cli_snippet("foffice", Some("/Users/alice/My Brief.docx")),
            "foffice edit '/Users/alice/My Brief.docx' --help"
        );
        assert_eq!(
            cli_snippet("/Applications/F-Office.app/Contents/MacOS/foffice", None),
            "/Applications/F-Office.app/Contents/MacOS/foffice edit document.docx --help"
        );
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    }

    #[test]
    fn activity_subtitle_reflects_running_and_completed_states() {
        let mut agent = ConnectedAgentInfo {
            agent_id: "mcp-1".into(),
            name: "claude-code".into(),
            version: "2.1.0".into(),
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
