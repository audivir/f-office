//! Streamable HTTP MCP bridge mounted at `/mcp` inside `foffice serve`.
//!
//! Wraps the standalone `crate::mcp::Server` so that its eight base tools (`new`, `read`,
//! `edit`, `check`, `convert`, `diff`, `redline`, `report`) run unchanged while coordinating
//! per-document write locks, undo snapshots, live agent status pills, and instant SSE updates,
//! and adds the viewer tools `status`, `open` and `focus`, and the
//! `foffice://workspace/state` resource.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListResourcesResult, ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams,
    ReadResourceResponse, ReadResourceResult, Resource, ResourceContents, ServerCapabilities,
    ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler, tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::failure::Failure;
use crate::mcp;
use crate::tools::{DocumentTool, ToolAccess};

use super::docs_pool::DocPool;
use super::security::random_hex_token;

/// MCP resource URI exposing the live workspace snapshot.
pub(crate) const WORKSPACE_STATE_URI: &str = "foffice://workspace/state";

/// Builds the Axum-compatible Streamable HTTP MCP service mounted at `/mcp`.
///
/// # Errors
///
/// When the MCP server does not start, such as when the configuration does not read.
pub(crate) fn build_streamable_http_service(
    pool: DocPool,
    allowed_hosts: Vec<String>,
) -> Result<StreamableHttpService<LiveMcpHandler, LocalSessionManager>, Failure> {
    let base = mcp::Server::new(pool.context().clone())?;
    let mut session_manager = LocalSessionManager::default();
    // Long-lived local IDE/CLI agents (Claude Code, Codex, Pi) stay connected while idle
    // between user prompts; never drop their MCP session after rmcp's 5-minute default.
    session_manager.session_config.keep_alive = None;
    let session_manager = Arc::new(session_manager);
    let mut config = StreamableHttpServerConfig::default();
    if !allowed_hosts.is_empty() {
        config.allowed_hosts = allowed_hosts;
    }
    Ok(StreamableHttpService::new(
        move || Ok(LiveMcpHandler::new(base.clone(), pool.clone())),
        session_manager,
        config,
    ))
}

/// Live workspace MCP handler wrapping `crate::mcp::Server` + `DocPool`.
#[derive(Clone)]
pub(crate) struct LiveMcpHandler {
    inner: mcp::Server,
    pool: DocPool,
    agent_id: String,
    workspace_router: ToolRouter<Self>,
}

impl LiveMcpHandler {
    /// Creates a handler for one MCP HTTP session.
    #[must_use]
    pub(crate) fn new(inner: mcp::Server, pool: DocPool) -> Self {
        let suffix = random_hex_token().map_or_else(
            |_| "session".to_owned(),
            |tok| tok.chars().take(12).collect(),
        );
        Self {
            inner,
            pool,
            agent_id: format!("agent-{suffix}"),
            workspace_router: Self::workspace_router(),
        }
    }

    fn client_label(context: &RequestContext<RoleServer>) -> String {
        context
            .peer
            .peer_info()
            .map(|info| info.client_info.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "MCP agent".to_owned())
    }
}

/// Arguments for `open`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OpenArgs {
    /// Path to the `.docx` file to open in the live workspace.
    file: PathBuf,
    /// Whether to switch the active browser tab to this document (default `true`).
    #[serde(default = "super::default_true")]
    focus: bool,
}

/// Arguments for `focus`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FocusArgs {
    /// Opaque document ID from `status` (optional if `file` is given).
    doc_id: Option<String>,
    /// Path to an open `.docx` file (optional if `doc_id` is given).
    file: Option<PathBuf>,
    /// Optional 1-based page number to scroll into view.
    page: Option<usize>,
    /// Optional `foffice` element address (e.g. `"p12"`, `"t1/r2/c1/p1"`).
    address: Option<String>,
}

#[derive(Serialize)]
struct OpenReply {
    doc_id: String,
    active: bool,
}

#[derive(Serialize)]
struct FocusReply {
    doc_id: String,
    focused: bool,
}

