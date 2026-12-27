use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use super::{
    idle_lock::{reap_idle_leases, ViewerStartGuard, PENDING_IDLE_LOCK},
    launch::launch,
    live::{sync_mic_off_thread, sync_quality, sync_sound},
    lock_live_session, now_ms, prune_stale_epoch_locked, running,
    session::{
        initial_scope, new_lease, CaptureScope, HelperTarget, LaunchSpec, RunningHelper,
        StartError, StartOptions, ViewerSessionJoin,
    },
    NEXT_SESSION_ID, STARTING,
};
use crate::paths::GxserverPaths;

/// Ensures the screen helper is running for background agent calls (screenshot, wait, input) or
/// display listing without creating a viewer lease or appearing in `viewers`.
pub(crate) async fn ensure_for_agent(
    paths: &GxserverPaths,
    idle_timeout: Duration,
    read_only: bool,
    expected_epoch: Option<u64>,
) -> Result<HelperTarget, StartError> {
    let _starting = STARTING.lock().await;
    let sharing_epoch =
        crate::remote_screen::approvals::check_sharing_strict(paths, expected_epoch)
            .map_err(|_| StartError::SharingOff)?;
    reap_idle_leases(idle_timeout);

    enum AgentAction {
        Ready(HelperTarget),
        WaitingForPermission,
        UpgradeCapture {
            session_id: u64,
            scope: CaptureScope,
        },
        LaunchFresh,
    }

    let action = {
        let mut guard = lock_live_session();
        match guard.as_mut() {
            Some(session) => {
                if session.capture_exited() && !cfg!(target_os = "macos") {
                    super::idle_lock::end_session(&mut guard);
                    AgentAction::LaunchFresh
                } else if let Some(capture) = session.capture.as_ref() {
                    if read_only || !session.capture_read_only {
                        session.agent_last_used = Some(Instant::now());
                        AgentAction::Ready(capture.target.clone())
                    } else {
                        AgentAction::UpgradeCapture {
                            session_id: session.session_id,
                            scope: session.capture_scope(),
                        }
                    }
                } else {
                    AgentAction::WaitingForPermission
                }
            }
            None => AgentAction::LaunchFresh,
        }
    };

    match action {
        AgentAction::Ready(target) => Ok(target),
        AgentAction::WaitingForPermission => Err(StartError::Failed(
            "Waiting for screen access on the Mac.".into(),
        )),
        AgentAction::UpgradeCapture { session_id, scope } => {
            let spec = LaunchSpec::from_scope(paths, scope, Some("Agent".to_string()), false);
            let (new_capture, problems) = launch(paths, &spec, false).await?;
            let target = new_capture.target.clone();
            let resolved = {
                let mut guard = running();
                if crate::remote_screen::approvals::check_sharing_strict(paths, Some(sharing_epoch))
                    .is_err()
                {
                    drop(new_capture);
                    let _ = prune_stale_epoch_locked(&mut guard);
                    return Err(StartError::SharingOff);
                }
                let Some(session) = guard
                    .as_mut()
                    .filter(|s| s.session_id == session_id && s.sharing_epoch == sharing_epoch)
                else {
                    drop(new_capture);
                    return Err(StartError::Failed(
                        "Remote screen stopped while starting agent access.".into(),
                    ));
                };
                if session.capture_read_only {
                    session.capture = Some(new_capture);
                    session.capture_read_only = false;
                    session.problems = problems;
                } else {
                    drop(new_capture);
                }
                session.agent_last_used = Some(Instant::now());
                session
                    .capture
                    .as_ref()
                    .map(|c| c.target.clone())
                    .unwrap_or(target)
            };
            sync_sound(paths);
            sync_quality(paths);
            sync_mic_off_thread(paths).await;
            Ok(resolved)
        }
        AgentAction::LaunchFresh => {
            let spec = LaunchSpec {
                viewer_name: Some("Agent".to_string()),
                file_transfers: false,
                sound: false,
                scope: CaptureScope::default(),
                for_person: false,
            };
            let (capture, problems) = launch(paths, &spec, read_only).await?;
            if crate::remote_screen::approvals::check_sharing_strict(paths, Some(sharing_epoch))
                .is_err()
            {
                drop(capture);
                return Err(StartError::SharingOff);
            }
            let target = capture.target.clone();
            let now = Instant::now();
            *running() = Some(RunningHelper {
                session_id: NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed),
                sharing_epoch,
                paths: paths.clone(),
                capture: Some(capture),
                capture_read_only: read_only,
                last_viewer: now,
                viewer_waiting: false,
                started_at_ms: now_ms(),
                display: None,
                max_pixels: None,
                scope: None,
                window_id: None,
                window_scope_locked: false,
                problems,
                leases: Vec::new(),
                had_viewer: false,
                agent_last_used: Some(now),
                preserve_session_state: false,
                clipboard_setting: crate::remote_screen::gate::remote_screen_clipboard_setting(
                    paths,
                ),
                shares_clipboard: crate::remote_screen::gate::remote_screen_shares_clipboard(paths),
                file_transfers_enabled:
                    crate::remote_screen::gate::remote_screen_file_transfer_enabled(paths),
                sound_enabled: crate::remote_screen::gate::remote_screen_sound_enabled(paths),
                mic_enabled: crate::remote_screen::gate::remote_screen_mic_enabled(paths),
                idle_timeout,
            });
            Ok(target)
        }
    }
}

