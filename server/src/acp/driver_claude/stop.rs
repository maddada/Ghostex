//! Stopping Claude, its turn, and starting it again after that.

use super::*;

pub(super) fn stop_claude_gracefully(
    transport: &ClaudeTransport,
    child: &mut Child,
    lifetime: &mut super::child_lifetime::ChildLifetime,
    child_pid: &AtomicU32,
) {
    transport.close_stdin();
    let deadline = SystemTime::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                child_pid.store(0, Ordering::Release);
                lifetime.cleanup();
                return;
            }
            Ok(None) => {
                if SystemTime::now() >= deadline {
                    super::child_lifetime::force_kill_child(child);
                    child_pid.store(0, Ordering::Release);
                    lifetime.cleanup();
                    return;
                }
                thread::sleep(Duration::from_millis(50));
            }
            Err(_) => {
                child_pid.store(0, Ordering::Release);
                lifetime.cleanup();
                return;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ClaudeStopOutcome {
    Stopped,
    NeedsRestart,
}

/// Deterministically finish an interrupted Claude turn:
/// - If already idle, cancels any stale pending permissions and returns immediately.
/// - Otherwise sends `interrupt` without blocking on `control_response` and waits on `turn_notify`
///   up to `wait_timeout` for the aborted turn's `result`.
/// - When `require_idle` is false (`abort` / Play on a mid-turn queued message), observing the
///   active turn finish (`completed_turns` advancing) counts as stopped even if Claude immediately
///   started a queued follow-up turn within milliseconds, so we never kill the follow-up turn.
/// - If `result` does not arrive within `wait_timeout`, stops the wedged Claude process under a
///   fresh generation and returns `NeedsRestart` so the caller can ack `abort` immediately before
///   spawning the resumed process (or restart before writing a new `send(interrupt: true)` turn).
#[allow(clippy::too_many_arguments)]
pub(super) fn stop_claude_turn_or_kill(
    proc: &mut ClaudeProcess,
    state: &Arc<Mutex<ClaudeState>>,
    turn_notify: &Arc<Condvar>,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<ClaudeTransport>>>>,
    process_gen: &Arc<AtomicU64>,
    wait_timeout: Duration,
    require_idle: bool,
) -> ClaudeStopOutcome {
    let (was_working, mut last_seen_turns) = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        if s.working {
            s.last_turn_interrupted = true;
            s.turn_interrupt_requested = true;
        }
        (s.working, s.completed_turns)
    };
    cancel_all_pending_claude(&proc.transport, state);
    if !was_working {
        return ClaudeStopOutcome::Stopped;
    }
    let deadline = Instant::now() + wait_timeout;
    // Re-check turn state after cancelling pending permissions so we never send a late
    // `interrupt` into a queued follow-up turn that started while we were cancelling permissions.
    let should_send_interrupt = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        if s.child_exited {
            None
        } else if !s.working {
            return ClaudeStopOutcome::Stopped;
        } else if s.completed_turns != last_seen_turns {
            if !require_idle {
                return ClaudeStopOutcome::Stopped;
            }
            last_seen_turns = s.completed_turns;
            s.last_turn_interrupted = true;
            s.turn_interrupt_requested = true;
            Some(())
        } else {
            Some(())
        }
    };
    let send_ok = if should_send_interrupt.is_some() {
        match proc
            .transport
            .send_control_request_no_wait(json!({ "subtype": "interrupt" }))
        {
            Ok(()) => true,
            Err(err) => {
                eprintln!("[Claude Native] Warning: interrupt control_request write failed: {err}");
                false
            }
        }
    } else {
        false
    };
    if send_ok {
        let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if guard.child_exited {
                break;
            }
            if !guard.working {
                return ClaudeStopOutcome::Stopped;
            }
            if guard.completed_turns != last_seen_turns {
                if !require_idle {
                    return ClaudeStopOutcome::Stopped;
                }
                last_seen_turns = guard.completed_turns;
                guard.last_turn_interrupted = true;
                guard.turn_interrupt_requested = true;
                drop(guard);
                cancel_all_pending_claude(&proc.transport, state);
                let still_live = {
                    let s = state.lock().unwrap_or_else(|p| p.into_inner());
                    if s.child_exited {
                        false
                    } else if !s.working {
                        return ClaudeStopOutcome::Stopped;
                    } else {
                        true
                    }
                };
                if !still_live {
                    break;
                }
                if let Err(err) = proc
                    .transport
                    .send_control_request_no_wait(json!({ "subtype": "interrupt" }))
                {
                    eprintln!(
                        "[Claude Native] Warning: follow-up interrupt control_request write failed: {err}"
                    );
                    break;
                }
                guard = state.lock().unwrap_or_else(|p| p.into_inner());
                continue;
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let remaining = deadline.saturating_duration_since(now);
            let (next_guard, _) = turn_notify
                .wait_timeout(guard, remaining)
                .unwrap_or_else(|p| p.into_inner());
            guard = next_guard;
        }
    }

    // The aborted turn's `result` did not arrive in time (or the child exited during interrupt):
    // clean up the old Claude process under a fresh generation so stale events/results can never
    // correlate with future turns.
    process_gen.fetch_add(1, Ordering::AcqRel);
    *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
    stop_claude_gracefully(
        &proc.transport,
        &mut proc.child,
        &mut proc.lifetime,
        child_pid,
    );
    {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.working = false;
        s.turn_interrupt_requested = false;
        s.safety_stop_taken_back = false;
        s.compacting = false;
        s.compacting_started_at = None;
        // Stop is about this message: it does not go out again by itself (unrecorded.rs).
        let stopped = s.active_turn_user_msg.take();
        if let Some(uuid) = stopped
            .as_ref()
            .filter(|_| !require_idle)
            .and_then(|message| message["uuid"].as_str())
        {
            s.unrecorded.forget(uuid);
        }
        s.pending_auth_retry = None;
        s.last_error = None;
        s.last_auth_error = None;
        s.last_turn_stop_error = None;
        s.turn_saw_api_error = None;
        s.turn_saw_auth_error = None;
        s.child_pid = 0;
        s.pending_requests.clear();
        s.clear_live_turn_output();
    }
    ClaudeStopOutcome::NeedsRestart
}

