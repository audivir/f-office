//! A WebSocket client (RFC 6455) of the desktop app, for the live room of a Drive file.
//!
//! It opens one connection over TCP, or over TLS with `rustls` (its `ring` provider) and the
//! system's certificates, as the desktop's HTTP client does, sends text messages and reads the
//! server's messages. A plain `ws://` connection goes only to this computer, for the tests and a
//! local site. Reads wait at most the time that the caller sets and then give nothing, so that one
//! thread can read and write the connection by turns. It answers the server's pings itself and
//! joins the parts of a message. A frame that breaks the protocol, a text that is not UTF-8 and a
//! message above [`MAX_MESSAGE_BYTES`] end the connection with an error.

use std::fmt;
use std::io::{self, Read, Write};
use std::net::{IpAddr, TcpStream, ToSocketAddrs as _};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use base64::Engine as _;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};

/// The largest message that the client takes, all its parts together: the room's answer to a
/// window that joins its shared document holds the whole Word file, of up to 25 MiB on Drive, in
/// base64, with the edits of the room's epoch.
pub(super) const MAX_MESSAGE_BYTES: usize = 64 * 1024 * 1024;

/// The largest answer to the opening handshake, its status line and its headers.
const MAX_HANDSHAKE_BYTES: usize = 16 * 1024;

/// The longest wait for a TCP connection to the server.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The longest wait for each part of the server's answer to the opening handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// The longest wait for the server to take a frame that the client writes.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// The text that the server joins to the client's key for its answer (RFC 6455, 1.3).
const ACCEPT_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// The close code of a normal end of the connection (RFC 6455, 7.4.1).
pub(super) const CLOSE_NORMAL: u16 = 1000;

/// Why a connection could not open, or ended with an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum WsError {
    /// The address is no `wss://` URL with a host, or a `ws://` URL of another computer.
    Address(String),
    /// The server could not be reached, TLS failed, or the connection broke or closed.
    Network(String),
    /// The server answered the opening handshake with this HTTP status, not with 101.
    Refused(u16),
    /// The server broke the protocol: a wrong handshake, a malformed frame, or a text message
    /// that is not UTF-8.
    Protocol(String),
    /// A message above [`MAX_MESSAGE_BYTES`].
    TooLarge,
}

impl fmt::Display for WsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Address(detail) => write!(f, "not a live room address: {detail}"),
            Self::Network(detail) => write!(f, "the live room connection failed: {detail}"),
            Self::Refused(status) => write!(f, "the live room answered HTTP {status}"),
            Self::Protocol(detail) => write!(f, "the live room broke the protocol: {detail}"),
            Self::TooLarge => write!(
                f,
                "the live room sent a message above {MAX_MESSAGE_BYTES} bytes"
            ),
        }
    }
}

impl std::error::Error for WsError {}

/// A message of the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Message {
    /// A text message.
    Text(String),
    /// A binary message.
    Binary(Vec<u8>),
    /// The server closed the connection, with its close code and reason when it gave them.
    Close {
        /// The close code.
        code: Option<u16>,
        /// The reason, empty when it gave none.
        reason: String,
    },
}

/// The kind of a frame (RFC 6455, 5.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Opcode {
    /// A further part of a message.
    Continuation,
    /// A text message, or its first part.
    Text,
    /// A binary message, or its first part.
    Binary,
    /// The end of the connection.
    Close,
    /// A ping, which the other side answers with a pong.
    Ping,
    /// A pong.
    Pong,
}

impl Opcode {
    /// The opcode of the frame's low four bits, none for a reserved one.
    const fn of(bits: u8) -> Option<Self> {
        Some(match bits {
            0x0 => Self::Continuation,
            0x1 => Self::Text,
            0x2 => Self::Binary,
            0x8 => Self::Close,
            0x9 => Self::Ping,
            0xA => Self::Pong,
            _ => return None,
        })
    }

    /// The opcode's bits.
    const fn bits(self) -> u8 {
        match self {
            Self::Continuation => 0x0,
            Self::Text => 0x1,
            Self::Binary => 0x2,
            Self::Close => 0x8,
            Self::Ping => 0x9,
            Self::Pong => 0xA,
        }
    }

