//! One request to this chat's gxserver, as this chat: HTTP/1.1 over a loopback connection of its
//! own, with the session's token.
//!
//! CDXC:Connectors 2026-12-28 WHY:
//! A client of its own instead of `ureq`: the address is always this computer's gxserver over plain HTTP, and TLS, proxies and decompression would be paid in memory by every open chat. It keeps the rules of the CLI's client: the token goes only to a listener of this account, a gxserver still starting is waited out, and a request is marked so a repeat joins the first run. It never reads a proxy from the environment.
//! SEE-ALSO: server/src/ghostex_cli/rpc.rs.

use std::fmt;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use ghostex_gx_protocol::{server_starting_retry_after_value, GXSERVER_PRODUCT};
use ghostex_paths::{loopback_connect, loopback_owner};
use serde_json::{json, Value};

pub const PROTOCOL_VERSION: u64 = 1;
const PROTOCOL_HEADER: &str = "x-gxserver-protocol-version";
/// The call gxserver ends with its caller, so it is never marked for joining.
const CALL_WITH_CALLER: &str = "/api/callGhostexTool";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a tool call waits for a gxserver that isn't listening: a restart takes a few seconds.
const RESTART_WAIT: Duration = Duration::from_secs(15);
const RESTART_POLL: Duration = Duration::from_millis(250);
const RESTART_POLL_LONGEST: Duration = Duration::from_secs(2);

/// Why a request has no result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// gxserver answered no: Connectors is off, the session is gone, the call isn't allowed.
    Refused(String),
    /// Nothing answered: gxserver is restarting or stopped, or took too long.
    Unreachable(String),
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CallError::Refused(message) | CallError::Unreachable(message) => f.write_str(message),
        }
    }
}

/// The chat this process serves and how it reaches gxserver.
pub struct Link {
    project_id: Option<String>,
    session_id: Option<String>,
    /// This computer's gxserver, `127.0.0.1` and its port; `None` outside a Ghostex session.
    server: Option<(String, u16)>,
    /// The session's own token, replaced when gxserver gave the session a new one.
    token: Mutex<String>,
}

fn read_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// The session an MCP server of Ghostex's runs in: `GHOSTEX_GLOBAL_SESSION_REF`
/// (`server:project:session`), else the zmx name in `GHOSTEX_SESSION_ID`
/// (`server-project-session`).
fn session_from_env() -> (Option<String>, Option<String>) {
    for (key, separator) in [
        ("GHOSTEX_GLOBAL_SESSION_REF", ':'),
        ("GHOSTEX_SESSION_ID", '-'),
    ] {
        if let Some(name) = read_env(key) {
            let parts: Vec<&str> = name.split(separator).collect();
            if parts.len() == 3 && !parts[1].is_empty() && !parts[2].is_empty() {
                return (Some(parts[1].to_string()), Some(parts[2].to_string()));
            }
        }
    }
    (None, None)
}

/// The host and port of a plain `http://` address on this computer, `None` for any other: the
/// token never leaves it.
fn server_of(base_url: &str) -> Option<(String, u16)> {
    let rest = base_url.strip_prefix("http://")?;
    let (host, port) = rest.split('/').next()?.rsplit_once(':')?;
    loopback_owner::is_loopback_host(host).then_some((host.to_string(), port.parse().ok()?))
}

impl Link {
    /// This chat's link, from the variables Ghostex starts a session with. Without the session's
    /// own token there is none: the owner's token file is never read here, because it may do more
    /// than the chat may.
    pub fn from_env() -> Link {
        let (project_id, session_id) = session_from_env();
        let token = read_env("GHOSTEX_SESSION_TOKEN").filter(|token| token.starts_with("gxs_"));
        let base_url = read_env("GHOSTEX_GXSERVER_BASE_URL").filter(|_| token.is_some());
        Link {
            project_id,
            session_id,
            server: base_url.and_then(|url| server_of(&url)),
            token: Mutex::new(token.unwrap_or_default()),
        }
    }

