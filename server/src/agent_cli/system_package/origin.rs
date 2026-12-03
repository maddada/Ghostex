//! Whether the request being answered may open the password prompt on this computer.
//!
//! CDXC:Updates 2026-12-03 DECISION: User, on the Live page for agent CLIs a Linux package
//! manager installed ("System password prompt"): Update shows the system password prompt and the
//! package manager installs the new package. The coordinator's brief adds: "A request from the
//! phone must never leave a password prompt open on an unattended computer." So only a click in
//! the Ghostex app on this computer opens it, while someone is at the computer: gxserver traces
//! the request's loopback connection to the process holding it in the kernel's socket table (as
//! remote_access/ssh_login_trace.rs does; a header or the token proves nothing, every agent here
//! can read the token), which must be the Ghostex app installed beside this gxserver and run as
//! this user, and logind must report the user's graphical session active, local and unlocked. The
//! phone, another computer's Ghostex (their requests arrive through SSH), the web build, the
//! `ghostex` CLI and agents, and automatic updates never open it; they get the command and Run in
//! terminal instead. Known limit, the same-user limit: a program running as this user can start
//! the app or inject code into it, and could as well run `pkexec` itself; it can never change what
//! the prompt installs (programs.rs, plan.rs).
use std::net::SocketAddr;
use std::path::PathBuf;

use super::programs::{query, query_text, Program};

/// Proof that the request being answered came from the Ghostex app on this computer while
/// someone is at it. Only [`request_grant`] makes one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PromptGrant {
    _proof: (),
}

/// The grant for the request being answered (`local_port`: this gxserver's local listener).
pub(crate) async fn request_grant(local_port: u16) -> Option<PromptGrant> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let client = crate::server::request_client_address()?;
    tokio::task::spawn_blocking(move || grant_for(client, local_port))
        .await
        .ok()
        .flatten()
}

fn grant_for(client: SocketAddr, local_port: u16) -> Option<PromptGrant> {
    if !client.ip().is_loopback() {
        return None;
    }
    let pid = crate::remote_access::ssh_login_trace::caller_pid(client, local_port).ok()?;
    (is_the_app(pid) && someone_at_the_computer()).then_some(PromptGrant { _proof: () })
}

/// The Ghostex app installed with this gxserver (`<app>/gxserver/bin/gxserver` beside it: the
/// Linux packages and the AppImage). `<app>/Ghostex` starts `<app>/ghostex-gpui-runtime` in its own
/// process on a release build, so the window's process runs that file; a local build runs
/// `<app>/Ghostex` itself. The browser's helper (`ghostex-gpui-cef-helper`) never counts.
fn app_executables() -> Vec<PathBuf> {
    let Some(app) = std::env::current_exe()
        .ok()
        .and_then(|gxserver| Some(gxserver.parent()?.parent()?.parent()?.to_path_buf()))
    else {
        return Vec::new();
    };
    ["Ghostex", "ghostex-gpui-runtime"]
        .iter()
        .filter_map(|name| std::fs::canonicalize(app.join(name)).ok())
        .collect()
}

/// The owner of a file (Unix only; the Windows and macOS builds compile this module but never
/// open the prompt, see [`request_grant`]).
#[cfg(unix)]
fn uid_of(metadata: &std::fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::MetadataExt as _;
    Some(metadata.uid())
}

#[cfg(not(unix))]
fn uid_of(_metadata: &std::fs::Metadata) -> Option<u32> {
    None
}

/// Whether `pid` runs the app's executable as this user. An app an update replaced while it ran
/// reads as `<path> (deleted)` and still counts.
fn is_the_app(pid: u32) -> bool {
    let apps = app_executables();
    if apps.is_empty() {
        return false;
    }
    let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) else {
        return false;
    };
    let exe = exe.to_string_lossy();
    let exe = exe.strip_suffix(" (deleted)").unwrap_or(&exe);
    let same_user = match (
        std::fs::metadata(format!("/proc/{pid}")),
        std::fs::metadata("/proc/self"),
    ) {
        (Ok(theirs), Ok(ours)) => uid_of(&theirs).is_some() && uid_of(&theirs) == uid_of(&ours),
        _ => false,
    };
    same_user && apps.iter().any(|app| std::path::Path::new(exe) == app)
}

/// Whether this user's graphical session (logind's Display session) is active, local and
/// unlocked, so a prompt opens in front of someone. Asked again just before the prompt opens
/// (root.rs): an Update all can wait a long time for the updates before it.
///
/// CDXC:Updates 2026-12-03 WHY: logind only knows of a lock a locker reported (`loginctl
/// lock-session`); Omarchy's own lock screen doesn't, so Omarchy's check of the compositor's lock is
/// asked too. Other Wayland lockers that don't report to logind read as unlocked.
pub(super) fn someone_at_the_computer() -> bool {
    let Some(uid) = std::fs::metadata("/proc/self")
        .ok()
        .and_then(|metadata| uid_of(&metadata))
    else {
        return false;
    };
    let uid = uid.to_string();
    let Ok(display) = query_text(
        Program::Loginctl,
        &["show-user", &uid, "-p", "Display", "--value"],
    ) else {
        return false;
    };
    let session = display.trim();
    if session.is_empty()
        || !session
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return false;
    }
    let Ok(facts) = query_text(
        Program::Loginctl,
        &[
            "show-session",
            session,
            "-p",
            "Active",
            "-p",
            "Remote",
            "-p",
            "LockedHint",
            "-p",
            "Type",
        ],
    ) else {
        return false;
    };
    let fact = |name: &str| {
        facts
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
            .map(str::trim)
    };
    fact("Active") == Some("yes")
        && fact("Remote") == Some("no")
        && fact("LockedHint") == Some("no")
        && matches!(fact("Type"), Some("wayland" | "x11" | "mir"))
        && !omarchy_locked()
}

/// Omarchy's answer to whether the compositor holds a lock: exit 0 locked, 1 unlocked, 2 can't
/// tell (read as unlocked, as Omarchy's own callers do).
fn omarchy_locked() -> bool {
    Program::OmarchySessionLocked.exists()
        && query(Program::OmarchySessionLocked, &[]).is_ok_and(|answer| answer.code == Some(0))
}