    /// Whether a frame of the opcode controls the connection and is no part of a message.
    const fn is_control(self) -> bool {
        matches!(self, Self::Close | Self::Ping | Self::Pong)
    }
}

/// One frame, its payload unmasked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Frame {
    /// Whether the frame ends its message.
    pub(super) fin: bool,
    /// The frame's kind.
    pub(super) opcode: Opcode,
    /// The frame's payload.
    pub(super) payload: Vec<u8>,
}

/// The frame of `opcode` with `payload` as one end writes it: masked with `mask`, as a client's
/// frames are, or unmasked, as a server's are.
pub(super) fn encode_frame(opcode: Opcode, payload: &[u8], mask: Option<[u8; 4]>) -> Vec<u8> {
    let mut frame = Vec::with_capacity(payload.len() + 14);
    frame.push(0x80 | opcode.bits());
    let masked = if mask.is_some() { 0x80 } else { 0x00 };
    // The two low bytes of the length, which hold all of it in the first two arms.
    let [.., high, low] = payload.len().to_be_bytes();
    match payload.len() {
        0..=125 => frame.push(masked | low),
        126..=0xFFFF => {
            frame.push(masked | 126);
            frame.extend_from_slice(&[high, low]);
        }
        len => {
            frame.push(masked | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
    }
    match mask {
        Some(key) => {
            frame.extend_from_slice(&key);
            frame.extend(
                payload
                    .iter()
                    .zip(key.iter().cycle())
                    .map(|(byte, mask)| byte ^ mask),
            );
        }
        None => frame.extend_from_slice(payload),
    }
    frame
}

/// The first frame of `bytes` and the number of its bytes, or none while `bytes` holds only a
/// part of it. A server reads masked frames (`masked`), and a client unmasked ones; a payload
/// above `most` bytes is [`WsError::TooLarge`].
///
/// # Errors
///
/// The frame sets a reserved bit or opcode, is masked when it must not be or not masked when it
/// must, gives its length in more bytes than it needs, or is a control frame that is split or
/// longer than 125 bytes.
pub(super) fn decode_frame(
    bytes: &[u8],
    masked: bool,
    most: usize,
) -> Result<Option<(Frame, usize)>, WsError> {
    let (Some(&first), Some(&second)) = (bytes.first(), bytes.get(1)) else {
        return Ok(None);
    };
    if first & 0x70 != 0 {
        return Err(WsError::Protocol("a reserved bit is set".to_owned()));
    }
    let fin = first & 0x80 != 0;
    let opcode = Opcode::of(first & 0x0F)
        .ok_or_else(|| WsError::Protocol(format!("the opcode {:#x} is reserved", first & 0x0F)))?;
    if (second & 0x80 != 0) != masked {
        return Err(WsError::Protocol(if masked {
            "a client's frame is not masked".to_owned()
        } else {
            "a server's frame is masked".to_owned()
        }));
    }
    let (len, mut at) = match second & 0x7F {
        126 => {
            let Some(field) = bytes
                .get(2..4)
                .and_then(|field| <[u8; 2]>::try_from(field).ok())
            else {
                return Ok(None);
            };
            let len = u64::from(u16::from_be_bytes(field));
            if len < 126 {
                return Err(WsError::Protocol("a length in too many bytes".to_owned()));
            }
            (len, 4)
        }
        127 => {
            let Some(field) = bytes
                .get(2..10)
                .and_then(|field| <[u8; 8]>::try_from(field).ok())
            else {
                return Ok(None);
            };
            let len = u64::from_be_bytes(field);
            if len <= 0xFFFF || len >> 63 != 0 {
                return Err(WsError::Protocol("a length in too many bytes".to_owned()));
            }
            (len, 10)
        }
        len => (u64::from(len), 2),
    };
    if opcode.is_control() && (!fin || len > 125) {
        return Err(WsError::Protocol(
            "a control frame is split or longer than 125 bytes".to_owned(),
        ));
    }
    let len = usize::try_from(len).map_err(|_| WsError::TooLarge)?;
    if len > most {
        return Err(WsError::TooLarge);
    }
    let key = if masked {
        let Some(key) = bytes
            .get(at..at + 4)
            .and_then(|key| <[u8; 4]>::try_from(key).ok())
        else {
            return Ok(None);
        };
        at += 4;
        Some(key)
    } else {
        None
    };
    let Some(payload) = bytes.get(at..at + len) else {
        return Ok(None);
    };
    let payload = match key {
        Some(key) => payload
            .iter()
            .zip(key.iter().cycle())
            .map(|(byte, mask)| byte ^ mask)
            .collect(),
        None => payload.to_vec(),
    };
    Ok(Some((
        Frame {
            fin,
            opcode,
            payload,
        },
        at + len,
    )))
}

/// The answer that the server gives to the key `key` of the opening handshake
/// (`Sec-WebSocket-Accept`).
pub(super) fn accept_of(key: &str) -> String {
    let mut digest = ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
    digest.update(key.as_bytes());
    digest.update(ACCEPT_GUID.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(digest.finish().as_ref())
}

/// The close code and the reason of a close frame's payload.
///
/// # Errors
///
/// The payload holds one byte, or a reason that is not UTF-8.
pub(super) fn close_of(payload: &[u8]) -> Result<(Option<u16>, String), WsError> {
    match payload {
        [] => Ok((None, String::new())),
        [high, low, reason @ ..] => {
            let reason = std::str::from_utf8(reason)
                .map_err(|_| WsError::Protocol("a close reason is not UTF-8".to_owned()))?;
            Ok((Some(u16::from_be_bytes([*high, *low])), reason.to_owned()))
        }
        [_] => Err(WsError::Protocol("a close frame of one byte".to_owned())),
    }
}

/// Where a connection goes: the host and the port, the request's target, and whether it runs
/// over TLS.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Address {
    secure: bool,
    /// The host as the URL gives it, an IPv6 address in brackets.
    host: String,
    port: u16,
    /// The `Host` header: the host, and the port when it is not the scheme's.
    authority: String,
    /// The path and the query.
    target: String,
}

impl Address {
    /// The address of `url`, a `wss://` URL or a `ws://` URL of this computer.
    fn parse(url: &str) -> Result<Self, WsError> {
        let bad = |why: &str| WsError::Address(format!("{why}: {url}"));
        let (scheme, rest) = url.split_once("://").ok_or_else(|| bad("no scheme"))?;
        let secure = match scheme {
            "wss" => true,
            "ws" => false,
            _ => return Err(bad("the scheme is not wss or ws")),
        };
        let (authority, target) = match rest.find('/') {
            Some(at) => rest.split_at(at),
            None => (rest, "/"),
        };
        let default_port = if secure { 443 } else { 80 };
        let (host, port) = if let Some(inside) = authority.strip_prefix('[') {
            let (address, after) = inside.split_once(']').ok_or_else(|| bad("no ]"))?;
            let port = match after.strip_prefix(':') {
                Some(port) => port.parse().map_err(|_| bad("a wrong port"))?,
                None if after.is_empty() => default_port,
                None => return Err(bad("a wrong host")),
            };
            (format!("[{address}]"), port)
        } else {
            match authority.rsplit_once(':') {
                Some((host, port)) => (
                    host.to_owned(),
                    port.parse().map_err(|_| bad("a wrong port"))?,
                ),
                None => (authority.to_owned(), default_port),
            }
        };
        let plain_host = host.trim_start_matches('[').trim_end_matches(']');
        if plain_host.is_empty()
            || !plain_host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
            || !target.bytes().all(|b| b.is_ascii_graphic() && b != b'#')
        {
            return Err(bad("a wrong host or path"));
        }
        if !secure && !is_loopback(plain_host) {
            return Err(bad("plain ws goes only to this computer"));
        }
        Ok(Self {
            secure,
            host,
            port,
            authority: authority.to_owned(),
            target: target.to_owned(),
        })
    }

    /// The host without the brackets of an IPv6 address, as DNS and TLS take it.
    fn bare_host(&self) -> &str {
        self.host.trim_start_matches('[').trim_end_matches(']')
    }
}

/// Whether `host` names this computer.
fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

/// The TLS setup of every connection: the `ring` provider, the safe protocol versions and the
/// system's certificates. Built once.
fn tls_config() -> Result<Arc<ClientConfig>, WsError> {
    static CONFIG: OnceLock<Result<Arc<ClientConfig>, String>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let loaded = rustls_native_certs::load_native_certs();
            for error in &loaded.errors {
                crate::host::log_error(&format!(
                    "live room skipped an unreadable OS cert: {error}"
                ));
            }
            let mut roots = RootCertStore::empty();
            let (added, _) = roots.add_parsable_certificates(loaded.certs);
            if added == 0 {
                crate::host::log_error("live room loaded no OS root certificates; wss will fail");
            }
            // `ring` satisfies `deny.toml`, as in the desktop's HTTP client.
            #[allow(deprecated)]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .map(|builder| {
                    Arc::new(builder.with_root_certificates(roots).with_no_client_auth())
                })
                .map_err(|error| error.to_string())
        })
        .clone()
        .map_err(WsError::Network)
}

