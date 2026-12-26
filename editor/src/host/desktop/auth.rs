//! The desktop app's sign-in to an f-office.org account, and the calls that it makes with the
//! session (RFC 7636 PKCE with `S256`, RFC 8252 loopback redirect).
//!
//! A sign-in starts a [`SignInAttempt`]: a random PKCE verifier, its `S256` challenge, a random
//! `state` and the redirect that the browser hands the one-time sign-in code back by: the
//! `f-office://auth/callback` deep link where the system knows the scheme, else a
//! [`LoopbackCallback`] on `127.0.0.1`, else none (the user pastes the code). The app opens
//! [`SignInAttempt::authorize_url`] in the system browser, which signs in on f-office.org and
//! hands back the code; [`exchange_code`] trades the code and the verifier for a session token,
//! which every later call sends as `Authorization: Bearer`.
//!
//! The HTTP calls go through the shared native-only [`super::http`] client (`ureq` with `rustls`
//! and the OS certificate store), with redirects disabled so that no session token is ever
//! forwarded to another host or downgraded to plain HTTP. Nothing here logs a secret: the secret
//! types print `..` in place of their value.

use std::fmt;
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;

use super::http::{self, HttpError, HttpRequest, Method};
use super::ipc::{DeepLink, is_base64url, parse_deep_link};

/// The environment variable that points the app at another f-office.org origin, such as a local
/// or staging server for tests.
pub const APP_ORIGIN_ENV: &str = "F_OFFICE_APP_ORIGIN";

/// The origin of f-office.org.
pub const DEFAULT_APP_ORIGIN: &str = "https://f-office.org";

/// The redirect of a sign-in through the `f-office://` deep link.
pub const SCHEME_REDIRECT_URI: &str = "f-office://auth/callback";

/// The redirect of a sign-in whose code the user pastes into the app.
pub const MANUAL_REDIRECT_URI: &str = "urn:ietf:wg:oauth:2.0:oob";

/// How long a sign-in waits for its callback before it is refused.
pub const SIGN_IN_TTL: Duration = Duration::from_secs(10 * 60);

/// How long the loopback listener of a sign-in waits for the browser.
pub const LOOPBACK_TTL: Duration = Duration::from_secs(5 * 60);

/// The prefix of a desktop session token.
const SESSION_TOKEN_PREFIX: &str = "fo_sess_";

/// The prefix of a one-time sign-in code.
const SIGN_IN_CODE_PREFIX: &str = "fo_dcode_";

/// The fewest and most base64url characters after a token's or a code's prefix.
const SECRET_BODY_LEN: std::ops::RangeInclusive<usize> = 22..=128;

const _: () = assert!(
    SIGN_IN_CODE_PREFIX.len() + *SECRET_BODY_LEN.end() <= crate::chrome::MAX_SIGN_IN_CODE_LEN
);

/// The most bytes of a JSON answer of the API.
const MAX_JSON_BYTES: usize = 256 * 1024;

/// The most characters of a device label, as the server keeps it.
const MAX_DEVICE_LABEL_CHARS: usize = 80;

/// The random bytes of a PKCE verifier and of a state (43 base64url characters each).
const RANDOM_BYTES: usize = 32;

/// The most bytes of the request line and headers that the loopback listener reads.
const MAX_LOOPBACK_REQUEST_BYTES: u64 = 8 * 1024;

/// How long the loopback listener waits for the browser's request on one connection.
const LOOPBACK_READ_TIMEOUT: Duration = Duration::from_secs(2);

/// How long the loopback listener sleeps between looks for a new connection.
const LOOPBACK_POLL: Duration = Duration::from_millis(50);

/// The MIME type of a Word document (`.docx`).
pub(super) const DOCX_MIME: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

/// Why a step of the sign-in or a call with the session did not work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthError {
    /// The server could not be reached, or the HTTP transfer failed.
    Network(String),
    /// The system gave no random bytes.
    Random(String),
    /// The server refused the sign-in code: it is wrong, used, expired or of another sign-in.
    CodeRejected,
    /// The callback came with no sign-in waiting, with another sign-in's state, or after
    /// [`SIGN_IN_TTL`].
    CallbackRejected,
    /// The session token is no longer valid: it was revoked, it expired or it is unknown.
    SessionEnded,
    /// The server has no such file for this user, or keeps it from them.
    FileUnavailable,
    /// The file is not a Word document.
    NotWordFile,
    /// A save named a version of the file that a newer change replaced.
    Conflict,
    /// The server refused the request for another reason, with its HTTP status.
    Refused(u16),
    /// The server's answer did not hold what the contract promises.
    BadAnswer(String),
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(detail) => write!(f, "cannot reach the server: {detail}"),
            Self::Random(detail) => write!(f, "the system gave no random bytes: {detail}"),
            Self::CodeRejected => f.write_str("the server refused the sign-in code"),
            Self::CallbackRejected => f.write_str("the sign-in link matches no waiting sign-in"),
            Self::SessionEnded => f.write_str("the session has ended"),
            Self::FileUnavailable => f.write_str("the file is not available"),
            Self::NotWordFile => f.write_str("the file is not a Word document"),
            Self::Conflict => f.write_str("a newer change of the file came first"),
            Self::Refused(status) => write!(f, "the server refused the request (HTTP {status})"),
            Self::BadAnswer(detail) => write!(f, "the server's answer is not valid: {detail}"),
        }
    }
}

