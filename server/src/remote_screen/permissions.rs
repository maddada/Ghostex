//! Whether this Mac lets the screen helper (GhostexScreen) see the screen and use the mouse and
//! keyboard, asked of the helper itself, and what happens when they are off as Remote screen turns on.
//!
//! CDXC:RemoteScreen 2026-12-17 DECISION: the user, after turning Remote screen on for a Mac from
//! another computer and then finding they could see it but not control it: "how are we not showing
//! a message telling the user what he needs to approve on the other machine so remote control works
//! well when he enabled remote control on that other machine?? we have to fix this". So the status
//! carries `permissions` (Screen Recording, Accessibility) on macOS; when Remote screen turns on
//! with either off, gxserver shows macOS's own prompts on that Mac (which also list GhostexScreen
//! in System Settings) and leaves a bell row there saying which switches to turn on; Settings >
//! Devices on that Mac shows each permission with a button to its System Settings pane, and the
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
/// macOS's prompts wait for the person; gxserver doesn't.
const ASK_TIMEOUT: Duration = Duration::from_secs(3);

/// What macOS allows GhostexScreen to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Permissions {
    pub(crate) screen_recording: bool,
    pub(crate) accessibility: bool,
}

impl Permissions {
    pub(crate) fn all_on(self) -> bool {
        self.screen_recording && self.accessibility
    }

    pub(crate) fn json(self) -> Value {
        json!({
            "screenRecording": self.screen_recording,
            "accessibility": self.accessibility,
        })
    }
}

static CACHE: Mutex<Option<(Instant, Permissions)>> = Mutex::new(None);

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
    run_helper(false, CHECK_TIMEOUT)
}

/// Checks now, whatever the last check said (blocking: run off the async threads).
pub(crate) fn check_now() -> Option<Permissions> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    run_helper(false, CHECK_TIMEOUT)
}

/// Shows macOS's prompts for what is off and answers what is on now.
pub(crate) fn ask() -> Option<Permissions> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    super::helper::trail("asking macOS to show its prompts for what is off for GhostexScreen");
    let answer = run_helper(true, ASK_TIMEOUT);
    if answer.is_none() {
        super::helper::trail("macOS's prompt is still open; checking again without it");
    }
    answer.or_else(|| run_helper(false, CHECK_TIMEOUT))
}

fn run_helper(ask: bool, timeout: Duration) -> Option<Permissions> {
    let binary = super::helper::helper_binary()?;
    let mut child = crate::platform::process::background_command(&binary)
        .arg(if ask {
            "--ghostex-permissions=ask"
        } else {
            "--ghostex-permissions"
        })
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                // Still asking (a prompt is up) or gone wrong: leave the prompt, take no answer.
                if !ask {
                    let _ = child.kill();
                }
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
    let before = CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .replace((Instant::now(), permissions))
        .map(|(_, before)| before);
    if ask || before != Some(permissions) {
        super::helper::trail(&format!(
            "GhostexScreen {}: Screen & System Audio Recording {}, Accessibility {}",
            if ask { "after asking macOS" } else { "checked" },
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

/// What is still off, in words for a person, as System Settings names it.
///
/// CDXC:RemoteScreen 2026-12-17 WHY: since macOS 15 (the oldest Ghostex runs on) Screen Recording is
/// called "Screen & System Audio Recording", and that one switch covers the screen's picture and its
/// sound, so hearing a Mac needs no permission of its own.
/// SEE-ALSO: packages/gx-protocol/src/remote_screen.rs (`RemoteScreenPermissions::missing_words`).
pub(crate) fn missing_words(permissions: Permissions) -> Option<&'static str> {
    match (permissions.screen_recording, permissions.accessibility) {
        (true, true) => None,
        (false, false) => Some("Screen & System Audio Recording and Accessibility"),
        (false, true) => Some("Screen & System Audio Recording"),
        (true, false) => Some("Accessibility"),
    }
}

/// Remote screen just turned on: on a Mac with a permission off, show macOS's prompts and leave a
/// bell row saying what to turn on. Runs off the async threads.
pub(crate) fn note_turned_on(state: &AppState) {
    let Some(before) = current() else {
        return;
    };
    if before.all_on() {
        return;
    }
    let now = ask().unwrap_or(before);
    let Some(missing) = missing_words(now) else {
        return;
    };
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
                "Remote screen is on, but {missing} is off for GhostexScreen. Open System Settings > Privacy & Security and turn on GhostexScreen under {missing}, or your other devices can't see, hear or control this Mac."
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