/// The byte stream under a connection: TCP, or TLS over TCP.
enum Transport {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Transport {
    fn socket(&self) -> &TcpStream {
        match self {
            Self::Plain(socket) => socket,
            Self::Tls(stream) => &stream.sock,
        }
    }
}

impl Read for Transport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(socket) => socket.read(buf),
            Self::Tls(stream) => stream.read(buf),
        }
    }
}

impl Write for Transport {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(socket) => socket.write(buf),
            Self::Tls(stream) => stream.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(socket) => socket.flush(),
            Self::Tls(stream) => stream.flush(),
        }
    }
}

/// Whether `error` is the end of a read's wait with no bytes, which is no failure.
fn is_wait(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
    )
}

/// An open connection.
pub(super) struct WebSocket {
    transport: Transport,
    /// The bytes read and not yet taken as frames.
    inbox: Vec<u8>,
    /// The first parts of a message that is not yet complete, with its kind.
    partial: Option<(Opcode, Vec<u8>)>,
    /// Whether the client sent its close frame.
    close_sent: bool,
}

impl fmt::Debug for WebSocket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebSocket")
            .field("inbox", &self.inbox.len())
            .field("close_sent", &self.close_sent)
            .finish_non_exhaustive()
    }
}

/// Opens a connection to `url` with the opening handshake, sending the request headers
/// `headers` with it, and waits at most `read_wait` in each later read.
///
/// # Errors
///
/// The address is wrong, the server cannot be reached, TLS fails, or the server refuses or
/// breaks the handshake.
pub(super) fn connect(
    url: &str,
    headers: &[(&str, &str)],
    read_wait: Duration,
) -> Result<WebSocket, WsError> {
    let address = Address::parse(url)?;
    let network = |error: io::Error| WsError::Network(error.to_string());
    let socket = (address.bare_host(), address.port)
        .to_socket_addrs()
        .map_err(network)?
        .find_map(|at| TcpStream::connect_timeout(&at, CONNECT_TIMEOUT).ok())
        .ok_or_else(|| WsError::Network(format!("cannot connect to {}", address.authority)))?;
    socket.set_nodelay(true).map_err(network)?;
    socket
        .set_read_timeout(Some(HANDSHAKE_TIMEOUT))
        .map_err(network)?;
    socket
        .set_write_timeout(Some(WRITE_TIMEOUT))
        .map_err(network)?;
    let transport = if address.secure {
        let name = ServerName::try_from(address.bare_host().to_owned())
            .map_err(|error| WsError::Address(error.to_string()))?;
        let connection = ClientConnection::new(tls_config()?, name)
            .map_err(|error| WsError::Network(error.to_string()))?;
        Transport::Tls(Box::new(StreamOwned::new(connection, socket)))
    } else {
        Transport::Plain(socket)
    };
    let mut nonce = [0_u8; 16];
    getrandom::fill(&mut nonce).map_err(|error| WsError::Network(error.to_string()))?;
    let key = base64::engine::general_purpose::STANDARD.encode(nonce);
    let mut request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nUser-Agent: f-office/{}\r\n",
        address.target,
        address.authority,
        crate::channel::APP_VERSION
    );
    for (name, value) in headers {
        if name.bytes().any(|b| !b.is_ascii_graphic() || b == b':')
            || value.bytes().any(|b| b == b'\r' || b == b'\n')
        {
            return Err(WsError::Address(format!("a wrong header {name}")));
        }
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    let mut socket = WebSocket {
        transport,
        inbox: Vec::new(),
        partial: None,
        close_sent: false,
    };
    socket
        .transport
        .write_all(request.as_bytes())
        .and_then(|()| socket.transport.flush())
        .map_err(network)?;
    let head = socket.read_head()?;
    check_answer(&head, &key)?;
    socket
        .transport
        .socket()
        .set_read_timeout(Some(read_wait))
        .map_err(network)?;
    Ok(socket)
}

