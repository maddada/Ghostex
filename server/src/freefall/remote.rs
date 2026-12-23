//! Remote Freefall control and live state fan-out (`/api/freefallCommand`, `/api/reportFreefallState`,
//! `freefallStateChanged`).
//!
//! CDXC:Freefall 2026-12-21 WHY: Freefall runs inside the desktop app where OS permissions live, so
//! gxserver bridges owner-only remote commands to the desktop renderer and fans out its latest state.

use std::sync::{Mutex, OnceLock};

use ghostex_gx_protocol::freefall::{
    FreefallCommandOp, FreefallDesktopReport, FreefallDesktopState,
};
use serde_json::{json, Map, Value};

use super::install::Client;
use super::{brain, feature, http};
use crate::constants::GXSERVER_PROTOCOL_VERSION;
use crate::domain::{read_domain_rpc_params, DomainStateError};
use crate::security::Principal;
use crate::server::AppState;

/// Authenticated remote command and status endpoint for Freefall.
pub(crate) const COMMAND_ENDPOINT: &str = "/api/freefallCommand";
/// Local-only endpoint the desktop app posts its live Freefall state snapshots to.
pub(crate) const REPORT_STATE_ENDPOINT: &str = "/api/reportFreefallState";
/// Event type broadcast whenever Freefall's remote-visible state changes.
pub(crate) const STATE_CHANGED_EVENT_TYPE: &str = "freefallStateChanged";
/// Narrow `/api/events?stream=freefall` stream token for clients watching Freefall live.
pub(crate) const EVENTS_STREAM_FREEFALL: &str = "freefall";
/// Capability advertised by `/api/health/server` and `ghostex server endpoint`.
pub(crate) const CAPABILITY_FREEFALL_REMOTE: &str = "freefallRemote";
/// Internal renderer command action dispatched to the desktop app (never in `RENDERER_COMMAND_ACTIONS`).
pub(crate) const RENDERER_ACTION: &str = "freefallCommand";

const STATUS_RENDERER_TIMEOUT_MS: u64 = 2_500;
const COMMAND_RENDERER_TIMEOUT_MS: u64 = 15_000;

fn failure(code: &'static str, message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code,
        message: message.into(),
    }
}

fn now_ms() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}

#[derive(Default)]
struct RemoteStateStore {
    revision: u64,
    updated_at_ms: u64,
    desktop: Option<FreefallDesktopReport>,
}

impl RemoteStateStore {
    /// Applies a snapshot reported by the desktop app, guarding against out-of-order reports from
    /// the same desktop instance. Returns `true` when the remote-visible state changed.
    fn apply_desktop(&mut self, incoming: FreefallDesktopReport) -> bool {
        if let Some(current) = &self.desktop {
            let same_instance = incoming.desktop_instance_id.is_some()
                && incoming.desktop_instance_id == current.desktop_instance_id;
            if same_instance
                && incoming.desktop_seq > 0
                && incoming.desktop_seq < current.desktop_seq
            {
                return false;
            }
            if current.state == incoming.state {
                if same_instance && incoming.desktop_seq > current.desktop_seq {
                    self.desktop = Some(incoming);
                }
                return false;
            }
        }
        self.desktop = Some(incoming);
        self.revision = self.revision.saturating_add(1);
        self.updated_at_ms = now_ms();
        true
    }

    /// Clears live desktop state when no desktop renderer remains connected.
    fn clear_on_disconnect(&mut self) -> bool {
        let had_active = self.desktop.as_ref().is_some_and(|report| {
            report.state.phase != "off"
                || !report.state.rows.is_empty()
                || report.state.confirm.is_some()
        });
        self.desktop = None;
        if !had_active {
            return false;
        }
        self.revision = self.revision.saturating_add(1);
        self.updated_at_ms = now_ms();
        true
    }

