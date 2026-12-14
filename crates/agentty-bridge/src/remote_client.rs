//! The desktop side of remote mode: this app working in another Agentty, through that Agentty's
//! remote-access server (`agentty-app/src/remote/server.rs`), the same way its web page does.
//!
//! Nothing here is trusted more than the page is: requests carry the page's `Origin`, the
//! `X-Agentty` header, JSON bodies and the session cookie the sign-in gave, and every check the
//! server makes still applies. Which addresses the password may be sent to is decided by the
//! caller (only devices of the same Tailscale account), not here.
//!
//! Blocking calls only: the app runs them on background threads.

use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read};
use std::time::Duration;

/// The port the remote-access page is served on, through Tailscale.
pub const DEFAULT_PORT: u16 = 8743;
/// How the desktop names itself, so the server lists it as this app and not as a browser.
const USER_AGENT_NAME: &str = "AgenttyDesktop";
/// No byte for this long on a live stream means it is gone: the server writes at least every 15 s.
const STREAM_READ_TIMEOUT: Duration = Duration::from_secs(40);
const CALL_TIMEOUT: Duration = Duration::from_secs(15);
/// Short, for asking many devices at once whether they run Agentty.
const PROBE_TIMEOUT: Duration = Duration::from_secs(4);
/// A file sent there may be large, over a slow link.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(180);
/// What the server takes: an image an agent reads (`/api/attach`), and a file into a workspace's
/// folder (`/api/workspace/file`), by size and, for a file, by its name's extension.
pub const IMAGE_MAX: u64 = 8 * 1024 * 1024;
pub const FILE_MAX: u64 = 25 * 1024 * 1024;
pub const FILE_TYPES: &[&str] = &[
    "pdf", "png", "jpg", "jpeg", "gif", "webp", "heic", "txt", "md", "csv", "json", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "rtf",
    "zip",
];
/// The longest file name it saves under, in characters.
const FILE_NAME_MAX: usize = 70;
/// A pull or a push there may take as long as its network does.
const GIT_TIMEOUT: Duration = Duration::from_secs(120);
/// Larger answers than this are not read (a chat answer is capped well below).
const MAX_BODY: u64 = 8 * 1024 * 1024;
/// The longest line of the live stream read.
const MAX_LINE: u64 = 32 * 1024 * 1024;

/// `https://machine.tailnet.ts.net:8743` from what the user typed or a QR code held: a scheme is
/// optional (https is assumed), a path or query is dropped, the default port is added. `None`
/// when it is not an address at all.
pub fn normalize_url(input: &str) -> Option<String> {
    let text = input.trim();
    if text.is_empty() || text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (scheme, rest) = match text.split_once("://") {
        Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
        None => ("https".to_string(), text),
    };
    if scheme != "https" && scheme != "http" {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !host.contains(']') || host.ends_with(']') => (host, Some(port.parse::<u16>().ok()?)),
        _ => (authority, None),
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '[' | ']' | ':');
    if host.is_empty() || !host.chars().all(valid) {
        return None;
    }
    let port = port.unwrap_or(if scheme == "https" { DEFAULT_PORT } else { 80 });
    Some(format!("{scheme}://{host}:{port}"))
}

/// The host of an address `normalize_url` made, without its port.
pub fn host_of(base: &str) -> &str {
    let rest = base.split_once("://").map_or(base, |(_, rest)| rest);
    rest.rsplit_once(':').map_or(rest, |(host, _)| host)
}

/// `name` as the server saves a file under: its last part, short enough, with its extension kept.
pub fn upload_name(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name).trim_start_matches('.');
    if name.chars().count() <= FILE_NAME_MAX {
        return name.to_string();
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if extension.chars().count() <= 8 => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    let room = FILE_NAME_MAX.saturating_sub(extension.chars().count());
    format!("{}{extension}", stem.chars().take(room).collect::<String>())
}

/// `value` as one value of a query string.
fn query_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// What went wrong talking to the server.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// No answer: the server is off, asleep, or not reachable from here.
    Network(String),
    /// Not signed in (or no longer).
    SignedOut,
    /// Refused before the password: another Tailscale account, or not this Agentty's address.
    Refused(String),
    /// Too many tries; the page is locked for this many seconds.
    Locked(u64),
    WrongPassword,
    /// The server has no web password set yet.
    NoPassword,
    /// Any other answer: its status and what it said.
    Status(u16, String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Network(what) => write!(f, "no answer: {what}"),
            Error::SignedOut => write!(f, "signed out"),
            Error::Refused(what) => write!(f, "refused: {what}"),
            Error::Locked(secs) => write!(f, "locked for {secs} s"),
            Error::WrongPassword => write!(f, "wrong password"),
            Error::NoPassword => write!(f, "no web password set"),
            Error::Status(status, what) => write!(f, "{status}: {what}"),
        }
    }
}

