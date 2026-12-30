//! Whether this Mac lets the screen helper (GhostexScreen) see the screen and use the mouse and
//! keyboard, asked of the helper itself, and what happens when they are off as Remote screen turns on.
//!
//! CDXC:RemoteScreen 2026-12-17 DECISION: the user, after turning Remote screen on for a Mac from
//! another computer and then finding they could see it but not control it: "how are we not showing
//! a message telling the user what he needs to approve on the other machine so remote control works
//! well when he enabled remote control on that other machine?? we have to fix this". So the status
//! carries `permissions` (Screen Recording, Accessibility) on macOS; when Remote screen turns on
//! with either off, gxserver asks the Mac to show the floating guide and leaves a bell row there saying which switches to turn on; Settings >
//! Devices on that Mac shows each permission with a button to reopen the guide, and the
//! computer's card on your other computers says what is still off there.
//! SEE-ALSO: apps/screen-helper/src/main.rs (`--ghostex-permissions`), apps/desktop/src/app/window/settings_modal/tabs/remote/remote_screen.rs, apps/desktop/src/app/remote_screen_state.rs, packages/gx-protocol/src/remote_screen.rs (`RemoteScreenPermissions`).

use std::io::Read as _;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::notification_feed::store::{
    insert_notification_feed_row, NewNotificationFeedRow, NOTIFICATION_FEED_KIND_CUSTOM,
};
use crate::server::AppState;

/// How long a check is reused: the status is read often, the grants change rarely.
const CACHE_FOR: Duration = Duration::from_secs(10);
/// A check that takes longer than this answers nothing.
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);
pub(super) use ghostex_gx_protocol::remote_screen::RemoteScreenPermissions as Permissions;

static CACHE: Mutex<Option<(Instant, Permissions)>> = Mutex::new(None);

/// Whether the helper's signature carries Apple's Persistent Content Capture entitlement, as its
/// last permission check said (`None`: not checked, or a helper that does not say).
static PERSISTENT_CONTENT_CAPTURE: Mutex<Option<bool>> = Mutex::new(None);

/// Whether GhostexScreen is signed with the Persistent Content Capture entitlement, which lets a
/// Mac keep it under Privacy & Security > Remote Desktop instead of asking every month.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: whether Remote Desktop itself is turned on cannot be read:
/// Apple's DTS answered "AFAICT there's no API that specifically returns the state of that
/// privilege" (developer forums thread 841530), `CGPreflightScreenCaptureAccess` ignores it, and a
/// ScreenCaptureKit call shows a system alert. Jump Desktop's own guide says "Connect cannot detect
/// this permission, so verify it manually". So only the entitlement is reported, and the Mac's
/// guide asks the person to check the row once.
pub(crate) fn persistent_content_capture() -> Option<bool> {
    *PERSISTENT_CONTENT_CAPTURE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// The permissions as last checked (`None` off macOS, without a helper, or before a check).
pub(crate) fn cached() -> Option<Permissions> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .map(|(_, permissions)| permissions)
}

/// Checks again when the last check is older than a few seconds (blocking: run off the async
/// threads). `None` off macOS or when the helper can't say.
pub(crate) fn current() -> Option<Permissions> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    if let Some((at, permissions)) = *CACHE.lock().unwrap_or_else(|e| e.into_inner()) {
        if at.elapsed() < CACHE_FOR {
            return Some(permissions);
        }
    }
    run_helper()
}

/// Checks now, whatever the last check said (blocking: run off the async threads).
pub(crate) fn check_now() -> Option<Permissions> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    run_helper()
}

/// Only the local Settings/guide call needs the signed bundle path.
pub(super) fn guide_probe() -> Value {
    let Some(now) = check_now() else {
        return Value::Null;
    };
    let Some(binary) = super::helper::helper_binary() else {
        return Value::Null;
    };
    let Some(app) = binary
        .ancestors()
        .find(|path| path.ends_with("GhostexScreen.app"))
    else {
        return Value::Null;
    };
    json!({
        "bundle": app,
        "permissions": now,
        "changedSignature": signature_changed(app, now),
        "persistentContentCapture": persistent_content_capture().unwrap_or(false),
    })
}