impl std::error::Error for AuthError {}

/// Whether `value` is `prefix` followed by base64url characters of an allowed length.
fn has_secret_form(value: &str, prefix: &str) -> bool {
    value
        .strip_prefix(prefix)
        .is_some_and(|body| SECRET_BODY_LEN.contains(&body.len()) && is_base64url(body))
}

/// Compares two byte strings in a time that does not depend on where they first differ.
#[must_use]
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    bool::from(a.ct_eq(b))
}

/// Encodes `bytes` as base64url without padding (RFC 4648, section 5).
#[must_use]
pub fn base64url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// `RANDOM_BYTES` random bytes of the system's random source, as base64url.
fn random_base64url() -> Result<String, AuthError> {
    let mut bytes = [0u8; RANDOM_BYTES];
    getrandom::fill(&mut bytes).map_err(|err| AuthError::Random(err.to_string()))?;
    Ok(base64url(&bytes))
}

/// The `S256` PKCE challenge of `verifier`: base64url of its SHA-256 (RFC 7636, section 4.2).
#[must_use]
pub fn s256_challenge(verifier: &str) -> String {
    base64url(&Sha256::digest(verifier.as_bytes()))
}

/// Percent-encodes `value` for a URL's query: every byte other than the unreserved characters
/// of RFC 3986.
pub(super) fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// A secret text whose `Debug` output leaves its value out.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// Parses `raw` (trimmed) as a secret starting with `prefix` and a valid base64url body.
    fn parse_prefixed(raw: &str, prefix: &str) -> Option<Self> {
        let raw = raw.trim();
        has_secret_form(raw, prefix).then(|| Self(raw.to_owned()))
    }

    /// The secret's value, for the one place that sends or stores it.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// A desktop session token: `fo_sess_` and base64url characters.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionToken(Secret);

impl SessionToken {
    /// Takes `raw` as a session token when it has the token's form.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        Secret::parse_prefixed(raw, SESSION_TOKEN_PREFIX).map(Self)
    }

    /// The token's value, for the one place that sends or stores it.
    #[must_use]
    pub fn expose(&self) -> &str {
        self.0.expose()
    }
}

impl fmt::Debug for SessionToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionToken(..)")
    }
}

/// A one-time sign-in code: `fo_dcode_` and base64url characters, as the callback brings it or
/// the user pastes it.
#[derive(Clone, PartialEq, Eq)]
pub struct SignInCode(Secret);

impl SignInCode {
    /// Takes `raw`, without the spaces around it, as a sign-in code when it has the code's form.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        Secret::parse_prefixed(raw, SIGN_IN_CODE_PREFIX).map(Self)
    }

    /// The code's value, for the one request that sends it.
    #[must_use]
    pub fn expose(&self) -> &str {
        self.0.expose()
    }
}

impl fmt::Debug for SignInCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SignInCode(..)")
    }
}

/// Whether the host of `authority` (a URL's host with an optional port of digits) is a loopback
/// host of this machine (`127.0.0.1`, `[::1]` or `localhost`), which the app may reach over plain
/// `http` for local tests.
#[must_use]
pub fn is_loopback_authority(authority: &str) -> bool {
    let host = authority
        .rsplit_once(':')
        .filter(|(_, port)| port.bytes().all(|b| b.is_ascii_digit()))
        .map_or(authority, |(host, _)| host);
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

/// The origin of the f-office.org server that the app signs in to: `https://` and a host, or
/// `http://` and a loopback host for local tests, with no path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppOrigin(String);

impl AppOrigin {
    /// Takes `raw`, without a trailing `/`, as an origin when it has an origin's form.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim().trim_end_matches('/');
        let (scheme, authority) = trimmed.split_once("://")?;
        let authority_ok = !authority.is_empty()
            && authority.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']')
            });
        if !authority_ok {
            return None;
        }
        let allowed = match scheme {
            "https" => true,
            "http" => is_loopback_authority(authority),
            _ => false,
        };
        allowed.then(|| Self(format!("{scheme}://{authority}")))
    }

    /// The origin that `env` names in [`APP_ORIGIN_ENV`], or f-office.org when it names none.
    ///
    /// # Errors
    ///
    /// Returns the variable's value when it is set and is no valid origin.
    pub fn from_env(env: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        match env(APP_ORIGIN_ENV).filter(|value| !value.trim().is_empty()) {
            Some(value) => Self::parse(&value).ok_or(value),
            None => Ok(Self(DEFAULT_APP_ORIGIN.to_owned())),
        }
    }

    /// The URL of `path` (which starts with `/`) at this origin.
    #[must_use]
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.0)
    }

    /// The origin's text, such as `https://f-office.org`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Where the browser hands the sign-in code back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Redirect {
    /// The `f-office://auth/callback` deep link, for an app whose scheme the system knows.
    Scheme,
    /// `http://127.0.0.1:<port>/callback`, which a [`LoopbackCallback`] listens on.
    Loopback(u16),
    /// No redirect: the user copies the code from the browser and pastes it into the app.
    Manual,
}

