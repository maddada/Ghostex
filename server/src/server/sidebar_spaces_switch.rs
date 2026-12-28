//! Tells connected clients when this machine's Spaces switch flips, so a client viewing this
//! machine shows or hides its Spaces within seconds (`crate::sidebar_spaces::read_sidebar_spaces_enabled`).
//!
//! CDXC:Spaces 2026-10-06 WHY:
//! The switch lives in the settings file, which the desktop's Settings page and `ghostex settings`
//! write directly, so gxserver never hears of the write. It reads the file every few seconds, as
//! the Auto Sleep sweep does, and broadcasts a `sidebarSpacesChanged` frame carrying the current
//! Spaces document and the new switch when the switch moved. Snapshots carry the switch too, so a
//! client that connects later needs no frame.

use super::*;

/// Retry delay only when publishing a noticed switch flip failed.
const RETRY_DELAY: Duration = Duration::from_secs(5);

pub(crate) fn start_sidebar_spaces_switch_watch(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    let mut settings_rx = super::subscribe_shared_settings_changes();
    tokio::spawn(async move {
        let mut published = crate::sidebar_spaces::read_sidebar_spaces_enabled(&state.paths);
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
            let enabled = crate::sidebar_spaces::read_sidebar_spaces_enabled(&state.paths);
            if enabled == published {
                retry_needed = false;
                continue;
            }
            let publish_state = state.clone();
            let sent = tokio::task::spawn_blocking(move || {
                publish_sidebar_spaces_switch(&publish_state, enabled)
            })
            .await;
            // A pass that could not publish tries again on the retry timer or next settings change.
            if matches!(sent, Ok(Ok(()))) {
                published = enabled;
                retry_needed = false;
            } else {
                retry_needed = true;
            }
        }
    });
}

fn publish_sidebar_spaces_switch(
    state: &AppState,
    enabled: bool,
) -> std::result::Result<(), DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let event_sequence = lock_presentation_event_sequence(state)?;
    let spaces = crate::sidebar_spaces::read_sidebar_spaces(&db)?;
    let revision = increment_presentation_revision(&db)?;
    state.event_hub.broadcast(json!({
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "revision": revision,
        "serverId": state.metadata.server_id.clone(),
        "sidebarSpaces": spaces,
        "sidebarSpacesEnabled": enabled,
        "type": "sidebarSpacesChanged",
    }));
    drop(event_sequence);
    // A muted Space mutes only while there are Spaces.
    super::inbox_http::try_publish_mutes(state).map_err(|message| DomainStateError {
        code: "internalError",
        message,
    })
}