    fn token(&self) -> String {
        let token = self.token.lock().unwrap_or_else(PoisonError::into_inner);
        token.clone()
    }

    /// Takes this session's present token after gxserver refused `refused`; `false` when there is no
    /// newer one. Another request refused at the same moment may have taken it already.
    ///
    /// CDXC:Connectors 2026-12-28 WHY:
    /// A session gets a new token when its terminal starts again, and its earlier one ends (security/session_tokens.rs). A Claude conversation that went to the background keeps running in Claude's own daemon while that happens, with this process and the ended token, and restarting the chat only attaches to it again. The CLI renews its token the same way (`present_session_token` in server/src/ghostex_cli/rpc.rs). Only the entry of the session named at the start is taken; the owner's token file is not read.
    fn renew_token(&self, refused: &str) -> bool {
        let (Some(project_id), Some(session_id)) = (&self.project_id, &self.session_id) else {
            return false;
        };
        // Held while the file is read, so an older read can't put an ended token back.
        let mut held = self.token.lock().unwrap_or_else(PoisonError::into_inner);
        // Beside the token file of the gxserver this chat belongs to; an agent may pass on only
        // the variables it was told to, so the folder is not looked up again.
        let saved: Value = read_env("GHOSTEX_GXSERVER_AUTH_TOKEN_FILE")
            .and_then(|file| {
                std::fs::read_to_string(Path::new(&file).with_file_name("security.json")).ok()
            })
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let mut tokens = saved["sessionTokens"].as_array().into_iter().flatten();
        let present = tokens
            .find(|entry| {
                entry["projectId"] == project_id.as_str()
                    && entry["sessionId"] == session_id.as_str()
            })
            .and_then(|entry| entry["token"].as_str())
            .filter(|token| token.starts_with("gxs_"));
        if let Some(token) = present {
            *held = token.to_string();
        }
        *held != refused
    }

    /// `path`'s `result` for `params`, which get this chat's project and session. For callers with
    /// retries of their own: a gxserver that isn't listening is an error at once.
    pub fn post(&self, path: &str, params: Value, timeout: Duration) -> Result<Value, CallError> {
        self.send(path, params, timeout, Duration::ZERO, &|| false)
    }

