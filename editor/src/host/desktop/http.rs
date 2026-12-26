//! Native-only synchronous HTTP client for the desktop host.
//!
//! Backed by a single shared [`ureq::Agent`] using `rustls` (`ring` provider) and the operating
//! system certificate store (`rustls-native-certs`), with connection pooling, bounded
//! connect/read/write timeouts, no short whole-transfer cap on large Drive uploads, and hard
//! response-size enforcement via [`Read::take`].
//!
//! Redirects are disabled by default so `Authorization: Bearer` tokens can never be forwarded to
//! another host or downgraded to plain HTTP. Unauthenticated downloads (such as updater fetches)
//! may opt into [`get_bytes_following_redirects`], which validates every hop against the caller's
//! URL policy before issuing the next request.

use std::fmt;
use std::io::Read as _;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use ureq::Agent;
use ureq::config::Config;
pub(super) use ureq::http::Method;
use ureq::http::{HeaderMap, HeaderName, HeaderValue, Request, Uri, header};
use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};

/// Timeout for DNS resolution.
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(10);

/// Timeout for establishing a TCP/TLS connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Timeout waiting for response headers after sending a request.
const RECV_RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);

/// Per-read idle timeout while streaming a response body (no whole-transfer cap).
const PER_READ_TIMEOUT: Duration = Duration::from_secs(30);

/// Per-write idle timeout while uploading a request body (no whole-transfer cap).
const PER_WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// Maximum redirect hops allowed for [`get_bytes_following_redirects`].
const MAX_REDIRECTS: usize = 5;

/// Shared pooled agent for all desktop HTTP calls.
static SHARED_AGENT: OnceLock<Agent> = OnceLock::new();

/// Error returned by the desktop HTTP client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum HttpError {
    /// DNS, connect, TLS, timeout, invalid URL/header, or body I/O failure.
    Network(String),
    /// Response body exceeded the caller's hard byte limit.
    TooLarge { max_bytes: usize },
    /// Non-2xx status returned by [`get_bytes_following_redirects`].
    Status(u16),
    /// Invalid, disallowed, or excessive redirect hop.
    Redirect(String),
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(detail) => f.write_str(detail),
            Self::TooLarge { max_bytes } => {
                write!(
                    f,
                    "response exceeded maximum allowed size of {max_bytes} bytes"
                )
            }
            Self::Status(status) => write!(f, "HTTP {status}"),
            Self::Redirect(detail) => write!(f, "redirect refused: {detail}"),
        }
    }
}

impl std::error::Error for HttpError {}

/// One HTTP request without automatic redirects.
pub(super) struct HttpRequest<'a> {
    pub(super) method: Method,
    pub(super) url: String,
    pub(super) headers: Vec<(&'static str, String)>,
    pub(super) content_type: Option<&'static str>,
    pub(super) body: &'a [u8],
    pub(super) max_bytes: usize,
}

/// Completed HTTP response with its headers and bounded body bytes.
pub(super) struct HttpResponse {
    pub(super) status: u16,
    pub(super) headers: HeaderMap,
    pub(super) body: Vec<u8>,
}

impl HttpResponse {
    /// Returns the UTF-8 value of the first header named `name`, trimmed.
    pub(super) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
    }
}

/// Loads TLS root certificates from the operating system trust store once for the shared agent.
fn load_os_root_certs() -> Arc<Vec<Certificate<'static>>> {
    let loaded = rustls_native_certs::load_native_certs();
    for err in &loaded.errors {
        crate::host::log_error(&format!("desktop HTTP skipped unreadable OS cert: {err}"));
    }
    let certs: Vec<Certificate<'static>> = loaded
        .certs
        .into_iter()
        .map(|cert| Certificate::from_der(cert.as_ref()).to_owned())
        .collect();
    if certs.is_empty() {
        crate::host::log_error("desktop HTTP loaded no OS root certificates; HTTPS will fail");
    }
    Arc::new(certs)
}

/// Returns the shared pooled [`Agent`] with redirects disabled and OS TLS verification enabled.
fn shared_agent() -> &'static Agent {
    SHARED_AGENT.get_or_init(|| {
        let user_agent = format!("f-office/{}", crate::channel::APP_VERSION);
        // `ring` satisfies `deny.toml` (`Apache-2.0 AND ISC`), whereas `aws-lc-rs` pulls an
        // OpenSSL license that `deny.toml` rejects.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::Specific(load_os_root_certs()))
            .unversioned_rustls_crypto_provider(provider)
            .build();
        let config = Config::builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(None)
            .timeout_resolve(Some(RESOLVE_TIMEOUT))
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_recv_response(Some(RECV_RESPONSE_TIMEOUT))
            .timeout_per_read(Some(PER_READ_TIMEOUT))
            .timeout_per_write(Some(PER_WRITE_TIMEOUT))
            .user_agent(user_agent)
            .tls_config(tls)
            .build();
        Agent::new_with_config(config)
    })
}

