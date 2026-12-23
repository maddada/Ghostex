use std::{sync::atomic::Ordering, time::Instant};

use ghostex_gx_protocol::remote_screen::{RemoteScreenAccessLevel, RemoteScreenStopReason};

use super::{
    idle_lock::PENDING_IDLE_LOCK,
    launch::{launch, trail},
    live::{sync_mic, sync_quality, sync_sound},
    lock_live_session, now_ms, prune_stale_epoch_locked, record_stop, running,
    session::{
        ControlAction, ControlError, ControlOutcome, HeartbeatOutcome, LaunchSpec, LeaveOutcome,
        RunningHelper,
    },
    STARTING,
};
use crate::paths::GxserverPaths;

/// Removes one viewer lease (matched by `lease_id`, `ticket`, or `device_id` for device callers).
/// Stops the helper only when no active viewer leases remain.
pub(crate) fn leave_lease(
    lease_id: Option<&str>,
    ticket: Option<&str>,
    caller_device_id: Option<&str>,
    enforce_owner: bool,
) -> Result<LeaveOutcome, &'static str> {
    let mut stop_reason = None;
    let outcome = {
        let mut guard = running();
        if prune_stale_epoch_locked(&mut guard) {
            return Ok(LeaveOutcome {
                left: false,
                stopped: true,
                remaining_viewers: 0,
                removed_had_control_grant: false,
                session_had_control_viewer: false,
            });
        }
        let Some(session) = guard.as_mut() else {
            return Ok(LeaveOutcome {
                left: false,
                stopped: false,
                remaining_viewers: 0,
                removed_had_control_grant: false,
                session_had_control_viewer: false,
            });
        };
        let target_idx = if let Some(id) = lease_id {
            session.leases.iter().position(|l| l.lease_id == id)
        } else if let Some(t) = ticket {
            session.leases.iter().position(|l| l.matches_ticket(t))
        } else if let Some(dev_id) = caller_device_id {
            session
                .leases
                .iter()
                .position(|l| l.is_device_principal && l.device_id.as_deref() == Some(dev_id))
        } else {
            None
        };
        let Some(idx) = target_idx else {
            return Ok(LeaveOutcome {
                left: false,
                stopped: false,
                remaining_viewers: session.leases.len(),
                removed_had_control_grant: false,
                session_had_control_viewer: session.had_control_viewer,
            });
        };
        if enforce_owner
            && (!session.leases[idx].is_device_principal
                || session.leases[idx].device_id.as_deref() != caller_device_id)
        {
            return Err("You can only end your own screen session.");
        }
        let removed = session.remove_lease_at(idx);
        let removed_had_control_grant = removed.granted_access_level.allows_control();
        let session_had_control_viewer = session.had_control_viewer;
        let remaining = session.leases.len();
        let stopped = if remaining == 0 {
            *guard = None;
            PENDING_IDLE_LOCK.store(false, Ordering::SeqCst);
            stop_reason = Some(RemoteScreenStopReason::AllViewersLeft);
            true
        } else {
            session.broadcast_signals();
            false
        };
        LeaveOutcome {
            left: true,
            stopped,
            remaining_viewers: remaining,
            removed_had_control_grant,
            session_had_control_viewer,
        }
    };
    if let Some(reason) = stop_reason {
        record_stop(reason);
        trail("last viewer left; stopped the screen helper");
    }
    Ok(outcome)
}

/// Removes all active leases belonging to a revoked `device_id`. Stops the helper only if no other
/// viewers remain.
pub(crate) fn kick_device(device_id: &str) -> (usize, bool) {
    let mut stop_reason = None;
    let res = {
        let mut guard = running();
        let Some(session) = guard.as_mut() else {
            return (0, false);
        };
        let mut kicked = 0usize;
        let mut idx = 0usize;
        while idx < session.leases.len() {
            if session.leases[idx].is_device_principal
                && session.leases[idx].device_id.as_deref() == Some(device_id)
            {
                session.remove_lease_at(idx);
                kicked += 1;
            } else {
                idx += 1;
            }
        }
        if kicked == 0 {
            return (0, false);
        }
        let stopped = if session.leases.is_empty() {
            *guard = None;
            stop_reason = Some(RemoteScreenStopReason::Revoked);
            true
        } else {
            session.broadcast_signals();
            false
        };
        (kicked, stopped)
    };
    if let Some(reason) = stop_reason {
        record_stop(reason);
        trail(&format!(
            "revoked device {device_id}; stopped the screen helper"
        ));
    } else if res.0 > 0 {
        trail(&format!(
            "revoked device {device_id}; closed {} viewer lease(s)",
            res.0
        ));
    }
    res
}

