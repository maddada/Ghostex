use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use super::{
    broadcast_state_changed, may_answer_screen_request, may_manage_screen, record_audit,
    require_sharing_strict, EndpointResult, Refusal,
};
use crate::{
    remote_screen::{helper, mic, watch},
    security::Principal,
    server::AppState,
};

/// How long a `mic::status` probe is reused on status reads (mirrors `permissions::CACHE_FOR`).
const MIC_DRIVER_CACHE_FOR: Duration = Duration::from_secs(10);

static MIC_DRIVER_CACHE: Mutex<Option<(Instant, mic::MicDriverStatus)>> = Mutex::new(None);

static DRIVER_ACTION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MicDriverAction {
    Install,
    Reload,
    Uninstall,
}

pub(in crate::remote_screen) fn cached_mic_driver() -> Option<mic::MicDriverStatus> {
    MIC_DRIVER_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|(_, status)| status.clone())
}

fn store_mic_driver_checked(status: mic::MicDriverStatus) -> (mic::MicDriverStatus, bool) {
    let mut guard = MIC_DRIVER_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let changed = guard.as_ref().is_some_and(|(_, prev)| {
        prev.ready != status.ready
            || prev.driver_installed != status.driver_installed
            || prev.driver_loaded != status.driver_loaded
    });
    *guard = Some((Instant::now(), status.clone()));
    (status, changed)
}

pub(super) fn store_mic_driver(status: mic::MicDriverStatus) -> mic::MicDriverStatus {
    store_mic_driver_checked(status).0
}

/// Refreshes the cached virtual microphone driver status when stale (blocking: run off async
/// threads). Returns `(status, changed)`. Whenever readiness or loaded state flips (e.g. Core
/// Audio finishes loading the driver), syncs any running screen helper so viewers receive an
/// updated `micOffer` automatically.
pub(in crate::remote_screen) fn refresh_mic_driver_cache(
    paths: &crate::paths::GxserverPaths,
) -> (mic::MicDriverStatus, bool) {
    if let Some((at, status)) = MIC_DRIVER_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        if at.elapsed() < MIC_DRIVER_CACHE_FOR {
            return (status.clone(), false);
        }
    }
    let (status, changed) = store_mic_driver_checked(mic::status(paths));
    if changed {
        helper::sync_mic(paths);
    }
    (status, changed)
}

pub(super) async fn handle_mic_status(state: &AppState) -> EndpointResult {
    let paths = state.paths.clone();
    let (status, changed) =
        tokio::task::spawn_blocking(move || store_mic_driver_checked(mic::status(&paths)))
            .await
            .unwrap_or_else(|_| (mic::MicDriverStatus::default(), false));
    if changed {
        helper::sync_mic_off_thread(&state.paths).await;
        broadcast_state_changed(state);
    }
    Ok(serde_json::to_value(status).unwrap_or_else(|_| json!({})))
}

