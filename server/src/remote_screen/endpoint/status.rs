use serde_json::{json, Map, Value};

use super::{
    may_manage_screen, microphone::cached_mic_driver, microphone::refresh_mic_driver_cache,
    EndpointResult, Refusal,
};
use crate::{
    constants::GXSERVER_PROTOCOL_VERSION,
    remote_screen::{approvals, diagnose, gate, helper, mic, permissions, watch, windows},
    security::Principal,
    server::AppState,
};

/// `remoteScreenStateChanged`: the whole status, with the frame header every client checks.
pub(in crate::remote_screen) fn broadcast_state_changed(state: &AppState) {
    broadcast_screen(state, false);
}

pub(in crate::remote_screen) fn broadcast_screen(state: &AppState, guide: bool) {
    let mut payload = status_json(state);
    if guide {
        payload["openPermissionGuide"] = Value::Bool(true);
    }
    watch::note_broadcast_activity(&payload);
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("type".into(), Value::from("remoteScreenStateChanged"));
        obj.insert(
            "protocolVersion".into(),
            Value::from(GXSERVER_PROTOCOL_VERSION),
        );
        obj.insert(
            "serverId".into(),
            Value::from(state.metadata.server_id.clone()),
        );
    }
    state.event_hub.broadcast(payload);
}

pub(super) async fn handle_status(state: &AppState) -> EndpointResult {
    let paths = state.paths.clone();
    let mic_changed = tokio::task::spawn_blocking(move || {
        let _ = permissions::current();
        mic::voice_shortcuts::refresh();
        refresh_mic_driver_cache(&paths).1
    })
    .await
    .unwrap_or(false);
    if mic_changed {
        broadcast_state_changed(state);
    }
    Ok(status_json(state))
}

