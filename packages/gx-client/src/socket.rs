//! Opening the `/api/events` socket of the loopback daemon.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use flate2::{Decompress, FlushDecompress, Status};
use ghostex_gx_protocol::{
    GXSERVER_EVENTS_PATH, GXSERVER_PROTOCOL_VERSION, GXSERVER_PROTOCOL_VERSION_HEADER,
};
#[cfg(unix)]
use ghostex_paths::socket_waker::write_with_timeout;
use tungstenite::client::client_with_config;
use tungstenite::http::Uri;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{ClientRequestBuilder, Error as SocketError, HandshakeError, WebSocket};

use crate::config::{
    CONNECT_TIMEOUT, MAX_FRAME_BYTES, SOCKET_BUFFER_BYTES, SOCKET_READ_TIMEOUT,
    SOCKET_WRITE_TIMEOUT,
};

pub(crate) type EventSocket = WebSocket<ProgressStream>;

/// The daemon's TCP stream, remembering when bytes last arrived, so the subscribe deadline can
/// tell a large frame still on its way from a daemon that said nothing
/// (`config::subscribe_ack_overdue`).
pub(crate) struct ProgressStream {
    stream: TcpStream,
    pub(crate) last_byte_at: Option<Instant>,
}

impl ProgressStream {
    #[cfg(unix)]
    pub(crate) fn stream(&self) -> &TcpStream {
        &self.stream
    }

    pub(crate) fn set_read_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        self.stream.set_read_timeout(timeout)
    }
}

impl Read for ProgressStream {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let count = self.stream.read(buffer)?;
        if count > 0 {
            self.last_byte_at = Some(Instant::now());
        }
        Ok(count)
    }
}

impl Write for ProgressStream {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        #[cfg(unix)]
        {
            write_with_timeout(&self.stream, buffer, SOCKET_WRITE_TIMEOUT)
        }
        #[cfg(not(unix))]
        {
            self.stream.write(buffer)
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.stream.flush()
    }
}

/// Host and port of a plain `http://host:port` base URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Endpoint {
    pub(crate) host: String,
    pub(crate) port: u16,
}

impl Endpoint {
    /// `None` for anything but `http://<host>:<port>` with an optional trailing slash: this client
    /// is for the loopback daemon and has no TLS.
    pub(crate) fn parse(base_url: &str) -> Option<Self> {
        let authority = base_url
            .trim()
            .strip_prefix("http://")?
            .trim_end_matches('/');
        if authority.is_empty() || authority.contains(['/', '?', '#', '@']) {
            return None;
        }
        let (host, port) = authority.rsplit_once(':')?;
        let port = port.parse().ok()?;
        (!host.is_empty()).then(|| Self {
            host: host.to_string(),
            port,
        })
    }

    pub(crate) fn http_url(&self, path: &str) -> String {
        format!("http://{}:{}{path}", self.host, self.port)
    }
}

/// One socket's raw deflate decoder, matching `server/src/server/link_compression.rs`'s
/// `FrameDeflater` (raw deflate stream flushed with `Z_SYNC_FLUSH` after every frame).
pub(crate) struct FrameInflater {
    decompressor: Decompress,
}

impl FrameInflater {
    pub(crate) fn new() -> Self {
        Self {
            decompressor: Decompress::new(false),
        }
    }

    pub(crate) fn bytes_in(&self) -> u64 {
        self.decompressor.total_in()
    }

    pub(crate) fn inflate(&mut self, input: &[u8]) -> Result<String, String> {
        let mut out = Vec::with_capacity(input.len().saturating_mul(4).max(1024));
        let mut consumed = 0usize;
        let mut chunk = [0u8; 16 * 1024];
        loop {
            let before_in = self.decompressor.total_in();
            let before_out = self.decompressor.total_out();
            let status = self
                .decompressor
                .decompress(&input[consumed..], &mut chunk, FlushDecompress::Sync)
                .map_err(|error| format!("deflate error: {error}"))?;
            let read_in = (self.decompressor.total_in() - before_in) as usize;
            let wrote_out = (self.decompressor.total_out() - before_out) as usize;
            consumed += read_in;
            if wrote_out > 0 {
                if out.len().saturating_add(wrote_out) > MAX_FRAME_BYTES {
                    return Err("inflated event frame exceeded maximum size".to_string());
                }
                out.extend_from_slice(&chunk[..wrote_out]);
            }
            match status {
                Status::StreamEnd => break,
                Status::Ok | Status::BufError => {
                    if (consumed >= input.len() && wrote_out == 0)
                        || (read_in == 0 && wrote_out == 0)
                    {
                        break;
                    }
                }
            }
        }
        String::from_utf8(out)
            .map_err(|error| format!("inflated event frame is not UTF-8: {error}"))
    }
}

