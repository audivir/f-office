//! Shared HTTP client, `User-Agent`, multipart builder, and the SHA-256 and hexadecimal helpers
//! of `foffice report`, `foffice update` and `foffice serve`, and the HTTP requests that a call
//! gives its caller to send ([`HttpRequest`]) with their responses ([`HttpResponse`]), so that the
//! call keeps its rules and the caller only moves the bytes.

use std::fmt::Write as _;
use std::time::Duration;

use sha2::{Digest as _, Sha256};

use crate::failure::{ErrorKind, Failure};

/// An HTTP request that a call gives its caller to send, after a delay: `foffice` sends it with
/// its own HTTP client, and a tool host with its own, such as `fetch`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct HttpRequest {
    /// The method, such as `GET` or `POST`.
    pub method: String,
    /// The URL.
    pub url: String,
    /// The headers, each a name and a value, in order.
    pub headers: Vec<(String, String)>,
    /// The body, empty when the request has none.
    pub body: Vec<u8>,
    /// How long the caller waits before it sends the request, such as the time between two
    /// polls; zero to send it at once.
    pub delay: Duration,
}

impl HttpRequest {
    /// The request `method` of `url` with `headers` and `body`, sent at once.
    fn new(method: &str, url: String, headers: Vec<(String, String)>, body: Vec<u8>) -> Self {
        Self {
            method: method.to_owned(),
            url,
            headers,
            body,
            delay: Duration::ZERO,
        }
    }

    /// The `GET` request of `url` with `headers`, sent at once.
    pub(crate) fn get(url: String, headers: Vec<(String, String)>) -> Self {
        Self::new("GET", url, headers, Vec::new())
    }

    /// The `POST` request of `url` with `headers` and `body`, sent at once.
    pub(crate) fn post(url: String, headers: Vec<(String, String)>, body: Vec<u8>) -> Self {
        Self::new("POST", url, headers, body)
    }

    /// The request, sent after `delay`.
    pub(crate) fn after(self, delay: Duration) -> Self {
        Self { delay, ..self }
    }
}

/// The response of an [`HttpRequest`]: its status and its body.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct HttpResponse {
    /// The HTTP status, such as 200.
    pub status: u16,
    /// The body.
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// The response of the status `status` with `body`.
    #[must_use]
    pub fn new(status: u16, body: Vec<u8>) -> Self {
        Self { status, body }
    }
}

/// Sends `request` with `agent` after its delay, and gives its response, or why no response
/// came, such as a failure of the network.
pub(crate) fn send(agent: &ureq::Agent, request: &HttpRequest) -> Result<HttpResponse, String> {
    if !request.delay.is_zero() {
        std::thread::sleep(request.delay);
    }
    let mut builder = (ureq::http::Request::builder())
        .method(request.method.as_str())
        .uri(request.url.as_str());
    for (name, value) in &request.headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    // A request without a body, such as a `GET`, sends none, not an empty one.
    let sent = if request.body.is_empty() {
        builder.body(()).map(|sent| agent.run(sent))
    } else {
        builder
            .body(request.body.as_slice())
            .map(|sent| agent.run(sent))
    };
    let mut response =
        (sent.map_err(|error| error.to_string())?).map_err(|error| error.to_string())?;
    let status = response.status().as_u16();
    let body = (response.body_mut().read_to_vec())
        .map_err(|error| format!("reading the reply: {error}"))?;
    Ok(HttpResponse::new(status, body))
}

/// Builds a `User-Agent` header value identifying `foffice` and any detected agent harness.
#[must_use]
pub(crate) fn user_agent(agent_name: Option<&str>) -> String {
    let version = crate::channel::BUILD_VERSION;
    match agent_name {
        Some(harness) => format!("foffice/{version} agent/{harness}"),
        None => format!("foffice/{version}"),
    }
}