impl Redirect {
    /// The `redirect_uri` of the sign-in, which the start URL and the exchange both send.
    #[must_use]
    pub fn uri(self) -> String {
        match self {
            Self::Scheme => SCHEME_REDIRECT_URI.to_owned(),
            Self::Loopback(port) => format!("http://127.0.0.1:{port}/callback"),
            Self::Manual => MANUAL_REDIRECT_URI.to_owned(),
        }
    }
}

/// One sign-in that waits for its code: the PKCE verifier, the state and the redirect, and when
/// it started.
#[derive(Debug)]
pub struct SignInAttempt {
    verifier: Secret,
    state: Secret,
    redirect: Redirect,
    started: Instant,
}

impl SignInAttempt {
    /// Starts a sign-in at `now` with fresh random values and the redirect `redirect`.
    ///
    /// # Errors
    ///
    /// Returns [`AuthError::Random`] when the system gives no random bytes.
    pub fn start(redirect: Redirect, now: Instant) -> Result<Self, AuthError> {
        Ok(Self::with_values(
            random_base64url()?,
            random_base64url()?,
            redirect,
            now,
        ))
    }

    fn with_values(verifier: String, state: String, redirect: Redirect, now: Instant) -> Self {
        Self {
            verifier: Secret(verifier),
            state: Secret(state),
            redirect,
            started: now,
        }
    }

    /// The sign-in's state, which the callback must bring back unchanged.
    #[must_use]
    pub fn state(&self) -> &Secret {
        &self.state
    }

    /// The sign-in's PKCE verifier.
    #[must_use]
    pub fn verifier(&self) -> &Secret {
        &self.verifier
    }

    /// The `S256` challenge of the sign-in's verifier.
    #[must_use]
    pub fn challenge(&self) -> String {
        s256_challenge(self.verifier.expose())
    }

    /// Where the browser hands the code back.
    #[must_use]
    pub fn redirect(&self) -> Redirect {
        self.redirect
    }

    /// The same sign-in with the redirect `redirect`: a loopback sign-in knows its port only once
    /// its listener listens for the sign-in's state.
    #[must_use]
    pub fn with_redirect(mut self, redirect: Redirect) -> Self {
        self.redirect = redirect;
        self
    }

    /// Whether the sign-in is older than [`SIGN_IN_TTL`] at `now`.
    #[must_use]
    pub fn is_expired(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) > SIGN_IN_TTL
    }

    /// The page of `origin` that the system browser opens to sign in, with the challenge, the
    /// state, the redirect and the device's label.
    #[must_use]
    pub fn authorize_url(&self, origin: &AppOrigin, device_label: &str) -> String {
        format!(
            "{}?code_challenge={}&code_challenge_method=S256&state={}&redirect_uri={}&device_label={}",
            origin.url("/auth/desktop"),
            self.challenge(),
            self.state.expose(),
            percent_encode(&self.redirect.uri()),
            percent_encode(&clean_device_label(device_label)),
        )
    }

    /// Checks a callback's `state` at `now`: it must equal the sign-in's state, compared in
    /// constant time, and the sign-in must not be expired.
    ///
    /// # Errors
    ///
    /// Returns [`AuthError::CallbackRejected`] otherwise.
    pub fn accept_callback(&self, state: &str, now: Instant) -> Result<(), AuthError> {
        if self.is_expired(now)
            || !constant_time_eq(state.as_bytes(), self.state.expose().as_bytes())
        {
            return Err(AuthError::CallbackRejected);
        }
        Ok(())
    }
}

/// `label` with only printable characters, at most [`MAX_DEVICE_LABEL_CHARS`] of them.
fn clean_device_label(label: &str) -> String {
    label
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_DEVICE_LABEL_CHARS)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// The label of this device in the user's list of sessions, such as `F-Office Desktop (macOS)`.
#[must_use]
pub fn device_label() -> String {
    let os = match std::env::consts::OS {
        "macos" => "macOS",
        "linux" => "Linux",
        "windows" => "Windows",
        other => other,
    };
    format!("F-Office Desktop ({os})")
}

/// The account of the signed-in user, as the API gives it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct AccountUser {
    /// The user's ID.
    #[serde(default)]
    pub id: String,
    /// The user's name, which can be empty.
    #[serde(default)]
    pub display_name: Option<String>,
    /// The user's email address, if the account has one.
    #[serde(default)]
    pub email: Option<String>,
    /// The URL of the user's picture, if the account has one.
    #[serde(default)]
    pub avatar_url: Option<String>,
}

/// A session that a sign-in made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    /// The session token.
    pub token: SessionToken,
    /// When the session ends, as the server wrote it.
    pub expires_at: Option<String>,
    /// The signed-in user.
    pub user: AccountUser,
}