#[tool_router(router = workspace_router)]
impl LiveMcpHandler {
    /// Returns the live workspace state: open documents, active tab, human selection, session
    /// annotations, mounted folders, and connected agents.
    #[tool(
        name = "status",
        description = "Read the live F-Office workspace state: open documents, active tab, the user's current page and selected element addresses, ephemeral review annotations, mounted folders, and connected agents."
    )]
    async fn status(&self) -> Result<CallToolResult, ErrorData> {
        self.pool.store().read(json_tool_result)
    }

    /// Opens a `.docx` file as a tab in the live workspace (and optionally focuses it).
    #[tool(
        name = "open",
        description = "Open a local .docx file as a tab in the live F-Office workspace browser UI and optionally focus it."
    )]
    async fn open(
        &self,
        Parameters(args): Parameters<OpenArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let client = Self::client_label(&context);
        let doc_id = self
            .pool
            .open_path(&args.file, args.focus)
            .await
            .map_err(|error| ErrorData::invalid_params(error.into_message(), None))?;
        if args.focus {
            self.pool
                .emit_focus(&doc_id, None, None, "agent", Some(client));
        }
        json_tool_result(&OpenReply {
            doc_id,
            active: args.focus,
        })
    }

    /// Switches the live workspace browser UI to an open document and scrolls to a page/address.
    #[tool(
        name = "focus",
        description = "Focus an open document tab in the live F-Office workspace and optionally scroll the user's viewport to a 1-based page or foffice address (such as p12)."
    )]
    async fn focus(
        &self,
        Parameters(args): Parameters<FocusArgs>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let client = Self::client_label(&context);
        let doc_id = resolve_focus_target(&self.pool, args.doc_id, args.file.as_deref())?;
        self.pool
            .set_active(&doc_id)
            .map_err(|error| ErrorData::invalid_params(error.into_message(), None))?;
        self.pool
            .emit_focus(&doc_id, args.page, args.address, "agent", Some(client));
        json_tool_result(&FocusReply {
            doc_id,
            focused: true,
        })
    }
}

impl ServerHandler for LiveMcpHandler {
    fn get_info(&self) -> ServerConfig {
        let base = self.inner.get_info();
        let instructions = format!(
            "{}\nViewer tools: status reads the open tabs, the user's selection and the session \
             annotations; open opens a .docx file in a tab of the viewer; focus brings a tab \
             to the front and scrolls the user to a page or an address.",
            base.instructions.unwrap_or_default()
        );
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_server_info(Implementation::new(
            "foffice",
            crate::channel::BUILD_VERSION,
        ))
        .with_instructions(instructions)
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let mut merged = self.inner.list_tools(request, context).await?;
        merged.tools.extend(self.workspace_router.list_all());
        Ok(merged)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let tool_name = request.name.to_string();
        let client = Self::client_label(&context);
        if self.workspace_router.has_route(&tool_name) {
            self.pool
                .set_agent_status(&self.agent_id, &client, "reading", None, Some(tool_name));
            let tool_ctx =
                rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
            let result = self.workspace_router.call(tool_ctx).await;
            self.pool
                .set_agent_status(&self.agent_id, &client, "idle", None, None);
            return result;
        }
        self.call_document_tool(request, context, &tool_name, &client)
            .await
    }

    fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListResourcesResult, ErrorData>> + Send + '_ {
        let resource = Resource::new(WORKSPACE_STATE_URI, "F-Office Workspace State")
            .with_description("Live JSON snapshot of open documents, human selection, annotations, and mounted folders")
            .with_mime_type("application/json");
        std::future::ready(Ok(ListResourcesResult::with_all_items(vec![resource])))
    }

    fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ReadResourceResponse, ErrorData>> + Send + '_ {
        let result = if request.uri == WORKSPACE_STATE_URI {
            (self.pool.store().read(serde_json::to_string_pretty))
                .map_err(|err| ErrorData::internal_error(format!("serialize failed: {err}"), None))
                .map(|json| {
                    ReadResourceResponse::Complete(ReadResourceResult::new(vec![
                        ResourceContents::text(json, WORKSPACE_STATE_URI),
                    ]))
                })
        } else {
            Err(ErrorData::resource_not_found(
                format!("unknown resource: {}", request.uri),
                None,
            ))
        };
        std::future::ready(result)
    }
}

