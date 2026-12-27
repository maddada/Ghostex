//! `POST /api/macPermissions`: what macOS lets Ghostex do on the Mac this gxserver runs on, for
//! Settings > System > Permissions there, on another computer, and on the phone.
//!
//! CDXC:MacPermissions 2026-12-24 WHY: macOS answers "may I" for the app that asks, and Ghostex.app holds the grants, so gxserver can't read them itself: the app on this Mac reads them and hands the list over (`report`), and gxserver keeps the last one, so it still answers while the app is closed.
//! SEE-ALSO: packages/gx-protocol/src/mac_permissions.rs (the rows and the user's decision), apps/desktop/src/app/mac_permissions/ (the reads).

use std::path::PathBuf;
use std::sync::Mutex;

use ghostex_gx_protocol::mac_permissions::{MacPermissions, MAC_PERMISSIONS_SETTINGS_TAB};
use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::security::Principal;
use crate::server::AppState;

/// How long the app on this Mac gets to open Settings there.
const SHOW_TIMEOUT_MS: u64 = 10_000;
/// A list longer than this isn't one of ours.
const MAX_ROWS: usize = 32;

/// The last list the app handed over, read from its file the first time.
static LAST: Mutex<Option<MacPermissions>> = Mutex::new(None);

fn file(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join("mac-permissions.json")
}

fn last(paths: &GxserverPaths) -> Option<MacPermissions> {
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_none() {
        *last = read_file(paths);
    }
    last.clone()
}

fn read_file(paths: &GxserverPaths) -> Option<MacPermissions> {
    serde_json::from_slice(&std::fs::read(file(paths)).ok()?).ok()
}

/// Keeps `list`; the file is written only when a row changed.
fn keep(paths: &GxserverPaths, list: MacPermissions) -> Result<(), DomainStateError> {
    let changed = !last(paths).is_some_and(|before| before.same_as(&list));
    if changed {
        let path = file(paths);
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, json!(list).to_string()));
        written.map_err(|error| {
            DomainStateError::corrupt_state(format!("Couldn't save the permissions: {error}"))
        })?;
    }
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(list);
    Ok(())
}

/// The user's own app or terminal, here or on another of their computers: never an agent's
/// session, a phone, a guest or an extension.
fn is_user(caller: &Principal) -> bool {
    crate::machine_extensions::may_switch(caller)
}

fn may_read(caller: &Principal) -> bool {
    !matches!(
        caller,
        Principal::Guest { .. } | Principal::Extension { .. } | Principal::Anonymous
    )
}

fn refused(message: &str) -> DomainStateError {
    DomainStateError {
        code: "forbidden",
        message: message.to_string(),
    }
}

/// `op`: `status` (the default), `report` (the app on this Mac, with `permissions`) or `show`
/// (opens Settings > System > Permissions on this Mac, where macOS takes the clicks).
pub(crate) async fn dispatch(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    match params.get("op").and_then(Value::as_str).unwrap_or("status") {
        "status" if may_read(caller) => Ok(status(&state.paths, cfg!(target_os = "macos"))),
        "status" => Err(refused("This caller can't read this Mac's permissions.")),
        "report" => {
            if !is_user(caller) {
                return Err(refused(
                    "Only the Ghostex app on this Mac can report its permissions.",
                ));
            }
            report(&state.paths, params)
        }
        "show" => {
            if !is_user(caller) {
                return Err(refused(
                    "Only you can open Settings on this Mac, from Ghostex on another of your computers.",
                ));
            }
            let payload = json!({ "tab": MAC_PERMISSIONS_SETTINGS_TAB, "userInitiated": true });
            let Value::Object(payload) = payload else {
                unreachable!()
            };
            state
                .event_hub
                .dispatch_renderer_command("openSettings".to_string(), payload, SHOW_TIMEOUT_MS)
                .await
                .map_err(|_| DomainStateError {
                    code: "dependencyUnavailable",
                    message: "Ghostex isn't open on that Mac. Open it there first.".to_string(),
                })
        }
        other => Err(DomainStateError::bad_request(format!(
            "Unknown op: {other}"
        ))),
    }
}

fn status(paths: &GxserverPaths, is_mac: bool) -> Value {
    json!({
        "isMac": is_mac,
        // `null` until the app on this Mac has read them once.
        "permissions": if is_mac { last(paths) } else { None },
    })
}

fn report(paths: &GxserverPaths, params: &Map<String, Value>) -> Result<Value, DomainStateError> {
    let list: MacPermissions = params
        .get("permissions")
        .cloned()
        .and_then(|list| serde_json::from_value(list).ok())
        .ok_or_else(|| DomainStateError::bad_request("permissions must be a list of rows."))?;
    if list.rows.len() > MAX_ROWS {
        return Err(DomainStateError::bad_request("Too many rows."));
    }
    keep(paths, list)?;
    Ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ghostex_gx_protocol::mac_permissions::{MacPermissionId, MacPermissionState};

    #[test]
    fn a_reported_list_is_kept_and_read_again_from_its_file() {
        let home = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
        assert_eq!(status(&paths, true)["permissions"], Value::Null);
        let params = json!({ "permissions": {
            "rows": [{ "id": "screenshots", "state": "notAllowed" }],
            "macosMajor": 27,
            "readAtMs": 7,
        }});
        report(&paths, params.as_object().unwrap()).unwrap();
        let read = read_file(&paths).unwrap();
        assert_eq!(
            read.state(MacPermissionId::Screenshots),
            Some(MacPermissionState::NotAllowed)
        );
        assert_eq!(
            status(&paths, true)["permissions"]["rows"][0]["id"],
            "screenshots"
        );
        assert_eq!(status(&paths, false)["permissions"], Value::Null);
        assert!(report(&paths, &Map::new()).is_err());
    }

    #[test]
    fn agents_phones_and_guests_only_get_what_is_theirs() {
        let session = Principal::Session {
            project_id: "P1".into(),
            session_id: "G1".into(),
            role: crate::security::SessionRole::Agent,
        };
        let phone = Principal::Device {
            device_id: "d".into(),
        };
        let guest = Principal::Guest {
            share_id: "s".into(),
        };
        assert!(may_read(&session) && !is_user(&session));
        assert!(may_read(&phone) && !is_user(&phone));
        assert!(!may_read(&guest) && !is_user(&guest));
    }
}