pub(super) async fn handle_ask_permissions(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> EndpointResult {
    if !may_manage_screen(caller) {
        return Err(Refusal::forbidden(
            "forbidden",
            "Only this computer can ask for its own permissions.",
        ));
    }
    if params.get("probeGuide").and_then(Value::as_bool) == Some(true) {
        let previous = permissions::cached();
        let result = tokio::task::spawn_blocking(permissions::guide_probe)
            .await
            .unwrap_or_default();
        if previous != permissions::cached() {
            broadcast_state_changed(state);
        }
        return Ok(result);
    }
    let now = tokio::task::spawn_blocking(permissions::check_now)
        .await
        .ok()
        .flatten();
    broadcast_screen(state, now.is_some_and(|p| !p.all_on()));
    Ok(status_json(state))
}

pub(super) fn handle_download_helper(state: &AppState, caller: &Principal) -> EndpointResult {
    if !may_manage_screen(caller) {
        return Err(Refusal::forbidden(
            "forbidden",
            "Only this computer can download its own screen sharing part.",
        ));
    }
    helper::download_helper_again();
    Ok(status_json(state))
}

pub(in crate::remote_screen) fn status_json(state: &AppState) -> Value {
    let raw_session = helper::current();
    // Background agent screenshot / display-list warm helpers hold no viewer lease, so they never
    // inflate `running`, `viewers`, or `viewerCount` for remote clients. The host desktop still
    // receives `agentActive` / `agentControlling` so the shared-screen bar and Stop sharing stay
    // visible whenever an agent uses the screen.
    let session = raw_session.as_ref().filter(|info| !info.viewers.is_empty());
    let snap = approvals::status_snapshot(&state.paths);
    let cached_permissions = permissions::cached();
    let agent_active = raw_session.as_ref().is_some_and(|info| info.agent_active);
    let agent_controlling = raw_session
        .as_ref()
        .is_some_and(|info| info.agent_controlling);
    let last_stop = helper::last_stop();
    let stop_problem = raw_session
        .is_none()
        .then(|| helper::stop_problem(&state.paths))
        .flatten();
    let mut status = json!({
        "enabled": snap.enabled,
        "sharingEpoch": snap.sharing_epoch,
        "helperInstalled": helper::helper_available(),
        "running": session.is_some(),
        "locked": watch::locked(),
        // Every viewer may control; the field stays for clients that knew it.
        "viewOnly": session.map(|_| false),
        "startedAtMs": session.map(|info| info.started_at_ms),
        "viewerDeviceId": session.and_then(|info| info.viewer_device_id.clone()),
        "viewerName": session.and_then(|info| info.viewer_name.clone()),
        "viewerCount": session.map(|info| info.viewers.len()).unwrap_or(0),
        "viewers": session.map(|info| info.viewers.clone()).unwrap_or_default(),
        // What works only in part on the running stream now (watch.rs takes a problem off once it
        // is fixed); a viewer that opened it with one drops it when it leaves this list.
        "problems": session.map(|info| {
            info.problems.iter().map(diagnose::Problem::json).collect::<Vec<_>>()
        }),
        "platform": gate::platform_label(),
        // macOS only: whether GhostexScreen may record the screen and use Accessibility.
        "permissions": cached_permissions,
        "portalTokenSaved": gate::portal_token_saved(&state.paths),
        "askOnce": gate::remote_screen_ask_once(&state.paths),
        "fileTransferEnabled": gate::remote_screen_file_transfer_enabled(&state.paths),
        // Viewers may hear this computer, and one of them has its sound on now.
        "soundEnabled": gate::remote_screen_sound_enabled(&state.paths),
        "clipboardEnabled": gate::remote_screen_clipboard_enabled(&state.paths),
        "micEnabled": mic::mic_enabled(&state.paths),
        "micMuted": session.is_some() && mic::session_muted(),
        "micActive": session
            .is_some_and(|info| !mic::session_muted() && watch::mic_active(info.session_id)),
        "micDriver": cached_mic_driver(),
        "voiceShortcuts": mic::voice_shortcuts::cached(),
        "lockOnEndEnabled": gate::remote_screen_lock_on_end_enabled(&state.paths),
        "idleTimeoutSecs": gate::remote_screen_idle_timeout_secs(&state.paths),
        "lastStopReason": last_stop.map(|(reason, _)| reason),
        // The helper ended by itself: what to tell whoever watched, and when that was.
        "stopProblem": stop_problem.as_ref().map(|(problem, _)| problem.json()),
        "stopProblemAtMs": stop_problem.as_ref().map(|(_, at)| at),
        "scope": session
            .or_else(|| raw_session.as_ref().filter(|info| info.agent_active))
            .and_then(|info| info.scope.clone()),
        "windowId": session.and_then(|info| info.window_id),
        "windowScopeLocked": session.is_some_and(|info| info.window_scope_locked),
        "notificationTargetMode": windows::remote_screen_notification_target(&state.paths).as_str(),
        // `sharp`, `balanced` or `smooth` (gate.rs `Quality`); the viewer's top bar shows it.
        "quality": gate::remote_screen_quality(&state.paths).as_str(),
        "listening": session
            .is_some_and(|info| watch::listening(info.session_id)),
        "agentAccessEnabled": gate::remote_screen_agent_access_enabled(&state.paths),
        "agentActive": agent_active,
        "agentControlling": agent_controlling,
        "approvedDevices": approvals::list_approved(&state.paths),
        "pendingApprovals": snap.pending,
    });
    // Added after the literal, which is at the `json!` macro's recursion limit.
    if let Some(fields) = status.as_object_mut() {
        // While the screen helper is not here yet: how far its download is, or why it failed.
        if let Some(download) = helper::helper_download() {
            fields.insert("helperDownload".into(), json!(download));
        }
        fields.insert(
            "neverChosen".into(),
            json!(gate::remote_screen_never_chosen(&state.paths)),
        );
        // This Mac's macOS version (`27.3`), null elsewhere: the phone names what macOS 15 and
        // later may be asking at the Mac when the picture does not come.
        fields.insert("macosVersion".into(), json!(gate::macos_product_version()));
        // Whether GhostexScreen carries Apple's Persistent Content Capture entitlement (no monthly
        // screen-recording question); whether Remote Desktop is on cannot be read (permissions.rs).
        fields.insert(
            "persistentContentCapture".into(),
            json!(permissions::persistent_content_capture()),
        );
        // A viewer silent this long has its held keys and button let go (proxy.rs);
        // the phone says so only when this is present.
        fields.insert(
            "inputReleaseAfterMs".into(),
            json!(crate::remote_screen::proxy::INPUT_RELEASE_AFTER.as_millis() as u64),
        );
        // Whether Keep the screen from locking is on; the phone's locked card suggests it only
        // while it is off (an older computer sends nothing, and the phone then suggests nothing).
        fields.insert(
            "keepsScreenUnlocked".into(),
            json!(gate::keeps_screen_unlocked(&state.paths)),
        );
    }
    status
}