    /// [`Link::post`] for a tool call: waits out a gxserver restart before it sends anything.
    /// `cancelled` is asked before every attempt: the cancellation of a call that wasn't sent yet
    /// can't reach gxserver either, and the call must not run once it is back.
    pub fn call(
        &self,
        path: &str,
        params: Value,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Value, CallError> {
        self.send(path, params, timeout, RESTART_WAIT, cancelled)
    }

    fn send(
        &self,
        path: &str,
        mut params: Value,
        timeout: Duration,
        restart_wait: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Value, CallError> {
        let Some((host, port)) = &self.server else {
            return Err(CallError::Refused(
                "These tools only work inside a Ghostex chat.".to_string(),
            ));
        };
        for (key, own) in [
            ("projectId", &self.project_id),
            ("sessionId", &self.session_id),
        ] {
            if let Some(own) = own {
                params[key] = json!(own);
            }
        }
        let body = json!({ "params": params, "protocolVersion": PROTOCOL_VERSION }).to_string();
        let mut request_id = uuid::Uuid::new_v4().to_string();
        let mut renewed = false;
        let deadline = Instant::now() + timeout;
        let restarted_by = deadline.min(Instant::now() + restart_wait);
        let mut pause = RESTART_POLL;
        loop {
            let connected = connect(host, *port)?;
            if cancelled() {
                return Err(CallError::Refused(CANCELLED.to_string()));
            }
            let Some(mut stream) = connected else {
                // Nothing was sent, so waiting for the restart and sending then is safe.
                if Instant::now() + pause < restarted_by {
                    std::thread::sleep(pause);
                    pause = (pause * 2).min(RESTART_POLL_LONGEST);
                    continue;
                }
                return Err(CallError::Unreachable(NOT_RUNNING.to_string()));
            };
            let token = self.token();
            let (status, answer) = exchange(
                &mut stream,
                (host, *port),
                &token,
                path,
                &request_id,
                &body,
                deadline,
            )
            .map_err(|error| CallError::Unreachable(cut_off_text(&error)))?;
            let answer: Value = serde_json::from_slice(&answer).unwrap_or(Value::Null);
            if status == 503 {
                if let Some(delay) = server_starting_retry_after_value(&answer) {
                    if Instant::now() + delay < deadline {
                        std::thread::sleep(delay);
                        continue;
                    }
                }
            }
            // Refused before it ran, so it may be sent again; under a new id, so it can't join the
            // refused one.
            if status == 401
                && answer["error"] == "unauthorized"
                && !renewed
                && self.renew_token(&token)
            {
                renewed = true;
                request_id = uuid::Uuid::new_v4().to_string();
                continue;
            }
            return result_of(status, answer);
        }
    }
}

fn exchange(
    stream: &mut TcpStream,
    (host, port): (&str, u16),
    token: &str,
    path: &str,
    request_id: &str,
    body: &str,
    deadline: Instant,
) -> std::io::Result<(u16, Vec<u8>)> {
    let mut head = format!(
        "POST {path} HTTP/1.1\r\nhost: {host}:{port}\r\nauthorization: Bearer {}\r\n\
         content-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\
         x-request-id: {request_id}\r\n{PROTOCOL_HEADER}: {PROTOCOL_VERSION}\r\n",
        token,
        body.len(),
    );
    if path != CALL_WITH_CALLER {
        head.push_str(&format!("x-ghostex-request-once: {request_id}\r\n"));
    }
    // The security log names the chat a sensitive request came from.
    if let Some(session) = read_env("GHOSTEX_GLOBAL_SESSION_REF")
        .or_else(|| read_env("GHOSTEX_SESSION_ID"))
        .filter(|name| name.bytes().all(|byte| byte.is_ascii_graphic()))
    {
        head.push_str(&format!("x-ghostex-caller-session: {session}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    read_answer(stream, deadline)
}

/// A connection to this account's gxserver, which may get the token; `None` when it isn't running.
fn connect(host: &str, port: u16) -> Result<Option<TcpStream>, CallError> {
    let foreign =
        |error: loopback_owner::ForeignListener| CallError::Unreachable(error.to_string());
    loopback_owner::check_host_port(host, port).map_err(foreign)?;
    let Ok(stream) = open(host, port) else {
        return Ok(None);
    };
    Ok(loopback_owner::listener_is_ours(host, port)
        .map_err(foreign)?
        .then_some(stream))
}

/// Connects past the guard against a connection to itself, which would keep gxserver from taking
/// its port back (ghostex_paths::loopback_connect).
fn open(host: &str, port: u16) -> std::io::Result<TcpStream> {
    let mut last = std::io::ErrorKind::AddrNotAvailable.into();
    for address in format!("{host}:{port}").to_socket_addrs()? {
        let opened =
            loopback_connect::connect_timeout(&address, CONNECT_TIMEOUT).and_then(|stream| {
                stream.set_nodelay(true)?;
                stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
                Ok(stream)
            });
        match opened {
            Ok(stream) => return Ok(stream),
            Err(error) => last = error,
        }
    }
    Err(last)
}

const CANCELLED: &str = "It was cancelled before it started, so it didn't run.";
const NOT_RUNNING: &str =
    "Ghostex isn't running right now, so this didn't run. Try again in a moment.";

/// What the agent reads when a request was sent and its answer never came: it may have run.
fn cut_off_text(error: &std::io::Error) -> String {
    use std::io::ErrorKind::{TimedOut, WouldBlock};
    let what = if matches!(error.kind(), TimedOut | WouldBlock) {
        "Ghostex took too long to answer."
    } else {
        "Ghostex stopped or restarted before it answered."
    };
    format!("{what} This may have run or not: check before you try it again.")
}

fn result_of(status: u16, answer: Value) -> Result<Value, CallError> {
    if answer["product"] == GXSERVER_PRODUCT
        && answer
            .get("protocolVersion")
            .is_some_and(|version| version.as_u64() != Some(PROTOCOL_VERSION))
    {
        return Err(CallError::Refused(
            "This chat started with another version of Ghostex. Restart the chat.".to_string(),
        ));
    }
    if !(200..300).contains(&status) || answer["ok"] == json!(false) {
        let message = ["message", "error"]
            .iter()
            .find_map(|key| answer[*key].as_str())
            .map(str::to_string)
            .unwrap_or_else(|| format!("Ghostex answered with an error ({status})."));
        return Err(CallError::Refused(message));
    }
    Ok(answer.get("result").cloned().unwrap_or(Value::Null))
}

/// Reads one HTTP answer: its status and its body, by `content-length`, in chunks or to the end of
/// the connection. An answer that stops early is an error, never a shorter body.
fn read_answer(stream: &mut TcpStream, deadline: Instant) -> std::io::Result<(u16, Vec<u8>)> {
    let mut answer = Answer {
        stream,
        deadline,
        read: Vec::new(),
    };
    loop {
        let head = answer.line_block()?;
        let mut lines = head.split("\r\n");
        let status: u16 = lines
            .next()
            .and_then(|line| line.split(' ').nth(1))
            .and_then(|code| code.parse().ok())
            .ok_or_else(broken)?;
        // `100 Continue` and its kind come before the answer itself.
        if (100..200).contains(&status) {
            continue;
        }
        let field = |name: &str| {
            head.split("\r\n").skip(1).find_map(|line| {
                let (key, value) = line.split_once(':')?;
                key.trim()
                    .eq_ignore_ascii_case(name)
                    .then(|| value.trim().to_string())
            })
        };
        let chunked = field("transfer-encoding")
            .is_some_and(|coding| coding.to_ascii_lowercase().contains("chunked"));
        let body = if chunked {
            answer.chunks()?
        } else if let Some(length) = field("content-length") {
            answer.take(length.parse().map_err(|_| broken())?)?
        } else {
            answer.rest()?
        };
        return Ok((status, body));
    }
}

fn broken() -> std::io::Error {
    std::io::ErrorKind::InvalidData.into()
}

struct Answer<'a> {
    stream: &'a mut TcpStream,
    deadline: Instant,
    /// Read from the connection and not used yet.
    read: Vec<u8>,
}

impl Answer<'_> {
    /// Reads more; `false` at the end of the connection.
    fn more(&mut self) -> std::io::Result<bool> {
        let mut chunk = [0u8; 8192];
        loop {
            let left = self.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            match self.stream.set_read_timeout(Some(left)) {
                // macOS refuses it once the other end is gone; what it sent can still be read.
                Err(error)
                    if cfg!(target_os = "macos")
                        && error.kind() == std::io::ErrorKind::InvalidInput => {}
                set => set?,
            }
            match self.stream.read(&mut chunk) {
                Ok(0) => return Ok(false),
                Ok(count) => {
                    self.read.extend_from_slice(&chunk[..count]);
                    return Ok(true);
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
    }

    fn must_read_more(&mut self) -> std::io::Result<()> {
        match self.more()? {
            true => Ok(()),
            false => Err(std::io::ErrorKind::UnexpectedEof.into()),
        }
    }

    /// Up to the next `end`, which is dropped.
    fn until(&mut self, end: &[u8]) -> std::io::Result<Vec<u8>> {
        let mut searched = 0;
        loop {
            let found = self.read[searched..]
                .windows(end.len())
                .position(|window| window == end);
            if let Some(at) = found {
                let part = self.read[..searched + at].to_vec();
                self.read.drain(..searched + at + end.len());
                return Ok(part);
            }
            searched = self.read.len().saturating_sub(end.len() - 1);
            self.must_read_more()?;
        }
    }

    fn line_block(&mut self) -> std::io::Result<String> {
        Ok(String::from_utf8_lossy(&self.until(b"\r\n\r\n")?).into_owned())
    }

    fn take(&mut self, length: usize) -> std::io::Result<Vec<u8>> {
        while self.read.len() < length {
            self.must_read_more()?;
        }
        let rest = self.read.split_off(length);
        Ok(std::mem::replace(&mut self.read, rest))
    }

    fn chunks(&mut self) -> std::io::Result<Vec<u8>> {
        let mut body = Vec::new();
        loop {
            let line = self.until(b"\r\n")?;
            let size = String::from_utf8_lossy(&line);
            let size = size.split(';').next().unwrap_or_default().trim();
            let size = usize::from_str_radix(size, 16).map_err(|_| broken())?;
            if size == 0 {
                return Ok(body);
            }
            body.extend(self.take(size)?);
            self.until(b"\r\n")?;
        }
    }

    fn rest(&mut self) -> std::io::Result<Vec<u8>> {
        while self.more()? {}
        Ok(std::mem::take(&mut self.read))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn answer(bytes: &'static [u8]) -> std::io::Result<(u16, Vec<u8>)> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let writer = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            for part in bytes.chunks(7) {
                stream.write_all(part).unwrap();
            }
        });
        let mut stream = TcpStream::connect(address).unwrap();
        let read = read_answer(&mut stream, Instant::now() + Duration::from_secs(5));
        writer.join().unwrap();
        read
    }

    #[test]
    fn reads_an_answer_by_length_in_chunks_and_to_the_end() {
        let by_length =
            answer(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{\"ok\":true}").unwrap();
        assert_eq!(by_length, (200, b"{\"ok\":true}".to_vec()));
        let chunked = answer(
            b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 409 Conflict\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n{\"ok\"\r\n6;x=1\r\n:true}\r\n0\r\n\r\n",
        )
        .unwrap();
        assert_eq!(chunked, (409, b"{\"ok\":true}".to_vec()));
        let to_the_end = answer(b"HTTP/1.1 200 OK\r\n\r\n{}").unwrap();
        assert_eq!(to_the_end, (200, b"{}".to_vec()));
    }

    #[test]
    fn an_answer_cut_short_is_an_error() {
        assert!(answer(b"HTTP/1.1 200 OK\r\nContent-Length: 40\r\n\r\n{\"ok\":true}").is_err());
        assert!(
            answer(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n{\"ok\"\r\n")
                .is_err()
        );
        assert!(answer(b"HTTP/1.1 200").is_err());
    }

    #[test]
    fn the_token_only_goes_to_plain_http_on_this_computer() {
        let server = |host: &str| Some((host.to_string(), 58744));
        assert_eq!(server_of("http://127.0.0.1:58744"), server("127.0.0.1"));
        assert_eq!(server_of("http://[::1]:58744/"), server("[::1]"));
        assert_eq!(server_of("https://127.0.0.1:58744"), None);
        assert_eq!(server_of("http://127.0.0.1"), None);
        assert_eq!(server_of("http://example.com:58744"), None);
        assert_eq!(server_of("http://127.0.0.1@example.com:58744"), None);
    }

    /// Another account that took the port while gxserver was down can accept a connection and stop
    /// listening before it is looked up.
    #[test]
    fn a_connection_whose_listener_is_gone_gets_no_token() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = connect("127.0.0.1", port).unwrap().expect("our own");
        let (_accepted, _) = listener.accept().unwrap();
        drop(listener);
        assert!(client.peer_addr().is_ok(), "still connected");
        assert_eq!(
            loopback_owner::listener_is_ours("127.0.0.1", port),
            Ok(false)
        );
    }
}