/// Checks the server's answer `head` to the handshake of the key `key`.
fn check_answer(head: &str, key: &str) -> Result<(), WsError> {
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split_ascii_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| WsError::Protocol("the answer has no status".to_owned()))?;
    if status != 101 {
        return Err(WsError::Refused(status));
    }
    let header = |name: &str| {
        head.split("\r\n").skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
        })
    };
    let upgrade = header("upgrade").is_some_and(|value| value.eq_ignore_ascii_case("websocket"));
    let connection = header("connection").is_some_and(|value| {
        value
            .split(',')
            .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
    });
    if !upgrade || !connection {
        return Err(WsError::Protocol(
            "the answer does not upgrade to a WebSocket".to_owned(),
        ));
    }
    if header("sec-websocket-accept") != Some(accept_of(key).as_str()) {
        return Err(WsError::Protocol(
            "the answer does not accept the key".to_owned(),
        ));
    }
    Ok(())
}

impl WebSocket {
    /// Reads the server's answer to the handshake up to its empty line; the bytes after it stay
    /// in the inbox, as the server's first frames.
    fn read_head(&mut self) -> Result<String, WsError> {
        loop {
            if let Some(end) = self
                .inbox
                .windows(4)
                .position(|window| window == b"\r\n\r\n")
            {
                let rest = self.inbox.split_off(end + 4);
                let head = std::mem::replace(&mut self.inbox, rest);
                return String::from_utf8(head)
                    .map_err(|_| WsError::Protocol("the answer is not text".to_owned()));
            }
            if self.inbox.len() > MAX_HANDSHAKE_BYTES {
                return Err(WsError::Protocol("the answer is too long".to_owned()));
            }
            if !self.fill()? {
                return Err(WsError::Network(
                    "the server did not answer the handshake".to_owned(),
                ));
            }
        }
    }

