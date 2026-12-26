//! `foffice report`: uploads a DOCX file to Fidelity Check to compare its rendered pages against
//! Microsoft Word, and optionally waits for the comparison score.
//!
//! The report's exchange with Fidelity Check ([`Exchange`]) has no network of its own: it gives
//! each HTTP request to send and takes its response, so that `foffice` sends the requests with
//! its own HTTP client and a tool host with its own, by the same rules.

use std::path::{Path, PathBuf};
use std::time::Duration;

use f_office::MarkupMode;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::Done;
use crate::args::{ReportAccess, ReportArgs};
use crate::context::Context;
use crate::document;
use crate::failure::{ErrorKind, Failure};
use crate::http::{self, HttpRequest, HttpResponse, Multipart};
use crate::output::{Format, Notes, Out, escaped};

/// Default public Fidelity Check base URL.
pub(crate) const DEFAULT_ENDPOINT: &str = "https://f-office.org";

/// Maximum file upload size accepted by Fidelity Check (25 MiB).
const MAX_UPLOAD_BYTES: u64 = 25 * 1024 * 1024;

/// The time that `--wait` waits between its polls, in all.
const WAIT_TIMEOUT: Duration = Duration::from_secs(120);

/// Interval between polls when `--wait` is set.
const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// The polls of `--wait` after its first one, which goes at once: one after each
/// [`POLL_INTERVAL`] until the waits make [`WAIT_TIMEOUT`]. The exchange counts its waits, not
/// the clock, because a host such as a page in a browser gives the engine no clock.
const MAX_WAITS: u64 = WAIT_TIMEOUT.as_secs() / POLL_INTERVAL.as_secs();

/// ZIP local file header magic (`PK\x03\x04`).
const ZIP_MAGIC: &[u8] = b"PK\x03\x04";

/// PDF header magic (`%PDF-`).
const PDF_MAGIC: &[u8] = b"%PDF-";

/// A request to submit a DOCX file to Fidelity Check.
#[derive(Debug)]
pub(crate) struct ReportRequest {
    /// The DOCX file to upload.
    pub(crate) file: PathBuf,
    /// Optional affected pages text (such as `"2"` or `"2-4"`).
    pub(crate) pages: Option<String>,
    /// Optional description of what looks different from Word.
    pub(crate) note: Option<String>,
    /// Visibility mode (`private` or `public-link`).
    pub(crate) access: ReportAccess,
    /// Optional Word-exported PDF reference file.
    pub(crate) reference_pdf: Option<PathBuf>,
    /// Whether to poll until Word finishes rendering or timeout.
    pub(crate) wait: bool,
    /// Fidelity Check base URL (default `https://f-office.org`).
    pub(crate) endpoint: String,
}

/// The reply of `foffice report` and its MCP tool.
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "mcp", derive(schemars::JsonSchema))]
pub(crate) struct ReportReply {
    /// The check ID assigned by Fidelity Check.
    pub(crate) id: String,
    /// Access mode recorded by the server (`private` or `public_link`).
    pub(crate) access_mode: String,
    /// Clean shareable view URL (`/check/<id>`), never containing the secret manage token.
    pub(crate) view_url: String,
    /// Manage URL carrying the manage token in the URL fragment (`/check/<id>#token=<token>`).
    pub(crate) manage_url: String,
    /// Secret manage token for viewing private checks, editing notes, or erasing immediately.
    pub(crate) manage_token: String,
    /// Lowercase hex SHA-256 of the uploaded DOCX file.
    pub(crate) document_sha256: String,
    /// Number of pages laid out locally by F-Office: 0 when the local layout failed, and none
    /// when the host has no fonts.
    pub(crate) page_count: Option<usize>,
    /// Current comparison status (`queued`, `ready`, `failed`, or `timed_out`).
    pub(crate) status: String,
    /// The mean page similarity of the pages against Word's (`0.0..=1.0`) when `--wait`
    /// finished.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) mean_page_similarity: Option<f64>,
    /// Microsoft Word producer string reported by the worker, if available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) word_producer: Option<String>,
}