/// The body of a request of the API.
pub(super) enum Body<'a> {
    /// No body.
    Empty,
    /// A JSON text.
    Json(String),
    /// The bytes of a Word document.
    Docx(&'a [u8]),
}

/// One HTTP request of the API.
pub(super) struct Request<'a> {
    method: Method,
    url: String,
    bearer: Option<&'a SessionToken>,
    /// The headers beyond the bearer token and the type of the body.
    headers: Vec<(&'static str, String)>,
    body: Body<'a>,
    max_bytes: usize,
}

impl<'a> Request<'a> {
    /// A request of `method` to `url` with the session `bearer`, whose answer may be at most
    /// `max_bytes` long.
    pub(super) fn new(
        method: Method,
        url: String,
        bearer: Option<&'a SessionToken>,
        max_bytes: usize,
    ) -> Self {
        Self {
            method,
            url,
            bearer,
            headers: Vec::new(),
            body: Body::Empty,
            max_bytes,
        }
    }

    /// The request with the header `name: value`.
    pub(super) fn header(mut self, name: &'static str, value: String) -> Self {
        self.headers.push((name, value));
        self
    }

    /// The request with `body`.
    pub(super) fn body(mut self, body: Body<'a>) -> Self {
        self.body = body;
        self
    }
}

/// The status, the body and the version header of an HTTP answer.
pub(super) struct Reply {
    pub(super) status: u16,
    pub(super) body: Vec<u8>,
    /// The version of a Word file that the answer names in its `X-Seq` header.
    pub(super) seq: Option<u64>,
}

/// Sends `request` over the shared native HTTP client with redirects disabled, so the session
/// token goes to the origin alone.
pub(super) fn send(request: &Request<'_>) -> Result<Reply, AuthError> {
    let mut headers = Vec::with_capacity(request.headers.len() + 2);
    headers.push(("Accept", "application/json".to_owned()));
    if let Some(token) = request.bearer {
        headers.push(("Authorization", format!("Bearer {}", token.expose())));
    }
    headers.extend(request.headers.iter().cloned());
    let (content_type, body): (Option<&'static str>, &[u8]) = match &request.body {
        Body::Empty => (None, &[]),
        Body::Json(json) => (Some("application/json"), json.as_bytes()),
        Body::Docx(bytes) => (Some(DOCX_MIME), bytes),
    };
    let response = http::send(&HttpRequest {
        method: request.method.clone(),
        url: request.url.clone(),
        headers,
        content_type,
        body,
        max_bytes: request.max_bytes,
    })
    .map_err(|err| match err {
        HttpError::TooLarge { max_bytes } => {
            AuthError::BadAnswer(format!("the answer is larger than {max_bytes} bytes"))
        }
        other => AuthError::Network(other.to_string()),
    })?;
    let seq = response
        .header("x-seq")
        .and_then(|value| value.parse::<u64>().ok());
    Ok(Reply {
        status: response.status,
        body: response.body,
        seq,
    })
}

/// Reads a JSON answer.
pub(super) fn parse_json<T: for<'de> Deserialize<'de>>(reply: &Reply) -> Result<T, AuthError> {
    serde_json::from_slice(&reply.body).map_err(|err| AuthError::BadAnswer(err.to_string()))
}

/// The body of the code exchange.
#[derive(Serialize)]
struct ExchangeBody<'a> {
    code: &'a str,
    code_verifier: &'a str,
    redirect_uri: String,
    device_label: String,
}

/// The answer of the code exchange.
#[derive(Deserialize)]
struct ExchangeAnswer {
    token: String,
    #[serde(default)]
    expires_at: Option<String>,
    #[serde(default)]
    user: AccountUser,
}

/// The answer of `/api/me`.
#[derive(Deserialize)]
struct MeAnswer {
    user: AccountUser,
}

/// Trades the sign-in's `code` and the verifier of `attempt` for a session at `origin`
/// (`POST /api/auth/desktop/exchange`).
///
/// # Errors
///
/// Returns [`AuthError::CodeRejected`] when the server refuses the code, and the network and
/// answer errors of the call.
pub fn exchange_code(
    origin: &AppOrigin,
    code: &SignInCode,
    attempt: &SignInAttempt,
    device_label: &str,
) -> Result<Session, AuthError> {
    let body = ExchangeBody {
        code: code.expose(),
        code_verifier: attempt.verifier().expose(),
        redirect_uri: attempt.redirect().uri(),
        device_label: clean_device_label(device_label),
    };
    let json = serde_json::to_string(&body).map_err(|err| AuthError::BadAnswer(err.to_string()))?;
    let reply = send(
        &Request::new(
            Method::POST,
            origin.url("/api/auth/desktop/exchange"),
            None,
            MAX_JSON_BYTES,
        )
        .body(Body::Json(json)),
    )?;
    match reply.status {
        200 => {}
        400 | 401 | 403 | 404 | 409 | 410 => return Err(AuthError::CodeRejected),
        status => return Err(AuthError::Refused(status)),
    }
    let answer: ExchangeAnswer = parse_json(&reply)?;
    let token = SessionToken::parse(&answer.token)
        .ok_or_else(|| AuthError::BadAnswer("the session token has another form".to_owned()))?;
    Ok(Session {
        token,
        expires_at: answer.expires_at,
        user: answer.user,
    })
}

