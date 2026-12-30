//! `POST /api/remoteScreenSwitch`: controls Remote screen on the computer this gxserver runs on
//! and answers structured readiness/entry status for phone and desktop entry points.
//!
//! - `{action: "status"}`: `/api/remoteScreenStatus`'s answer plus `computer` and caller-aware
//!   `entry` readiness metadata.
//! - `{action: "entry"}`: structured phone/desktop entry-point status (4-step setup checklist,
//!   calling device's approval state + live countdown, quality/cellular presets, and capabilities).
//! - `{action: "set", on}`: saves `remoteScreenEnabled` through the app's own settings save (or
//!   gxserver's, on a computer without the app), waits until the settings file holds it, then
//!   answers the status. Stays restricted to the user's own computer/CLI/relayed desktop. With
//!   `byDefault: true` it only turns on a switch nobody has touched (below).
//! - `{action: "quality", quality}`: saves `remoteScreenQuality` (`sharp`, `balanced` or `smooth`)
//!   the same way, for the viewer's top bar on another of your computers or an approved/active
//!   paired phone (CDXC:RemoteScreen 2026-12-18 in gate.rs); a running stream takes it at once.
//! - `{action: "cancelApproval"}`: lets a waiting paired phone cancel its own pending ask-once
//!   request.
//!
//! CDXC:RemoteScreen 2026-12-14 DECISION:
//! User: "i literally can't enable remote control on a remote machine if i'm not physically accessing it … add a way to enable remote connect on my arch remote headless machine from my main machine that's paired to my arch machine". They picked a Turn on button on the computer's card in Remote, with `ghostex screen enable|disable --computer <name>` from their own terminal (Q1513, option A "Button on the computer's card"). Who may: the same callers as a built-in extension switch (`machine_extensions::may_switch_with`): this computer's owner app, the desktop connected here through Settings > Devices (the token file, naming no session), the `ghostex` CLI in your own terminal or over SSH, and a connected computer's relay only when it vouches the call came from you there and the owner's app connected that computer here. Refused, with a security-log entry: agent sessions, Ghostex terminal panes, paired phones and server links. The switch stays user-only for `ghostex settings set` and `updateSettingsPatch`. Turning it on writes `remoteScreen.enable`, which notifies (audit/notify.rs). Phones still ask before they open the screen; this only flips the switch.
//!
//! CDXC:RemoteScreen 2026-12-28 DECISION:
//! User: "make screen control enabled by default please for connected pcs". The desktop that connects to a computer turns Remote screen on there by itself (`byDefault`), under the same rule for who may as its Turn on button. It only does so while the switch was never touched, so an "off" somebody chose stays off, and a computer nobody connected to stays off. A phone still asks before its first look (approvals.rs), and Allow agents to use this screen stays off. On a Mac that still needs permissions it leaves the bell row but doesn't open the floating guide: nobody at that Mac asked for it.
//! SEE-ALSO: server/src/machine_extensions.rs (the shared rule and save), server/src/connected_computers/relay.rs (`relayed_user_header`), apps/desktop/src/app/remote_screen_state.rs (the Turn on button), server/src/ghostex_cli/screen.rs (`enable`/`disable`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use super::{approvals, gate, helper, permissions, watch};
use crate::domain::DomainStateError;
use crate::security::Principal;
use crate::server::AppState;

pub const REMOTE_SCREEN_SWITCH_ENDPOINT: &str = "/api/remoteScreenSwitch";

/// Recommended phone stream pixel budgets: ~1080p on Wi-Fi, 720p on throttled cellular links.
pub(crate) const DEFAULT_PHONE_MAX_PIXELS: u64 = 1920 * 1080;
pub(crate) const CELLULAR_PHONE_MAX_PIXELS: u64 = 1280 * 720;

/// The refusal for any caller that isn't you (turning Remote screen on or off).
const REFUSAL: &str = "Only you can turn Remote screen on or off: in Settings > Devices on that computer, with Turn on on its card in Remote on another of your computers, or with `ghostex screen enable` from a terminal outside Ghostex (or over SSH). Agent sessions, Ghostex terminal panes and phones can't.";