/// Applies an owner-driven access-level change for `device_id` immediately to any active lease.
/// Downgrading to `View` revokes control at once (proxy sends ReleaseAll + readOnly hello).
pub(crate) fn apply_device_access_change(
    device_id: &str,
    access_level: RemoteScreenAccessLevel,
) -> bool {
    let mut guard = running();
    let Some(session) = guard.as_mut() else {
        return false;
    };
    let mut changed = false;
    let mut drop_control = false;
    for lease in &mut session.leases {
        if lease.is_device_principal && lease.device_id.as_deref() == Some(device_id) {
            if lease.granted_access_level != access_level {
                lease.granted_access_level = access_level;
                changed = true;
            }
            if access_level.is_view_only()
                && session.control_holder_lease_id.as_deref() == Some(lease.lease_id.as_str())
            {
                drop_control = true;
            }
        }
    }
    if drop_control {
        session.control_holder_lease_id = None;
        changed = true;
    }
    if changed {
        session.broadcast_signals();
    }
    changed
}

/// Renews one viewer's lease and returns its current control/expiry state.
pub(crate) fn heartbeat_lease(
    lease_id: Option<&str>,
    ticket: Option<&str>,
    caller_device_id: Option<&str>,
    enforce_owner: bool,
) -> Result<Option<HeartbeatOutcome>, &'static str> {
    let mut guard = lock_live_session();
    let Some(session) = guard.as_mut() else {
        return Ok(None);
    };
    let Some(idx) = session
        .find_owned_lease_idx(lease_id, ticket, caller_device_id, enforce_owner)
        .map_err(|()| "You can only renew your own screen lease.")?
    else {
        return Ok(None);
    };
    let now = Instant::now();
    let ts = now_ms();
    session.leases[idx].last_activity = now;
    session.leases[idx].last_activity_ms = ts;
    let idle_ms = session.idle_timeout.as_millis() as u64;
    Ok(Some(HeartbeatOutcome {
        control: session.lease_control_state(idx),
        expires_at_ms: ts.saturating_add(idle_ms),
        viewer_count: session.leases.len(),
    }))
}