/// Starts the helper, or adds a new viewer lease to the session already running without
/// disconnecting other active viewers.
pub(in crate::remote_screen) async fn start_viewer(
    paths: &GxserverPaths,
    options: StartOptions,
    grants: Option<crate::remote_screen::permissions::Permissions>,
    expected_epoch: u64,
) -> Result<ViewerSessionJoin, StartError> {
    let _viewer_start = ViewerStartGuard::enter();
    let _starting = STARTING.lock().await;
    let sharing_epoch =
        crate::remote_screen::approvals::check_sharing_strict(paths, Some(expected_epoch))
            .map_err(|_| StartError::SharingOff)?;

    let revoked = || super::revoke_count() != options.revoke_count;
    if revoked() {
        return Err(StartError::Revoked);
    }

    // Reap stale leases before deciding whether other viewers are actively watching.
    reap_idle_leases(options.idle_timeout);

    // Check whether a live session already exists and whether we should join it, upgrade its
    // capture process in place (from `--read-only=true` to writable), or restart it because the
    // caller is the sole viewer asking for a different display/resolution.
    enum ExistingAction {
        None,
        Joined(ViewerSessionJoin),
        UpgradeToWritable {
            session_id: u64,
            scope: CaptureScope,
        },
        RestartForSoleViewer,
    }

    let action = {
        let mut guard = lock_live_session();
        if let Some(session) = guard.as_mut() {
            if session.capture_exited() && !cfg!(target_os = "macos") {
                super::idle_lock::end_session(&mut guard);
                ExistingAction::None
            } else {
                // Count viewers OTHER than the caller's own previous lease (reconnecting device
                // or explicit replace_lease_id for non-device callers).
                let other_viewers = session
                    .leases
                    .iter()
                    .filter(|l| {
                        !l.is_replaceable_by(
                            options.is_device_principal,
                            options.viewer_device_id.as_deref(),
                            options.replace_lease_id.as_deref(),
                        )
                    })
                    .count();

                // CDXC:RemoteScreen 2026-11-26 WHY: one helper streams one size. When no other
                // viewer is connected, a sole viewer requesting a different display or max_pixels
                // cleanly restarts the helper. When other viewers ARE connected, keep the running
                // helper alive so a second viewer never disconnects existing viewers; if upgrading
                // from a read-only helper to writable, swap only the child capture while keeping
                // existing viewer tickets valid.
                let only_background_agent = session.leases.is_empty();
                // An agent's screenshots run the helper read-only.
                let needs_writable = session.capture_read_only;
                let size_or_scope_changed = session.display != options.display
                    || session.max_pixels != options.max_pixels
                    || session.window_id != options.window_id
                    || session.window_scope_locked != options.lock_window_scope;

                if only_background_agent
                    || (other_viewers == 0 && (size_or_scope_changed || needs_writable))
                {
                    ExistingAction::RestartForSoleViewer
                } else if needs_writable && session.capture.is_some() {
                    ExistingAction::UpgradeToWritable {
                        session_id: session.session_id,
                        scope: session.capture_scope(),
                    }
                } else {
                    if let Some(now) = grants {
                        session.update_notice(now);
                        if !now.screen_recording {
                            session.viewer_waiting = false;
                            session.capture.take();
                            session.last_viewer = Instant::now();
                        }
                    }
                    ExistingAction::Joined(session.attach_viewer_lease(&options))
                }
            }
        } else {
            ExistingAction::None
        }
    };

    let mut preserved_session_state = false;
    let mut carried_viewer = false;
    match action {
        ExistingAction::Joined(join) => return Ok(join),
        ExistingAction::UpgradeToWritable { session_id, scope } => {
            let spec = LaunchSpec {
                viewer_name: options.viewer_name.clone(),
                file_transfers: options.file_transfers,
                sound: options.sound,
                scope,
                for_person: true,
            };
            let (new_capture, problems) = launch(paths, &spec, false).await?;
            let join = {
                let mut guard = running();
                let Some(session) = guard.as_mut().filter(|s| s.session_id == session_id) else {
                    drop(new_capture);
                    return Err(StartError::Failed(
                        "Remote screen stopped while it was starting.".into(),
                    ));
                };
                if crate::remote_screen::approvals::check_sharing_strict(paths, Some(sharing_epoch))
                    .is_err()
                {
                    drop(new_capture);
                    let _ = prune_stale_epoch_locked(&mut guard);
                    return Err(StartError::SharingOff);
                }
                if revoked() {
                    drop(new_capture);
                    return Err(StartError::Revoked);
                }
                if session.capture_read_only {
                    session.capture = Some(new_capture);
                    session.capture_read_only = false;
                    session.problems = problems;
                    if let Some(now) = grants {
                        session.update_notice(now);
                    }
                } else {
                    // Another viewer already upgraded the helper while we were launching.
                    drop(new_capture);
                }
                session.attach_viewer_lease(&options)
            };
            sync_sound(paths);
            sync_quality(paths);
            sync_mic_off_thread(paths).await;
            return Ok(join);
        }
        ExistingAction::RestartForSoleViewer => {
            // Preserve host session mic mute and Linux FIFO across a sole-viewer
            // size/display/window reconnect.
            let old = running().take();
            if let Some(mut old) = old {
                if !old.leases.is_empty() {
                    old.preserve_session_state = true;
                    preserved_session_state = true;
                    carried_viewer = old.had_viewer;
                }
                // Gone before the next helper starts, so the two never capture at once.
                if let Some(capture) = old.capture.take() {
                    let _ = tokio::task::spawn_blocking(move || capture.end()).await;
                }
                drop(old);
            }
        }
        ExistingAction::None => {}
    }

    let launch_spec = LaunchSpec::from_start_options(&options);
    let (capture, problems) = if grants.is_some_and(|p| !p.screen_recording) {
        (None, Vec::new())
    } else {
        match launch(paths, &launch_spec, false).await {
            Ok((capture, problems)) => (Some(capture), problems),
            Err(err) => {
                if preserved_session_state {
                    crate::remote_screen::mic::on_helper_stopped(paths);
                }
                if carried_viewer {
                    // The restart ended a session a person watched (`idle_lock::end_session`).
                    super::idle_lock::note_viewer_gone(now_ms());
                    PENDING_IDLE_LOCK.store(true, Ordering::SeqCst);
                    super::record_stop(
                        ghostex_gx_protocol::remote_screen::RemoteScreenStopReason::HelperExited,
                    );
                }
                return Err(err);
            }
        }
    };
    if crate::remote_screen::approvals::check_sharing_strict(paths, Some(sharing_epoch)).is_err() {
        if preserved_session_state {
            crate::remote_screen::mic::on_helper_stopped(paths);
        }
        return Err(StartError::SharingOff);
    }
    let started_at_ms = now_ms();
    let window_scope_locked = options.lock_window_scope && options.window_id.is_some();
    let lease = new_lease(&options);
    let lease_id = lease.lease_id.clone();
    let join = {
        let mut guard = running();
        // Under the lock `kick_device` and `stop_all` raise it with, so neither can slip between.
        if revoked() {
            drop(guard);
            drop(capture);
            crate::remote_screen::mic::on_helper_stopped(paths);
            return Err(StartError::Revoked);
        }
        PENDING_IDLE_LOCK.store(false, Ordering::SeqCst);
        let mut session = RunningHelper {
            session_id: NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed),
            sharing_epoch,
            paths: paths.clone(),
            capture,
            capture_read_only: false,
            last_viewer: Instant::now(),
            viewer_waiting: false,
            started_at_ms,
            display: options.display.clone(),
            max_pixels: options.max_pixels,
            scope: initial_scope(options.display.as_deref(), options.window_id),
            window_id: options.window_id,
            window_scope_locked,
            problems,
            leases: vec![lease],
            had_viewer: true,
            agent_last_used: None,
            preserve_session_state: false,
            clipboard_setting: options.clipboard_setting,
            shares_clipboard: options.shares_clipboard,
            file_transfers_enabled: options.file_transfers,
            sound_enabled: options.sound,
            mic_enabled: options.mic,
            idle_timeout: options.idle_timeout,
        };
        if let Some(now) = grants {
            session.update_notice(now);
        }
        session.broadcast_signals();
        let join = session.join_info(&lease_id).expect("initial lease exists");
        *guard = Some(session);
        join
    };
    sync_sound(paths);
    sync_mic_off_thread(paths).await;
    Ok(join)
}