/// The turn-on being saved is a `byDefault` one, for whichever reader of the settings file sees it
/// first (`watch::note_settings_changed`).
static BY_DEFAULT: AtomicBool = AtomicBool::new(false);

/// One change of the switch at a time, so a `byDefault` one that waits for the app can't land on an
/// "off" that came in meanwhile.
static ONE_CHANGE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Whether the turn-on just seen was `byDefault`; answers it once.
pub(super) fn take_by_default() -> bool {
    BY_DEFAULT.swap(false, Ordering::SeqCst)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// Whether `caller` may change stream quality (`sharp`, `balanced`, `smooth`):
/// the user's own computer/CLI/relayed desktop, OR a paired phone that is approved for Remote
/// screen (or currently viewing the active stream) while Remote screen is switched on.
pub(crate) fn may_set_quality(
    paths: &crate::paths::GxserverPaths,
    caller: &Principal,
    params: &Map<String, Value>,
    active_viewer_device_id: Option<&str>,
) -> bool {
    if crate::machine_extensions::may_switch_with(caller, params) {
        return true;
    }
    if let Principal::Device { device_id } = caller {
        if !gate::remote_screen_enabled(paths) {
            return false;
        }
        return !gate::remote_screen_ask_once(paths)
            || approvals::is_approved(paths, device_id)
            || active_viewer_device_id == Some(device_id.as_str());
    }
    false
}

/// Structured 4-step setup checklist for phone and desktop entry points (`SetupStatusCard`).
fn setup_steps(
    computer: &str,
    platform: &str,
    helper_installed: bool,
    helper_download: Option<&ghostex_gx_protocol::remote_screen::RemoteScreenHelperDownload>,
    enabled: bool,
    perms: Option<ghostex_gx_protocol::remote_screen::RemoteScreenPermissions>,
    portal_token_saved: bool,
    macos: Option<ghostex_gx_protocol::remote_screen::MacosVersion>,
) -> (Vec<Value>, bool, bool, bool) {
    let mut steps = Vec::with_capacity(4);

    steps.push(json!({
        "id": "helper",
        "title": "Screen helper installed",
        "detail": match helper_download {
            Some(download) => download.line(&computer),
            None if helper_installed => format!("Ghostex on {computer} has GhostexScreen."),
            None => format!("Update Ghostex on {computer} to get GhostexScreen."),
        },
        // `optional` while it downloads: a start waits for it, so it stops nothing.
        "status": if helper_download.is_some() {
            "optional"
        } else if helper_installed {
            "ready"
        } else {
            "missing"
        },
        "required": helper_download.is_none(),
    }));

    steps.push(json!({
        "id": "enabled",
        "title": "Remote screen turned on",
        "detail": if enabled {
            format!("Remote screen is on for {computer}.")
        } else {
            format!("Open Settings > Devices > Remote screen on {computer} and turn it on.")
        },
        "status": if enabled { "ready" } else { "missing" },
        "required": true,
    }));

    let (can_see_perm, can_control_perm) = if platform == "macos" {
        let screen_ok = perms.map(|p| p.screen_recording).unwrap_or(false);
        let input_ok = perms.map(|p| p.accessibility).unwrap_or(false);
        // The rows as this Mac's System Settings names them (`macos_privacy_names`, CDXC:RemoteScreen
        // 2026-12-22 in gx-protocol).
        let names = ghostex_gx_protocol::remote_screen::macos_privacy_names(macos);
        let (screen_row, input_row) = (names.screen_recording, names.accessibility);
        steps.push(json!({
            "id": "screenRecording",
            "title": screen_row,
            "detail": if screen_ok {
                format!("Allowed for GhostexScreen on {computer}.")
            } else {
                format!("On {computer}, turn on GhostexScreen in System Settings > Privacy & Security > {screen_row}.")
            },
            "status": if screen_ok { "ready" } else { "missing" },
            "required": true,
        }));
        steps.push(json!({
            "id": "accessibility",
            "title": format!("{input_row} (mouse & keyboard)"),
            "detail": if input_ok {
                format!("Allowed for GhostexScreen on {computer}.")
            } else {
                format!("On {computer}, turn on GhostexScreen in System Settings > Privacy & Security > {input_row} to control the screen (watching works without it).")
            },
            "status": if input_ok { "ready" } else { "missing" },
            "required": false,
        }));
        (screen_ok, input_ok)
    } else if platform == "linux-wayland-portal" {
        steps.push(json!({
            "id": "portal",
            "title": "Desktop screen sharing permission",
            "detail": if portal_token_saved {
                format!("Screen sharing is already allowed on {computer}.")
            } else {
                format!("The first time a screen opens, {computer}'s desktop asks to allow screen sharing.")
            },
            "status": if portal_token_saved { "ready" } else { "optional" },
            "required": false,
        }));
        (true, true)
    } else {
        (true, true)
    };

    let can_see = helper_installed && enabled && can_see_perm;
    let can_control = can_see && can_control_perm;
    let ready = can_see;
    (steps, ready, can_see, can_control)
}

fn device_approval_json(
    paths: &crate::paths::GxserverPaths,
    caller: &Principal,
    pending_list: &[approvals::PendingApprovalInfo],
    now: u64,
) -> Value {
    let Principal::Device { device_id } = caller else {
        return json!({
            "state": "notRequired",
            "approvalId": Value::Null,
            "expiresAtMs": Value::Null,
            "remainingMs": Value::Null,
        });
    };
    if !gate::remote_screen_ask_once(paths) {
        return json!({
            "state": "notRequired",
            "approvalId": Value::Null,
            "expiresAtMs": Value::Null,
            "remainingMs": Value::Null,
        });
    }
    if approvals::is_approved(paths, device_id) {
        return json!({
            "state": "approved",
            "approvalId": Value::Null,
            "expiresAtMs": Value::Null,
            "remainingMs": Value::Null,
        });
    }
    if let Some(pending) = pending_list
        .iter()
        .find(|entry| entry.device_id == *device_id)
    {
        return json!({
            "state": "pending",
            "approvalId": pending.approval_id,
            "expiresAtMs": pending.expires_at_ms,
            "remainingMs": pending.expires_at_ms.saturating_sub(now),
        });
    }
    json!({
        "state": "ask",
        "approvalId": Value::Null,
        "expiresAtMs": Value::Null,
        "remainingMs": Value::Null,
    })
}

fn active_viewer_id_for_caller<'a>(
    session: Option<&'a helper::ScreenSessionInfo>,
    caller: &Principal,
) -> Option<&'a str> {
    let info = session?;
    if let Principal::Device { device_id } = caller {
        if let Some(viewer) = info
            .viewers
            .iter()
            .find(|lease| lease.device_id.as_deref() == Some(device_id.as_str()))
        {
            return viewer.device_id.as_deref();
        }
    }
    info.viewer_device_id.as_deref()
}