/// Manages the single exclusive control lease: `Acquire`, `Release`, or `Status`.
/// Upgrades a `--read-only=true` helper to writable in place when a newly-upgraded device acquires
/// control.
pub(crate) async fn manage_control(
    paths: &GxserverPaths,
    lease_id: Option<&str>,
    ticket: Option<&str>,
    caller_device_id: Option<&str>,
    enforce_owner: bool,
    action: ControlAction,
) -> Result<ControlOutcome, ControlError> {
    let needs_upgrade = {
        let mut guard = lock_live_session();
        let Some(session) = guard.as_mut() else {
            return Err(ControlError::NotFound);
        };
        let idx = session
            .find_owned_lease_idx(lease_id, ticket, caller_device_id, enforce_owner)
            .map_err(|()| ControlError::Forbidden)?
            .ok_or(ControlError::NotFound)?;
        match action {
            ControlAction::Status => {
                return Ok(ControlOutcome {
                    control: session.lease_control_state(idx),
                    changed: false,
                });
            }
            ControlAction::Release => {
                let id = session.leases[idx].lease_id.clone();
                let changed = if session.control_holder_lease_id.as_deref() == Some(id.as_str()) {
                    session.control_holder_lease_id = None;
                    session.broadcast_signals();
                    true
                } else {
                    false
                };
                return Ok(ControlOutcome {
                    control: session.lease_control_state(idx),
                    changed,
                });
            }
            ControlAction::Acquire { take_control } => {
                if session.leases[idx].granted_access_level.is_view_only() {
                    return Err(ControlError::ViewOnly);
                }
                let id = session.leases[idx].lease_id.clone();
                if session.control_holder_lease_id.as_deref() == Some(id.as_str()) {
                    return Ok(ControlOutcome {
                        control: session.lease_control_state(idx),
                        changed: false,
                    });
                }
                if !take_control {
                    if let Some(holder) = session.control_holder() {
                        return Err(ControlError::HeldByOther {
                            holder_name: holder.device_name.clone(),
                        });
                    }
                }
                if session.capture_read_only && session.capture.is_some() {
                    Some((session.session_id, id, take_control))
                } else {
                    session.control_holder_lease_id = Some(id);
                    session.had_control_viewer = true;
                    session.broadcast_signals();
                    return Ok(ControlOutcome {
                        control: session.lease_control_state(idx),
                        changed: true,
                    });
                }
            }
        }
    };

    // Upgrade capture helper from `--read-only=true` to writable while keeping all tickets and
    // current capture scope intact. Re-read the live scope under `STARTING` so a concurrent
    // upgrade or scope update can never be overwritten by a stale snapshot.
    let Some((session_id, target_lease_id, take_control)) = needs_upgrade else {
        return Err(ControlError::NotFound);
    };
    let _starting = STARTING.lock().await;
    let upgrade_spec = {
        let mut guard = lock_live_session();
        let Some(session) = guard.as_mut().filter(|s| s.session_id == session_id) else {
            return Err(ControlError::NotFound);
        };
        let Some(idx) = session
            .leases
            .iter()
            .position(|l| l.lease_id == target_lease_id)
        else {
            return Err(ControlError::NotFound);
        };
        if session.leases[idx].granted_access_level.is_view_only() {
            return Err(ControlError::ViewOnly);
        }
        if !session.capture_read_only {
            return grant_control_locked(session, idx, target_lease_id, take_control);
        }
        LaunchSpec::from_scope(
            paths,
            session.capture_scope(),
            Some(session.leases[idx].device_name.clone()),
            true,
        )
    };
    let (new_capture, problems) = launch(paths, &upgrade_spec, false)
        .await
        .map_err(|err| ControlError::UpgradeFailed(format!("{err:?}")))?;
    let mut guard = lock_live_session();
    let Some(session) = guard.as_mut().filter(|s| s.session_id == session_id) else {
        drop(new_capture);
        return Err(ControlError::NotFound);
    };
    let Some(idx) = session
        .leases
        .iter()
        .position(|l| l.lease_id == target_lease_id)
    else {
        drop(new_capture);
        return Err(ControlError::NotFound);
    };
    if session.leases[idx].granted_access_level.is_view_only() {
        drop(new_capture);
        return Err(ControlError::ViewOnly);
    }
    if session.capture_read_only {
        session.capture = Some(new_capture);
        session.capture_read_only = false;
        session.problems = problems;
    } else {
        drop(new_capture);
    }
    let out = grant_control_locked(session, idx, target_lease_id, take_control)?;
    drop(guard);
    sync_sound(paths);
    sync_quality(paths);
    sync_mic(paths);
    Ok(out)
}

fn grant_control_locked(
    session: &mut RunningHelper,
    idx: usize,
    target_lease_id: String,
    take_control: bool,
) -> Result<ControlOutcome, ControlError> {
    if !take_control
        && session.control_holder_lease_id.is_some()
        && session.control_holder_lease_id.as_deref() != Some(target_lease_id.as_str())
    {
        if let Some(holder) = session.control_holder() {
            return Err(ControlError::HeldByOther {
                holder_name: holder.device_name.clone(),
            });
        }
    }
    session.control_holder_lease_id = Some(target_lease_id);
    session.had_control_viewer = true;
    session.broadcast_signals();
    Ok(ControlOutcome {
        control: session.lease_control_state(idx),
        changed: true,
    })
}