    /// Reads what the connection holds into the inbox; false when the wait ended with nothing.
    fn fill(&mut self) -> Result<bool, WsError> {
        let mut buffer = [0_u8; 16 * 1024];
        match self.transport.read(&mut buffer) {
            Ok(0) => Err(WsError::Network(
                "the server closed the connection".to_owned(),
            )),
            Ok(read) => {
                self.inbox
                    .extend_from_slice(buffer.get(..read).unwrap_or_default());
                Ok(true)
            }
            Err(error) if is_wait(&error) => Ok(false),
            Err(error) => Err(WsError::Network(error.to_string())),
        }
    }

    /// The server's next message, or none when the wait ended before a whole message came. A
    /// ping is answered here, and gives no message.
    ///
    /// # Errors
    ///
    /// The connection broke or closed with no close frame, or the server broke the protocol.
    pub(super) fn read(&mut self) -> Result<Option<Message>, WsError> {
        loop {
            match decode_frame(&self.inbox, false, MAX_MESSAGE_BYTES)? {
                Some((frame, used)) => {
                    self.inbox.drain(..used);
                    if let Some(message) = self.take(frame)? {
                        return Ok(Some(message));
                    }
                }
                None => {
                    if !self.fill()? {
                        return Ok(None);
                    }
                }
            }
        }
    }

