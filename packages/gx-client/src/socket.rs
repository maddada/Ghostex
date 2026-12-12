//! Opening the `/api/events` socket of the loopback daemon.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use ghostex_gx_protocol::{
    GXSERVER_EVENTS_PATH, GXSERVER_PROTOCOL_VERSION, GXSERVER_PROTOCOL_VERSION_HEADER,
};
#[cfg(unix)]
use ghostex_paths::socket_waker::write_with_timeout;
use tungstenite::client::client_with_config;
use tungstenite::http::Uri;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{ClientRequestBuilder, Error as SocketError, HandshakeError, WebSocket};

#[cfg(not(unix))]
use crate::config::SOCKET_READ_TIMEOUT;
use crate::config::{CONNECT_TIMEOUT, MAX_FRAME_BYTES, SOCKET_BUFFER_BYTES, SOCKET_WRITE_TIMEOUT};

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

    #[cfg(not(unix))]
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

/// Connects and completes the WebSocket handshake. The token travels in the `Authorization`
/// header so it never appears in a URL; the protocol version travels in its header too, which is
/// the first place the daemon's exact-match gate looks.
///
/// Errors are short fixed descriptions plus, at most, an HTTP status or an OS error: never the
/// token, and never a response body.
pub(crate) fn connect(
    endpoint: &Endpoint,
    auth_token: &str,
    handshake_timeout: Duration,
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

    let uri: Uri = format!(
        "ws://{}:{}{GXSERVER_EVENTS_PATH}",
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
    #[cfg(unix)]
    configure(socket.get_ref().stream().set_nonblocking(true))?;
    // From here on a read only blocks briefly on platforms without `SocketWaker`, so the thread
    // stays responsive to its host.
    #[cfg(not(unix))]
    configure(socket.get_ref().set_read_timeout(Some(SOCKET_READ_TIMEOUT)))?;
    Ok(socket)
}
