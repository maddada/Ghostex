//! The chat host's side: reach the sharing program of its group, starting it when none runs.

use std::io::{ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::ShareSpec;
use crate::ghostex_cli::launchers::{cli_command, running_program};

/// Codex answers `initialize` in well under a second; a cold disk takes longer.
const START_TIMEOUT: Duration = Duration::from_secs(45);
/// How long a host that leaves waits until its conversation is free: the sharing program stops the
/// running turn first ([`super::router::Router::leave`]).
const LEAVE_TIMEOUT: Duration = Duration::from_secs(12);

/// The files of one sharing program, all owner-only.
pub(super) struct ShareFiles {
    pub(super) dir: PathBuf,
    pub(super) socket: PathBuf,
    pub(super) lock: PathBuf,
    /// The Codex a sharing program started, for the next one to end if it was left behind.
    pub(super) record: PathBuf,
    /// Present when this group's Codex is too old to share.
    pub(super) unfit: PathBuf,
    /// What a host must say first. It lies beside gxserver's own token, which the chats of
    /// strangers can't read (`gxserver_private_paths`).
    pub(super) secret: PathBuf,
}

impl ShareFiles {
    pub(super) fn of(key: &str) -> Self {
        let paths = crate::paths::get_gxserver_paths(None);
        let dir = paths.runtime_dir.join("codex-share");
        let file = |ending: &str| dir.join(format!("{key}.{ending}"));
        Self {
            socket: file("sock"),
            lock: file("lock"),
            record: file("json"),
            unfit: file("unfit"),
            secret: paths.auth_dir.join("codex-share.key"),
            dir,
        }
    }

    /// The system's limit for a socket's path: 104 bytes on macOS, 108 on Linux, with the end mark.
    pub(super) fn socket_path_fits(&self) -> bool {
        self.socket.as_os_str().len() < 104
    }

    pub(super) fn read_secret(&self) -> Result<String, String> {
        std::fs::read_to_string(&self.secret)
            .map(|secret| secret.trim().to_string())
            .ok()
            .filter(|secret| secret.len() >= 32)
            .ok_or_else(|| "the key of the shared Codex can't be read".to_string())
    }

    /// Made under the lock, once.
    fn ensure(&self) -> Result<(), String> {
        let private_dir = |dir: &Path| {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
        };
        private_dir(&self.dir).map_err(|error| error.to_string())?;
        if self.read_secret().is_ok() {
            return Ok(());
        }
        if let Some(dir) = self.secret.parent() {
            private_dir(dir).map_err(|error| error.to_string())?;
        }
        let secret: String = (0..32)
            .map(|_| format!("{:02x}", rand::random::<u8>()))
            .collect();
        // Beside the real name first, so nobody reads half a key; two groups can start at once.
        let part = self
            .secret
            .with_extension(format!("{}.new", std::process::id()));
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&part)
            .and_then(|mut file| file.write_all(secret.as_bytes()))
            .and_then(|()| std::fs::hard_link(&part, &self.secret));
        let _ = std::fs::remove_file(&part);
        match written {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => Err(error.to_string()),
            _ => self.read_secret().map(|_| ()),
        }
    }
}

