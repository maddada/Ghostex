//! Whether this gxserver can create symbolic links, which Settings > Agents and Settings >
//! Integrations read (`canCreateSymlinks`) to hide their Windows Developer Mode notice
//! (apps/desktop/src/app/window/settings_modal/tabs/windows_link_notice.rs).
//!
//! CDXC:RemoteMachines 2026-12-01 WHY:
//! The notice showed on every Windows machine, also with Developer Mode on (user: "please stop showing me this!! I already have it on! can't u detect this"). This probes by creating a real symbolic link instead of reading the Developer Mode registry value (`AppModelUnlock\AllowDevelopmentWithoutDevLicense`): the link is made the way Agent Sync makes its links (std's `symlink_file`, which asks for unprivileged creation), so it also says yes for a gxserver running as administrator, and it answers for the machine whose gxserver links hooks and skills, remote ones included.
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

/// How long one probe's answer is reused: the Agents page reads every agent CLI at once, and each
/// answer carries the field.
const REUSE_FOR: Duration = Duration::from_secs(10);

static LAST_PROBE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);

/// `Some(can create)` on Windows; `None` elsewhere, where symbolic links always work and the notice
/// never shows.
pub(crate) fn windows_can_create_symlinks() -> Option<bool> {
    if !cfg!(windows) {
        return None;
    }
    // Held while probing, so the agents read at once share one probe.
    let Ok(mut last) = LAST_PROBE.lock() else {
        return Some(probe());
    };
    if let Some((at, answer)) = *last {
        if at.elapsed() < REUSE_FOR {
            return Some(answer);
        }
    }
    let answer = probe();
    *last = Some((Instant::now(), answer));
    Some(answer)
}

/// Creates a link to a file that does not exist (Windows allows a dangling link) in a fresh temp
/// folder, then removes the folder.
#[cfg(windows)]
fn probe() -> bool {
    let folder = probe_folder();
    if std::fs::create_dir_all(&folder).is_err() {
        return false;
    }
    let created = std::os::windows::fs::symlink_file(folder.join("target"), folder.join("link"));
    let _ = std::fs::remove_dir_all(&folder);
    created.is_ok()
}

#[cfg(not(windows))]
fn probe() -> bool {
    true
}

#[cfg(windows)]
fn probe_folder() -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    std::env::temp_dir().join(format!(
        "ghostex-symlink-probe-{}-{nanos}",
        std::process::id()
    ))
}