/// Local summary collected from opening the DOCX before upload.
struct LocalInspect {
    page_count: Option<usize>,
    diagnostics_json: String,
}

/// Runs `foffice report` from the command line and prints the reply.
///
/// # Errors
///
/// When the input files cannot be read or allowed, or the Fidelity Check service rejects or fails
/// the upload.
pub(crate) fn run(args: &ReportArgs, context: &Context, out: &mut Out<'_>) -> Result<(), Failure> {
    let request = ReportRequest {
        file: args.file.clone(),
        pages: args.pages.clone(),
        note: args.note.clone(),
        access: args.access,
        reference_pdf: args.reference_pdf.clone(),
        wait: args.wait,
        endpoint: args.endpoint.clone(),
    };
    let done = execute(&request, context, out)?;
    write_reply(&done.reply, out);
    Ok(())
}

/// Executes a Fidelity Check submission for both the CLI and MCP tool, with the HTTP client of
/// `foffice`.
///
/// # Errors
///
/// When a path is disallowed or unreadable, the file is invalid or exceeds 25 MiB, or the HTTP
/// submission fails.
pub(crate) fn execute(
    request: &ReportRequest,
    context: &Context,
    notes: &mut dyn Notes,
) -> Result<Done<ReportReply>, Failure> {
    let (mut exchange, mut sent) = Exchange::start(request, context, notes)?;
    let agent = http::agent();
    loop {
        match exchange.respond(http::send(&agent, &sent))? {
            Step::Send(next, request) => (exchange, sent) = (next, request),
            Step::Done(reply) => return Ok(Done { reply, next: None }),
        }
    }
}

/// A report's exchange with Fidelity Check, without a network of its own: it gives each HTTP
/// request that the report sends and takes its response, until it has the reply. It makes the
/// check with a `POST` of the file, and with `wait` polls the check with a `GET` until Word's
/// rendering fails, a comparison is ready or the waits reach two minutes.
#[derive(Debug)]
pub(crate) struct Exchange {
    /// The base URL of Fidelity Check, such as `https://f-office.org`.
    base: String,
    /// The `User-Agent` header of each request.
    user_agent: String,
    /// The request whose response the exchange waits for.
    state: State,
}

/// The request whose response an [`Exchange`] waits for.
#[derive(Debug)]
enum State {
    /// The `POST` that makes the check.
    Creating {
        /// The SHA-256 of the file, in lowercase hexadecimal.
        sha: String,
        /// The pages that the local layout found, if it ran.
        page_count: Option<usize>,
        /// Whether to poll the check until it is done.
        wait: bool,
    },
    /// A `GET` that polls the check, after `waits` waits of [`POLL_INTERVAL`].
    Polling {
        /// The reply so far.
        reply: ReportReply,
        /// The waits before this poll.
        waits: u64,
    },
}

/// What an [`Exchange`] does after a response.
#[derive(Debug)]
pub(crate) enum Step {
    /// It sends the request, after its delay, and waits for its response.
    Send(Exchange, HttpRequest),
    /// It has the reply.
    Done(ReportReply),
}

impl Exchange {
    /// Reads the files of `request`, lays the file out when `context` lays out, to send its
    /// page count, and gives the exchange with its first request, the `POST` of the files.
    ///
    /// # Errors
    ///
    /// When a path is disallowed or unreadable, a file is invalid or exceeds 25 MiB, or the
    /// endpoint is not an HTTP URL.
    pub(crate) fn start(
        request: &ReportRequest,
        context: &Context,
        notes: &mut dyn Notes,
    ) -> Result<(Self, HttpRequest), Failure> {
        context.files().check_allowed(&request.file)?;
        let docx_bytes = read_checked_file(&request.file, (ZIP_MAGIC, "DOCX"), context)?;
        let pdf_bytes = match &request.reference_pdf {
            Some(path) => {
                context.files().check_allowed(path)?;
                Some(read_checked_file(path, (PDF_MAGIC, "PDF"), context)?)
            }
            None => None,
        };

        let sha = http::sha256_hex(&docx_bytes);
        let inspect = inspect_locally(&request.file, context, notes);
        let base = normalize_base(&request.endpoint)?;
        let (content_type, body) =
            build_submission_form(request, &docx_bytes, pdf_bytes.as_deref(), &sha, &inspect);
        let user_agent = context.user_agent().to_owned();
        let headers = vec![
            (String::from("User-Agent"), user_agent.clone()),
            (String::from("Content-Type"), content_type),
        ];
        let post = HttpRequest::post(format!("{base}/api/checks"), headers, body);
        let state = State::Creating {
            sha,
            page_count: inspect.page_count,
            wait: request.wait,
        };
        let exchange = Self {
            base,
            user_agent,
            state,
        };
        Ok((exchange, post))
    }