/// Held while a sharing program is started and while one ends, so a host never meets a half.
pub(super) struct StartLock(#[allow(dead_code)] std::fs::File);

impl StartLock {
    pub(super) fn take(path: &Path, wait: Duration) -> Result<Self, String> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(path)
            .map_err(|error| error.to_string())?;
        let until = Instant::now() + wait;
        // SAFETY: flock on a descriptor this function owns; closing the file releases it.
        while unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            if Instant::now() >= until {
                return Err("another chat is still starting the shared Codex".to_string());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(Self(file))
    }
}

/// One chat's line to the shared Codex: the same newline-separated JSON as Codex's own stdio.
pub(in crate::acp) struct ShareLink {
    stream: UnixStream,
    /// The shared Codex. Only ever shown or looked at: every chat of the group runs in it.
    pub(in crate::acp) codex_pid: u32,
    pub(in crate::acp) linked_at_ms: i64,
}

impl ShareLink {
    pub(in crate::acp) fn reader(&self) -> std::io::Result<UnixStream> {
        self.stream.try_clone()
    }

    /// Dropping it tells the sharing program that this chat leaves.
    pub(in crate::acp) fn writer(&self) -> std::io::Result<impl Write + Send> {
        self.stream.try_clone().map(HostWriter)
    }

    /// One question before the chat's own reader starts.
    pub(in crate::acp) fn ask(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let failed = |error: std::io::Error| error.to_string();
        self.stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .map_err(failed)?;
        let request = json!({ "id": "before", "method": method, "params": params });
        writeln!(self.stream, "{request}").map_err(failed)?;
        let answer = loop {
            let Some(message) = read_line(&mut self.stream) else {
                return Err(format!("the shared Codex did not answer {method}"));
            };
            if message["id"] == "before" {
                break message;
            }
        };
        self.stream.set_read_timeout(None).map_err(failed)?;
        match answer.get("error") {
            Some(_) => Err(format!("the shared Codex refused {method}")),
            None => Ok(answer["result"].clone()),
        }
    }

    /// Leaves, and waits until the sharing program let go of the conversation: whatever opens it
    /// next (this host again, or Codex in a terminal) is refused before that.
    pub(in crate::acp) fn leave(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Write);
        let _ = self
            .stream
            .set_read_timeout(Some(Duration::from_millis(250)));
        let until = Instant::now() + LEAVE_TIMEOUT;
        let mut rest = [0u8; 4096];
        while Instant::now() < until {
            match self.stream.read(&mut rest) {
                Ok(0) => break,
                Ok(_) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                    ) => {}
                Err(_) => break,
            }
        }
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

struct HostWriter(UnixStream);

impl Write for HostWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.write(bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

impl Drop for HostWriter {
    fn drop(&mut self) {
        let _ = self.0.shutdown(Shutdown::Write);
    }
}

/// Joins the sharing program of `spec`'s group, or starts it. The error says why this chat needs a
/// Codex of its own instead.
pub(in crate::acp) fn connect(spec: &ShareSpec) -> Result<ShareLink, String> {
    let files = ShareFiles::of(&spec.key);
    if let Some(link) = join(&files) {
        return Ok(link);
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&files.dir)
        .map_err(|error| error.to_string())?;
    let _lock = StartLock::take(&files.lock, START_TIMEOUT)?;
    // Another chat may have started it while this one waited for the lock.
    if let Some(link) = join(&files) {
        return Ok(link);
    }
    files.ensure()?;
    start(spec)?;
    join(&files).ok_or_else(|| "the shared Codex ended while this chat joined it".to_string())
}

/// `None` when no sharing program answers: none runs, or it is just ending.
fn join(files: &ShareFiles) -> Option<ShareLink> {
    let mut stream = UnixStream::connect(&files.socket).ok()?;
    let secret = files.read_secret().ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .ok()?;
    writeln!(stream, "{}", json!({ "ghostexShare": secret })).ok()?;
    let hello = read_line(&mut stream)?;
    stream.set_read_timeout(None).ok()?;
    Some(ShareLink {
        codex_pid: u32::try_from(hello["codexPid"].as_u64()?).ok()?,
        linked_at_ms: crate::acp::host::now_ms(),
        stream,
    })
}

/// One line, byte by byte: what follows it belongs to the chat's reader.
pub(super) fn read_line(stream: &mut impl Read) -> Option<Value> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while line.len() < 16 << 20 {
        match stream.read(&mut byte) {
            Ok(1) if byte[0] == b'\n' => return serde_json::from_slice(&line).ok(),
            Ok(1) => line.push(byte[0]),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            _ => return None,
        }
    }
    None
}

/// Starts the sharing program and waits until its Codex answers.
///
/// It starts through a program that ends at once and in a session of its own, so it is nobody's
/// child: below the first chat's `zmx` it would count as that chat's (its memory, its commands)
/// and end with it.
fn start(spec: &ShareSpec) -> Result<(), String> {
    let ghostex = running_program().map_err(|error| error.to_string())?;
    let mut command = cli_command(&ghostex);
    command
        .arg(super::SHARE_COMMAND)
        .arg("detach")
        .arg(&spec.key)
        .env_clear()
        .envs(&spec.env)
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let order = json!({
        "prog": spec.prog,
        "argv": spec.argv,
        "client": crate::acp::client_info(),
    });
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{order}");
    }
    let answer = child.stdout.take().and_then(|stdout| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut stdout = stdout;
            let _ = tx.send(read_line(&mut stdout));
        });
        rx.recv_timeout(START_TIMEOUT).ok().flatten()
    });
    let _ = child.wait();
    match answer {
        Some(answer) if answer["ready"] == true => Ok(()),
        Some(answer) => Err(answer["error"]
            .as_str()
            .unwrap_or("the shared Codex did not start")
            .to_string()),
        None => Err("the shared Codex did not start in time".to_string()),
    }
}