/// Sends `request` over the shared pooled agent with redirects disabled.
///
/// Any HTTP status (including 3xx, 4xx, and 5xx) is returned as [`Ok(HttpResponse)`] so callers
/// inspect the status code directly. The response body is bounded by `request.max_bytes` via
/// [`Read::take`].
pub(super) fn send(request: &HttpRequest<'_>) -> Result<HttpResponse, HttpError> {
    let mut builder = Request::builder()
        .method(request.method.clone())
        .uri(&request.url);
    for (name, value) in &request.headers {
        let header_name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|err| HttpError::Network(format!("invalid header name {name:?}: {err}")))?;
        let header_value = HeaderValue::from_str(value)
            .map_err(|err| HttpError::Network(format!("invalid header value for {name}: {err}")))?;
        builder = builder.header(header_name, header_value);
    }
    if let Some(content_type) = request.content_type {
        builder = builder.header(header::CONTENT_TYPE, content_type);
    }
    let http_req = builder
        .body(request.body)
        .map_err(|err| HttpError::Network(format!("invalid HTTP request: {err}")))?;
    let mut response = shared_agent()
        .run(http_req)
        .map_err(|err| HttpError::Network(err.to_string()))?;
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let body = read_body_limited(response.body_mut(), request.max_bytes)?;
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

/// Downloads bytes from `url` with `GET` and no authentication headers, following up to
/// [`MAX_REDIRECTS`] HTTP redirects only when each hop passes `validate_url`.
pub(super) fn get_bytes_following_redirects(
    url: &str,
    max_bytes: usize,
    validate_url: impl Fn(&str) -> Result<(), String>,
) -> Result<Vec<u8>, HttpError> {
    let mut current = url.trim().to_owned();
    for hop in 0..=MAX_REDIRECTS {
        validate_url(&current).map_err(HttpError::Redirect)?;
        let http_req = Request::builder()
            .method(Method::GET)
            .uri(&current)
            .body(&[][..])
            .map_err(|err| HttpError::Network(format!("invalid HTTP request: {err}")))?;
        let mut response = shared_agent()
            .run(http_req)
            .map_err(|err| HttpError::Network(err.to_string()))?;
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_REDIRECTS {
                return Err(HttpError::Redirect(format!(
                    "exceeded maximum of {MAX_REDIRECTS} redirects"
                )));
            }
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    HttpError::Redirect(format!("HTTP {status} without valid Location header"))
                })?;
            current = resolve_redirect_url(&current, location)?;
            continue;
        }
        if !(200..=299).contains(&status) {
            return Err(HttpError::Status(status));
        }
        return read_body_limited(response.body_mut(), max_bytes);
    }
    Err(HttpError::Redirect(format!(
        "exceeded maximum of {MAX_REDIRECTS} redirects"
    )))
}

/// Reads a response body up to `max_bytes` using [`Read::take(max_bytes + 1)`].
///
/// Fails fast when `Content-Length` already exceeds `max_bytes`, and still enforces the cap when
/// `Content-Length` is omitted (chunked encoding) or understated.
fn read_body_limited(body: &mut ureq::Body, max_bytes: usize) -> Result<Vec<u8>, HttpError> {
    let max_u64 = max_bytes as u64;
    if let Some(len) = body.content_length()
        && len > max_u64
    {
        return Err(HttpError::TooLarge { max_bytes });
    }
    let cap = max_u64.saturating_add(1);
    let mut out = Vec::new();
    body.as_reader()
        .take(cap)
        .read_to_end(&mut out)
        .map_err(|err| HttpError::Network(err.to_string()))?;
    if out.len() > max_bytes {
        return Err(HttpError::TooLarge { max_bytes });
    }
    Ok(out)
}