/// What `/api/me` says before signing in.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Me {
    #[serde(default)]
    pub signed_in: bool,
    #[serde(default)]
    pub locked_for: Option<u64>,
    /// A web password is set there.
    #[serde(default)]
    pub ready: bool,
    /// The address the server was reached at.
    #[serde(default)]
    pub target: String,
}

/// One server, and the session signed in to it.
pub struct Client {
    base: String,
    agent: ureq::Agent,
    user_agent: String,
    /// `name=value` of the session cookie, once signed in.
    cookie: std::sync::RwLock<Option<String>>,
}

impl Client {
    /// A client for `base` (as `normalize_url` gives it), signed in with `cookie` when one was kept.
    pub fn new(base: &str, cookie: Option<String>) -> Client {
        // The system as the server reads it from a user agent (`device_name`).
        let system = if cfg!(target_os = "macos") {
            "Macintosh; Mac OS X"
        } else if cfg!(windows) {
            "Windows"
        } else {
            "Linux"
        };
        let user_agent = format!("{USER_AGENT_NAME}/{} ({system})", env!("CARGO_PKG_VERSION"));
        let agent = crate::http::agent_builder().timeout(CALL_TIMEOUT).user_agent(&user_agent).redirects(0).build();
        Client { base: base.trim_end_matches('/').to_string(), agent, user_agent, cookie: std::sync::RwLock::new(cookie) }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// The session cookie (`name=value`), to keep for the next start.
    pub fn cookie(&self) -> Option<String> {
        self.cookie.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn get(&self, agent: &ureq::Agent, path: &str) -> ureq::Request {
        let mut request = agent.get(&format!("{}{path}", self.base));
        if let Some(cookie) = self.cookie() {
            request = request.set("Cookie", &cookie);
        }
        request
    }

    fn post(&self, path: &str) -> ureq::Request {
        let mut request = self
            .agent
            .post(&format!("{}{path}", self.base))
            .set("Origin", &self.base)
            .set("X-Agentty", "1")
            .set("Content-Type", "application/json");
        if let Some(cookie) = self.cookie() {
            request = request.set("Cookie", &cookie);
        }
        request
    }

    /// Whether this is an Agentty, and whether this session is still signed in there.
    pub fn me(&self) -> Result<Me, Error> {
        self.me_within(CALL_TIMEOUT)
    }

    /// `me` with a short wait, to ask many devices at once.
    pub fn probe(&self) -> Result<Me, Error> {
        self.me_within(PROBE_TIMEOUT)
    }

    fn me_within(&self, wait: Duration) -> Result<Me, Error> {
        let value = answer(self.get(&self.agent, "/api/me").timeout(wait).call())?;
        // An answer that isn't the page's is no Agentty.
        if value.get("signedIn").is_none() {
            return Err(Error::Status(200, "not an Agentty".into()));
        }
        serde_json::from_value(value).map_err(|_| Error::Status(200, "not an Agentty".into()))
    }

    /// Signs in with the web password; the session it gives is kept in this client.
    pub fn login(&self, password: &str) -> Result<(), Error> {
        let result = self.post("/api/login").send_string(&json!({ "password": password }).to_string());
        match result {
            Ok(response) => {
                let cookie = response.header("set-cookie").and_then(|c| c.split(';').next()).map(str::to_string);
                let Some(cookie) = cookie.filter(|c| c.contains('=')) else {
                    return Err(Error::Status(200, "no session".into()));
                };
                *self.cookie.write().unwrap_or_else(|e| e.into_inner()) = Some(cookie);
                Ok(())
            }
            Err(ureq::Error::Status(status, response)) => {
                let body: Value = response.into_json().unwrap_or(Value::Null);
                let error = body["error"].as_str().unwrap_or_default();
                Err(match (status, error) {
                    (429, _) => Error::Locked(body["lockedFor"].as_u64().unwrap_or(60)),
                    (401, "wrong password") => Error::WrongPassword,
                    (409, _) => Error::NoPassword,
                    (403 | 421, _) => Error::Refused(error.to_string()),
                    _ => Error::Status(status, error.to_string()),
                })
            }
            Err(err) => Err(Error::Network(err.to_string())),
        }
    }

    /// Signs this session out there, and forgets it here.
    pub fn logout(&self) {
        let _ = self.post("/api/logout").send_string("{}");
        *self.cookie.write().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Sends one thing typed or asked in a terminal (see `Input`).
    pub fn input(&self, input: &Input) -> Result<(), Error> {
        answer(self.post("/api/input").send_string(&input.body().to_string())).map(|_| ())
    }

    /// A workspace action: `{"workspace": id, "action": "wake" | "sleep" | "new" | "close", ...}`.
    pub fn workspace(&self, body: &Value) -> Result<Value, Error> {
        answer(self.post("/api/workspace").send_string(&body.to_string()))
    }

    /// Sends an image (PNG, JPEG, GIF or WebP, by its bytes) for the agent in `pane` to read, and
    /// gives the path it was saved at there.
    pub fn attach(&self, pane: u64, bytes: &[u8]) -> Result<String, Error> {
        // Raw bytes: the JSON content type is what the server's same-origin check asks for.
        let value = answer(self.post(&format!("/api/attach?pane={pane}")).timeout(UPLOAD_TIMEOUT).send_bytes(bytes))?;
        value["path"].as_str().map(str::to_string).ok_or_else(|| Error::Status(200, "no path".into()))
    }

    /// Sends a file into a workspace's folder there, and gives its path inside that folder.
    pub fn workspace_file(&self, workspace: u64, name: &str, bytes: &[u8]) -> Result<String, Error> {
        let path = format!("/api/workspace/file?workspace={workspace}&name={}", query_value(&upload_name(name)));
        let value = answer(self.post(&path).timeout(UPLOAD_TIMEOUT).send_bytes(bytes))?;
        value["path"].as_str().map(str::to_string).ok_or_else(|| Error::Status(200, "no path".into()))
    }

    /// The repository a terminal there works in, as its branch menu shows it.
    pub fn git(&self, pane: u64) -> Result<GitState, Error> {
        let value = answer(self.get(&self.agent, &format!("/api/git?pane={pane}")).call())?;
        serde_json::from_value(value).map_err(|_| Error::Status(200, "not understood".into()))
    }

    /// `{"pane": id, "action": "pull" | "push" | "checkout" | "create", "name": branch, "remote": bool}`
    /// in that repository. A refusal of git's is an answer (`ok: false`), not an error.
    pub fn git_action(&self, body: &Value) -> Result<GitAnswer, Error> {
        let value = answer(self.post("/api/git").timeout(GIT_TIMEOUT).send_string(&body.to_string()))?;
        serde_json::from_value(value).map_err(|_| Error::Status(200, "not understood".into()))
    }

    /// The conversation of a chat pane; `None` when it is still the one `rev` named.
    pub fn chat(&self, pane: u64, rev: Option<&str>) -> Result<Option<Value>, Error> {
        let mut path = format!("/api/chat?pane={pane}");
        if let Some(rev) = rev {
            path.push_str("&rev=");
            path.push_str(&rev.chars().filter(char::is_ascii_hexdigit).collect::<String>());
        }
        match self.get(&self.agent, &path).call() {
            Ok(response) if response.status() == 304 => Ok(None),
            result => answer(result).map(Some),
        }
    }

    /// Follows the live stream (`pane`: also that terminal's screen) until `on_event` returns
    /// false, the server ends it, it breaks, or the `Closer` handed to `on_open` closes it (from
    /// any thread: the server counts open streams, so one no longer looked at is closed at once
    /// rather than at its next event). Blocks.
    pub fn events(&self, pane: Option<u64>, on_open: impl FnOnce(Closer), mut on_event: impl FnMut(Event) -> bool) -> Result<(), Error> {
        let path = match pane {
            Some(pane) => format!("/api/events?pane={pane}"),
            None => "/api/events".to_string(),
        };
        let (closer, body) = stream::open(&self.base, &path, self.cookie().as_deref(), &self.user_agent)?;
        on_open(closer);
        let mut reader = BufReader::new(body);
        let mut parser = SseParser::default();
        let mut line = String::new();
        loop {
            line.clear();
            // One event is one line of JSON, a full screen at most: anything far longer is not
            // read into memory.
            match (&mut reader).take(MAX_LINE).read_line(&mut line) {
                Ok(0) => return Ok(()),
                Ok(_) if !line.ends_with('\n') && line.len() as u64 >= MAX_LINE => {
                    return Err(Error::Network("an event too long".into()));
                }
                Ok(_) => {}
                Err(err) => return Err(Error::Network(err.to_string())),
            }
            if let Some(event) = parser.line(line.trim_end_matches(['\r', '\n'])) {
                if event.name == "signedout" {
                    return Err(Error::SignedOut);
                }
                if !on_event(event) {
                    return Ok(());
                }
            }
        }
    }
}

/// Closes a live stream from another thread: its read returns at once.
#[derive(Clone)]
pub struct Closer(std::sync::Arc<std::net::TcpStream>);

impl Closer {
    pub fn close(&self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

/// The live stream on a socket of its own, so it can be closed (`Closer`): plain HTTP/1.1, over
/// TLS for https, the body read through chunked encoding when the proxy (Tailscale) uses it.
mod stream {
    use super::{Closer, Error, CALL_TIMEOUT, STREAM_READ_TIMEOUT};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    use std::sync::Arc;

    pub fn open(base: &str, path: &str, cookie: Option<&str>, user_agent: &str) -> Result<(Closer, Box<dyn Read + Send>), Error> {
        let (scheme, authority) = base.split_once("://").ok_or_else(|| Error::Network("bad address".into()))?;
        let host = super::host_of(base).to_string();
        let addrs: Vec<_> = authority.to_socket_addrs().map_err(|err| Error::Network(err.to_string()))?.collect();
        let tcp = addrs
            .iter()
            .find_map(|addr| TcpStream::connect_timeout(addr, CALL_TIMEOUT).ok())
            .ok_or_else(|| Error::Network(format!("can't reach {authority}")))?;
        let _ = tcp.set_nodelay(true);
        tcp.set_read_timeout(Some(STREAM_READ_TIMEOUT)).map_err(|err| Error::Network(err.to_string()))?;
        tcp.set_write_timeout(Some(CALL_TIMEOUT)).map_err(|err| Error::Network(err.to_string()))?;
        let closer = Closer(Arc::new(tcp.try_clone().map_err(|err| Error::Network(err.to_string()))?));
        let mut head = format!(
            "GET {path} HTTP/1.1\r\nHost: {authority}\r\nUser-Agent: {user_agent}\r\nAccept: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n"
        );
        if let Some(cookie) = cookie {
            head.push_str(&format!("Cookie: {cookie}\r\n"));
        }
        head.push_str("\r\n");
        let mut io: Box<dyn ReadWrite> = if scheme == "https" {
            let name = rustls::pki_types::ServerName::try_from(host).map_err(|_| Error::Network("bad host name".into()))?;
            let conn = rustls::ClientConnection::new(crate::http::tls_config(), name).map_err(|err| Error::Network(err.to_string()))?;
            Box::new(rustls::StreamOwned::new(conn, tcp))
        } else {
            Box::new(tcp)
        };
        io.write_all(head.as_bytes()).map_err(|err| Error::Network(err.to_string()))?;
        io.flush().map_err(|err| Error::Network(err.to_string()))?;
        let mut reader = BufReader::new(io);
        let mut line = String::new();
        reader.read_line(&mut line).map_err(|err| Error::Network(err.to_string()))?;
        let status: u16 = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or_else(|| Error::Network("no answer".into()))?;
        let mut chunked = false;
        loop {
            line.clear();
            if reader.read_line(&mut line).map_err(|err| Error::Network(err.to_string()))? == 0 {
                break;
            }
            let header = line.trim_end();
            if header.is_empty() {
                break;
            }
            if let Some((name, value)) = header.split_once(':') {
                if name.eq_ignore_ascii_case("transfer-encoding") && value.to_ascii_lowercase().contains("chunked") {
                    chunked = true;
                }
            }
        }
        match status {
            200 => {}
            401 => return Err(Error::SignedOut),
            403 | 421 => return Err(Error::Refused(status.to_string())),
            other => return Err(Error::Status(other, String::new())),
        }
        let body: Box<dyn Read + Send> = if chunked { Box::new(Chunked { inner: reader, left: 0, done: false }) } else { Box::new(reader) };
        Ok((closer, body))
    }

    trait ReadWrite: Read + Write + Send {}
    impl<T: Read + Write + Send> ReadWrite for T {}

    /// `Transfer-Encoding: chunked`, undone.
    pub struct Chunked<R> {
        pub inner: R,
        pub left: usize,
        pub done: bool,
    }

    impl<R: BufRead> Read for Chunked<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.done {
                return Ok(0);
            }
            if self.left == 0 {
                let mut size = String::new();
                // The line break that ends the previous chunk comes first.
                while size.trim().is_empty() {
                    size.clear();
                    if self.inner.read_line(&mut size)? == 0 {
                        self.done = true;
                        return Ok(0);
                    }
                }
                let size = size.trim().split(';').next().unwrap_or("");
                self.left = usize::from_str_radix(size, 16).map_err(|_| std::io::Error::other("bad chunk"))?;
                if self.left == 0 {
                    self.done = true;
                    return Ok(0);
                }
            }
            let want = buf.len().min(self.left);
            let read = self.inner.read(&mut buf[..want])?;
            if read == 0 {
                self.done = true;
            }
            self.left -= read;
            Ok(read)
        }
    }
}

fn error_of(err: ureq::Error) -> Error {
    match err {
        ureq::Error::Status(401, _) => Error::SignedOut,
        ureq::Error::Status(status @ (403 | 421), response) => {
            Error::Refused(response.into_string().unwrap_or_default().chars().take(200).collect::<String>().trim().to_string())
                .or_status(status)
        }
        ureq::Error::Status(status, response) => {
            let body: Value = response.into_json().unwrap_or(Value::Null);
            Error::Status(status, body["error"].as_str().unwrap_or_default().to_string())
        }
        ureq::Error::Transport(transport) => Error::Network(transport.to_string()),
    }
}

impl Error {
    fn or_status(self, status: u16) -> Error {
        match self {
            Error::Refused(text) if text.is_empty() => Error::Refused(status.to_string()),
            other => other,
        }
    }
}

/// A JSON answer, or what went wrong.
fn answer(result: Result<ureq::Response, ureq::Error>) -> Result<Value, Error> {
    match result {
        Ok(response) => {
            use std::io::Read;
            let mut text = String::new();
            response.into_reader().take(MAX_BODY).read_to_string(&mut text).map_err(|err| Error::Network(err.to_string()))?;
            if text.trim().is_empty() {
                return Ok(Value::Null);
            }
            serde_json::from_str(&text).map_err(|_| Error::Status(200, "not JSON".into()))
        }
        Err(err) => Err(error_of(err)),
    }
}

/// One thing sent to a terminal there.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// A named key (`enter`, `up`, `f5`, …) or one printable character, with modifiers.
    Key {
        pane: u64,
        key: String,
        ctrl: bool,
        alt: bool,
        shift: bool,
    },
    /// Text typed as it is.
    Text {
        pane: u64,
        text: String,
    },
    /// A prompt: the text, then Enter, the way the agent takes a prompt.
    Prompt {
        pane: u64,
        text: String,
    },
    /// A message to a chat's lead.
    Chat {
        pane: u64,
        text: String,
    },
    Resize {
        pane: u64,
        cols: u16,
        rows: u16,
    },
    /// Lines up (positive) or down.
    Scroll {
        pane: u64,
        lines: i32,
    },
    /// Option `n` (1-based) of what the agent asks.
    Choice {
        pane: u64,
        option: usize,
    },
    Stop {
        pane: u64,
    },
}

impl Input {
    fn body(&self) -> Value {
        match self {
            Input::Key { pane, key, ctrl, alt, shift } => {
                json!({ "pane": pane, "kind": "key", "key": key, "ctrl": ctrl, "alt": alt, "shift": shift })
            }
            Input::Text { pane, text } => json!({ "pane": pane, "kind": "text", "text": text }),
            Input::Prompt { pane, text } => json!({ "pane": pane, "kind": "prompt", "text": text }),
            Input::Chat { pane, text } => json!({ "pane": pane, "kind": "chat", "text": text }),
            Input::Resize { pane, cols, rows } => json!({ "pane": pane, "kind": "resize", "cols": cols, "rows": rows }),
            Input::Scroll { pane, lines } => json!({ "pane": pane, "kind": "scroll", "lines": lines }),
            Input::Choice { pane, option } => json!({ "pane": pane, "kind": "choice", "key": option.to_string() }),
            Input::Stop { pane } => json!({ "pane": pane, "kind": "stop" }),
        }
    }
}

/// The sizes the server takes for a terminal.
pub const COLS: std::ops::RangeInclusive<u16> = 20..=400;
pub const ROWS: std::ops::RangeInclusive<u16> = 5..=200;

/// One server-sent event.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub name: String,
    pub data: String,
}

/// Reads `text/event-stream` line by line.
#[derive(Debug, Default)]
pub struct SseParser {
    name: String,
    data: String,
}

impl SseParser {
    /// Takes one line (without its line break); an event once a blank line ends it.
    pub fn line(&mut self, line: &str) -> Option<Event> {
        if line.is_empty() {
            if self.data.is_empty() {
                self.name.clear();
                return None;
            }
            let name = if self.name.is_empty() { "message".to_string() } else { std::mem::take(&mut self.name) };
            let mut data = std::mem::take(&mut self.data);
            if data.ends_with('\n') {
                data.pop();
            }
            return Some(Event { name, data });
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = line.split_once(':').map_or((line, ""), |(f, v)| (f, v.strip_prefix(' ').unwrap_or(v)));
        match field {
            "event" => self.name = value.to_string(),
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
            }
            _ => {}
        }
        None
    }
}

// ---------------------------------------------------------------------------------------------
// What the server lists
// ---------------------------------------------------------------------------------------------

/// The `sessions` event: workspaces in the sidebar's order, their terminals, and what it allows.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Overview {
    #[serde(default)]
    pub workspaces: Vec<Workspace>,
    #[serde(default)]
    pub sessions: Vec<Session>,
    #[serde(default)]
    pub windows: Vec<Window>,
    /// How many live streams this sign-in may hold; a server from before it said gives four.
    #[serde(default)]
    pub streams: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Workspace {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub group_color: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    /// The note its owner keeps on it (an Agentty from before notes sends none).
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub sleeping: bool,
    #[serde(default)]
    pub active_tab: usize,
    #[serde(default)]
    pub tabs: Vec<Tab>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Tab {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub active_pane: u64,
    #[serde(default)]
    pub panes: Vec<u64>,
    /// How the panes are split; a server from before it told lists them only.
    #[serde(default)]
    pub layout: Option<Layout>,
    #[serde(default)]
    pub chat: Option<ChatTab>,
}

/// A tab's split: a pane, or panes and splits side by side (or stacked, `down`), each with its
/// share of the room.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Layout {
    Pane(u64),
    Split {
        #[serde(default)]
        down: bool,
        #[serde(default)]
        sizes: Vec<f32>,
        children: Vec<Layout>,
    },
}

impl Layout {
    /// This layout with only the panes of `shown`: a split left with one part becomes that part.
    pub fn only(&self, shown: &[u64]) -> Option<Layout> {
        match self {
            Layout::Pane(pane) => shown.contains(pane).then(|| self.clone()),
            Layout::Split { down, sizes, children } => {
                let mut kept = Vec::new();
                let mut kept_sizes = Vec::new();
                for (index, child) in children.iter().enumerate() {
                    if let Some(child) = child.only(shown) {
                        kept.push(child);
                        kept_sizes.push(sizes.get(index).copied().filter(|s| s.is_finite() && *s > 0.).unwrap_or(1.));
                    }
                }
                match kept.len() {
                    0 => None,
                    1 => kept.pop(),
                    _ => Some(Layout::Split { down: *down, sizes: kept_sizes, children: kept }),
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ChatTab {
    pub lead: u64,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Session {
    pub pane: u64,
    #[serde(default)]
    pub workspace_id: u64,
    #[serde(default)]
    pub tab: usize,
    #[serde(default)]
    pub title: String,
    /// claude, codex, gemini, shell, …
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub status: String,
    /// `#rrggbb`.
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub needs_user: bool,
    #[serde(default)]
    pub working: bool,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub asks: Option<String>,
    /// The branch it works on, whether changes wait to be committed, and commits not pushed yet.
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub dirty: bool,
    #[serde(default)]
    pub ahead: Option<u32>,
    #[serde(default, rename = "chatCapable")]
    pub chat_capable: bool,
    #[serde(default, rename = "chatView")]
    pub chat_view: bool,
}

/// A repository there, as the branch menu shows it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct GitState {
    /// The terminal is in a repository at all.
    pub repo: bool,
    pub branch: Option<String>,
    /// The branch is on the remote.
    pub upstream: bool,
    pub ahead: u32,
    pub behind: u32,
    pub dirty: bool,
    pub branches: Vec<GitBranch>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct GitBranch {
    pub name: String,
    pub remote: bool,
    pub current: bool,
}

/// What a pull, push or switch there came to.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct GitAnswer {
    pub ok: bool,
    /// What git said, when it refused.
    pub error: Option<String>,
    /// A pull refused because the branch and its upstream went different ways.
    pub diverged: bool,
    pub pulled: Option<GitPulled>,
    /// The repository afterwards.
    pub state: Option<GitState>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct GitPulled {
    pub commits: usize,
    pub added: usize,
    pub modified: usize,
    pub deleted: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Window {
    pub slot: usize,
    #[serde(default)]
    pub account: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// A terminal's screen
// ---------------------------------------------------------------------------------------------

/// A stretch of cells in one style, as the server sends it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Deserialize)]
pub struct Run {
    pub t: String,
    #[serde(default)]
    pub f: Option<u32>,
    #[serde(default)]
    pub b: Option<u32>,
    #[serde(default)]
    pub s: u8,
}

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const UNDERLINE: u8 = 4;
pub const STRIKE: u8 = 8;
pub const DIM: u8 = 16;
pub const WIDE: u8 = 32;

/// A terminal there, kept up to date from its `screen` events.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Screen {
    pub cols: u16,
    pub rows: u16,
    /// How many of `lines` are scrollback, above the screen's `rows`.
    pub history: usize,
    pub program_scrolls: bool,
    /// Column and row on the screen (not counting `history`).
    pub cursor: Option<(u16, u16)>,
    pub fg: u32,
    pub bg: u32,
    pub lines: Vec<Vec<Run>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScreenUpdate {
    #[serde(default)]
    full: bool,
    #[serde(default)]
    shift: usize,
    #[serde(default)]
    len: Option<usize>,
    cols: u16,
    rows: u16,
    #[serde(default)]
    history: usize,
    #[serde(default)]
    program_scrolls: bool,
    #[serde(default)]
    cursor: Option<(u16, u16)>,
    #[serde(default)]
    fg: u32,
    #[serde(default)]
    bg: u32,
    #[serde(default)]
    lines: Vec<(usize, Vec<Run>)>,
}

/// Lines kept at most, whatever an update says: the server sends 1000 of scrollback.
const MAX_LINES: usize = 1000 + 200;

impl Screen {
    /// Applies one `screen` event (as `remote/snapshot.rs::screen_update` makes them). Returns the
    /// pane it was for, or `None` when it could not be read.
    pub fn apply(&mut self, data: &str) -> Option<u64> {
        let value: Value = serde_json::from_str(data).ok()?;
        let pane = value["pane"].as_u64()?;
        let update: ScreenUpdate = serde_json::from_value(value).ok()?;
        if update.full || self.cols != update.cols {
            self.lines.clear();
        } else if update.shift > 0 {
            let shift = update.shift.min(self.lines.len());
            self.lines.drain(..shift);
        }
        let len = update.len.unwrap_or(update.rows as usize).min(MAX_LINES);
        self.lines.resize_with(len, Vec::new);
        for (index, runs) in update.lines {
            if let Some(line) = self.lines.get_mut(index) {
                *line = runs;
            }
        }
        self.cols = update.cols;
        self.rows = update.rows;
        self.history = update.history.min(self.lines.len());
        self.program_scrolls = update.program_scrolls;
        self.cursor = update.cursor;
        self.fg = update.fg;
        self.bg = update.bg;
        Some(pane)
    }

    /// The index in `lines` of the cursor's row, when it shows.
    pub fn cursor_line(&self) -> Option<(u16, usize)> {
        let (col, row) = self.cursor?;
        let first = self.lines.len().saturating_sub(self.rows as usize);
        Some((col, first + row as usize))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_sent_under_a_name_the_server_takes() {
        assert_eq!(upload_name("/Users/someone/Desktop/shot 1.png"), "shot 1.png");
        assert_eq!(upload_name(".hidden.txt"), "hidden.txt", "no hidden name");
        let long = format!("{}.pdf", "가".repeat(100));
        let sent = upload_name(&long);
        assert_eq!(sent.chars().count(), 70);
        assert!(sent.ends_with(".pdf"), "the extension says what it is");
        assert_eq!(query_value("보고서 1.pdf"), "%EB%B3%B4%EA%B3%A0%EC%84%9C%201.pdf");
        assert_eq!(query_value("a&b=c#d.txt"), "a%26b%3Dc%23d.txt");
    }

    #[test]
    fn a_layout_keeps_only_what_is_shown() {
        let layout: Layout =
            serde_json::from_str(r#"{"down":false,"sizes":[0.5,0.5],"children":[1,{"down":true,"sizes":[0.3,0.7],"children":[2,3]}]}"#)
                .unwrap();
        assert_eq!(layout.only(&[1, 2, 3]), Some(layout.clone()));
        // The stacked half loses a pane and becomes the other one; the shares that remain stay.
        assert_eq!(
            layout.only(&[1, 3]),
            Some(Layout::Split { down: false, sizes: vec![0.5, 0.5], children: vec![Layout::Pane(1), Layout::Pane(3)] })
        );
        assert_eq!(layout.only(&[2]), Some(Layout::Pane(2)));
        assert_eq!(layout.only(&[9]), None);
        // An overview without one (an older server) still reads.
        let tab: Tab = serde_json::from_str(r#"{"title":"t","panes":[1]}"#).unwrap();
        assert_eq!(tab.layout, None);
    }

    #[test]
    fn addresses_are_made_whole() {
        assert_eq!(normalize_url("mac.tail1234.ts.net").as_deref(), Some("https://mac.tail1234.ts.net:8743"));
        assert_eq!(normalize_url(" https://Mac.tail1234.ts.net:8743/ ").as_deref(), Some("https://mac.tail1234.ts.net:8743"));
        assert_eq!(normalize_url("https://mac.tail1234.ts.net:8743/#pane=3").as_deref(), Some("https://mac.tail1234.ts.net:8743"));
        assert_eq!(normalize_url("http://127.0.0.1:5000/x").as_deref(), Some("http://127.0.0.1:5000"));
        assert_eq!(normalize_url("ftp://x"), None);
        assert_eq!(normalize_url("https://user@evil.example"), None);
        assert_eq!(normalize_url("a b"), None);
        assert_eq!(normalize_url("https://mac:99999"), None);
        assert_eq!(host_of("https://mac.tail1234.ts.net:8743"), "mac.tail1234.ts.net");
    }

    #[test]
    fn events_are_read_from_the_stream() {
        let mut parser = SseParser::default();
        let lines = [": ping", "", "event: sessions", "data: {\"a\":1}", "", "event: screen", "data: x", "data: y", ""];
        let events: Vec<Event> = lines.iter().filter_map(|l| parser.line(l)).collect();
        assert_eq!(
            events,
            vec![Event { name: "sessions".into(), data: "{\"a\":1}".into() }, Event { name: "screen".into(), data: "x\ny".into() }]
        );
    }

    fn update(full: bool, shift: usize, len: usize, lines: &[(usize, &str)]) -> String {
        let lines: Vec<Value> = lines.iter().map(|(i, t)| json!([i, [{ "t": t }]])).collect();
        json!({ "pane": 3, "full": full, "shift": shift, "len": len, "cols": 10, "rows": 2, "history": len.saturating_sub(2),
                "programScrolls": false, "cursor": [1, 1], "fg": 1, "bg": 2, "lines": lines })
        .to_string()
    }

    fn texts(screen: &Screen) -> Vec<String> {
        screen.lines.iter().map(|l| l.iter().map(|r| r.t.as_str()).collect()).collect()
    }

    #[test]
    fn screens_follow_their_updates() {
        let mut screen = Screen::default();
        assert_eq!(screen.apply(&update(true, 0, 3, &[(0, "a"), (1, "b"), (2, "c")])), Some(3));
        assert_eq!(texts(&screen), ["a", "b", "c"]);
        screen.apply(&update(false, 0, 3, &[(1, "B")]));
        assert_eq!(texts(&screen), ["a", "B", "c"]);
        // Two lines left the top, two came in below.
        screen.apply(&update(false, 2, 3, &[(1, "d"), (2, "e")]));
        assert_eq!(texts(&screen), ["c", "d", "e"]);
        assert_eq!(screen.cursor_line(), Some((1, 2)));
        assert_eq!(screen.history, 1);
        // A new width starts over.
        screen.apply(&update(true, 0, 1, &[(0, "z")]));
        assert_eq!(texts(&screen), ["z"]);
        assert_eq!(screen.apply("not json"), None);
    }

    /// The live stream's own HTTP over TLS against a real Agentty through Tailscale: without a
    /// sign-in it must be refused as signed out, not fail as a connection.
    /// `AGENTTY_REMOTE_TEST_URL=https://<machine>.<tailnet>.ts.net cargo test -p agentty-bridge -- --ignored stream_over_tls`
    #[test]
    #[ignore]
    fn stream_over_tls_is_refused_without_a_sign_in() {
        let Ok(url) = std::env::var("AGENTTY_REMOTE_TEST_URL") else { return };
        let base = normalize_url(&url).expect("an address");
        let client = Client::new(&base, None);
        assert!(!client.me().expect("an Agentty answers").signed_in);
        assert_eq!(client.events(None, |_| {}, |_| true), Err(Error::SignedOut));
    }

    #[test]
    fn chunked_bodies_are_undone() {
        use std::io::Read;
        let raw = b"6\r\nevent:\r\n3\r\n x\n\r\n0\r\n\r\n";
        let mut body = String::new();
        stream::Chunked { inner: std::io::BufReader::new(&raw[..]), left: 0, done: false }.read_to_string(&mut body).unwrap();
        assert_eq!(body, "event: x\n");
    }

    #[test]
    fn inputs_are_what_the_server_reads() {
        assert_eq!(
            Input::Key { pane: 1, key: "c".into(), ctrl: true, alt: false, shift: false }.body(),
            json!({ "pane": 1, "kind": "key", "key": "c", "ctrl": true, "alt": false, "shift": false })
        );
        assert_eq!(Input::Choice { pane: 1, option: 2 }.body(), json!({ "pane": 1, "kind": "choice", "key": "2" }));
        assert_eq!(Input::Resize { pane: 1, cols: 80, rows: 24 }.body()["kind"], "resize");
    }
}