    /// Takes the response of the exchange's request, or why no response came, and gives the
    /// next request or the reply.
    ///
    /// # Errors
    ///
    /// A failure of [`ErrorKind::Network`] when no response came, its status is not a success
    /// or its body is not the JSON that Fidelity Check gives.
    pub(crate) fn respond(self, response: Result<HttpResponse, String>) -> Result<Step, Failure> {
        let Self {
            base,
            user_agent,
            state,
        } = self;
        match state {
            State::Creating {
                sha,
                page_count,
                wait,
            } => {
                let url = format!("{base}/api/checks");
                let created: CreatedCheck = response_json("POST", &url, response)?;
                let view_url = format!("{base}/check/{}", created.id);
                let manage_url = format!("{view_url}#token={}", created.manage_token);
                let reply = ReportReply {
                    id: created.id,
                    access_mode: created.access_mode,
                    view_url,
                    manage_url,
                    manage_token: created.manage_token,
                    document_sha256: sha,
                    page_count,
                    status: String::from("queued"),
                    mean_page_similarity: None,
                    word_producer: None,
                };
                if !wait {
                    return Ok(Step::Done(reply));
                }
                let poll = poll_request(&base, &user_agent, &reply);
                let state = State::Polling { reply, waits: 0 };
                Ok(Step::Send(
                    Self {
                        base,
                        user_agent,
                        state,
                    },
                    poll,
                ))
            }
            State::Polling { mut reply, waits } => {
                let url = poll_url(&base, &reply);
                let polled: PollCheck = response_json("GET", &url, response)?;
                if apply_poll_result(&polled, &mut reply) {
                    return Ok(Step::Done(reply));
                }
                if waits >= MAX_WAITS {
                    reply.status = String::from("timed_out");
                    return Ok(Step::Done(reply));
                }
                let poll = poll_request(&base, &user_agent, &reply).after(POLL_INTERVAL);
                let state = State::Polling {
                    reply,
                    waits: waits + 1,
                };
                Ok(Step::Send(
                    Self {
                        base,
                        user_agent,
                        state,
                    },
                    poll,
                ))
            }
        }
    }
}

/// Validates and reads an input file within the 25 MiB Fidelity Check upload limit.
/// It reads at most one byte more than the limit, so a larger file costs no more memory.
fn read_checked_file(
    path: &Path,
    (magic, kind): (&[u8], &str),
    context: &Context,
) -> Result<Vec<u8>, Failure> {
    let unreadable = |error: std::io::Error| {
        Failure::new(
            ErrorKind::InputUnreadable,
            format!(
                "{}: {error}: check that the file exists and can be read",
                path.display()
            ),
        )
    };
    let size_failure = |size: &str| {
        Failure::new(
            ErrorKind::LimitExceeded,
            format!(
                "{}: {kind} must be between 1 byte and 25 MiB (got {size})",
                path.display()
            ),
        )
    };
    let bytes = (context.files().read_capped(path, MAX_UPLOAD_BYTES)).map_err(unreadable)?;
    if u64::try_from(bytes.len()).map_or(true, |length| length > MAX_UPLOAD_BYTES) {
        return Err(size_failure("more than 25 MiB"));
    }
    if bytes.is_empty() {
        return Err(size_failure("0 bytes"));
    }
    if !bytes.starts_with(magic) {
        return Err(Failure::new(
            ErrorKind::NotDocx,
            format!(
                "{}: not a valid {kind} file: check that it is an uncorrupted {kind}",
                path.display()
            ),
        ));
    }
    Ok(bytes)
}