/// The status of an answer to a call with the session: `Ok` for 2xx, else its error.
pub(super) fn session_status(status: u16) -> Result<(), AuthError> {
    match status {
        200..=299 => Ok(()),
        401 => Err(AuthError::SessionEnded),
        status => Err(AuthError::Refused(status)),
    }
}

/// The signed-in user of `token` at `origin` (`GET /api/me`).
///
/// # Errors
///
/// Returns [`AuthError::SessionEnded`] when the server no longer knows the token, and the
/// network and answer errors of the call.
pub fn fetch_profile(origin: &AppOrigin, token: &SessionToken) -> Result<AccountUser, AuthError> {
    let reply = send(&Request::new(
        Method::GET,
        origin.url("/api/me"),
        Some(token),
        MAX_JSON_BYTES,
    ))?;
    session_status(reply.status)?;
    let answer: MeAnswer = parse_json(&reply)?;
    Ok(answer.user)
}

/// Ends the session of `token` at `origin` (`POST /api/auth/logout`). A token that the server no
/// longer knows counts as ended.
///
/// # Errors
///
/// Returns the network errors of the call, and [`AuthError::Refused`] for another refusal.
pub fn revoke_session(origin: &AppOrigin, token: &SessionToken) -> Result<(), AuthError> {
    let reply = send(
        &Request::new(
            Method::POST,
            origin.url("/api/auth/logout"),
            Some(token),
            MAX_JSON_BYTES,
        )
        .body(Body::Json("{}".to_owned())),
    )?;
    match session_status(reply.status) {
        Ok(()) | Err(AuthError::SessionEnded) => Ok(()),
        Err(err) => Err(err),
    }
}

/// The page that the browser shows after it handed the code to the loopback listener.
const LOOPBACK_DONE_PAGE: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<title>F-Office</title></head><body style=\"font-family:system-ui,sans-serif;margin:3rem;\">\
<p>You can close this tab and go back to F-Office.</p></body></html>";

/// A one-shot HTTP listener on `127.0.0.1` that takes the browser's sign-in callback
/// (`GET /callback?code=…&state=…`), for an app whose `f-office://` scheme the system does not
/// know. It hands on the first callback with the sign-in's state and stops; it answers other
/// requests with an error and keeps listening, and it stops after [`LOOPBACK_TTL`] or when it is
/// dropped.
pub struct LoopbackCallback {
    port: u16,
    stop: Arc<AtomicBool>,
}

impl LoopbackCallback {
    /// Listens on a free port of `127.0.0.1` for the callback of the sign-in whose state is
    /// `state`, for `ttl`, and calls `on_code` with the code of the first callback that brings
    /// that state.
    ///
    /// # Errors
    ///
    /// Returns the error of binding the port.
    pub fn start(
        state: Secret,
        ttl: Duration,
        on_code: impl FnOnce(SignInCode) + Send + 'static,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        std::thread::Builder::new()
            .name("f-office-sign-in".to_owned())
            .spawn(move || listen(&listener, &state, ttl, &thread_stop, on_code))?;
        Ok(Self { port, stop })
    }

    /// The port that the listener listens on.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for LoopbackCallback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn listen(
    listener: &TcpListener,
    state: &Secret,
    ttl: Duration,
    stop: &AtomicBool,
    on_code: impl FnOnce(SignInCode),
) {
    let deadline = Instant::now() + ttl;
    while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(code) = answer_callback(stream, state) {
                    if !stop.load(Ordering::Relaxed) {
                        on_code(code);
                    }
                    return;
                }
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(LOOPBACK_POLL);
            }
            Err(_) => std::thread::sleep(LOOPBACK_POLL),
        }
    }
}

/// Reads one request of the browser and answers it: the code when it is the callback of the
/// sign-in whose state is `state`, else `None`.
fn answer_callback(stream: TcpStream, state: &Secret) -> Option<SignInCode> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(LOOPBACK_READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(LOOPBACK_READ_TIMEOUT));
    let mut line = String::new();
    let read = BufReader::new((&stream).take(MAX_LOOPBACK_REQUEST_BYTES)).read_line(&mut line);
    let code = read.ok().and_then(|_| callback_code(&line, state));
    let (status, body) = match code {
        Some(_) => ("200 OK", LOOPBACK_DONE_PAGE),
        None => ("404 Not Found", "Not found"),
    };
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = stream;
    let _ = stream.write_all(reply.as_bytes());
    let _ = stream.flush();
    code
}