#[allow(clippy::too_many_arguments)]
pub(super) fn restart_claude_after_stop(
    proc: &mut ClaudeProcess,
    spec: &AcpAgentSpec,
    parsed: &HostArgs,
    cwd: &str,
    spool_session_id: &str,
    record_target: Option<&super::child_lifetime::ChildRecordTarget>,
    state: &Arc<Mutex<ClaudeState>>,
    turn_notify: &Arc<Condvar>,
    activity: &ClaudeActivityReporter,
    mode_sync_lock: &Arc<Mutex<()>>,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<ClaudeTransport>>>>,
    process_gen: &Arc<AtomicU64>,
) -> Result<(), String> {
    let new_gen = process_gen.fetch_add(1, Ordering::AcqRel) + 1;
    let (resume_id, model, effort, read_only, level) = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.child_exited = false;
        (
            s.native_session_id.clone(),
            s.current_model.clone(),
            s.current_effort.clone(),
            s.read_only,
            s.explicit_approval_level.then_some(s.approval_level),
        )
    };
    let next_proc = match spawn_and_init_claude(
        spec,
        parsed,
        cwd,
        spool_session_id,
        record_target,
        resume_id.as_deref(),
        false,
        model.as_deref(),
        effort.as_deref(),
        read_only,
        level,
        state,
        turn_notify,
        activity,
        mode_sync_lock,
        child_pid,
        active_transport,
        process_gen,
        new_gen,
    ) {
        Ok(p) => p,
        Err(_err)
            if resume_id.as_deref().is_some_and(|id| {
                crate::agent_transcripts::find_claude_transcript(id).is_none()
            }) =>
        {
            // Only when NO transcript exists on disk for `resume_id` (turn-1 abort before Claude
            // ever persisted a conversation) retry once with a fresh session. Never wipe
            // `native_session_id` or open a blank chat when a persisted transcript exists.
            let retry_gen = process_gen.fetch_add(1, Ordering::AcqRel) + 1;
            {
                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                s.native_session_id = None;
                s.child_exited = false;
            }
            spawn_and_init_claude(
                spec,
                parsed,
                cwd,
                spool_session_id,
                record_target,
                None,
                false,
                model.as_deref(),
                effort.as_deref(),
                read_only,
                level,
                state,
                turn_notify,
                activity,
                mode_sync_lock,
                child_pid,
                active_transport,
                process_gen,
                retry_gen,
            )?
        }
        Err(err) => return Err(err),
    };
    *proc = next_proc;
    Ok(())
}