/// Resolves a redirect `Location` value against `base_url`.
fn resolve_redirect_url(base_url: &str, location: &str) -> Result<String, HttpError> {
    if location.contains("://") {
        return Ok(location.to_owned());
    }
    let base: Uri = base_url
        .parse()
        .map_err(|err| HttpError::Redirect(format!("invalid base URL {base_url}: {err}")))?;
    let scheme = base
        .scheme_str()
        .ok_or_else(|| HttpError::Redirect(format!("base URL has no scheme: {base_url}")))?;
    let authority = base
        .authority()
        .map(ureq::http::uri::Authority::as_str)
        .ok_or_else(|| HttpError::Redirect(format!("base URL has no host: {base_url}")))?;
    if location.starts_with("//") {
        return Ok(format!("{scheme}:{location}"));
    }
    if location.starts_with('/') {
        return Ok(format!("{scheme}://{authority}{location}"));
    }
    let base_path = base.path();
    let dir = match base_path.rfind('/') {
        Some(idx) => base_path.get(..=idx).unwrap_or("/"),
        None => "/",
    };
    Ok(format!("{scheme}://{authority}{dir}{location}"))
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    use super::{
        HttpError, HttpRequest, Method, get_bytes_following_redirects, resolve_redirect_url, send,
    };

    fn spawn_server(
        handler: impl Fn(&str) -> (&'static str, Vec<(&'static str, String)>, Vec<u8>) + Send + 'static,
    ) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let handle = thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    break;
                };
                let mut reader = BufReader::new(&stream);
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                if head.is_empty() {
                    continue;
                }
                let (status, headers, body) = handler(&head);
                let mut response = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
                    body.len()
                );
                for (name, value) in headers {
                    response.push_str(&format!("{name}: {value}\r\n"));
                }
                response.push_str("\r\n");
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn send_does_not_follow_redirects_or_leak_bearer_tokens() {
        let target_hits = Arc::new(AtomicUsize::new(0));
        let hits = Arc::clone(&target_hits);
        let (base, _handle) = spawn_server(move |head| {
            let line = head.lines().next().unwrap_or("");
            if line.starts_with("GET /start ") {
                (
                    "302 Found",
                    vec![("Location", "/secret-target".to_owned())],
                    Vec::new(),
                )
            } else {
                hits.fetch_add(1, Ordering::SeqCst);
                ("200 OK", Vec::new(), b"leaked".to_vec())
            }
        });

        let response = send(&HttpRequest {
            method: Method::GET,
            url: format!("{base}/start"),
            headers: vec![("Authorization", "Bearer fo_sess_secret".to_owned())],
            content_type: None,
            body: &[],
            max_bytes: 1024,
        })
        .expect("redirect response");
        assert_eq!(response.status, 302);
        assert_eq!(response.header("location"), Some("/secret-target"));
        assert_eq!(target_hits.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn send_enforces_max_bytes_limit() {
        let (base, _handle) = spawn_server(|_| ("200 OK", Vec::new(), vec![b'x'; 32]));
        let err = send(&HttpRequest {
            method: Method::GET,
            url: format!("{base}/big"),
            headers: Vec::new(),
            content_type: None,
            body: &[],
            max_bytes: 16,
        })
        .err()
        .expect("should reject oversized body");
        assert_eq!(err, HttpError::TooLarge { max_bytes: 16 });
    }

    #[test]
    fn send_enforces_max_bytes_without_content_length() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let _handle = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut reader = BufReader::new(&stream);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n\
                      14\r\n01234567890123456789\r\n0\r\n\r\n",
                );
            }
        });
        let err = send(&HttpRequest {
            method: Method::GET,
            url: format!("http://{addr}/chunked"),
            headers: Vec::new(),
            content_type: None,
            body: &[],
            max_bytes: 10,
        })
        .err()
        .expect("should reject oversized chunked body");
        assert_eq!(err, HttpError::TooLarge { max_bytes: 10 });
    }

    #[test]
    fn get_bytes_follows_validated_redirects_and_rejects_disallowed_hops() {
        let (base, _handle) = spawn_server(|head| {
            let line = head.lines().next().unwrap_or("");
            if line.starts_with("GET /hop1 ") {
                (
                    "302 Found",
                    vec![("Location", "/hop2".to_owned())],
                    Vec::new(),
                )
            } else if line.starts_with("GET /hop2 ") {
                ("200 OK", Vec::new(), b"payload".to_vec())
            } else if line.starts_with("GET /evil ") {
                (
                    "302 Found",
                    vec![("Location", "http://example.com/bad".to_owned())],
                    Vec::new(),
                )
            } else if line.starts_with("GET /loop ") {
                (
                    "302 Found",
                    vec![("Location", "/loop".to_owned())],
                    Vec::new(),
                )
            } else {
                ("404 Not Found", Vec::new(), Vec::new())
            }
        });

        let validate = |url: &str| {
            if url.starts_with("http://127.0.0.1:") {
                Ok(())
            } else {
                Err(format!("refused {url}"))
            }
        };

        let bytes = get_bytes_following_redirects(&format!("{base}/hop1"), 1024, validate)
            .expect("followed redirect");
        assert_eq!(bytes, b"payload");

        let refused = get_bytes_following_redirects(&format!("{base}/evil"), 1024, validate)
            .expect_err("disallowed redirect");
        assert!(matches!(refused, HttpError::Redirect(_)), "{refused:?}");

        let looped = get_bytes_following_redirects(&format!("{base}/loop"), 1024, validate)
            .expect_err("redirect loop");
        assert!(matches!(looped, HttpError::Redirect(_)), "{looped:?}");

        let missing = get_bytes_following_redirects(&format!("{base}/missing"), 1024, validate)
            .expect_err("404 status");
        assert_eq!(missing, HttpError::Status(404));
    }

    #[test]
    fn resolve_redirect_url_handles_absolute_and_relative_locations() {
        assert_eq!(
            resolve_redirect_url("https://f-office.org/downloads/a", "https://cdn.example/b"),
            Ok("https://cdn.example/b".to_owned())
        );
        assert_eq!(
            resolve_redirect_url("https://f-office.org/downloads/a", "//cdn.example/b"),
            Ok("https://cdn.example/b".to_owned())
        );
        assert_eq!(
            resolve_redirect_url("https://f-office.org/downloads/a", "/releases/b"),
            Ok("https://f-office.org/releases/b".to_owned())
        );
        assert_eq!(
            resolve_redirect_url("https://f-office.org/downloads/a", "b.tar.gz"),
            Ok("https://f-office.org/downloads/b.tar.gz".to_owned())
        );
    }
}