/// Builds a `ureq` agent backed by the OS native TLS stack and platform root certificates. A
/// WebAssembly build has no sockets and no TLS stack, so its requests fail with a network error.
#[must_use]
pub(crate) fn agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder();
    #[cfg(not(target_arch = "wasm32"))]
    let config = config.tls_config(
        ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build(),
    );
    config
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into()
}

/// Lowercase 64-character hex SHA-256 digest of `bytes`.
#[must_use]
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    lowercase_hex(&Sha256::digest(bytes))
}

/// `bytes` as lowercase hexadecimal, two digits for each byte.
#[must_use]
pub(crate) fn lowercase_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Maps a transport error, such as one of `ureq`, into a [`Failure`] of [`ErrorKind::Network`].
pub(crate) fn network_error(context: &str, error: &dyn std::fmt::Display) -> Failure {
    Failure::new(
        ErrorKind::Network,
        format!("{context}: {error}: check your network connection and retry"),
    )
}

/// A simple `multipart/form-data` payload builder without external crate dependencies.
#[derive(Debug)]
pub(crate) struct Multipart {
    boundary: String,
    body: Vec<u8>,
}

impl Multipart {
    /// Starts a new multipart body using a deterministic-length boundary.
    #[must_use]
    pub(crate) fn new(boundary_seed: &str) -> Self {
        let short = &boundary_seed[..boundary_seed.len().min(24)];
        Self {
            boundary: format!("----foffice-{short}"),
            body: Vec::new(),
        }
    }

    /// Appends a plain UTF-8 text field.
    pub(crate) fn text(&mut self, name: &str, value: &str) {
        self.write_boundary();
        let _ = write!(
            self.body_string_mut_adapter(),
            "Content-Disposition: form-data; name=\"{}\"\r\n\r\n",
            escape_quoted(name)
        );
        self.body.extend_from_slice(value.as_bytes());
        self.body.extend_from_slice(b"\r\n");
    }

    /// Appends a binary file field.
    pub(crate) fn file(&mut self, name: &str, filename: &str, content_type: &str, bytes: &[u8]) {
        self.write_boundary();
        let header = format!(
            "Content-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\n\
             Content-Type: {content_type}\r\n\r\n",
            escape_quoted(name),
            escape_quoted(filename),
        );
        self.body.extend_from_slice(header.as_bytes());
        self.body.extend_from_slice(bytes);
        self.body.extend_from_slice(b"\r\n");
    }

    /// Finalizes the payload and returns `(content_type_header, body_bytes)`.
    #[must_use]
    pub(crate) fn finish(mut self) -> (String, Vec<u8>) {
        self.body.extend_from_slice(b"--");
        self.body.extend_from_slice(self.boundary.as_bytes());
        self.body.extend_from_slice(b"--\r\n");
        let content_type = format!("multipart/form-data; boundary={}", self.boundary);
        (content_type, self.body)
    }

    fn write_boundary(&mut self) {
        self.body.extend_from_slice(b"--");
        self.body.extend_from_slice(self.boundary.as_bytes());
        self.body.extend_from_slice(b"\r\n");
    }

    fn body_string_mut_adapter(&mut self) -> ByteWriter<'_> {
        ByteWriter(&mut self.body)
    }
}

/// Minimal `fmt::Write` adapter into a `Vec<u8>`.
struct ByteWriter<'a>(&'a mut Vec<u8>);

impl std::fmt::Write for ByteWriter<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

/// Escapes quotes and strips CR/LF so header parameters stay valid.
fn escape_quoted(value: &str) -> String {
    value
        .chars()
        .filter(|ch| *ch != '\r' && *ch != '\n')
        .map(|ch| if ch == '"' { '\'' } else { ch })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::user_agent;

    #[test]
    fn user_agent_uses_build_version() {
        let version = crate::channel::BUILD_VERSION;
        assert_eq!(user_agent(None), format!("foffice/{version}"));
        assert_eq!(
            user_agent(Some("codex")),
            format!("foffice/{version} agent/codex")
        );
    }
}
