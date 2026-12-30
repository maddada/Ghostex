//! The DevTools link on native Windows: the browser's own loopback port, read from the profile's
//! `DevToolsActivePort` file.

use std::{
    io::ErrorKind,
    net::{SocketAddr, TcpStream},
    path::Path,
    process::{Child, Command},
    time::{Duration, Instant},
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Dense pages at double density produce large base64 PNG replies; match the pipe limit.
const MESSAGE_MAX_BYTES: usize = 128 * 1024 * 1024;

pub(super) struct Link {
    socket: tungstenite::WebSocket<TcpStream>,
}

impl Link {
    pub(super) fn start(
        mut command: Command,
        profile: &Path,
        deadline: Instant,
    ) -> Result<(Child, Link), String> {
        command.arg("--remote-debugging-port=0");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn().map_err(|error| error.to_string())?;
        match connect(&mut child, profile, deadline) {
            Ok(socket) => Ok((child, Link { socket })),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(error)
            }
        }
    }

    pub(super) fn send(&mut self, message: &str) -> Result<(), String> {
        self.socket
            .send(tungstenite::Message::Text(message.into()))
            .map_err(|error| error.to_string())
    }

    /// The next message, or `None` when none came in time.
    pub(super) fn receive(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String> {
        let _ = self.socket.get_mut().set_read_timeout(Some(wait));
        match self.socket.read() {
            Ok(tungstenite::Message::Text(text)) => Ok(Some(text.as_bytes().to_vec())),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error.to_string()),
        }
    }
}

fn connect(
    child: &mut Child,
    profile: &Path,
    deadline: Instant,
) -> Result<tungstenite::WebSocket<TcpStream>, String> {
    let (port, path) = loop {
        if let Some(found) = active_port(profile) {
            break found;
        }
        if matches!(child.try_wait(), Ok(Some(_))) {
            return Err("it ended".to_string());
        }
        if Instant::now() >= deadline {
            return Err("it took too long".to_string());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let stream =
        TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), CONNECT_TIMEOUT)
            .map_err(|error| error.to_string())?;
    let _ = stream.set_read_timeout(Some(CONNECT_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CONNECT_TIMEOUT));
    let config = tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(MESSAGE_MAX_BYTES))
        .max_frame_size(Some(MESSAGE_MAX_BYTES));
    tungstenite::client::client_with_config(
        format!("ws://127.0.0.1:{port}{path}"),
        stream,
        Some(config),
    )
    .map(|(socket, _)| socket)
    .map_err(|error| error.to_string())
}

/// The port and the browser's socket path, once Chrome has written both lines.
fn active_port(profile: &Path) -> Option<(u16, String)> {
    let text = std::fs::read_to_string(profile.join("DevToolsActivePort")).ok()?;
    let mut lines = text.lines().map(str::trim);
    let port = lines.next()?.parse().ok()?;
    let path = lines.next().filter(|path| path.starts_with('/'))?;
    Some((port, path.to_string()))
}
