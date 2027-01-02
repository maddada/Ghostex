//! Keeps the agent's own mode in step with the chat's permission level.

use super::*;

/// Keep the underlying ACP server in its advertised `auto` mode only while `target_level` is
/// `Auto` (and the agent advertises both an auto mode and a safe non-auto mode to return to), and
/// in its default/ask mode for `Ask`, `Auto-edits`, and `Full access` so `acp-host` evaluates
/// every `session/request_permission` live with `allow_once`.
///
/// Serialized by `mode_sync_lock` and records `in_flight_target_level` so an agent's own
/// `current_mode_update` notification during an intentional transition into `Auto` is never
/// misread as drift. Fails visibly (`Err`) whenever leaving an active native auto/bypass mode
/// cannot be confirmed on the subprocess.
pub(super) fn apply_approval_level_and_sync_native_mode(
    transport: &AcpTransport,
    state: &Mutex<HostState>,
    mode_sync_lock: &Mutex<()>,
    target_level: AcpApprovalLevel,
) -> Result<(), String> {
    let _mode_guard = mode_sync_lock.lock().unwrap_or_else(|p| p.into_inner());
    if target_level == AcpApprovalLevel::FullAccess || !transport.is_shared() {
        return apply_approval_level_and_sync_native_mode_locked(transport, state, target_level);
    }

    move_to_own(transport, state, target_level)
}

pub(super) fn check_shared_agent(
    transport: &AcpTransport,
    state: &Mutex<HostState>,
    mode_sync_lock: &Mutex<()>,
) -> Result<(), String> {
    if !transport.is_shared() || agy_share::ready() {
        return Ok(());
    }
    let _mode_guard = mode_sync_lock.lock().unwrap_or_else(|p| p.into_inner());
    if !transport.is_shared() {
        return Ok(());
    }
    let level = {
        let s = state.lock().unwrap_or_else(|p| p.into_inner());
        if s.working {
            return Err("ACP_AGENT_BUSY".into());
        }
        s.approval_level
    };
    move_to_own(transport, state, level)
}

fn move_to_own(
    transport: &AcpTransport,
    state: &Mutex<HostState>,
    target_level: AcpApprovalLevel,
) -> Result<(), String> {
    {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.approval_level = AcpApprovalLevel::Ask;
        if s.working {
            s.last_turn_interrupted = true;
            s.stopped_for_permissions = Some(now_iso_rfc3339());
        }
    }
    let result = transport.leave_shared_agent().and_then(|()| {
        {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            s.shared_agent = Value::Null;
            s.pending_permissions.clear();
            // The resumed process may have a different mode. Require a fresh, confirmed write.
            s.current_mode = None;
            s.native_auto_active = true;
        }
        apply_approval_level_and_sync_native_mode_locked(transport, state, target_level)
    });
    if result.is_err() {
        transport.close_stdin();
    }
    result
}

/// Acquires `mode_sync_lock` FIRST, then re-reads the current `approval_level` and native mode
/// under the lock before re-syncing, preventing a stale drift thread from reverting a newer user
/// switch into `Auto`.
pub(super) fn resync_native_mode_if_drifted(
    transport: &AcpTransport,
    state: &Mutex<HostState>,
    mode_sync_lock: &Mutex<()>,
    drifted_mode: &str,
) {
    let _mode_guard = mode_sync_lock.lock().unwrap_or_else(|p| p.into_inner());
    let target_level = {
        let s = state.lock().unwrap_or_else(|p| p.into_inner());
        let expected = s.in_flight_target_level.unwrap_or(s.approval_level);
        let still_in_auto = s.native_auto_active
            || s.current_mode
                .as_deref()
                .is_some_and(is_auto_or_bypass_mode_id);
        let auto_expected = expected == AcpApprovalLevel::Auto
            || super::antigravity_review::runs_native_auto_at(&s.family, expected);
        (!auto_expected && still_in_auto).then_some(s.approval_level)
    };
    if let Some(level) = target_level {
        if let Err(err) = apply_approval_level_and_sync_native_mode_locked(transport, state, level)
        {
            eprintln!(
                "[Native] Warning: agent switched to native mode `{drifted_mode}` while level is {}: {err}",
                level.label()
            );
        }
    }
}