impl LiveMcpHandler {
    async fn call_document_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
        tool_name: &str,
        client: &str,
    ) -> Result<CallToolResponse, ErrorData> {
        // Arguments that are not the tool's make the call fail, so that it reads and writes no
        // file.
        let no_arguments = serde_json::Map::new();
        let arguments = request.arguments.as_ref().unwrap_or(&no_arguments);
        let access = DocumentTool::named(tool_name)
            .and_then(|tool| tool.access(arguments).ok())
            .unwrap_or(ToolAccess::ReadOnly { file: None });
        let (target_path, changed_addresses) = match access {
            ToolAccess::ReadOnly { file } => (file, None),
            ToolAccess::Writes {
                target,
                dry_run: true,
                ..
            } => (Some(target), None),
            ToolAccess::Writes {
                target,
                dry_run: false,
                addresses,
            } => (Some(target), Some(addresses)),
        };
        let mutating = changed_addresses.is_some();
        let open_doc_id = target_path
            .as_deref()
            .and_then(|p| self.pool.doc_id_for_open_path(p));

        let activity = if mutating { "editing" } else { "reading" };
        self.pool.set_agent_status(
            &self.agent_id,
            client,
            activity,
            open_doc_id.clone(),
            Some(tool_name.to_owned()),
        );

        let write_lock = self.resolve_write_lock(mutating, target_path.as_deref());
        let _guard = match write_lock.as_ref() {
            Some(lock) => Some(lock.lock().await),
            None => None,
        };

        let result = self.inner.call_tool(request, context).await;
        if let Some(changed_addresses) = changed_addresses
            && tool_succeeded(&result)
        {
            self.sync_after_mutation(
                target_path.as_deref(),
                open_doc_id.as_deref(),
                client,
                tool_name,
                changed_addresses,
            )
            .await;
        }
        self.pool
            .set_agent_status(&self.agent_id, client, "idle", open_doc_id, None);
        result
    }

    fn resolve_write_lock(
        &self,
        mutating: bool,
        target: Option<&Path>,
    ) -> Option<Arc<tokio::sync::Mutex<()>>> {
        if !mutating {
            return None;
        }
        let canon = std::fs::canonicalize(target?).ok()?;
        Some(self.pool.write_lock_for(&canon))
    }

    async fn sync_after_mutation(
        &self,
        target_path: Option<&Path>,
        open_doc_id: Option<&str>,
        client: &str,
        tool_name: &str,
        changed_addresses: Vec<String>,
    ) {
        let doc_id = open_doc_id
            .map(str::to_owned)
            .or_else(|| target_path.and_then(|p| self.pool.doc_id_for_open_path(p)));
        if let Some(id) = doc_id {
            let summary = if changed_addresses.is_empty() {
                format!("{client} ran {tool_name}")
            } else {
                format!("{client} edited {}", changed_addresses.join(", "))
            };
            let _ = self
                .pool
                .reload_from_disk(&id, "agent", &summary, changed_addresses)
                .await;
        }
        for (folder_id, folder_path) in self.pool.tracked_folders() {
            self.pool.refresh_folder(&folder_id, &folder_path);
        }
    }
}

fn resolve_focus_target(
    pool: &DocPool,
    doc_id: Option<String>,
    file: Option<&Path>,
) -> Result<String, ErrorData> {
    if let Some(id) = doc_id {
        return Ok(id);
    }
    if let Some(path) = file {
        return pool.doc_id_for_open_path(path).ok_or_else(|| {
            ErrorData::invalid_params(
                format!(
                    "{} is not open in the workspace; call open first",
                    path.display()
                ),
                None,
            )
        });
    }
    Err(ErrorData::invalid_params(
        "either doc_id or file is required",
        None,
    ))
}

fn tool_succeeded(result: &Result<CallToolResponse, ErrorData>) -> bool {
    matches!(
        result,
        Ok(CallToolResponse::Complete(res)) if !res.is_error.unwrap_or(false)
    )
}

fn json_tool_result<T: Serialize>(value: &T) -> Result<CallToolResult, ErrorData> {
    let json = serde_json::to_value(value)
        .map_err(|err| ErrorData::internal_error(format!("serialize failed: {err}"), None))?;
    let mut result = CallToolResult::success(vec![ContentBlock::text(json.to_string())]);
    result.structured_content = Some(json);
    Ok(result)
}