fn entry_json(state: &AppState, caller: &Principal, params: &Map<String, Value>) -> Value {
    let snap = approvals::status_snapshot(&state.paths);
    let enabled = snap.enabled;
    let computer = crate::connected_computers::this_computer_name();
    let platform = gate::platform_label();
    let helper_installed = helper::helper_available();
    let helper_download = helper::helper_download();
    let session = helper::current();
    let locked = watch::locked();
    let perms = permissions::cached();
    let portal_saved = gate::portal_token_saved(&state.paths);
    let (steps, steps_ready, can_see, can_control) = setup_steps(
        &computer,
        platform,
        helper_installed,
        helper_download.as_ref(),
        enabled,
        perms,
        portal_saved,
        gate::macos_version(),
    );
    let active_viewer_id = active_viewer_id_for_caller(session.as_ref(), caller);
    let can_toggle = crate::machine_extensions::may_switch_with(caller, params);
    let can_change_quality = may_set_quality(&state.paths, caller, params, active_viewer_id);
    let approval = device_approval_json(&state.paths, caller, &snap.pending, now_ms());

    json!({
        "computer": computer,
        "platform": platform,
        "enabled": enabled,
        "sharingEpoch": snap.sharing_epoch,
        "helperInstalled": helper_installed,
        "helperDownload": helper_download,
        "running": session.is_some(),
        "locked": locked,
        "ready": steps_ready && !locked,
        "canSee": can_see,
        "canControl": can_control,
        "canToggle": can_toggle,
        "canChangeQuality": can_change_quality,
        "quality": gate::remote_screen_quality(&state.paths).as_str(),
        "availableQualities": ["sharp", "balanced", "smooth"],
        "presets": {
            "defaultMaxPixels": DEFAULT_PHONE_MAX_PIXELS,
            "cellularMaxPixels": CELLULAR_PHONE_MAX_PIXELS,
        },
        "deviceApproval": approval,
        "setupSteps": steps,
    })
}