    fn bump_server_state(&mut self) {
        self.revision = self.revision.saturating_add(1);
        self.updated_at_ms = now_ms();
    }

    fn has_desktop_state(&self) -> bool {
        self.desktop.is_some()
    }

    fn snapshot(&self, app_connected: bool) -> (u64, u64, FreefallDesktopState) {
        let live = if app_connected {
            self.desktop
                .as_ref()
                .map(|r| r.state.clone())
                .unwrap_or_default()
        } else {
            FreefallDesktopState::default()
        };
        (self.revision, self.updated_at_ms, live)
    }
}

fn store() -> &'static Mutex<RemoteStateStore> {
    static STORE: OnceLock<Mutex<RemoteStateStore>> = OnceLock::new();
    STORE.get_or_init(Default::default)
}

fn with_store<T>(f: impl FnOnce(&mut RemoteStateStore) -> T) -> T {
    let mut guard = store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f(&mut guard)
}

/// Composes the full remote Freefall state returned by `/api/freefallCommand` and embedded inside
/// `freefallStateChanged` frames.
pub(super) fn compose_state_json(
    paths: &crate::paths::GxserverPaths,
    client: Client,
    app_connected: bool,
) -> Value {
    let mut payload = http::read_server_facts(paths, client);
    let (revision, updated_at_ms, live) = with_store(|s| s.snapshot(app_connected));
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("appConnected".into(), Value::Bool(app_connected));
        obj.insert("revision".into(), Value::from(revision));
        obj.insert("updatedAtMs".into(), Value::from(updated_at_ms));
        obj.insert("active".into(), Value::Bool(live.phase != "off"));
        if let Ok(Value::Object(fields)) = serde_json::to_value(live) {
            obj.extend(fields);
        }
    }
    payload
}

fn state_frame(state: &AppState, mut payload: Value) -> Value {
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("type".into(), Value::from(STATE_CHANGED_EVENT_TYPE));
        obj.insert(
            "protocolVersion".into(),
            Value::from(GXSERVER_PROTOCOL_VERSION),
        );
        obj.insert(
            "serverId".into(),
            Value::from(state.metadata.server_id.clone()),
        );
    }
    payload
}

/// Builds a `freefallStateChanged` frame for a newly opened `/api/events?stream=freefall` socket.
pub(crate) async fn current_state_frame(state: &AppState) -> Value {
    let app_connected = state.event_hub.has_renderer_client().await;
    let paths = state.paths.clone();
    let payload = tokio::task::spawn_blocking(move || {
        compose_state_json(&paths, Client::native(), app_connected)
    })
    .await
    .unwrap_or_else(|_| json!({ "appConnected": app_connected, "phase": "off", "active": false }));
    state_frame(state, payload)
}

/// Broadcasts `freefallStateChanged` to full `/api/events` and `stream=freefall` subscribers.
pub(super) async fn broadcast_state_changed(state: &AppState, client: Client) {
    let app_connected = state.event_hub.has_renderer_client().await;
    let paths = state.paths.clone();
    let payload =
        tokio::task::spawn_blocking(move || compose_state_json(&paths, client, app_connected))
            .await
            .unwrap_or_else(
                |_| json!({ "appConnected": app_connected, "phase": "off", "active": false }),
            );
    state.event_hub.broadcast(state_frame(state, payload));
}

/// Called after server-side Freefall routes (`/api/stopFreefall`, `/api/installFreefall`) change
/// brain or install status so watching remote clients stay in sync.
pub(super) async fn note_server_state_changed(state: &AppState, client: Client, stopped: bool) {
    with_store(|s| {
        if stopped {
            s.desktop = Some(FreefallDesktopReport::default());
        }
        s.bump_server_state();
    });
    broadcast_state_changed(state, client).await;
}

