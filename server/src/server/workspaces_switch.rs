//! Follows the Workspaces built-in extension's switch (`crate::workspaces::workspaces_feature_enabled`)
//! so turning it on or off reaches every connected client within seconds: the team subscriptions
//! start or stop, a work-mode pass runs when it comes on, and every client gets one fresh
//! presentation snapshot (with or without the workspaces document and project workspace ids).
//! It also follows the two Issues Workflow settings (`crate::work_mode::issues_workflow_settings`):
//! a flip runs a work pass, which republishes the open sessions whose title or Clean up offer
//! changed.
//!
//! CDXC:Workspaces 2026-10-09 WHY:
//! The switch lives in the settings file, which the desktop's Settings page and `ghostex settings`
//! write directly, so gxserver never hears of the write; it is read every few seconds like the
//! Spaces switch (`sidebar_spaces_switch.rs`). One full snapshot is sent instead of per-row deltas
//! because the switch changes every project row, every work-mode session and a side document at
//! once, and a snapshot is the one frame every client already applies wholesale.

use super::*;

/// Retry delay only when publishing a noticed switch flip failed.
const RETRY_DELAY: Duration = Duration::from_secs(5);

pub(crate) fn start_workspaces_switch_watch(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    let mut settings_rx = super::subscribe_shared_settings_changes();
    tokio::spawn(async move {
        let mut published = crate::workspaces::read_workspaces_feature_enabled(&state.paths);
        crate::workspaces::remember_workspaces_feature_enabled(published);
        let mut issues_settings = crate::work_mode::read_issues_workflow_settings(&state.paths);
        crate::work_mode::remember_issues_workflow_settings(issues_settings);
        let mut retry_needed = false;
        loop {
            if retry_needed {
                tokio::select! {
                    _ = shutdown.recv() => break,
                    changed = settings_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                    _ = tokio::time::sleep(RETRY_DELAY) => {}
                }
            } else {
                tokio::select! {
                    _ = shutdown.recv() => break,
                    changed = settings_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                }
            }
            let next_issues_settings =
                crate::work_mode::read_issues_workflow_settings(&state.paths);
            if next_issues_settings != issues_settings {
                issues_settings = next_issues_settings;
                crate::work_mode::remember_issues_workflow_settings(issues_settings);
                super::work_mode_sync::spawn_work_mode_refresh(&state);
            }
            let enabled = crate::workspaces::read_workspaces_feature_enabled(&state.paths);
            if enabled == published {
                retry_needed = false;
                continue;
            }
            crate::workspaces::remember_workspaces_feature_enabled(enabled);
            crate::team_sync::reload_team_sync();
            let publish_state = state.clone();
            let sent =
                tokio::task::spawn_blocking(move || publish_presentation_snapshot(&publish_state))
                    .await;
            // A pass that could not publish tries again on the retry timer or next settings change.
            if matches!(sent, Ok(Ok(()))) {
                published = enabled;
                retry_needed = false;
                if enabled {
                    super::work_mode_sync::spawn_work_mode_refresh(&state);
                }
            } else {
                retry_needed = true;
            }
        }
    });
}

pub(crate) fn publish_presentation_snapshot(
    state: &AppState,
) -> std::result::Result<(), DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let _sequence = lock_presentation_event_sequence(state)?;
    let sessions = repository.list_presentation_sessions()?;
    let snapshot = build_snapshot_locked(
        state,
        &db,
        &state.metadata.server_id,
        sessions,
        session_lifecycle::read_sweep_auto_settle_after_days(&state.paths),
        session_lifecycle::read_sidebar_v2_selected(&state.paths),
        crate::sidebar_spaces::read_sidebar_spaces_enabled(&state.paths),
    )?;
    let revision = snapshot
        .get("revision")
        .and_then(Value::as_i64)
        .unwrap_or(1);
    state.event_hub.broadcast(json!({
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "revision": revision,
        "serverId": state.metadata.server_id.clone(),
        "snapshot": snapshot,
        "type": "presentationSnapshot",
    }));
    Ok(())
}