/// Attempts a local layout pass to record page count and target diagnostics; never blocks reporting
/// a valid ZIP DOCX that fails to open locally.
fn inspect_locally(file: &Path, context: &Context, notes: &mut dyn Notes) -> LocalInspect {
    let target = (context.layered().ok())
        .and_then(|layered| layered.configuration.target)
        .unwrap_or_default()
        .to_string();
    match document::open_for_text(file, MarkupMode::NoMarkup, context, notes) {
        Ok(opened) => LocalInspect {
            page_count: opened.page_count(),
            diagnostics_json: json!({
                "source": "foffice-cli",
                "target": target,
                "local_open": "ok",
            })
            .to_string(),
        },
        Err(failure) => LocalInspect {
            page_count: Some(0),
            diagnostics_json: json!({
                "source": "foffice-cli",
                "target": target,
                "local_open": "failed",
                "local_error_kind": failure.kind.name(),
            })
            .to_string(),
        },
    }
}

/// Strips trailing slashes and any `/api/checks` suffix so `--endpoint` accepts either an origin
/// (`https://f-office.org`) or the full checks URL.
fn normalize_base(endpoint: &str) -> Result<String, Failure> {
    let trimmed = endpoint.trim().trim_end_matches('/');
    let base = trimmed.strip_suffix("/api/checks").unwrap_or(trimmed);
    if base.starts_with("https://") || base.starts_with("http://") {
        Ok(base.to_owned())
    } else {
        Err(Failure::new(
            ErrorKind::Usage,
            format!("--endpoint {endpoint}: expected an http:// or https:// URL"),
        ))
    }
}

/// Builds the multipart body matching `POST /api/checks`.
fn build_submission_form(
    request: &ReportRequest,
    docx_bytes: &[u8],
    pdf_bytes: Option<&[u8]>,
    sha: &str,
    inspect: &LocalInspect,
) -> (String, Vec<u8>) {
    let doc_name = request
        .file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("document.docx");
    let mut form = Multipart::new(sha);
    form.file(
        "document",
        doc_name,
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        docx_bytes,
    );
    if let Some(pdf) = pdf_bytes {
        let pdf_name = request
            .reference_pdf
            .as_deref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("reference.pdf");
        form.file("reference_pdf", pdf_name, "application/pdf", pdf);
    }
    form.text("f_office_version", crate::channel::BUILD_VERSION);
    if let Some(count) = inspect.page_count {
        form.text("page_count", &count.to_string());
    }
    form.text("affected_pages", request.pages.as_deref().unwrap_or(""));
    form.text("issue_note", request.note.as_deref().unwrap_or(""));
    form.text("access_mode", request.access.api_value());
    form.text("retention_policy", "delete_after_30_days");
    form.text("diagnostics_json", &inspect.diagnostics_json);
    form.finish()
}

/// Subset of `POST /api/checks` JSON reply.
#[derive(Deserialize)]
struct CreatedCheck {
    id: String,
    manage_token: String,
    #[serde(default = "default_private")]
    access_mode: String,
}

fn default_private() -> String {
    String::from("private")
}

/// The JSON of the response of the request `method` of `url`.
///
/// # Errors
///
/// A failure of [`ErrorKind::Network`] when no response came, its status is not a success or its
/// body is not the JSON of `T`.
fn response_json<T: DeserializeOwned>(
    method: &str,
    url: &str,
    response: Result<HttpResponse, String>,
) -> Result<T, Failure> {
    let response =
        response.map_err(|error| http::network_error(&format!("{method} {url}"), &error))?;
    if !(200..300).contains(&response.status) {
        return Err(Failure::new(
            ErrorKind::Network,
            format!(
                "{method} {url} returned HTTP {}: {}",
                response.status,
                error_detail(&String::from_utf8_lossy(&response.body))
            ),
        ));
    }
    serde_json::from_slice(&response.body).map_err(|error| {
        Failure::new(
            ErrorKind::Network,
            format!("unexpected JSON from {url}: {error}"),
        )
    })
}