pub(super) async fn handle_mic_driver_action(
    state: &AppState,
    caller: &Principal,
    action: MicDriverAction,
) -> EndpointResult {
    let (verb, action_id, title_verb, done_outcome) = match action {
        MicDriverAction::Install => ("install", "remoteScreen.micInstall", "Install", "installed"),
        MicDriverAction::Reload => (
            "restart sound for",
            "remoteScreen.micReload",
            "Restart sound for",
            "reloaded",
        ),
        MicDriverAction::Uninstall => (
            "uninstall",
            "remoteScreen.micUninstall",
            "Uninstall",
            "uninstalled",
        ),
    };
    // Only the desktop owner door session may trigger macOS root driver installation/reload/removal;
    // a LocalAgent reading the token file must never raise an admin prompt.
    if !may_answer_screen_request(caller) {
        return Err(Refusal::forbidden(
            "forbidden",
            format!("Only the Ghostex app on this computer can {verb} Ghostex Microphone."),
        ));
    }
    // One password dialog at a time: two root scripts use the same staging folder, and overlapping
    // ones could leave the Mac with no Ghostex Microphone at all.
    let Ok(_one_at_a_time) = DRIVER_ACTION.try_lock() else {
        return Err(Refusal::new(
            axum::http::StatusCode::CONFLICT,
            "remoteScreenMicBusy",
            "Already waiting for your password on this computer.",
        ));
    };
    let paths = state.paths.clone();
    let outcome = tokio::task::spawn_blocking(move || match action {
        MicDriverAction::Install => mic::install(&paths),
        MicDriverAction::Reload => mic::reload(&paths),
        MicDriverAction::Uninstall => mic::uninstall(&paths),
    })
    .await
    .map_err(|error| {
        Refusal::internal(
            "failed",
            format!("Virtual microphone {verb} task failed: {error}"),
        )
    })?;
    store_mic_driver(outcome.status.clone());
    let audit_outcome = audit_outcome_for(&outcome, done_outcome);
    record_audit(
        action_id,
        format!(
            "{title_verb} Remote screen virtual microphone on {}",
            crate::connected_computers::this_computer_name()
        ),
        "Remote screen",
        audit_outcome,
    );
    if outcome.outcome == done_outcome || outcome.status.driver_loaded {
        helper::sync_mic_off_thread(&state.paths).await;
    }
    broadcast_state_changed(state);
    Ok(serde_json::to_value(outcome).unwrap_or_else(|_| json!({})))
}

pub(super) fn handle_mic_mute(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> EndpointResult {
    if !may_manage_screen(caller) {
        return Err(Refusal::forbidden(
            "forbidden",
            "Only this computer can mute or unmute the session microphone.",
        ));
    }
    require_sharing_strict(state, params)?;
    let muted = params.get("muted").and_then(Value::as_bool).unwrap_or(true);
    let Some((mic_muted, mic_enabled)) = helper::set_session_mic_muted(&state.paths, muted) else {
        return Err(Refusal::not_found("No remote screen session is running."));
    };
    record_audit(
        "remoteScreen.micMute",
        format!(
            "{} Remote screen phone microphone for current session on {}",
            if mic_muted { "Mute" } else { "Unmute" },
            crate::connected_computers::this_computer_name()
        ),
        "Remote screen",
        crate::audit::Outcome::Done,
    );
    broadcast_state_changed(state);
    let mic_active = !mic_muted
        && helper::current()
            .as_ref()
            .is_some_and(|info| watch::mic_active(info.session_id));
    Ok(json!({
        "ok": true,
        "micMuted": mic_muted,
        "micEnabled": mic_enabled,
        "micActive": mic_active,
    }))
}

fn audit_outcome_for(outcome: &mic::MicActionOutcome, done_outcome: &str) -> crate::audit::Outcome {
    if outcome.outcome == done_outcome {
        crate::audit::Outcome::Done
    } else {
        crate::audit::Outcome::Failed(outcome.message.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_records_failed_whenever_outcome_does_not_match_done_outcome() {
        let failed = mic::MicActionOutcome {
            outcome: "failed".into(),
            message: "AuthorizationCopyRights returned -60005".into(),
            status: mic::MicDriverStatus::default(),
        };
        assert!(matches!(
            audit_outcome_for(&failed, "installed"),
            crate::audit::Outcome::Failed(ref msg) if msg.contains("-60005")
        ));
        let reload_needed = mic::MicActionOutcome {
            outcome: "reloadNeeded".into(),
            message: "Restart this Mac to finish.".into(),
            status: mic::MicDriverStatus::default(),
        };
        assert!(matches!(
            audit_outcome_for(&reload_needed, "installed"),
            crate::audit::Outcome::Failed(_)
        ));
        let done = mic::MicActionOutcome {
            outcome: "installed".into(),
            message: "Ghostex Microphone is installed and ready.".into(),
            status: mic::MicDriverStatus::default(),
        };
        assert!(matches!(
            audit_outcome_for(&done, "installed"),
            crate::audit::Outcome::Done
        ));
    }
}