fn status(state: &AppState, caller: &Principal, params: &Map<String, Value>) -> Value {
    let mut status = super::endpoint::status_json(state);
    let entry = entry_json(state, caller, params);
    if let Some(object) = status.as_object_mut() {
        object.insert(
            "computer".into(),
            Value::from(crate::connected_computers::this_computer_name()),
        );
        object.insert("entry".into(), entry);
    }
    status
}

fn audit(caller: &Principal, on: bool, by_default: bool, outcome: crate::audit::Outcome) {
    let by_itself = if by_default { " by itself" } else { "" };
    let from = match caller {
        Principal::Peer { name, .. } => format!(" from {name}"),
        _ => String::new(),
    };
    crate::audit::record(
        crate::audit::Action::new(
            if on {
                "remoteScreen.enable"
            } else {
                "remoteScreen.disable"
            },
            format!(
                "Turn {} Remote screen on {}{by_itself}{from}",
                if on { "on" } else { "off" },
                crate::connected_computers::this_computer_name()
            ),
        )
        .target("Remote screen"),
        crate::audit::Actor::current(),
        outcome,
        None,
    );
}

async fn set(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let on = params
        .get("on")
        .and_then(Value::as_bool)
        .ok_or_else(|| DomainStateError::bad_request("Say whether to turn it on or off."))?;
    let by_default = params.get("byDefault").and_then(Value::as_bool) == Some(true);
    if !crate::machine_extensions::may_switch_with(caller, params) {
        audit(
            caller,
            on,
            false,
            crate::audit::Outcome::Refused(REFUSAL.to_string()),
        );
        return Err(DomainStateError {
            code: "forbidden",
            message: REFUSAL.to_string(),
        });
    }
    // A task of its own finishes what it started, also when the caller is gone by then. It keeps the
    // request's caller for the security log.
    let task = {
        let (state, caller) = (state.clone(), caller.clone());
        tokio::spawn(crate::audit::within_caller(
            crate::audit::current_caller(),
            async move { change(&state, &caller, on, by_default).await },
        ))
    };
    task.await.unwrap_or_else(|_| {
        Err(DomainStateError {
            code: "internalError",
            message: "Changing it stopped unexpectedly. Check whether it is on now.".to_string(),
        })
    })?;
    Ok(status(state, caller, params))
}

/// Saves the switch and writes the security log, one change at a time from the first look to the
/// log entry.
async fn change(
    state: &AppState,
    caller: &Principal,
    on: bool,
    by_default: bool,
) -> Result<(), DomainStateError> {
    let _one = ONE_CHANGE.lock().await;
    if by_default && !(on && gate::remote_screen_never_chosen(&state.paths)) {
        return Ok(());
    }
    let mut patch = Map::new();
    patch.insert(gate::REMOTE_SCREEN_SETTING.to_string(), Value::Bool(on));
    BY_DEFAULT.store(by_default, Ordering::SeqCst);
    if let Err(error) = crate::machine_extensions::save_user_switch(state, &patch).await {
        BY_DEFAULT.store(false, Ordering::SeqCst);
        audit(
            caller,
            on,
            by_default,
            crate::audit::Outcome::Failed(error.message.clone()),
        );
        return Err(error);
    }
    // The settings watch tells every client too; this makes the answer and the frame agree now.
    super::watch::note_settings_changed(state);
    BY_DEFAULT.store(false, Ordering::SeqCst);
    audit(caller, on, by_default, crate::audit::Outcome::Done);
    Ok(())
}