fn apply_approval_level_and_sync_native_mode_locked(
    transport: &AcpTransport,
    state: &Mutex<HostState>,
    target_level: AcpApprovalLevel,
) -> Result<(), String> {
    let family_sync = {
        let s = state.lock().unwrap_or_else(|p| p.into_inner());
        if s.native_session_id.is_none()
            && super::antigravity_review::runs_native_auto_at(&s.family, target_level)
        {
            return Err("Antigravity did not open a session for Auto mode.".into());
        }
        super::family_options::level_sync(
            &s.family,
            target_level,
            &s.config_options,
            &s.available_modes,
        )
        .map(|sync| (sync, s.native_session_id.clone()))
    };
    if let Some((sync, sid)) = family_sync {
        let sync = sync?;
        if let (Some((config_id, value)), Some(sid)) = (sync.write.as_ref(), sid) {
            let result = transport.call(
                "session/set_config_option",
                json!({ "sessionId": sid, "configId": config_id, "value": value }),
                ACP_RPC_TIMEOUT,
            )?;
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(options) = result.get("configOptions") {
                apply_config_options(&mut s, options, false);
                // The answer still shows the old value: the agent did not take the level.
                if let Some(current) = super::family_options::select_current(options, config_id)
                    .filter(|current| current != value)
                {
                    return Err(format!(
                        "The agent stayed on {current} instead of switching to {value}."
                    ));
                }
            }
        }
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.in_flight_target_level = None;
        s.approval_level = target_level;
        s.native_auto_active = sync.native_auto;
        if sync.mode_id.is_some() {
            s.current_mode = sync.mode_id;
        }
        return Ok(());
    }
    let (sid, current_mode, was_auto_or_bypass, target_mode, is_auto_target) = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        let auto_id = find_advertised_auto_mode_id(&s.available_modes);
        let default_id = s.default_native_mode.clone().or_else(|| {
            find_advertised_default_mode_id(&s.available_modes, s.current_mode.as_deref())
        });
        let was_auto = s.native_auto_active
            || s.current_mode
                .as_deref()
                .is_some_and(is_auto_or_bypass_mode_id);
        let (target, is_auto) = match target_level {
            AcpApprovalLevel::Auto => match (auto_id, default_id.clone()) {
                // Only enter native auto if we also know a safe non-auto mode to switch back to.
                (Some(id), Some(_)) => (Some(id), true),
                (_, default) => (default, false),
            },
            AcpApprovalLevel::Ask | AcpApprovalLevel::AutoEdits | AcpApprovalLevel::FullAccess => {
                (default_id, false)
            }
        };
        s.in_flight_target_level = Some(target_level);
        (
            s.native_session_id.clone(),
            s.current_mode.clone(),
            was_auto,
            target,
            is_auto,
        )
    };

    let Some(sid) = sid else {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.in_flight_target_level = None;
        s.approval_level = target_level;
        return Ok(());
    };

    let Some(target_mode) = target_mode else {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.in_flight_target_level = None;
        if was_auto_or_bypass && !is_auto_target {
            return Err(
                "Could not leave the agent's automatic mode because the agent did not advertise a safe non-automatic mode.".to_string(),
            );
        }
        s.approval_level = target_level;
        s.native_auto_active = false;
        return Ok(());
    };

    if current_mode.as_deref() == Some(target_mode.as_str()) {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.in_flight_target_level = None;
        s.approval_level = target_level;
        s.native_auto_active = target_level == AcpApprovalLevel::Auto && is_auto_target;
        return Ok(());
    }

    match transport.call(
        "session/set_mode",
        json!({ "sessionId": sid, "modeId": target_mode }),
        ACP_RPC_TIMEOUT,
    ) {
        Ok(_) => {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            s.in_flight_target_level = None;
            s.approval_level = target_level;
            s.current_mode = Some(target_mode);
            s.native_auto_active = target_level == AcpApprovalLevel::Auto && is_auto_target;
            Ok(())
        }
        Err(err) => {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            s.in_flight_target_level = None;
            if was_auto_or_bypass && !is_auto_target {
                s.native_auto_active = true;
                return Err(format!("Could not leave the agent's automatic mode: {err}"));
            }
            // Entering native Auto failed: stay safely on the non-auto native mode (behaving like
            // Ask) while recording the requested level.
            s.approval_level = target_level;
            s.native_auto_active = false;
            Ok(())
        }
    }
}