/// Called when a desktop renderer WebSocket disconnects (`server/src/server/ws.rs`). If no desktop
/// renderer remains connected, clears any active Freefall live state, stops any leftover brain, and
/// notifies remote clients so stale "on" or confirmation cards disappear immediately.
pub(crate) async fn on_renderer_disconnected(state: &AppState) {
    if state.event_hub.has_renderer_client().await {
        return;
    }
    let changed = with_store(RemoteStateStore::clear_on_disconnect);
    if !changed {
        return;
    }
    let _ = tokio::task::spawn_blocking(brain::stop).await;
    broadcast_state_changed(state, Client::native()).await;
}

/// Only the local Ghostex desktop app running on this computer may post live Freefall driver state.
fn may_report_local_state(caller: &Principal) -> bool {
    matches!(caller, Principal::Owner { .. } | Principal::LocalAgent)
        && caller.is_users_own_caller()
}

/// Handles `POST /api/reportFreefallState` from the local desktop app.
pub(super) async fn handle_report_state(
    state: &AppState,
    caller: &Principal,
    body: &Value,
) -> Result<Value, DomainStateError> {
    if !may_report_local_state(caller) {
        return Err(failure(
            "forbidden",
            "Only the Ghostex desktop app on this computer may report Freefall state.",
        ));
    }
    let params = read_domain_rpc_params(body)?;
    let state_value = params.get("state").unwrap_or(&Value::Null);
    let incoming = FreefallDesktopReport::from_value(state_value).ok_or_else(|| {
        failure(
            "invalidParams",
            "Freefall state report requires a state object.",
        )
    })?;
    let client = Client::of_request(body);
    let changed = with_store(|s| s.apply_desktop(incoming));
    if changed {
        broadcast_state_changed(state, client).await;
    }
    let app_connected = state.event_hub.has_renderer_client().await;
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || compose_state_json(&paths, client, app_connected))
        .await
        .map_err(|error| failure("internalError", error.to_string()))
}

fn map_desktop_error_code(raw: &str) -> &'static str {
    match raw {
        "turnedOff" => "turnedOff",
        "notInstalled" => "notInstalled",
        "notRunning" => "notRunning",
        "missingKey" => "missingKey",
        "driveNotAllowed" => "driveNotAllowed",
        "confirmExpired" => "confirmExpired",
        "confirmMismatch" => "confirmMismatch",
        "invalidParams" => "invalidParams",
        "forbidden" => "forbidden",
        "dependencyUnavailable" => "dependencyUnavailable",
        _ => "freefallCommandFailed",
    }
}

async fn dispatch_to_desktop(
    state: &AppState,
    payload: Map<String, Value>,
    timeout_ms: u64,
    client: Client,
) -> Result<Value, DomainStateError> {
    let answer = state
        .event_hub
        .dispatch_renderer_command(RENDERER_ACTION.to_string(), payload, timeout_ms)
        .await
        .map_err(|error| failure(error.code, error.message))?;

    let Value::Object(obj) = answer else {
        return Err(failure(
            "freefallCommandFailed",
            "Ghostex returned an unexpected Freefall response.",
        ));
    };

    if obj.get("ok").and_then(Value::as_bool) == Some(false) {
        let message = obj
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("Freefall command failed on this computer.");
        if message.contains("Unsupported renderer command") {
            return Err(failure(
                "dependencyUnavailable",
                "Ghostex on this computer is too old for remote Freefall commands; update it there once.",
            ));
        }
        return Err(failure("freefallCommandFailed", message));
    }

    if let Some(desktop_state) = obj.get("state").and_then(FreefallDesktopReport::from_value) {
        let changed = with_store(|s| s.apply_desktop(desktop_state));
        if changed {
            broadcast_state_changed(state, client).await;
        }
    }

    if obj.get("accepted").and_then(Value::as_bool) == Some(false) {
        let code = obj
            .get("code")
            .and_then(Value::as_str)
            .map(map_desktop_error_code)
            .unwrap_or("freefallCommandFailed");
        let message = obj
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Freefall couldn't perform that command.");
        return Err(failure(code, message));
    }

    let app_connected = state.event_hub.has_renderer_client().await;
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || compose_state_json(&paths, client, app_connected))
        .await
        .map_err(|error| failure("internalError", error.to_string()))
}