    /// Takes the frame `frame`: a whole message, a part of one, or a control frame.
    fn take(&mut self, frame: Frame) -> Result<Option<Message>, WsError> {
        match frame.opcode {
            Opcode::Ping => {
                self.send_frame(Opcode::Pong, &frame.payload)?;
                Ok(None)
            }
            Opcode::Pong => Ok(None),
            Opcode::Close => {
                let (code, reason) = close_of(&frame.payload)?;
                if !self.close_sent {
                    // The answer echoes the code, as RFC 6455 (5.5.1) says.
                    let echo = code.map(u16::to_be_bytes).unwrap_or_default();
                    let echo = if code.is_some() { &echo[..] } else { &[] };
                    let _ = self.send_frame(Opcode::Close, echo);
                    self.close_sent = true;
                }
                Ok(Some(Message::Close { code, reason }))
            }
            Opcode::Text | Opcode::Binary => {
                if self.partial.is_some() {
                    return Err(WsError::Protocol(
                        "a message began before the last one ended".to_owned(),
                    ));
                }
                if frame.fin {
                    return message_of(frame.opcode, frame.payload).map(Some);
                }
                self.partial = Some((frame.opcode, frame.payload));
                Ok(None)
            }
            Opcode::Continuation => {
                let Some((opcode, mut data)) = self.partial.take() else {
                    return Err(WsError::Protocol(
                        "a further part with no message".to_owned(),
                    ));
                };
                if data.len() + frame.payload.len() > MAX_MESSAGE_BYTES {
                    return Err(WsError::TooLarge);
                }
                data.extend_from_slice(&frame.payload);
                if frame.fin {
                    return message_of(opcode, data).map(Some);
                }
                self.partial = Some((opcode, data));
                Ok(None)
            }
        }
    }

    /// Writes one masked frame.
    fn send_frame(&mut self, opcode: Opcode, payload: &[u8]) -> Result<(), WsError> {
        let mut key = [0_u8; 4];
        getrandom::fill(&mut key).map_err(|error| WsError::Network(error.to_string()))?;
        let frame = encode_frame(opcode, payload, Some(key));
        self.transport
            .write_all(&frame)
            .and_then(|()| self.transport.flush())
            .map_err(|error| WsError::Network(error.to_string()))
    }

    /// Sends the text message `text`.
    ///
    /// # Errors
    ///
    /// The message is above [`MAX_MESSAGE_BYTES`], the connection broke, or the client closed
    /// it already.
    pub(super) fn send_text(&mut self, text: &str) -> Result<(), WsError> {
        if self.close_sent {
            return Err(WsError::Network("the connection is closing".to_owned()));
        }
        if text.len() > MAX_MESSAGE_BYTES {
            return Err(WsError::TooLarge);
        }
        self.send_frame(Opcode::Text, text.as_bytes())
    }

    /// Closes the connection with `code` and `reason`, which the server answers with its own
    /// close frame.
    ///
    /// # Errors
    ///
    /// The connection broke.
    pub(super) fn close(&mut self, code: u16, reason: &str) -> Result<(), WsError> {
        if self.close_sent {
            return Ok(());
        }
        let mut payload = code.to_be_bytes().to_vec();
        // A close frame's payload holds at most 125 bytes.
        payload.extend(reason.bytes().take(123));
        self.close_sent = true;
        self.send_frame(Opcode::Close, &payload)
    }
}

/// The message of `opcode` whose payload is `payload`.
fn message_of(opcode: Opcode, payload: Vec<u8>) -> Result<Message, WsError> {
    match opcode {
        Opcode::Text => String::from_utf8(payload)
            .map(Message::Text)
            .map_err(|_| WsError::Protocol("a text message is not UTF-8".to_owned())),
        _ => Ok(Message::Binary(payload)),
    }
}

