//! Settings > System > Permissions with a scripted Mac: Allow and Allow all switch the rows on one
//! after the other, as macOS would once the user did its part in System Settings.
//!
//! States: `mac-permissions` (three things missing), `mac-permissions-old` (macOS lists an older
//! copy, and Computer Use wants a restart), `mac-permissions-restart`, `mac-permissions-done` and
//! `mac-permissions-other` (another Mac, to look at only). `computer-use` (settings_e.rs) gets its
//! one line about macOS from here too.
use ghostex_gx_protocol::mac_permissions::{
    MAC_PERMISSIONS_ENDPOINT, MAC_PERMISSIONS_SETTINGS_TAB, MacPermissionId, MacPermissionRow,
    MacPermissionState, MacPermissions,
};
use serde_json::{Map, Value, json};
use std::cell::RefCell;

/// How long one step of Allow takes here.
const STEP_MS: u64 = 1500;

const COMPUTER_USE: &str = "computer-use";

thread_local! {
    static ROWS: RefCell<Option<MacPermissions>> = const { RefCell::new(None) };
}

pub(super) fn owns(state: &str) -> bool {
    state.starts_with("mac-permissions")
}

pub(super) fn story_settings(state: &str, settings: &mut Map<String, Value>) {
    if state == "mac-permissions-other" {
        settings.insert(
            "remoteMachines".into(),
            json!([{ "id": "remote-1", "name": "Mac16", "sshHost": "10.0.0.16", "sshUser": "you" }]),
        );
    }
}

pub(super) fn open_message(state: &str) -> Option<Value> {
    owns(state).then(|| match state {
        "mac-permissions-other" => {
            json!({ "initialTab": MAC_PERMISSIONS_SETTINGS_TAB, "initialMachineId": "remote-1" })
        }
        "mac-permissions" => {
            json!({ "initialTab": MAC_PERMISSIONS_SETTINGS_TAB, "initialSection": "screenshots" })
        }
        _ => json!({ "initialTab": MAC_PERMISSIONS_SETTINGS_TAB }),
    })
}

fn story(state: &str) -> MacPermissions {
    use MacPermissionId::*;
    use MacPermissionState::*;
    let state_of = |id| match (state, id) {
        ("mac-permissions-done", _) => Allowed,
        ("mac-permissions-old", Screenshots) => OutOfDate,
        ("mac-permissions-old", ComputerUse) => NeedsRestart,
        ("mac-permissions-restart", Screenshots) => NeedsRestart,
        (COMPUTER_USE, ComputerUse) => NotAllowed,
        ("mac-permissions" | "mac-permissions-other", Screenshots | Microphone | Folders) => {
            NotAllowed
        }
        _ => Allowed,
    };
    MacPermissions {
        rows: MacPermissionId::ALL
            .into_iter()
            .map(|id| MacPermissionRow {
                id,
                state: state_of(id),
                refused: false,
            })
            .collect(),
        macos_major: Some(27),
        macos_minor: Some(3),
        read_at_ms: 1,
    }
}

fn now(state: &str) -> MacPermissions {
    ROWS.with(|rows| {
        rows.borrow_mut()
            .get_or_insert_with(|| story(state))
            .clone()
    })
}

fn payload(list: &MacPermissions, walk: Option<(MacPermissionId, usize, usize)>) -> Value {
    json!({
        "type": "macPermissions",
        "permissions": list,
        "walk": walk.map(|(id, step, steps)| json!({ "id": id, "step": step, "steps": steps })),
        "restarting": false,
    })
}

/// What the app answers, and after how many milliseconds.
pub(super) fn script(state: &str, message: &Value) -> Vec<(u64, Value)> {
    if !owns(state) && state != COMPUTER_USE {
        return Vec::new();
    }
    let ids = match message.get("type").and_then(Value::as_str) {
        Some("requestRemoteMachineConnectStates") => {
            let connected = if state == "mac-permissions-other" {
                json!({ "remote-1": "connected" })
            } else {
                json!({})
            };
            return vec![(
                0,
                json!({
                    "type": "remoteMachineConnectStates",
                    "states": connected,
                    "macs": ["remote-1"],
                }),
            )];
        }
        // Once, so a later poll never undoes a step the script is still showing.
        Some("requestMacPermissions") => {
            return if ROWS.with(|rows| rows.borrow().is_none()) {
                vec![(0, payload(&now(state), None))]
            } else {
                Vec::new()
            };
        }
        Some("allowAllMacPermissions") => now(state).missing(),
        Some("allowMacPermission" | "restartForMacPermission") => message
            .get("id")
            .and_then(Value::as_str)
            .and_then(MacPermissionId::from_id)
            .map_or_else(
                || {
                    let rows = now(state).rows;
                    rows.iter()
                        .filter(|row| row.state == MacPermissionState::NeedsRestart)
                        .map(|row| row.id)
                        .collect()
                },
                |id| vec![id],
            ),
        _ => return Vec::new(),
    };
    let mut list = now(state);
    let mut answers = Vec::new();
    for (index, id) in ids.iter().enumerate() {
        let at = STEP_MS * index as u64;
        answers.push((at, payload(&list, Some((*id, index + 1, ids.len())))));
        list = list.with_rows(&[MacPermissionRow {
            id: *id,
            state: MacPermissionState::Allowed,
            refused: false,
        }]);
    }
    answers.push((STEP_MS * ids.len() as u64, payload(&list, None)));
    ROWS.with(|rows| *rows.borrow_mut() = Some(list));
    answers
}

/// Mac16's gxserver.
pub(super) fn remote_rpc(state: &str, path: &str, params: &Value) -> Option<Result<Value, String>> {
    (owns(state) && path == MAC_PERMISSIONS_ENDPOINT).then(|| {
        Ok(match params.get("op").and_then(Value::as_str) {
            Some("show") => json!({ "ok": true }),
            _ => json!({ "isMac": true, "permissions": story(state) }),
        })
    })
}