/// Checks whether `caller` may drive Freefall or answer safety confirmations.
///
/// CDXC:Freefall 2026-12-21 WHY:
/// A paired device restricted to Remote screen "View only" (whether stored as `view`, granted
/// "Allow once — View only", downgraded live, or currently not holding the control lease) must
/// not bypass that restriction by driving the computer through Freefall or approving Freefall's
/// own safety prompts. The local desktop owner (`Principal::Owner`) and user-owned local CLI
/// calls outside Ghostex sessions (`Principal::LocalAgent`) always retain control; a paired
/// `Principal::Device` requires control (matching `remote_screen/endpoint.rs`).
fn caller_may_control_freefall_with_lease(
    paths: &crate::paths::GxserverPaths,
    caller: &Principal,
    active_lease_has_control: Option<bool>,
) -> bool {
    match caller {
        Principal::Owner { .. } | Principal::LocalAgent => true,
        Principal::Device { device_id } => crate::remote_screen::device_may_control_with_lease(
            paths,
            device_id,
            active_lease_has_control,
        ),
        _ => false,
    }
}

pub(super) fn caller_may_control_freefall(
    paths: &crate::paths::GxserverPaths,
    caller: &Principal,
) -> bool {
    let active_lease = match caller {
        Principal::Device { device_id } => {
            crate::remote_screen::device_has_control_lease(device_id)
        }
        _ => None,
    };
    caller_may_control_freefall_with_lease(paths, caller, active_lease)
}

