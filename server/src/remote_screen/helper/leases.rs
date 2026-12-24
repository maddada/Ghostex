use std::{sync::atomic::Ordering, time::Instant};

use ghostex_gx_protocol::remote_screen::RemoteScreenStopReason;

use super::{
    idle_lock::PENDING_IDLE_LOCK,
    launch::trail,
    lock_live_session, now_ms, prune_stale_epoch_locked, record_stop, running,
    session::{HeartbeatOutcome, LeaveOutcome},
};

/// Ends the viewers of `caller_device_id` on a computer (`None`: of the token file's callers), for
/// older desktops, which close their window with an empty `/api/remoteScreenStop`. Paired phones
/// and other computers' viewers stay.
pub(crate) fn leave_computer_viewers(caller_device_id: Option<&str>) -> LeaveOutcome {
    let own: Vec<String> = lock_live_session()
        .as_ref()
        .map(|session| {
            session
                .leases
                .iter()
                .filter(|l| !l.is_device_principal && l.device_id.as_deref() == caller_device_id)
                .map(|l| l.lease_id.clone())
                .collect()
        })
        .unwrap_or_default();
    let mut outcome = LeaveOutcome {
        left: false,
        stopped: false,
        remaining_viewers: super::current().map_or(0, |info| info.viewers.len()),
        had_viewer: false,
    };
    for lease_id in own {
        if let Ok(left) = leave_lease(Some(&lease_id), None, None, false) {
            outcome = left;
        }
    }
    outcome
}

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
                had_viewer: false,
            });
        }
        let Some(session) = guard.as_mut() else {
            return Ok(LeaveOutcome {
                left: false,
                stopped: false,
                remaining_viewers: 0,
                had_viewer: false,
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
                had_viewer: session.had_viewer,
            });
        };
        if enforce_owner
            && (!session.leases[idx].is_device_principal
                || session.leases[idx].device_id.as_deref() != caller_device_id)
        {
            return Err("You can only end your own screen session.");
        }
        session.remove_lease_at(idx);
        let remaining = session.leases.len();
        let agent_uses_it = session
            .agent_last_used
            .is_some_and(|at| at.elapsed() < session.idle_timeout);
        let stopped = if remaining == 0 && agent_uses_it {
            // An agent still works with this helper: only the person's session ends.
            session.had_viewer = false;
            PENDING_IDLE_LOCK.store(false, Ordering::SeqCst);
            stop_reason = Some(RemoteScreenStopReason::AllViewersLeft);
            true
        } else if remaining == 0 {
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
            had_viewer: true,
        }
    };
    if let Some(reason) = stop_reason {
        record_stop(reason);
        trail("last viewer left; the screen session ended");
    }
    Ok(outcome)
}

/// Removes all active leases belonging to a revoked `device_id`. Stops the helper only if no other
/// viewers remain.
pub(crate) fn kick_device(device_id: &str) -> (usize, bool) {
    let mut stop_reason = None;
    let res = {
        let mut guard = running();
        super::state::note_revoked();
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

/// Renews one viewer's lease and returns when it expires.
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
    session.leases[idx].heartbeats = true;
    Ok(Some(HeartbeatOutcome {
        lease_id: session.leases[idx].lease_id.clone(),
        expires_at_ms: session.leases[idx].expires_at_ms(session.idle_timeout),
        viewer_count: session.leases.len(),
    }))
}