fn run_helper() -> Option<Permissions> {
    let binary = super::helper::helper_binary()?;
    let mut child = crate::platform::process::background_command(&binary)
        .arg("--ghostex-permissions")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + CHECK_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut text = String::new();
    child.stdout.take()?.read_to_string(&mut text).ok()?;
    let value: Value = serde_json::from_str(text.trim()).ok()?;
    let permissions = Permissions {
        screen_recording: value.get("screenRecording")?.as_bool()?,
        accessibility: value.get("accessibility")?.as_bool()?,
    };
    *PERSISTENT_CONTENT_CAPTURE
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = value
        .get("persistentContentCapture")
        .and_then(Value::as_bool);
    if permissions.all_on() {
        if let Some(app) = binary
            .ancestors()
            .find(|path| path.ends_with("GhostexScreen.app"))
        {
            signature_changed(app, permissions);
        }
    }
    let before = CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .replace((Instant::now(), permissions))
        .map(|(_, before)| before);
    if before != Some(permissions) {
        super::helper::trail(&format!(
            "GhostexScreen checked: Screen & System Audio Recording {}, Accessibility {}",
            on_off(permissions.screen_recording),
            on_off(permissions.accessibility),
        ));
    }
    Some(permissions)
}

fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

/// Remote screen just turned on: on a Mac with a permission off, show the floating guide (`guide`:
/// not when it turned on by default, switch.rs) and leave a bell row saying what to turn on. Runs
/// off the async threads.
pub(crate) fn note_turned_on(state: &AppState, guide: bool) {
    // Only GhostexScreen can say, and turning Remote screen on is what downloads it.
    if cfg!(target_os = "macos")
        && !super::helper::wait_for_helper(std::time::Duration::from_secs(10 * 60))
    {
        return;
    }
    let missing = check_now().map(|now| now.missing_rows(super::gate::macos_version()));
    let Some(missing) = missing.filter(|rows| !rows.is_empty()) else {
        return;
    };
    let missing = missing.join(" and ");
    if !super::gate::remote_screen_enabled(&state.paths) {
        return;
    }
    if guide {
        super::endpoint::broadcast_screen(state, true);
    }
    let name = crate::connected_computers::this_computer_name();
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let _ = insert_notification_feed_row(
        &db,
        NewNotificationFeedRow {
            project_id: PROJECT_ID.to_string(),
            session_id: SESSION_ID.to_string(),
            kind: NOTIFICATION_FEED_KIND_CUSTOM,
            title: format!("Allow screen sharing on {name}"),
            subtitle: name.clone(),
            body: format!(
                "Remote screen is on, but {missing} is off for GhostexScreen. In Ghostex there, open Settings > System > Permissions and press Allow beside Remote screen."
            ),
            agent_name: None,
            attention_event_id: None,
        },
    );
    super::endpoint::broadcast_state_changed(state);
}

/// The bell row's place: under the account prefix, so the phones already installed show it as a
/// row with no session behind it (as the Storage notices do, notification_feed/store.rs).
const SESSION_ID: &str = "account:remote-screen:permissions";
const PROJECT_ID: &str = "remote-screen";

// CDXC:RemoteScreen 2026-12-20 WHY: macOS can keep a checked row for the old
// signing identity. Compare designated requirements (a normal rebuild changes
// the binary hash). A failed preflight alone cannot tell us what the switch says.
fn requirement(app: &std::path::Path) -> Option<String> {
    let out = crate::platform::process::background_command("/usr/bin/codesign")
        .arg("-dr-")
        .arg(app)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    [out.stdout, out.stderr].iter().find_map(|bytes| {
        String::from_utf8_lossy(bytes)
            .lines()
            .find_map(|line| line.strip_prefix("designated => ").map(str::to_owned))
    })
}

fn previous_file() -> std::path::PathBuf {
    crate::ghostex_cli::rpc::ghostex_data_home()
        .join("remote-screen.noindex/last-granted-requirement")
}

pub(super) fn remember_previous(app: &std::path::Path) {
    let path = previous_file();
    if !path.exists() {
        if let Some(value) = requirement(app) {
            let _ = std::fs::write(path, value);
        }
    }
}

fn stale(now: Permissions, previous: Option<&str>, current: &str) -> bool {
    !now.all_on() && previous.is_some_and(|old| old != current)
}

fn signature_changed(app: &std::path::Path, now: Permissions) -> bool {
    static IDENTITY: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let Some(current) = IDENTITY.get_or_init(|| requirement(app)) else {
        return false;
    };
    let path = previous_file();
    let previous = std::fs::read_to_string(&path).ok();
    if now.all_on() && previous.as_ref() != Some(current) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, current);
    }
    stale(now, previous.as_deref(), current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_entry_requires_changed_identity_and_denied_access() {
        let denied = Permissions {
            screen_recording: false,
            accessibility: true,
        };
        assert!(stale(denied, Some("development"), "release"));
        assert!(!stale(denied, None, "release"));
        assert!(!stale(denied, Some("release"), "release"));
        assert!(!stale(
            Permissions {
                screen_recording: true,
                ..denied
            },
            Some("development"),
            "release"
        ));
    }
}