/// Handles `POST /api/freefallCommand` from the owner's devices (desktop, web, paired phone, or
/// user terminal outside Ghostex; agents, peers, extensions and guests are rejected earlier by
/// `owner_only` in `server/security_gates.rs`). Paired devices restricted to Remote screen
/// view-only may only call `status`, `stop`, and `turnOff`; all driving commands and confirmation
/// answers require screen control and return `403 remoteScreenViewOnly` otherwise.
pub(super) async fn handle_command(
    state: &AppState,
    caller: &Principal,
    body: &Value,
) -> Result<Value, DomainStateError> {
    let params = read_domain_rpc_params(body)?;
    let client = Client::of_request(body);
    let action = params
        .get("action")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("status");

    // Enforce the view-only gate before inspecting parameters so restricted devices always get
    // `403 remoteScreenViewOnly` on any driving action.
    if !FreefallCommandOp::action_allowed_without_screen_control(action) {
        let paths = state.paths.clone();
        let caller_clone = caller.clone();
        let may_control =
            tokio::task::spawn_blocking(move || caller_may_control_freefall(&paths, &caller_clone))
                .await
                .map_err(|error| failure("internalError", error.to_string()))?;
        if !may_control {
            return Err(failure(
                "remoteScreenViewOnly",
                "This device only has view-only access on this computer. Request control approval to drive Freefall or answer confirmations.",
            ));
        }
    }

    if action == "status" {
        let app_connected = state.event_hub.has_renderer_client().await;
        if app_connected && !with_store(|s| s.has_desktop_state()) {
            let _ = dispatch_to_desktop(
                state,
                FreefallCommandOp::Status.to_renderer_payload(),
                STATUS_RENDERER_TIMEOUT_MS,
                client,
            )
            .await;
        }
        let app_connected = state.event_hub.has_renderer_client().await;
        let paths = state.paths.clone();
        return tokio::task::spawn_blocking(move || {
            compose_state_json(&paths, client, app_connected)
        })
        .await
        .map_err(|error| failure("internalError", error.to_string()));
    }

    if action == "turnOff" {
        let app_connected = state.event_hub.has_renderer_client().await;
        if app_connected {
            match dispatch_to_desktop(
                state,
                FreefallCommandOp::TurnOff.to_renderer_payload(),
                COMMAND_RENDERER_TIMEOUT_MS,
                client,
            )
            .await
            {
                Ok(composed) => return Ok(composed),
                Err(error) if error.code == "dependencyUnavailable" => {}
                Err(error) => return Err(error),
            }
        }
        let _ = tokio::task::spawn_blocking(brain::stop).await;
        note_server_state_changed(state, client, true).await;
        let app_connected = state.event_hub.has_renderer_client().await;
        let paths = state.paths.clone();
        return tokio::task::spawn_blocking(move || {
            compose_state_json(&paths, client, app_connected)
        })
        .await
        .map_err(|error| failure("internalError", error.to_string()));
    }

    let enabled = {
        let paths = state.paths.clone();
        tokio::task::spawn_blocking(move || feature::freefall_on(&paths))
            .await
            .unwrap_or(false)
    };
    if !enabled {
        return Err(failure("turnedOff", feature::off_message()));
    }

    let op = FreefallCommandOp::parse_params(&params, "action", Some("status"))
        .map_err(|message| failure("invalidParams", message))?;
    dispatch_to_desktop(
        state,
        op.to_renderer_payload(),
        COMMAND_RENDERER_TIMEOUT_MS,
        client,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_orders_reports_per_desktop_instance_and_dedupes() {
        let mut s = RemoteStateStore::default();
        let first = FreefallDesktopReport::from_value(&json!({
            "desktopInstanceId": "win-1",
            "desktopSeq": 2,
            "phase": "on",
            "statusText": "Ready",
            "live": false,
            "rows": [{ "kind": "you", "text": "Open Safari" }],
            "confirm": { "id": "c-1", "summary": "Click Send" }
        }))
        .expect("valid state");
        assert!(s.apply_desktop(first));
        assert_eq!(s.revision, 1);

        // Stale lower sequence from same instance is ignored.
        let stale = FreefallDesktopReport::from_value(&json!({
            "desktopInstanceId": "win-1",
            "desktopSeq": 1,
            "phase": "starting",
            "statusText": "Starting"
        }))
        .expect("valid state");
        assert!(!s.apply_desktop(stale));
        assert_eq!(s.revision, 1);

        // Identical state at a newer sequence does not trigger a duplicate broadcast.
        let same = FreefallDesktopReport::from_value(&json!({
            "desktopInstanceId": "win-1",
            "desktopSeq": 3,
            "phase": "on",
            "statusText": "Ready",
            "live": false,
            "rows": [{ "kind": "you", "text": "Open Safari" }],
            "confirm": { "id": "c-1", "summary": "Click Send" }
        }))
        .expect("valid state");
        assert!(!s.apply_desktop(same));
        assert_eq!(s.revision, 1);

        // New desktop instance resets sequence ordering cleanly.
        let restarted = FreefallDesktopReport::from_value(&json!({
            "desktopInstanceId": "win-2",
            "desktopSeq": 1,
            "phase": "off",
            "statusText": ""
        }))
        .expect("valid state");
        assert!(s.apply_desktop(restarted));
        assert_eq!(s.revision, 2);
        assert_eq!(s.snapshot(true).2.confirm, None);
    }

    #[test]
    fn confirm_and_partial_are_dropped_when_phase_is_not_on() {
        let report = FreefallDesktopReport::from_value(&json!({
            "phase": "off",
            "partial": { "kind": "you", "text": "half sentence" },
            "confirm": { "id": "c-1", "summary": "Delete file" }
        }))
        .expect("valid state");
        assert_eq!(report.state.partial, None);
        assert_eq!(report.state.confirm, None);
    }

    #[test]
    fn report_state_allows_local_desktop_only_not_paired_phone() {
        let owner = Principal::Owner {
            device_id: "owner-1".to_string(),
        };
        let phone = Principal::Device {
            device_id: "phone-1".to_string(),
        };
        let session = Principal::Session {
            project_id: "P1".to_string(),
            session_id: "S1".to_string(),
            role: crate::security::SessionRole::Agent,
        };
        assert!(may_report_local_state(&owner));
        assert!(!may_report_local_state(&phone));
        assert!(!may_report_local_state(&session));
    }

    #[test]
    fn disconnect_clears_active_state_and_confirm() {
        let mut s = RemoteStateStore::default();
        let active = FreefallDesktopReport::from_value(&json!({
            "phase": "on",
            "statusText": "Working",
            "confirm": { "id": "c-9", "summary": "Press Send" }
        }))
        .expect("valid");
        assert!(s.apply_desktop(active));
        assert!(s.clear_on_disconnect());
        assert_eq!(s.revision, 2);
        let (_, _, snap) = s.snapshot(false);
        assert_eq!(snap.phase, "off");
        assert_eq!(snap.confirm, None);
        assert!(!s.clear_on_disconnect());
    }

    #[test]
    fn freefall_control_gate_enforces_view_only_active_leases_and_ask_once() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        std::fs::create_dir_all(&paths.app_config_dir).expect("config dir");
        std::fs::create_dir_all(&paths.app_state_dir).expect("state dir");

        let owner = Principal::Owner {
            device_id: "desktop-1".to_string(),
        };
        let phone_view = Principal::Device {
            device_id: "phone-view".to_string(),
        };
        let phone_ctrl = Principal::Device {
            device_id: "phone-ctrl".to_string(),
        };
        let phone_new = Principal::Device {
            device_id: "phone-new".to_string(),
        };
        let session = Principal::Session {
            project_id: "P1".to_string(),
            session_id: "S1".to_string(),
            role: crate::security::SessionRole::Agent,
        };

        std::fs::write(
            paths.app_state_dir.join("remote-screen-approved.json"),
            r#"[
              {"deviceId":"phone-view","deviceName":"View","approvedAtMs":1,"accessLevel":"view"},
              {"deviceId":"phone-ctrl","deviceName":"Ctrl","approvedAtMs":2,"accessLevel":"control"}
            ]"#,
        )
        .expect("write approved");

        assert!(caller_may_control_freefall_with_lease(&paths, &owner, None));
        assert!(caller_may_control_freefall_with_lease(
            &paths,
            &Principal::LocalAgent,
            None
        ));
        assert!(!caller_may_control_freefall_with_lease(
            &paths, &session, None
        ));

        assert!(!caller_may_control_freefall_with_lease(
            &paths,
            &phone_view,
            None
        ));
        assert!(!caller_may_control_freefall_with_lease(
            &paths,
            &phone_view,
            Some(false)
        ));
        assert!(caller_may_control_freefall_with_lease(
            &paths,
            &phone_ctrl,
            None
        ));
        assert!(caller_may_control_freefall_with_lease(
            &paths,
            &phone_ctrl,
            Some(true)
        ));
        assert!(!caller_may_control_freefall_with_lease(
            &paths,
            &phone_ctrl,
            Some(false)
        ));

        assert!(!caller_may_control_freefall_with_lease(
            &paths,
            &phone_new,
            Some(false)
        ));
        assert!(caller_may_control_freefall_with_lease(
            &paths,
            &phone_new,
            Some(true)
        ));

        assert!(!caller_may_control_freefall_with_lease(
            &paths, &phone_new, None
        ));

        std::fs::write(
            crate::shared_settings_file::shared_settings_path(&paths),
            r#"{"remoteScreenAskOnce":false}"#,
        )
        .expect("write settings");
        assert!(!caller_may_control_freefall_with_lease(
            &paths,
            &phone_view,
            None
        ));
        assert!(caller_may_control_freefall_with_lease(
            &paths, &phone_new, None
        ));
    }
}