/// Extracts a server error message from a JSON body when available.
fn error_detail(text: &str) -> String {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v.get("message")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| text.chars().take(200).collect())
}

/// Subset of `GET /api/checks/:id` used by `--wait`.
#[derive(Deserialize)]
struct PollCheck {
    reference: Option<PollReference>,
    #[serde(default)]
    runs: Vec<PollRun>,
}

#[derive(Deserialize)]
struct PollReference {
    status: String,
    word_producer: Option<String>,
}

#[derive(Deserialize)]
struct PollRun {
    status: String,
    mean_page_similarity_ratio: Option<f64>,
}

/// The URL of the check of `reply`, which `--wait` polls.
fn poll_url(base: &str, reply: &ReportReply) -> String {
    format!("{base}/api/checks/{}", reply.id)
}

/// The `GET` of the check of `reply`, with its manage token, sent at once.
fn poll_request(base: &str, user_agent: &str, reply: &ReportReply) -> HttpRequest {
    let headers = vec![
        (String::from("User-Agent"), user_agent.to_owned()),
        (String::from("X-Manage-Token"), reply.manage_token.clone()),
    ];
    HttpRequest::get(poll_url(base, reply), headers)
}

/// Applies one polled snapshot to `reply` and reports whether polling can stop.
fn apply_poll_result(parsed: &PollCheck, reply: &mut ReportReply) -> bool {
    if let Some(reference) = &parsed.reference {
        if reference.word_producer.is_some() {
            reply.word_producer.clone_from(&reference.word_producer);
        }
        if reference.status == "failed" {
            reply.status = String::from("failed");
            return true;
        }
    }
    if let Some(run) = parsed.runs.iter().find(|r| r.status == "ready") {
        reply.status = String::from("ready");
        reply.mean_page_similarity = run.mean_page_similarity_ratio;
        return true;
    }
    false
}

/// Writes `reply` to `out` in the chosen CLI output format.
fn write_reply(reply: &ReportReply, out: &mut Out<'_>) {
    match out.format {
        Format::Json => {
            if let Ok(value) = serde_json::to_value(reply) {
                out.json(&value);
            }
        }
        Format::Quiet => out.data(&reply.view_url),
        Format::Agent => write_agent_reply(reply, out),
        Format::Human => write_human_reply(reply, out),
    }
}

fn write_agent_reply(reply: &ReportReply, out: &mut Out<'_>) {
    out.data("id\taccess_mode\tstatus\tview_url\tmanage_url\tmanage_token\tdocument_sha256");
    out.data(format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}",
        escaped(&reply.id),
        escaped(&reply.access_mode),
        escaped(&reply.status),
        escaped(&reply.view_url),
        escaped(&reply.manage_url),
        escaped(&reply.manage_token),
        escaped(&reply.document_sha256),
    ));
}

fn write_human_reply(reply: &ReportReply, out: &mut Out<'_>) {
    let p = out.palette();
    out.data(format!(
        "{} {}",
        p.dim("Check ID:            "),
        p.bold(&reply.id)
    ));
    out.data(format!(
        "{} {}",
        p.dim("Access:              "),
        reply.access_mode
    ));
    out.data(format!(
        "{} {}",
        p.dim("Status:              "),
        p.accent(&reply.status)
    ));
    out.data(format!(
        "{} {}",
        p.dim("View URL:            "),
        p.success(&reply.view_url)
    ));
    out.data(format!(
        "{} {}",
        p.dim("Manage URL:          "),
        p.accent(&reply.manage_url)
    ));
    out.data(format!(
        "{} {}",
        p.dim("Manage token:        "),
        reply.manage_token
    ));
    out.data(format!(
        "{} {}",
        p.dim("SHA-256:             "),
        p.dim(&reply.document_sha256)
    ));
    if let Some(similarity) = reply.mean_page_similarity {
        out.data(format!(
            "{} {}",
            p.dim("Mean page similarity:"),
            p.success(format_args!("{:.2}%", similarity * 100.0))
        ));
    }
    if let Some(word) = &reply.word_producer {
        out.data(format!("{} {word}", p.dim("Word version:        ")));
    }
}