/// Connects and completes the WebSocket handshake. The token travels in the `Authorization`
/// header so it never appears in a URL; the protocol version travels in its header too, which is
/// the first place the daemon's exact-match gate looks.
///
/// When `deflate` is true (remote machines), appends `encoding=deflate` so daemons with
/// `linkCompression` send deflated binary frames; older daemons ignore the parameter and send
/// plain text frames.
///
/// Errors are short fixed descriptions plus, at most, an HTTP status or an OS error: never the
/// token, and never a response body.
pub(crate) fn connect(
    endpoint: &Endpoint,
    auth_token: &str,
    handshake_timeout: Duration,
    use_nonblocking: bool,
    deflate: bool,
) -> Result<EventSocket, String> {
    let address = (endpoint.host.as_str(), endpoint.port)
        .to_socket_addrs()
        .map_err(|error| format!("could not resolve the daemon address: {error}"))?
        .next()
        .ok_or_else(|| "the daemon address resolved to nothing".to_string())?;
    ghostex_paths::loopback_owner::check_host_port(&endpoint.host, endpoint.port)
        .map_err(|error| error.to_string())?;
    let stream = ghostex_paths::loopback_connect::connect_timeout(&address, CONNECT_TIMEOUT)
        .map_err(|error| format!("could not reach the daemon: {error}"))?;
    let configure = |result: std::io::Result<()>| {
        result.map_err(|error| format!("could not configure the event socket: {error}"))
    };
    configure(stream.set_nodelay(true))?;
    configure(stream.set_read_timeout(Some(handshake_timeout)))?;
    configure(stream.set_write_timeout(Some(SOCKET_WRITE_TIMEOUT)))?;

    let query = if deflate { "?encoding=deflate" } else { "" };
    let uri: Uri = format!(
        "ws://{}:{}{GXSERVER_EVENTS_PATH}{query}",
        endpoint.host, endpoint.port
    )
    .parse()
    .map_err(|_| "the daemon address is not a valid URL".to_string())?;
    let request = ClientRequestBuilder::new(uri)
        .with_header("Authorization", format!("Bearer {auth_token}"))
        .with_header(
            GXSERVER_PROTOCOL_VERSION_HEADER,
            GXSERVER_PROTOCOL_VERSION.to_string(),
        );
    let config = WebSocketConfig::default()
        .read_buffer_size(SOCKET_BUFFER_BYTES)
        .write_buffer_size(SOCKET_BUFFER_BYTES)
        .max_message_size(Some(MAX_FRAME_BYTES))
        .max_frame_size(Some(MAX_FRAME_BYTES));
    let stream = ProgressStream {
        stream,
        last_byte_at: None,
    };
    let (socket, _response) =
        client_with_config(request, stream, Some(config)).map_err(|error| match error {
            HandshakeError::Interrupted(_) => "the event stream handshake timed out".to_string(),
            HandshakeError::Failure(SocketError::Http(response)) => format!(
                "the daemon refused the event stream with HTTP {}",
                response.status().as_u16()
            ),
            HandshakeError::Failure(error) => {
                format!("the event stream handshake failed: {error}")
            }
        })?;
    if use_nonblocking {
        configure(socket.get_ref().stream.set_nonblocking(true))?;
    } else {
        // From here on a read only blocks briefly when `SocketWaker` is unavailable, so the thread
        // stays responsive to its host.
        configure(socket.get_ref().set_read_timeout(Some(SOCKET_READ_TIMEOUT)))?;
    }
    Ok(socket)
}
