//! What else is on gxserver's port: another copy of Ghostex, or another program.
//!
//! CDXC:ServerDaemon 2026-12-17 WHY:
//! GitHub #1810: an old second install (its own `GHOSTEX_HOME`) was set to the port the current
//! one uses. Whichever server started first got it, and while the old one had it the app and every
//! paired computer said "Couldn't reach Ghostex. It may be restarting.", which cost an hour of
//! pairing again. Two copies keep different tokens, so the sure sign is this copy's token being
//! refused where the open health answer (`/api/health`) is a gxserver's. That answer has no more
//! than the version, and in older releases (10.13.0 among them) only the crate's placeholder
//! 0.1.0, so the app, and on macOS the version, come from the process that listens. Callers only
//! name the other copy; nothing here or in them stops, unloads or deletes it.
//! SEE-ALSO: server/src/server/port_takeover_linux.rs and stale_server_takeover.rs (gxserver's
//! start), apps/desktop/src/app/helpers/board_gxserver/port_conflict.rs (the app).

use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::loopback_owner;

/// The error code a client's refusal carries when another copy of Ghostex answered it.
pub const OTHER_COPY_CODE: &str = "otherGhostexCopy";

/// How every sentence about another copy starts.
const OTHER_COPY_PREFIX: &str = "Another copy of Ghostex is using port";
/// How the sentences about this computer end.
const TRY_AGAIN: &str = ", then try again.";

/// What older releases' health answers say instead of their version.
const PLACEHOLDER_VERSION: &str = "0.1.0";

const HEALTH_TIMEOUT: Duration = Duration::from_millis(800);
/// A health answer is a few hundred bytes; another program may answer anything.
const HEALTH_ANSWER_LIMIT: u64 = 64 * 1024;

/// The process that listens on the port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listener {
    pub pid: u32,
    pub program: Option<PathBuf>,
}

/// Who has gxserver's port instead of this copy's own gxserver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortConflict {
    OtherCopy {
        port: u16,
        version: Option<String>,
        /// It answered as a gxserver; a hung one does not.
        answers: bool,
        listener: Listener,
    },
    OtherProgram {
        port: u16,
        listener: Listener,
    },
}

impl fmt::Display for PortConflict {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OtherCopy {
                port,
                version,
                listener,
                ..
            } => {
                write!(formatter, "{OTHER_COPY_PREFIX} {port}: ")?;
                if let Some(version) = version {
                    write!(formatter, "version {version} ")?;
                }
                let program = listener.program.as_deref();
                match program.filter(|program| is_gxserver_program(program)) {
                    Some(gxserver) => {
                        let within = if version.is_some() { "in " } else { "" };
                        write!(formatter, "{within}{} ", display_path(&app_folder(gxserver)))?;
                    }
                    // A forward (ssh, WSL's relay) that leads to another computer's Ghostex.
                    None if program.is_some() => {
                        write!(formatter, "through {} ", program_name(program))?
                    }
                    None => {}
                }
                write!(
                    formatter,
                    "(process {pid}). End process {pid}{TRY_AGAIN}",
                    pid = listener.pid
                )
            }
            Self::OtherProgram { port, listener } => write!(
                formatter,
                "Port {port} is already in use by {} (process {}), which is not Ghostex. Quit that program, then try again.",
                program_name(listener.program.as_deref()),
                listener.pid
            ),
        }
    }
}

/// Whether `message` is the sentence naming another copy.
pub fn is_other_copy_message(message: &str) -> bool {
    message.starts_with(OTHER_COPY_PREFIX)
}

/// The sentence `gxserver start` on a connected computer printed about another copy there, worded
/// for this one. `printed` is everything the start wrote, its JSON included.
pub fn other_copy_said_by_that_computer(printed: &str) -> Option<String> {
    let start = printed.find(OTHER_COPY_PREFIX)?;
    let sentence = &printed[start..];
    let sentence = &sentence[..sentence.find(TRY_AGAIN)?];
    if sentence.len() > 600 || sentence.contains(char::is_control) {
        return None;
    }
    let (port, copy) = sentence.split_once(": ")?;
    Some(format!("{port} on that computer: {copy}, then reconnect."))
}

/// What to say when a connected computer's gxserver port answered as another copy there and its own
/// Ghostex, an older one, did not name it. Which app it is can't be read from here.
pub fn other_copy_on_that_computer(port: u16, health: &GxserverHealth) -> String {
    let version = match &health.version {
        Some(version) => format!(": version {version}"),
        None => String::new(),
    };
    format!(
        "{OTHER_COPY_PREFIX} {port} on that computer{version}. Stop that copy there, then reconnect."
    )
}

/// Who has `port` when this copy's gxserver does not. `None` when nothing listens there, when the
/// listener is this copy's own gxserver, or when it can't be told (another account's program,
/// which `loopback_owner` names).
pub fn port_conflict(port: u16) -> Option<PortConflict> {
    let own = loopback_owner::recorded_gxserver_pid(port);
    if own.is_some_and(|pid| loopback_owner::pid_listens(pid, port)) {
        return None;
    }
    let pid = loopback_owner::own_listener_pid(port).filter(|pid| *pid != std::process::id())?;
    let listener = Listener {
        pid,
        program: process_program(pid),
    };
    let health = open_health(port, HEALTH_TIMEOUT);
    let gxserver = listener
        .program
        .as_deref()
        .filter(|program| is_gxserver_program(program));
    Some(if health.is_some() || gxserver.is_some() {
        PortConflict::OtherCopy {
            port,
            answers: health.is_some(),
            version: health
                .and_then(|health| health.version)
                .or_else(|| bundle_version(&app_folder(gxserver?))),
            listener,
        }
    } else {
        PortConflict::OtherProgram { port, listener }
    })
}