async fn set_quality(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let expected_epoch = super::state_machine::parse_expected_epoch(params.get("sharingEpoch"))
        .map_err(DomainStateError::bad_request)?;
    let quality = params
        .get("quality")
        .and_then(Value::as_str)
        .and_then(gate::Quality::parse)
        .ok_or_else(|| DomainStateError::bad_request("Say sharp, balanced or smooth."))?;
    if matches!(caller, Principal::Device { .. }) {
        if let Err((_status, code, message)) =
            approvals::check_sharing_strict(&state.paths, expected_epoch)
        {
            return Err(DomainStateError { code, message });
        }
    }
    let session = helper::current();
    let active_viewer_id = active_viewer_id_for_caller(session.as_ref(), caller);
    if !may_set_quality(&state.paths, caller, params, active_viewer_id) {
        let message = match caller {
            Principal::Device { .. } if !gate::remote_screen_enabled(&state.paths) => {
                "Remote screen is off on this computer."
            }
            Principal::Device { .. } => {
                "Approve this phone on the computer before changing stream quality."
            }
            _ => "Only you or an approved viewer can change how this screen looks: in Settings > Devices on that computer, or from the screen viewer's quality menu.",
        };
        return Err(DomainStateError {
            code: "forbidden",
            message: message.to_string(),
        });
    }
    let mut patch = Map::new();
    patch.insert(
        gate::REMOTE_SCREEN_QUALITY_SETTING.to_string(),
        Value::from(quality.as_str()),
    );
    crate::machine_extensions::save_user_switch(state, &patch).await?;
    super::watch::note_settings_changed(state);
    Ok(status(state, caller, params))
}

fn cancel_approval(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let Principal::Device { device_id } = caller else {
        return Err(DomainStateError {
            code: "forbidden",
            message: "Only a waiting paired device can cancel its own screen request.".to_string(),
        });
    };
    let expected_epoch = super::state_machine::parse_expected_epoch(params.get("sharingEpoch"))
        .map_err(DomainStateError::bad_request)?;
    let snap = approvals::status_snapshot(&state.paths);
    if !super::state_machine::epoch_matches(snap.sharing_epoch, expected_epoch) {
        return Ok(json!({ "cancelled": false }));
    }
    let pending: Vec<String> = snap
        .pending
        .into_iter()
        .filter(|entry| entry.device_id == *device_id)
        .map(|entry| entry.approval_id)
        .collect();
    let cancelled = !pending.is_empty();
    for approval_id in pending {
        approvals::remove_pending(&approval_id);
    }
    if cancelled {
        super::endpoint::broadcast_state_changed(state);
    }
    Ok(json!({ "cancelled": cancelled }))
}