/// The code of the request line `line` when it is `GET /callback?…` with a code and the state
/// `state`.
fn callback_code(line: &str, state: &Secret) -> Option<SignInCode> {
    let mut parts = line.split_ascii_whitespace();
    let (method, target) = (parts.next()?, parts.next()?);
    if method != "GET" || !parts.next()?.starts_with("HTTP/1.") {
        return None;
    }
    let query = target.strip_prefix("/callback?")?;
    let link = format!("{SCHEME_REDIRECT_URI}?{query}");
    let Some(DeepLink::AuthCallback {
        code,
        state: got_state,
    }) = parse_deep_link(&link)
    else {
        return None;
    };
    if !constant_time_eq(got_state.as_bytes(), state.expose().as_bytes()) {
        return None;
    }
    SignInCode::parse(&code)
}

#[cfg(test)]
pub(crate) mod mock_room;
#[cfg(test)]
pub(crate) mod mock_site;

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    use super::mock_site::{MockSite, USER_EMAIL, USER_NAME};
    use super::{
        AppOrigin, AuthError, DOCX_MIME, LoopbackCallback, Redirect, Secret, SessionToken,
        SignInAttempt, SignInCode, base64url, callback_code, constant_time_eq, exchange_code,
        fetch_profile, percent_encode, revoke_session, s256_challenge,
    };
    use crate::host::desktop::drive::fetch_cloud_file;
    use crate::host::desktop::ipc::CloudHandle;

    /// The label that the tests send.
    const LABEL: &str = "F-Office Desktop (Linux)";

    /// A sign-in whose code the site issued, traded for a session.
    fn signed_in(site: &MockSite) -> SessionToken {
        let attempt = SignInAttempt::start(Redirect::Scheme, Instant::now()).expect("attempt");
        let code = site.issue_code(&attempt.challenge(), &attempt.redirect().uri());
        let code = SignInCode::parse(&code).expect("code");
        exchange_code(&site.origin(), &code, &attempt, LABEL)
            .expect("session")
            .token
    }

    /// The answer of the server on `port` of `127.0.0.1` to `GET target`.
    fn get(port: u16, target: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        write!(stream, "GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").expect("send");
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer
    }

    #[test]
    fn the_site_trades_a_code_once_and_only_with_its_verifier_and_redirect() {
        let site = MockSite::start();
        let origin = site.origin();
        let attempt = SignInAttempt::start(Redirect::Scheme, Instant::now()).expect("attempt");
        let other = SignInAttempt::start(Redirect::Scheme, Instant::now()).expect("other");
        let refused = [
            // A code of another sign-in, which this sign-in's verifier does not match.
            site.issue_code(&other.challenge(), &other.redirect().uri()),
            // A code that the site issued for another redirect.
            site.issue_code(&attempt.challenge(), &Redirect::Manual.uri()),
        ];
        for code in refused {
            let code = SignInCode::parse(&code).expect("code");
            assert_eq!(
                exchange_code(&origin, &code, &attempt, LABEL),
                Err(AuthError::CodeRejected)
            );
        }
        let code = site.issue_code(&attempt.challenge(), &attempt.redirect().uri());
        let code = SignInCode::parse(&code).expect("code");
        let session = exchange_code(&origin, &code, &attempt, LABEL).expect("session");
        assert_eq!(session.user.display_name.as_deref(), Some(USER_NAME));
        assert_eq!(session.user.email.as_deref(), Some(USER_EMAIL));
        assert!(session.expires_at.is_some());
        assert_eq!(site.sessions(), 1);
        // The code is single-use.
        assert_eq!(
            exchange_code(&origin, &code, &attempt, LABEL),
            Err(AuthError::CodeRejected)
        );
        assert_eq!(site.sessions(), 1);
        // The verifier and the label travel in the body, and no secret in a request line.
        let body = site.bodies().pop().expect("body");
        assert!(body.contains(attempt.verifier().expose()), "{body}");
        assert!(body.contains(LABEL), "{body}");
        for head in site.heads() {
            let line = head.lines().next().unwrap_or_default();
            assert!(!line.contains("fo_"), "{line}");
            assert!(!line.contains(attempt.verifier().expose()), "{line}");
        }
    }

    #[test]
    fn the_profile_the_files_and_the_sign_out_go_with_the_bearer_token() {
        let site = MockSite::start();
        let origin = site.origin();
        let token = signed_in(&site);
        let user = fetch_profile(&origin, &token).expect("profile");
        assert_eq!(user.display_name.as_deref(), Some(USER_NAME));
        assert!(site.heads().iter().any(|head| {
            head.starts_with("GET /api/me ")
                && head.to_ascii_lowercase().contains(&format!(
                    "authorization: bearer {}",
                    token.expose().to_ascii_lowercase()
                ))
        }));

        let plan = CloudHandle::parse("PlanPlanPlanPlanPlan01").expect("handle");
        let scan = CloudHandle::parse("ScanScanScanScanScan01").expect("handle");
        let gone = CloudHandle::parse("GoneGoneGoneGoneGone01").expect("handle");
        let bytes = b"PK\x03\x04 a docx package".to_vec();
        site.add_file(plan.as_str(), "Plan.docx", DOCX_MIME, &bytes);
        site.add_file(scan.as_str(), "Scan.pdf", "application/pdf", b"%PDF-1.7");
        let file = fetch_cloud_file(&origin, &token, &plan).expect("file");
        assert_eq!(file.item.name, "Plan.docx");
        assert_eq!(file.bytes, bytes);
        assert_eq!(
            fetch_cloud_file(&origin, &token, &scan),
            Err(AuthError::NotWordFile)
        );
        assert_eq!(
            fetch_cloud_file(&origin, &token, &gone),
            Err(AuthError::FileUnavailable)
        );

        revoke_session(&origin, &token).expect("sign out");
        assert_eq!(site.sessions(), 0);
        assert_eq!(fetch_profile(&origin, &token), Err(AuthError::SessionEnded));
        assert_eq!(
            fetch_cloud_file(&origin, &token, &plan),
            Err(AuthError::SessionEnded)
        );
        // A session that the site already ended counts as signed out.
        revoke_session(&origin, &token).expect("sign out again");
        for head in site.heads() {
            let line = head.lines().next().unwrap_or_default();
            assert!(!line.contains(token.expose()), "{line}");
        }
    }

    #[test]
    fn a_site_out_of_reach_is_a_network_error() {
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .expect("free port")
            .port();
        let origin = AppOrigin::parse(&format!("http://127.0.0.1:{port}")).expect("origin");
        let token = SessionToken::parse(&format!("fo_sess_{}", "a".repeat(43))).expect("token");
        assert!(matches!(
            fetch_profile(&origin, &token),
            Err(AuthError::Network(_))
        ));
    }

    #[test]
    fn the_loopback_listener_hands_on_the_browser_callback_and_stops() {
        let attempt = SignInAttempt::start(Redirect::Manual, Instant::now()).expect("attempt");
        let (sender, codes) = std::sync::mpsc::channel();
        let listener = LoopbackCallback::start(
            attempt.state().clone(),
            Duration::from_secs(30),
            move |code| {
                let _ = sender.send(code);
            },
        )
        .expect("listen");
        let port = listener.port();
        let code = format!("fo_dcode_{}", "c".repeat(43));
        // Another state and another path get an error, and the listener stays.
        let wrong = get(
            port,
            &format!("/callback?code={code}&state={}", "T".repeat(43)),
        );
        assert!(wrong.starts_with("HTTP/1.1 404"), "{wrong}");
        assert!(get(port, "/favicon.ico").starts_with("HTTP/1.1 404"));
        assert!(codes.try_recv().is_err());
        let right = get(
            port,
            &format!("/callback?code={code}&state={}", attempt.state().expose()),
        );
        assert!(right.starts_with("HTTP/1.1 200"), "{right}");
        assert!(right.contains("go back to F-Office"), "{right}");
        let taken = codes.recv_timeout(Duration::from_secs(5)).expect("code");
        assert_eq!(taken.expose(), code);
        // After its callback the listener no longer takes connections.
        let mut closed = false;
        for _ in 0..100 {
            if TcpStream::connect(("127.0.0.1", port)).is_err() {
                closed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(closed, "the listener still listens");
    }

    #[test]
    fn base64url_and_s256_follow_rfc_4648_and_rfc_7636() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(b"foob"), "Zm9vYg");
        assert_eq!(base64url(&[0xfb, 0xff, 0xfe]), "-__-");
        // RFC 7636, appendix B.
        assert_eq!(
            s256_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn a_sign_in_has_fresh_43_character_values_and_an_s256_challenge() {
        let now = Instant::now();
        let a = SignInAttempt::start(Redirect::Scheme, now).expect("random bytes");
        let b = SignInAttempt::start(Redirect::Scheme, now).expect("random bytes");
        for attempt in [&a, &b] {
            let verifier = attempt.verifier().expose();
            assert_eq!(verifier.len(), 43, "43..128 characters (RFC 7636)");
            assert_eq!(attempt.state().expose().len(), 43);
            assert_eq!(attempt.challenge(), s256_challenge(verifier));
            assert_eq!(attempt.challenge().len(), 43);
        }
        assert_ne!(a.verifier(), b.verifier());
        assert_ne!(a.state(), b.state());
        assert_ne!(a.verifier(), a.state());
        let printed = format!("{a:?}");
        assert!(!printed.contains(a.verifier().expose()));
        assert!(!printed.contains(a.state().expose()));
    }

    #[test]
    fn the_start_url_carries_the_challenge_state_redirect_and_label() {
        let origin = AppOrigin::parse("https://f-office.org/").expect("origin");
        let attempt = SignInAttempt::with_values(
            "v".repeat(43),
            "s".repeat(43),
            Redirect::Loopback(51234),
            Instant::now(),
        );
        let url = attempt.authorize_url(&origin, "F-Office Desktop (Linux)\n");
        assert_eq!(
            url,
            format!(
                "https://f-office.org/auth/desktop?code_challenge={}&code_challenge_method=S256\
                 &state={}&redirect_uri=http%3A%2F%2F127.0.0.1%3A51234%2Fcallback\
                 &device_label=F-Office%20Desktop%20%28Linux%29",
                s256_challenge(&"v".repeat(43)),
                "s".repeat(43)
            )
        );
        assert!(
            !url.contains(&"v".repeat(43)),
            "the verifier never leaves the app"
        );
        assert_eq!(Redirect::Scheme.uri(), "f-office://auth/callback");
        assert_eq!(Redirect::Manual.uri(), "urn:ietf:wg:oauth:2.0:oob");
        assert_eq!(percent_encode("a b/é"), "a%20b%2F%C3%A9");
    }

    #[test]
    fn a_callback_needs_the_same_state_within_ten_minutes() {
        let start = Instant::now();
        let state = "S".repeat(43);
        let attempt =
            SignInAttempt::with_values("v".repeat(43), state.clone(), Redirect::Scheme, start);
        assert!(attempt.accept_callback(&state, start).is_ok());
        assert!(
            attempt
                .accept_callback(&state, start + Duration::from_secs(599))
                .is_ok()
        );
        assert!(attempt.accept_callback(&"T".repeat(43), start).is_err());
        assert!(attempt.accept_callback(&"S".repeat(42), start).is_err());
        assert!(attempt.accept_callback("", start).is_err());
        assert!(
            attempt
                .accept_callback(&state, start + Duration::from_secs(601))
                .is_err()
        );
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
    }

    #[test]
    fn tokens_codes_and_origins_must_have_their_form() {
        let body = "A".repeat(43);
        assert!(SessionToken::parse(&format!("fo_sess_{body}")).is_some());
        assert!(SessionToken::parse(&format!(" fo_sess_{body}\n")).is_some());
        for bad in [
            String::new(),
            body.clone(),
            format!("fom_{body}"),
            format!("fo_local_{body}"),
            format!("fo_sess_{body}'; rm -rf"),
            format!("fo_sess_{}", "A".repeat(21)),
            format!("fo_sess_{}", "A".repeat(129)),
        ] {
            assert!(SessionToken::parse(&bad).is_none(), "{bad:?}");
        }
        assert!(SignInCode::parse(&format!("  fo_dcode_{body} ")).is_some());
        assert!(SignInCode::parse(&format!("fo_sess_{body}")).is_none());
        assert!(SignInCode::parse(&format!("fo_dcode_{body} x")).is_none());
        let token = SessionToken::parse(&format!("fo_sess_{body}")).expect("token");
        assert_eq!(format!("{token:?}"), "SessionToken(..)");
        assert_eq!(format!("{:?}", Secret("x".to_owned())), "Secret(..)");

        assert_eq!(
            AppOrigin::parse("https://f-office.org").map(|o| o.url("/api/me")),
            Some("https://f-office.org/api/me".to_owned())
        );
        assert!(AppOrigin::parse("https://staging.f-office.org:8443/").is_some());
        assert!(AppOrigin::parse("http://127.0.0.1:8787").is_some());
        assert!(AppOrigin::parse("http://localhost:8787").is_some());
        assert!(AppOrigin::parse("http://[::1]:8787").is_some());
        for bad in [
            "",
            "f-office.org",
            "http://f-office.org",
            "http://127.0.0.1.evil.example",
            "ftp://f-office.org",
            "https://f-office.org/docs",
            "https://user@f-office.org",
            "https://f-office.org?x=1",
            "https://",
        ] {
            assert!(AppOrigin::parse(bad).is_none(), "{bad:?}");
        }
        assert_eq!(
            AppOrigin::from_env(|_| None).map(|o| o.as_str().to_owned()),
            Ok("https://f-office.org".to_owned())
        );
        assert_eq!(
            AppOrigin::from_env(|_| Some("http://127.0.0.1:9".to_owned()))
                .map(|o| o.as_str().to_owned()),
            Ok("http://127.0.0.1:9".to_owned())
        );
        assert!(AppOrigin::from_env(|_| Some("http://example.com".to_owned())).is_err());
    }

    #[test]
    fn the_loopback_listener_takes_only_its_own_callback() {
        let state = Secret("S".repeat(43));
        let code = format!("fo_dcode_{}", "c".repeat(43));
        let line = |target: &str| format!("GET {target} HTTP/1.1\r\n");
        let good = line(&format!("/callback?code={code}&state={}", "S".repeat(43)));
        assert_eq!(
            callback_code(&good, &state).map(|c| c.expose().to_owned()),
            Some(code.clone())
        );
        for bad in [
            line(&format!("/callback?code={code}&state={}", "T".repeat(43))),
            line(&format!("/callback?code={code}")),
            line(&format!("/other?code={code}&state={}", "S".repeat(43))),
            line("/favicon.ico"),
            format!(
                "POST /callback?code={code}&state={} HTTP/1.1\r\n",
                "S".repeat(43)
            ),
            format!("GET /callback?code={code}&state={}\r\n", "S".repeat(43)),
            line(&format!(
                "/callback?code=not-a-code&state={}",
                "S".repeat(43)
            )),
        ] {
            assert!(callback_code(&bad, &state).is_none(), "{bad:?}");
        }
    }
}