/// [`port_conflict`], only when it is another copy of Ghostex that answers. A silent one may be
/// this copy's own gxserver hung in its start, which a new start replaces.
pub fn other_copy(port: u16) -> Option<PortConflict> {
    port_conflict(port)
        .filter(|conflict| matches!(conflict, PortConflict::OtherCopy { answers: true, .. }))
}

/// What a gxserver says to anyone who asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GxserverHealth {
    /// `None` when it does not say which release it is.
    pub version: Option<String>,
}

/// The open health answer of a gxserver on 127.0.0.1:`port`, asked without a token; `None` when
/// nothing answers in time or the answer is not a gxserver's.
pub fn open_health(port: u16, timeout: Duration) -> Option<GxserverHealth> {
    let mut stream = crate::loopback_connect::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        timeout,
    )
    .ok()?;
    stream.set_read_timeout(Some(timeout)).ok()?;
    stream.set_write_timeout(Some(timeout)).ok()?;
    stream
        .write_all(
            format!(
                "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .ok()?;
    let mut answer = Vec::new();
    // A server that keeps the connection open has still answered by the time the read gives up.
    let _ = stream.take(HEALTH_ANSWER_LIMIT).read_to_end(&mut answer);
    parse_health(&String::from_utf8_lossy(&answer))
}

fn parse_health(answer: &str) -> Option<GxserverHealth> {
    let status = answer.lines().next()?.split_whitespace().nth(1)?;
    if status != "200" {
        return None;
    }
    let (_, body) = answer.split_once("\r\n\r\n")?;
    // From brace to brace, so a chunked answer (an old release's) reads too.
    let body = body.get(body.find('{')?..=body.rfind('}')?)?;
    let health: serde_json::Value = serde_json::from_str(body).ok()?;
    if health.get("product")?.as_str()? != "gxserver" {
        return None;
    }
    Some(GxserverHealth {
        version: health
            .get("version")
            .and_then(serde_json::Value::as_str)
            .and_then(readable_version),
    })
}

fn readable_version(version: &str) -> Option<String> {
    let version = version.trim();
    (!version.is_empty()
        && version != PLACEHOLDER_VERSION
        && version.len() <= 40
        && !version.contains(char::is_control))
    .then(|| version.to_string())
}

/// The version in a macOS app's Info.plist; `None` for anything else.
fn bundle_version(app: &Path) -> Option<String> {
    let plist = std::fs::read_to_string(app.join("Contents/Info.plist")).ok()?;
    let (_, value) = plist.split_once("<key>CFBundleShortVersionString</key>")?;
    let (value, _) = value.split_once("</string>")?;
    readable_version(value.split_once("<string>")?.1)
}

/// gxserver, which is also the `ghostex` and `gx` programs (links to it).
fn is_gxserver_program(program: &Path) -> bool {
    program
        .file_name()
        .and_then(|name| name.to_str())
        .map(|name| name.trim_end_matches(" (deleted)").trim_end_matches(".exe"))
        .is_some_and(|name| matches!(name, "gxserver" | "ghostex" | "gx"))
}

/// The app a gxserver program belongs to: its `.app` on macOS, else the folder the gxserver
/// package sits in.
fn app_folder(program: &Path) -> PathBuf {
    if let Some(app) = program.ancestors().find(|folder| {
        folder
            .extension()
            .is_some_and(|extension| extension == "app")
    }) {
        return app.to_path_buf();
    }
    program
        .ancestors()
        .find(|folder| folder.ends_with("gxserver/bin"))
        .and_then(|bin| bin.parent()?.parent())
        .unwrap_or(program)
        .to_path_buf()
}

fn display_path(path: &Path) -> String {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    match home.and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(below) if !below.as_os_str().is_empty() => {
            format!("~{}{}", std::path::MAIN_SEPARATOR, below.display())
        }
        _ => path.display().to_string(),
    }
}

fn program_name(program: Option<&Path>) -> String {
    program
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "another program".to_string())
}

#[cfg(target_os = "linux")]
fn process_program(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(target_os = "macos")]
fn process_program(pid: u32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut path = vec![0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer holds `path.len()` writable bytes.
    let written = unsafe {
        libc::proc_pidpath(
            libc::c_int::try_from(pid).ok()?,
            path.as_mut_ptr().cast(),
            path.len() as u32,
        )
    };
    if written <= 0 {
        return None;
    }
    path.truncate(written as usize);
    Some(std::ffi::OsString::from_vec(path).into())
}

#[cfg(windows)]
fn process_program(pid: u32) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let mut path = vec![0_u16; 32 * 1024];
    let mut length = path.len() as u32;
    // SAFETY: the handle is closed below, and the buffer holds `length` writable characters.
    let read = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let read = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length);
        CloseHandle(process);
        read
    };
    (read != 0).then(|| std::ffi::OsString::from_wide(&path[..length as usize]).into())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn process_program(_pid: u32) -> Option<PathBuf> {
    None
}