pub(crate) async fn dispatch(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    match params
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("status")
    {
        "status" => {
            let _ = tokio::task::spawn_blocking(permissions::current).await;
            Ok(status(state, caller, params))
        }
        "entry" => {
            let _ = tokio::task::spawn_blocking(permissions::current).await;
            Ok(entry_json(state, caller, params))
        }
        "set" => set(state, caller, params).await,
        "quality" => set_quality(state, caller, params).await,
        "cancelApproval" => cancel_approval(state, caller, params),
        _ => Err(DomainStateError::bad_request(
            "Unknown Remote screen action.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ghostex_gx_protocol::remote_screen::{MacosVersion, RemoteScreenPermissions};

    fn write_settings(paths: &crate::paths::GxserverPaths, body: &str) {
        std::fs::create_dir_all(&paths.app_config_dir).unwrap();
        std::fs::write(
            crate::shared_settings_file::shared_settings_path(paths),
            body,
        )
        .unwrap();
    }

    #[test]
    fn phone_quality_permission_requires_enabled_and_approved_or_active() {
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
        let phone = Principal::Device {
            device_id: "phone-1".into(),
        };
        let agent = Principal::Session {
            project_id: "P1".into(),
            session_id: "S1".into(),
            role: crate::security::SessionRole::Agent,
        };
        let owner = Principal::Owner {
            device_id: "mac-1".into(),
        };
        let empty = Map::new();

        // Off by default: owner may still configure quality; phone and agent may not.
        assert!(may_set_quality(&paths, &owner, &empty, None));
        assert!(!may_set_quality(&paths, &phone, &empty, None));
        assert!(!may_set_quality(&paths, &agent, &empty, None));

        // Remote screen on with ask-once: unapproved idle phone is refused, active viewer allowed.
        write_settings(
            &paths,
            r#"{"remoteScreenEnabled":true,"remoteScreenAskOnce":true}"#,
        );
        assert!(!may_set_quality(&paths, &phone, &empty, None));
        assert!(may_set_quality(&paths, &phone, &empty, Some("phone-1")));
        assert!(!may_set_quality(&paths, &phone, &empty, Some("phone-2")));
        assert!(!may_set_quality(&paths, &agent, &empty, Some("S1")));

        // Ask-once disabled: paired phone may change quality while Remote screen is on.
        write_settings(
            &paths,
            r#"{"remoteScreenEnabled":true,"remoteScreenAskOnce":false}"#,
        );
        assert!(may_set_quality(&paths, &phone, &empty, None));
        assert!(!may_set_quality(&paths, &agent, &empty, None));
    }

    #[test]
    fn macos_setup_steps_name_the_rows_as_that_mac_names_them() {
        let off = Some(RemoteScreenPermissions {
            screen_recording: false,
            accessibility: false,
        });
        let (steps, ..) = setup_steps(
            "MacBook",
            "macos",
            true,
            None,
            true,
            off,
            false,
            MacosVersion::parse("27.0"),
        );
        let input = steps[3]["detail"].as_str().unwrap();
        assert!(input.contains("Privacy & Security > Device Control and Data Access"));
        assert!(steps[3]["title"]
            .as_str()
            .unwrap()
            .starts_with("Device Control and Data Access"));
        let (steps, ..) = setup_steps(
            "MacBook",
            "macos",
            true,
            None,
            true,
            off,
            false,
            MacosVersion::parse("26.0"),
        );
        assert!(steps[3]["detail"]
            .as_str()
            .unwrap()
            .contains("Privacy & Security > Accessibility"));
        let (steps, ..) = setup_steps(
            "MacBook",
            "macos",
            true,
            None,
            true,
            off,
            false,
            MacosVersion::parse("14.0"),
        );
        assert!(steps[2]["detail"]
            .as_str()
            .unwrap()
            .contains("Privacy & Security > Screen Recording."));
    }

    #[test]
    fn macos_setup_steps_distinguish_watch_and_control_readiness() {
        let (steps, ready, can_see, can_control) = setup_steps(
            "MacBook",
            "macos",
            true,
            None,
            true,
            Some(RemoteScreenPermissions {
                screen_recording: true,
                accessibility: false,
            }),
            false,
            MacosVersion::parse("27.0"),
        );
        assert_eq!(steps.len(), 4);
        assert!(ready);
        assert!(can_see);
        assert!(!can_control);
        assert_eq!(steps[2]["id"], "screenRecording");
        assert_eq!(steps[2]["status"], "ready");
        assert_eq!(steps[3]["id"], "accessibility");
        assert_eq!(steps[3]["status"], "missing");
        assert_eq!(steps[3]["required"], false);

        let (_, ready_off, can_see_off, can_control_off) = setup_steps(
            "MacBook",
            "macos",
            true,
            None,
            false,
            Some(RemoteScreenPermissions {
                screen_recording: true,
                accessibility: true,
            }),
            false,
            MacosVersion::parse("27.0"),
        );
        assert!(!ready_off);
        assert!(!can_see_off);
        assert!(!can_control_off);
    }
}