#[cfg(test)]
pub(in crate::host::desktop) mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::thread;
    use std::time::Duration;

    use super::{
        Address, MAX_MESSAGE_BYTES, Message, Opcode, WsError, accept_of, close_of, connect,
        decode_frame, encode_frame,
    };

    /// The server's side of the opening handshake on `stream`: reads the request up to its
    /// empty line, answers 101 with the accept of its key, and gives the request's head.
    pub(in crate::host::desktop) fn accept_handshake(stream: &mut TcpStream) -> String {
        let head = read_request_head(stream);
        let key = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("sec-websocket-key")
                    .then(|| value.trim().to_owned())
            })
            .expect("the request has a key");
        let answer = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Accept: {}\r\n\r\n",
            accept_of(&key)
        );
        stream.write_all(answer.as_bytes()).expect("answer");
        head
    }

    /// The request's head on `stream`, up to its empty line.
    pub(in crate::host::desktop) fn read_request_head(stream: &mut TcpStream) -> String {
        let mut head = Vec::new();
        let mut byte = [0_u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).expect("the request");
            head.push(byte[0]);
        }
        String::from_utf8(head).expect("text")
    }

    /// The server's reader of the client's frames on one connection.
    pub(in crate::host::desktop) struct ServerReader {
        inbox: Vec<u8>,
    }

    impl ServerReader {
        pub(in crate::host::desktop) fn new() -> Self {
            Self { inbox: Vec::new() }
        }

        /// The client's next frame on `stream`, none when the stream ended or its wait ended.
        pub(in crate::host::desktop) fn next(
            &mut self,
            stream: &mut TcpStream,
        ) -> Option<super::Frame> {
            loop {
                if let Some((frame, used)) =
                    decode_frame(&self.inbox, true, MAX_MESSAGE_BYTES).expect("a client frame")
                {
                    self.inbox.drain(..used);
                    return Some(frame);
                }
                let mut buffer = [0_u8; 4096];
                match stream.read(&mut buffer) {
                    Ok(0) | Err(_) => return None,
                    Ok(read) => self.inbox.extend_from_slice(&buffer[..read]),
                }
            }
        }
    }

    /// A server's text frame of `text`.
    pub(in crate::host::desktop) fn server_text(text: &str) -> Vec<u8> {
        encode_frame(Opcode::Text, text.as_bytes(), None)
    }

    #[test]
    fn frames_round_trip_with_each_length_field_and_mask() {
        for len in [0, 1, 125, 126, 0xFFFF, 0x1_0000] {
            let payload: Vec<u8> = (0..len).map(|at| (at % 251) as u8).collect();
            for mask in [None, Some([1, 2, 3, 4])] {
                let bytes = encode_frame(Opcode::Binary, &payload, mask);
                let (frame, used) = decode_frame(&bytes, mask.is_some(), usize::MAX)
                    .expect("a frame")
                    .expect("whole");
                assert_eq!(used, bytes.len(), "{len}");
                assert_eq!(frame.payload, payload, "{len}");
                assert!(frame.fin);
                // Each shorter prefix is a part of the frame.
                assert_eq!(
                    decode_frame(&bytes[..bytes.len() - 1], mask.is_some(), usize::MAX),
                    Ok(None)
                );
            }
        }
    }

    #[test]
    fn a_client_refuses_frames_that_break_the_protocol() {
        let masked = encode_frame(Opcode::Text, b"hi", Some([9, 9, 9, 9]));
        assert!(matches!(
            decode_frame(&masked, false, 100),
            Err(WsError::Protocol(_))
        ));
        let mut reserved = encode_frame(Opcode::Text, b"hi", None);
        reserved[0] |= 0x40;
        assert!(matches!(
            decode_frame(&reserved, false, 100),
            Err(WsError::Protocol(_))
        ));
        assert!(matches!(
            decode_frame(&[0x83, 0x00], false, 100),
            Err(WsError::Protocol(_))
        ));
        // A split ping.
        assert!(matches!(
            decode_frame(&[0x09, 0x00], false, 100),
            Err(WsError::Protocol(_))
        ));
        // A length of 5 in the 16-bit field.
        assert!(matches!(
            decode_frame(&[0x81, 126, 0, 5], false, 100),
            Err(WsError::Protocol(_))
        ));
        let long = encode_frame(Opcode::Text, &[b'a'; 200], None);
        assert_eq!(decode_frame(&long, false, 100), Err(WsError::TooLarge));
    }

    #[test]
    fn the_accept_and_the_close_payload_follow_the_rfc() {
        // The example of RFC 6455, 1.3.
        assert_eq!(
            accept_of("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
        assert_eq!(close_of(&[]), Ok((None, String::new())));
        assert_eq!(
            close_of(&[0x11, 0x33, b'n', b'o']),
            Ok((Some(4403), "no".to_owned()))
        );
        assert!(close_of(&[1]).is_err());
    }

    #[test]
    fn addresses_take_wss_anywhere_and_ws_only_on_this_computer() {
        let address = Address::parse("wss://f-office.org/api/files/x/ws?a=1").expect("wss");
        assert_eq!(
            (address.secure, address.port, address.target.as_str()),
            (true, 443, "/api/files/x/ws?a=1")
        );
        assert_eq!(
            Address::parse("ws://127.0.0.1:8080/ws")
                .expect("loopback")
                .port,
            8080
        );
        assert_eq!(
            Address::parse("ws://[::1]:9/")
                .expect("loopback v6")
                .bare_host(),
            "::1"
        );
        assert!(matches!(
            Address::parse("ws://f-office.org/ws"),
            Err(WsError::Address(_))
        ));
        assert!(matches!(
            Address::parse("https://f-office.org/ws"),
            Err(WsError::Address(_))
        ));
        assert!(matches!(
            Address::parse("wss://f office.org/ws"),
            Err(WsError::Address(_))
        ));
    }

    #[test]
    fn a_connection_sends_reads_answers_pings_and_closes() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("address").port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let head = accept_handshake(&mut stream);
            // The first message comes in the same packet as the answer.
            stream.write_all(&server_text("hello")).expect("hello");
            let mut reader = ServerReader::new();
            let first = reader.next(&mut stream).expect("the client's text");
            stream
                .write_all(&encode_frame(Opcode::Ping, b"p", None))
                .expect("ping");
            let pong = reader.next(&mut stream).expect("the pong");
            // A message in two parts.
            let mut parts = encode_frame(Opcode::Text, b"two ", None);
            parts[0] &= 0x7F;
            parts.extend(encode_frame(Opcode::Continuation, b"parts", None));
            stream.write_all(&parts).expect("parts");
            stream
                .write_all(&encode_frame(Opcode::Close, &[0x11, 0x33, b'r'], None))
                .expect("close");
            let echo = reader.next(&mut stream).expect("the close echo");
            (head, first, pong, echo)
        });
        let mut socket = connect(
            &format!("ws://127.0.0.1:{port}/api/files/h/ws"),
            &[("Authorization", "Bearer fo_sess_test")],
            Duration::from_millis(50),
        )
        .expect("connect");
        let mut messages = Vec::new();
        socket.send_text("mine").expect("send");
        while messages.len() < 3 {
            if let Some(message) = socket.read().expect("read") {
                messages.push(message);
            }
        }
        let (head, first, pong, echo) = server.join().expect("server");
        assert!(
            head.starts_with("GET /api/files/h/ws HTTP/1.1\r\n"),
            "{head}"
        );
        assert!(
            head.contains("Authorization: Bearer fo_sess_test\r\n"),
            "{head}"
        );
        assert_eq!(
            (first.opcode, first.payload),
            (Opcode::Text, b"mine".to_vec())
        );
        assert_eq!((pong.opcode, pong.payload), (Opcode::Pong, b"p".to_vec()));
        assert_eq!(
            (echo.opcode, echo.payload),
            (Opcode::Close, vec![0x11, 0x33])
        );
        assert_eq!(
            messages,
            vec![
                Message::Text("hello".to_owned()),
                Message::Text("two parts".to_owned()),
                Message::Close {
                    code: Some(4403),
                    reason: "r".to_owned()
                },
            ]
        );
    }

    #[test]
    fn a_refused_or_wrong_handshake_is_an_error() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("address").port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            read_request_head(&mut stream);
            stream
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                .expect("answer");
            let (mut stream, _) = listener.accept().expect("accept");
            read_request_head(&mut stream);
            stream
                .write_all(
                    b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\
                      Connection: Upgrade\r\nSec-WebSocket-Accept: wrong\r\n\r\n",
                )
                .expect("answer");
        });
        let url = format!("ws://127.0.0.1:{port}/ws");
        assert_eq!(
            connect(&url, &[], Duration::from_millis(50)).map(|_| ()),
            Err(WsError::Refused(403))
        );
        assert!(matches!(
            connect(&url, &[], Duration::from_millis(50)),
            Err(WsError::Protocol(_))
        ));
        server.join().expect("server");
    }
}
