//! The host's main loop: prompts, commands and changes from the chat.

use super::*;

pub(in crate::acp) fn run(spec: &AcpAgentSpec, parsed: HostArgs) -> i32 {
    let cwd_path = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let cwd = cwd_path.to_string_lossy().to_string();
    let writable_roots = canonicalize_writable_roots(&cwd_path, &parsed.writable_roots);
    let gx_paths = crate::paths::get_gxserver_paths(None);
    let endpoint = GxserverEndpoint::from_env_or_secret_file(parsed.channel_secret_file.as_deref());
    if let Some(ep) = endpoint.as_ref() {
        let account_id = super::live_rate_limits::resolve_launched_account_id(
            spec.family,
            &parsed.profile,
            &gx_paths.home_dir,
        );
        super::live_rate_limits::install(ep, account_id);
        super::options_changed::install(ep, "claude");
    }
    let spool_session_id = endpoint
        .as_ref()
        .map(|ep| ep.session_id.clone())
        .unwrap_or_else(|| format!("local-{}", std::process::id()));

    println!("Ghostex Native Host · {} · Starting...", spec.display_name);
    let _ = std::io::stdout().flush();

    let signal_guard = TerminationSignalGuard::install();

    let state = Arc::new(Mutex::new(ClaudeState::new(
        parsed.approval_level,
        parsed.read_only,
        cwd_path.clone(),
        writable_roots,
        parsed.model.clone(),
        parsed.effort.clone(),
    )));
    state.lock().unwrap_or_else(|p| p.into_inner()).gxserver = endpoint.clone();
    let turn_notify = Arc::new(Condvar::new());
    let mode_sync_lock = Arc::new(Mutex::new(()));
    if !parsed.fork_session {
        if let Some(resume_id) = parsed
            .resume_session_id
            .as_deref()
            .filter(|s| !s.is_empty())
        {
            let resumed_size = transcript_path_for_session("claude", resume_id)
                .and_then(|transcript| super::claude_last_size::last_size_once(&transcript));
            let mut state = state.lock().unwrap_or_else(|p| p.into_inner());
            state.native_session_id = Some(resume_id.to_string());
            state.resumed_size = resumed_size;
        }
    }
    let activity = ClaudeActivityReporter::start(endpoint.clone(), state.clone());
    let shutting_down = Arc::new(AtomicBool::new(false));
    let child_pid = Arc::new(AtomicU32::new(0));
    let active_transport: Arc<Mutex<Option<Arc<ClaudeTransport>>>> = Arc::new(Mutex::new(None));
    let process_gen = Arc::new(AtomicU64::new(1));

    let record_target = endpoint
        .as_ref()
        .map(super::child_lifetime::ChildRecordTarget::from_endpoint);
    let mut proc = match spawn_and_init_claude(
        spec,
        &parsed,
        &cwd,
        &spool_session_id,
        record_target.as_ref(),
        parsed.resume_session_id.as_deref(),
        parsed.fork_session,
        parsed.model.as_deref(),
        parsed.effort.as_deref(),
        parsed.read_only,
        parsed.approval_level,
        &state,
        &turn_notify,
        &activity,
        &mode_sync_lock,
        &child_pid,
        &active_transport,
        &process_gen,
        1,
    ) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("{err}");
            super::host::report_driver_startup_error(
                endpoint.as_ref(),
                spec.family,
                &err,
                super::startup_error::looks_like_auth_error(&err),
            );
            return 1;
        }
    };

    #[cfg(unix)]
    {
        let pid_sig = child_pid.clone();
        let transport_sig = active_transport.clone();
        let down_sig = shutting_down.clone();
        let ep_sig = endpoint.clone();
        let target_sig = record_target.clone();
        let state_sig = state.clone();
        thread::spawn(move || {
            if super::host::wait_for_termination(&down_sig) {
                down_sig.store(true, Ordering::Release);
                if let Some(t) = transport_sig
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .take()
                {
                    t.close_stdin();
                }
                let pid = pid_sig.swap(0, Ordering::AcqRel);
                super::child_lifetime::terminate_child_on_host_signal(pid, target_sig.as_ref());
                background::shut_down(&state_sig);
                if let Some(ep) = ep_sig.as_ref() {
                    ep.close_channel();
                }
                std::process::exit(143);
            }
        });
    }

    let native_sid = state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .native_session_id
        .clone();
    println!(
        "Ghostex Native Host · {} · Ready (conversation: {})",
        spec.display_name,
        native_sid.as_deref().unwrap_or("pending")
    );
    let _ = std::io::stdout().flush();
    activity.sync();
    background::start_watcher(background::Watcher {
        spec: *spec,
        parsed: parsed.clone(),
        cwd: cwd.clone(),
        state: state.clone(),
        active_transport: active_transport.clone(),
        shutting_down: shutting_down.clone(),
        activity: activity.clone(),
    });

    // 3. Main `/api/agentChatChannel` long-poll loop.
    let mut switch_to_cli_requested = false;
    let mut chat_asks = false;
    let capabilities = json!([
        "acp",
        "send",
        "mid_turn_send",
        "abort",
        "interrupt_only",
        "approve",
        "answer_question",
        "stage_question",
        "model",
        "mode",
        "state",
        "switch_to_cli",
        "rewind",
        "dismiss_notice",
        "prepare_compaction"
    ]);
    let channel_agent = format!("acp:{}", spec.family);
    let mut reconnecting = false;
    let mut crash_restarts: VecDeque<Instant> = VecDeque::new();

    loop {
        if shutting_down.load(Ordering::Acquire) {
            break;
        }
        let retry_msg = {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            s.pending_auth_retry.take()
        };
        if let Some(mut retry_user_msg) = retry_msg {
            // Claude recorded this message with the failed turn; a second row can't have its name.
            if let Some(uuid) = retry_user_msg["uuid"].as_str() {
                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                s.unrecorded.forget(uuid);
                drop(s);
                retry_user_msg["uuid"] = json!(uuid::Uuid::new_v4().to_string());
            }
            let new_gen = process_gen.fetch_add(1, Ordering::AcqRel) + 1;
            *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
            stop_claude_gracefully(
                &proc.transport,
                &mut proc.child,
                &mut proc.lifetime,
                &child_pid,
            );
            let (resume_id, model, effort, read_only, level) = {
                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                s.child_pid = 0;
                s.child_exited = false;
                s.pending_requests.clear();
                s.clear_live_turn_output();
                (
                    s.native_session_id.clone(),
                    s.current_model.clone(),
                    s.current_effort.clone(),
                    s.read_only,
                    s.explicit_approval_level.then_some(s.approval_level),
                )
            };
            match spawn_and_init_claude(
                spec,
                &parsed,
                &cwd,
                &spool_session_id,
                record_target.as_ref(),
                resume_id.as_deref(),
                false,
                model.as_deref(),
                effort.as_deref(),
                read_only,
                level,
                &state,
                &turn_notify,
                &activity,
                &mode_sync_lock,
                &child_pid,
                &active_transport,
                &process_gen,
                new_gen,
            ) {
                Ok(next_proc) => {
                    proc = next_proc;
                    let sid = state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .native_session_id
                        .clone();
                    if let Some(sid_str) = sid.as_deref() {
                        retry_user_msg["session_id"] = json!(sid_str);
                    }
                    if let Err(err) = proc.transport.write_json(&retry_user_msg) {
                        eprintln!(
                            "[Claude Native] Failed to replay turn after OAuth restart: {err}"
                        );
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        s.working = false;
                        s.turn_interrupt_requested = false;
                        s.last_auth_error = Some(format!(
                            "Failed to authenticate: OAuth session expired ({err})."
                        ));
                        s.last_turn_stop_error = Some("authentication_failed".to_string());
                        drop(s);
                        activity.sync();
                    } else {
                        println!("[Claude Native] Replayed turn after credential refresh restart.");
                        let _ = std::io::stdout().flush();
                        unrecorded::resend(&proc.transport, &state, false);
                    }
                }
                Err(err) => {
                    eprintln!("[Claude Native] Could not restart Claude after OAuth error: {err}");
                    let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                    s.working = false;
                    s.turn_interrupt_requested = false;
                    s.last_auth_error = Some(format!(
                        "Failed to authenticate: OAuth session expired ({err})."
                    ));
                    s.last_turn_stop_error = Some("authentication_failed".to_string());
                    drop(s);
                    activity.sync();
                }
            }
            continue;
        }
        if state.lock().unwrap_or_else(|p| p.into_inner()).child_exited {
            let now = Instant::now();
            while crash_restarts
                .front()
                .is_some_and(|at| now.duration_since(*at) > Duration::from_secs(60))
            {
                crash_restarts.pop_front();
            }
            if crash_restarts.len() >= 3 {
                println!("\r\n[Claude Native] Agent process exited repeatedly; stopping host.");
                break;
            }
            crash_restarts.push_back(now);
            println!("\r\n[Claude Native] Agent process exited unexpectedly; restarting...");
            let _ = std::io::stdout().flush();
            thread::sleep(Duration::from_millis(500));
            let ending = crate::acp::out_of_memory::ending(&mut proc.child);
            let new_gen = process_gen.fetch_add(1, Ordering::AcqRel) + 1;
            *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
            stop_claude_gracefully(
                &proc.transport,
                &mut proc.child,
                &mut proc.lifetime,
                &child_pid,
            );
            let (resume_id, model, effort, read_only, level) = {
                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                s.working = false;
                s.turn_interrupt_requested = false;
                s.compacting = false;
                s.compacting_started_at = None;
                s.child_pid = 0;
                s.child_exited = false;
                s.pending_requests.clear();
                s.clear_live_turn_output();
                (
                    s.native_session_id.clone(),
                    s.current_model.clone(),
                    s.current_effort.clone(),
                    s.read_only,
                    s.explicit_approval_level.then_some(s.approval_level),
                )
            };
            match spawn_and_init_claude(
                spec,
                &parsed,
                &cwd,
                &spool_session_id,
                record_target.as_ref(),
                resume_id.as_deref(),
                false,
                model.as_deref(),
                effort.as_deref(),
                read_only,
                level,
                &state,
                &turn_notify,
                &activity,
                &mode_sync_lock,
                &child_pid,
                &active_transport,
                &process_gen,
                new_gen,
            ) {
                Ok(next_proc) => {
                    proc = next_proc;
                    println!(
                        "\r\n[Claude Native] Agent process restarted and conversation resumed."
                    );
                    let _ = std::io::stdout().flush();
                    unrecorded::resend(&proc.transport, &state, true);
                    activity.sync();
                    ending.report(
                        endpoint.as_ref(),
                        "claude",
                        crate::acp::out_of_memory::Next::StartedAgain,
                    );
                    continue;
                }
                Err(err) => {
                    eprintln!("[Claude Native] Failed to restart crashed agent process: {err}");
                    ending.report(
                        endpoint.as_ref(),
                        "claude",
                        crate::acp::out_of_memory::Next::WaitsForMessage,
                    );
                    break;
                }
            }
        }
        crate::acp::out_of_memory::look();
        let Some(ep) = endpoint.as_ref() else {
            thread::sleep(Duration::from_millis(500));
            continue;
        };
        let waits_for_record = unrecorded::settle(&state);
        let is_working_now = state.lock().unwrap_or_else(|p| p.into_inner()).working;
        let mut poll_params = json!({
            "action": "poll",
            "sessionRef": ep.session_ref,
            "agent": channel_agent,
            "pid": std::process::id(),
            "instance": ep.instance,
            "version": 1,
            "capabilities": crate::acp::capabilities_now(
                &capabilities,
                Some(&state.lock().unwrap_or_else(|p| p.into_inner()).native_mode),
            ),
        });
        if is_working_now || waits_for_record {
            poll_params["holdMs"] = json!(1500);
        }
        if let Some(secret) = ep.channel_secret.as_deref() {
            poll_params["channelSecret"] = json!(secret);
        }
        let poll_body = json!({
            "requestId": format!("acp-poll-{}", now_ms()),
            "params": poll_params,
        });
        let resp = match ep.post_json("/api/agentChatChannel", poll_body, Duration::from_secs(28)) {
            Ok(resp) => {
                let newly_registered = resp
                    .pointer("/result/newlyRegistered")
                    .or_else(|| resp.get("newlyRegistered"))
                    .and_then(Value::as_bool)
                    == Some(true);
                let mut had_desired_approval = false;
                if let Some(desired) = resp
                    .pointer("/result/desiredApprovalLevel")
                    .or_else(|| resp.get("desiredApprovalLevel"))
                    .and_then(Value::as_str)
                    .and_then(AcpApprovalLevel::parse)
                {
                    had_desired_approval = true;
                    let (current, explicit) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (s.approval_level, s.explicit_approval_level)
                    };
                    if desired != current || !explicit {
                        let _ = apply_claude_approval_level(
                            &proc.transport,
                            &state,
                            &mode_sync_lock,
                            desired,
                            false,
                        );
                    }
                }
                if reconnecting || newly_registered || had_desired_approval {
                    reconnecting = false;
                    activity.sync();
                }
                resp
            }
            Err(_) => {
                reconnecting = true;
                thread::sleep(POLL_RETRY_DELAY);
                continue;
            }
        };
        let commands = resp
            .pointer("/result/commands")
            .or_else(|| resp.get("commands"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut cmd_iter = commands.into_iter();
        while let Some(cmd) = cmd_iter.next() {
            let id = cmd.get("id").and_then(Value::as_str).unwrap_or_default();
            let kind = cmd.get("kind").and_then(Value::as_str).unwrap_or_default();
            let params = cmd.get("params").cloned().unwrap_or(Value::Null);
            match kind {
                "state" => {
                    let snap = state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .snapshot_json();
                    ep.ack(id, true, snap, None);
                }
                // The usual abort kills and resumes a wedged process. Quit All Agents
                // must leave it running until the user explicitly asks for force.
                "interrupt_only" => {
                    let working = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        if s.working {
                            s.last_turn_interrupted = true;
                            s.turn_interrupt_requested = true;
                        }
                        s.working
                    };
                    cancel_all_pending_claude(&proc.transport, &state);
                    let sent = !working
                        || proc
                            .transport
                            .send_control_request_no_wait(json!({ "subtype": "interrupt" }))
                            .is_ok();
                    ep.ack(
                        id,
                        sent,
                        json!({ "requested": sent }),
                        (!sent).then_some("Could not interrupt Claude."),
                    );
                }
                "abort" => {
                    if params["pauseHeld"] == true {
                        state
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .unrecorded
                            .prevent_replay();
                    }
                    let outcome = stop_claude_turn_or_kill(
                        &mut proc,
                        &state,
                        &turn_notify,
                        &child_pid,
                        &active_transport,
                        &process_gen,
                        Duration::from_secs(4),
                        false,
                    );
                    activity.sync();
                    ep.ack(id, true, json!({ "aborted": true }), None);
                    if outcome == ClaudeStopOutcome::NeedsRestart {
                        ep.defer_batched_commands_on_restart(cmd_iter.by_ref());
                        if let Err(err) = restart_claude_after_stop(
                            &mut proc,
                            spec,
                            &parsed,
                            &cwd,
                            &spool_session_id,
                            record_target.as_ref(),
                            &state,
                            &turn_notify,
                            &activity,
                            &mode_sync_lock,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                        ) {
                            eprintln!(
                                "[Claude Native] Warning: could not restart Claude after stop: {err}"
                            );
                            state.lock().unwrap_or_else(|p| p.into_inner()).child_exited = true;
                            activity.sync();
                        } else {
                            unrecorded::resend(&proc.transport, &state, true);
                            activity.sync();
                        }
                        break;
                    }
                }
                "approve" => {
                    let decision = params
                        .get("decision")
                        .and_then(Value::as_str)
                        .unwrap_or("allow");
                    let target_tool_use_id = params
                        .get("toolUseId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let req = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(wanted) = target_tool_use_id {
                            s.pending_requests
                                .iter()
                                .position(|p| {
                                    !p.is_question && p.tool_use_id.as_deref() == Some(wanted)
                                })
                                .and_then(|idx| s.pending_requests.remove(idx))
                        } else {
                            s.pending_requests
                                .iter()
                                .position(|p| !p.is_question)
                                .and_then(|idx| s.pending_requests.remove(idx))
                        }
                    };
                    let Some(req) = req else {
                        ep.ack(id, false, Value::Null, Some("No pending Claude approval."));
                        continue;
                    };
                    let norm = decision.trim().to_ascii_lowercase();
                    let is_deny = matches!(
                        norm.as_str(),
                        "deny"
                            | "reject"
                            | "reject_once"
                            | "reject_always"
                            | "escape"
                            | "cancel"
                            | "\x1b"
                            | "n"
                            | "no"
                    );
                    let leaving_plan = !is_deny && req.tool_name == "ExitPlanMode";
                    // Who declined it, by Autopilot's name for why (server/autopilot_answers.rs).
                    let denied = match params.get("declinedBy").and_then(Value::as_str) {
                        Some("autopilot") => "Autopilot held this step for the user, who hasn't said no. Go on without it.",
                        Some("autopilotCouldNotRead") => "Autopilot couldn't read this for certain, so it didn't run. Its message says how to write it instead.",
                        _ => "User denied permission.",
                    };
                    let res = if is_deny {
                        proc.transport.control_respond_deny(
                            &req.request_id,
                            denied,
                            false,
                            req.tool_use_id.as_deref(),
                        )
                    } else {
                        proc.transport.control_respond_allow(
                            &req.request_id,
                            req.raw_input,
                            req.tool_use_id.as_deref(),
                        )
                    };
                    match res {
                        Ok(()) => {
                            if leaving_plan {
                                let level = {
                                    let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                                    s.read_only = false;
                                    s.approval_level
                                };
                                let _ = apply_claude_approval_level(
                                    &proc.transport,
                                    &state,
                                    &mode_sync_lock,
                                    level,
                                    true,
                                );
                            }
                            activity.sync();
                            ep.ack(id, true, json!({ "answered": true }), None);
                        }
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
                }
                // The note about a tool's declined question is the one Claude's host keeps.
                "dismiss_notice" => {
                    let snap = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        s.declined_elicitation = None;
                        s.snapshot_json()
                    };
                    activity.sync();
                    ep.ack(id, true, snap, None);
                }
                "prepare_compaction" => {
                    let answer = background::prepare_now(
                        &mut state.lock().unwrap_or_else(|p| p.into_inner()),
                    );
                    ep.ack(id, true, answer, None);
                }
                "answer_question" => {
                    let selections = params
                        .get("selections")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let target_tool_use_id = params
                        .get("toolUseId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let req = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(wanted) = target_tool_use_id {
                            s.pending_requests
                                .iter()
                                .position(|p| {
                                    p.is_question && p.tool_use_id.as_deref() == Some(wanted)
                                })
                                .and_then(|idx| s.pending_requests.remove(idx))
                        } else {
                            s.pending_requests
                                .iter()
                                .position(|p| {
                                    // Which model goes on is answered by name only.
                                    p.is_question
                                        && !model_switch_question::is_model_switch_id(
                                            p.tool_use_id.as_deref(),
                                        )
                                })
                                .and_then(|idx| s.pending_requests.remove(idx))
                        }
                    };
                    let Some(req) = req else {
                        ep.ack(id, false, Value::Null, Some("NO_PENDING_QUESTION"));
                        continue;
                    };
                    let asked = req.elicitation.as_ref();
                    let asked = match asked.map(|asked| asked.answer(&selections)).transpose() {
                        Ok(answer) => answer,
                        // The card comes back with what is still needed.
                        Err(needed) => {
                            state
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .pending_requests
                                .push_front(req);
                            activity.sync();
                            ep.ack(id, false, Value::Null, Some(&needed));
                            continue;
                        }
                    };
                    let res = if let Some(answer) = asked {
                        proc.transport
                            .control_respond_dialog(&req.request_id, answer)
                    } else if model_switch_question::is_model_switch_id(req.tool_use_id.as_deref())
                    {
                        let picked = model_switch_question::picked(&req.raw_input, &selections);
                        if picked == model_switch_question::cancelled() {
                            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                            s.safety_stop_taken_back = s.working;
                        }
                        proc.transport
                            .control_respond_dialog(&req.request_id, picked)
                    } else if let Some(updated_input) =
                        build_ask_user_answers(&req.raw_input, &selections)
                    {
                        proc.transport.control_respond_allow(
                            &req.request_id,
                            updated_input,
                            req.tool_use_id.as_deref(),
                        )
                    } else {
                        proc.transport.control_respond_deny(
                            &req.request_id,
                            "User dismissed the question.",
                            false,
                            req.tool_use_id.as_deref(),
                        )
                    };
                    match res {
                        Ok(()) => {
                            activity.sync();
                            ep.ack(id, true, json!({ "answered": true }), None);
                        }
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
                }
                // The safety check card's next stage (model_switch_question/handover.rs).
                "stage_question" => {
                    let wanted = params.get("toolUseId").and_then(Value::as_str);
                    let stage = params
                        .get("stage")
                        .and_then(Value::as_str)
                        .and_then(model_switch_question::Stage::from_name);
                    match (wanted, stage) {
                        (Some(card), Some(stage)) if stage_question(&state, card, stage) => {
                            if stage == model_switch_question::Stage::Writing {
                                give_up_writing_later(&state, &activity, card);
                            }
                            activity.sync();
                            ep.ack(id, true, json!({ "staged": true }), None);
                        }
                        _ => ep.ack(id, false, Value::Null, Some("NO_PENDING_QUESTION")),
                    }
                }
                "model" => {
                    let model = params
                        .get("model")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let effort = params
                        .get("effort")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if !model.is_empty() {
                        let answer = match proc.transport.control_request(
                            json!({ "subtype": "set_model", "model": model }),
                            CLAUDE_CTRL_TIMEOUT,
                        ) {
                            Ok(answer) => answer,
                            Err(err) => {
                                ep.ack(id, false, Value::Null, Some(&err));
                                continue;
                            }
                        };
                        state
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .current_model = Some(model_switch::picked_model(&model, &answer));
                        background::options_picked(&state);
                        super::options_changed::notify();
                    }
                    if !effort.is_empty() {
                        // Claude Code 2.1.284+ keeps Ultracode as a switch beside the effort
                        // level (Ultracode runs at xhigh). In Ghostex it is the level after Max,
                        // so every live change sets both: picking High after Ultracode must turn
                        // the switch off, or the session keeps running dynamic workflows at about
                        // 3.5 times the cost (GitHub #694, same as the launch path in
                        // agents/claude_launch_ultracode.rs).
                        let flag_settings = if effort.eq_ignore_ascii_case("ultracode") {
                            json!({ "effortLevel": "xhigh", "ultracode": true })
                        } else {
                            json!({ "effortLevel": effort, "ultracode": false })
                        };
                        if let Err(err) = proc.transport.control_request(
                            json!({
                                "subtype": "apply_flag_settings",
                                "settings": flag_settings,
                            }),
                            CLAUDE_CTRL_TIMEOUT,
                        ) {
                            ep.ack(
                                id,
                                false,
                                Value::Null,
                                Some(&format!("Could not update Claude effort level: {err}")),
                            );
                            continue;
                        }
                        state
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .current_effort = Some(effort);
                        background::options_picked(&state);
                    }
                    let snap = state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .snapshot_json();
                    ep.ack(id, true, snap, None);
                }
                "mode" => {
                    let mode = params
                        .get("mode")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let Some(level) = AcpApprovalLevel::parse(mode) else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some(&format!("Unsupported approval level: {mode}")),
                        );
                        continue;
                    };
                    if let Err(err) = apply_claude_approval_level(
                        &proc.transport,
                        &state,
                        &mode_sync_lock,
                        level,
                        level != AcpApprovalLevel::Ask,
                    ) {
                        ep.ack(id, false, Value::Null, Some(&err));
                        continue;
                    }
                    let snap = state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .snapshot_json();
                    ep.ack(id, true, snap, None);
                }
                "send" => {
                    let text = params
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let images: Vec<String> = params
                        .get("images")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    let interrupt = params
                        .get("interrupt")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let (is_working, has_pending) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (s.working, !s.pending_requests.is_empty())
                    };
                    if !interrupt && has_pending {
                        ep.ack(id, false, Value::Null, Some("ACP_AGENT_WAITING_INPUT"));
                        continue;
                    }
                    let content = match build_claude_user_content(&gx_paths, &text, &images) {
                        Ok(c) => c,
                        Err(err) => {
                            ep.ack(id, false, Value::Null, Some(&err));
                            continue;
                        }
                    };
                    if !is_working {
                        match background::apply_before_send(
                            &mut proc,
                            spec,
                            &parsed,
                            &cwd,
                            &spool_session_id,
                            record_target.as_ref(),
                            &state,
                            &turn_notify,
                            &activity,
                            &mode_sync_lock,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                            &text,
                            !images.is_empty(),
                        ) {
                            background::Applied::Compacted => {
                                let snap = state
                                    .lock()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .snapshot_json();
                                ep.ack(
                                    id,
                                    true,
                                    json!({
                                        "accepted": true,
                                        "compacted": true,
                                        "sessionId": snap["nativeSessionId"],
                                        "transcriptPath": snap["transcriptPath"],
                                        "childPid": snap["childPid"],
                                    }),
                                    None,
                                );
                                continue;
                            }
                            background::Applied::Switched | background::Applied::No => {}
                        }
                    }
                    if is_working && !interrupt {
                        let sid = state
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .native_session_id
                            .clone();
                        let mut user_msg = json!({
                            "type": "user",
                            "message": {
                                "role": "user",
                                "content": content,
                            }
                        });
                        if let Some(sid_str) = sid.as_deref() {
                            user_msg["session_id"] = json!(sid_str);
                        }
                        let uuid = state
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .unrecorded
                            .sending(&mut user_msg, &text, sid.as_deref());
                        println!("\r\n[Claude Native] Queued mid-turn message...");
                        let _ = std::io::stdout().flush();
                        match proc.transport.write_json(&user_msg) {
                            Ok(()) => {
                                ep.ack(
                                    id,
                                    true,
                                    json!({
                                        "accepted": true,
                                        "midTurn": true,
                                        "sessionId": sid,
                                    }),
                                    None,
                                );
                            }
                            Err(err) => {
                                state
                                    .lock()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .unrecorded
                                    .forget(&uuid);
                                ep.ack(id, false, Value::Null, Some(&err));
                            }
                        }
                        continue;
                    }
                    let mut sent_again = 0;
                    let mut restarted = false;
                    if is_working && interrupt {
                        let outcome = stop_claude_turn_or_kill(
                            &mut proc,
                            &state,
                            &turn_notify,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                            Duration::from_secs(4),
                            true,
                        );
                        if outcome == ClaudeStopOutcome::NeedsRestart {
                            if let Err(err) = restart_claude_after_stop(
                                &mut proc,
                                spec,
                                &parsed,
                                &cwd,
                                &spool_session_id,
                                record_target.as_ref(),
                                &state,
                                &turn_notify,
                                &activity,
                                &mode_sync_lock,
                                &child_pid,
                                &active_transport,
                                &process_gen,
                            ) {
                                state.lock().unwrap_or_else(|p| p.into_inner()).child_exited = true;
                                activity.sync();
                                ep.ack(id, false, Value::Null, Some(&err));
                                continue;
                            }
                            restarted = true;
                            sent_again = unrecorded::resend(&proc.transport, &state, false);
                        }
                    }
                    cancel_all_pending_claude(&proc.transport, &state);
                    let sid = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        s.working = true;
                        s.turn_is_command = text.trim_start().starts_with('/');
                        s.turn_ran_no_model = false;
                        s.compacting = false;
                        s.compacting_started_at = None;
                        s.last_turn_interrupted = false;
                        s.turn_interrupt_requested = false;
                        s.last_turn_stop_error = None;
                        s.last_auth_error = None;
                        s.last_error = None;
                        s.active_turn_auth_retried = false;
                        s.turn_saw_auth_error = None;
                        s.turn_saw_api_error = None;
                        s.pending_auth_retry = None;
                        s.clear_live_turn_output();
                        s.native_session_id.clone()
                    };
                    let mut user_msg = json!({
                        "type": "user",
                        "message": {
                            "role": "user",
                            "content": content,
                        }
                    });
                    if let Some(sid_str) = sid.as_deref() {
                        user_msg["session_id"] = json!(sid_str);
                    }
                    let uuid = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        let uuid = s.unrecorded.sending(&mut user_msg, &text, sid.as_deref());
                        s.active_turn_user_msg = Some(user_msg.clone());
                        uuid
                    };
                    // The user's rules can change between turns (a settings file edited).
                    refresh_claude_ask_rules(&proc.transport, &state);
                    activity.sync();
                    println!("\r\n[Claude Native] Turn started...");
                    let _ = std::io::stdout().flush();
                    match proc.transport.write_json(&user_msg) {
                        Ok(()) => {
                            activity.sync();
                            ep.ack(
                                id,
                                true,
                                json!({
                                    "accepted": true,
                                    "sessionId": sid,
                                    "interruptedTurn": is_working && interrupt,
                                    "restartedAgent": restarted,
                                    "sentAgain": sent_again,
                                }),
                                None,
                            );
                        }
                        Err(err) => {
                            {
                                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                                s.working = false;
                                s.unrecorded.forget(&uuid);
                                s.last_turn_interrupted = true;
                                s.turn_interrupt_requested = false;
                            }
                            activity.sync();
                            ep.ack(id, false, Value::Null, Some(&err));
                        }
                    }
                }
                "rewind" => {
                    let leaf_id = params
                        .get("leafId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|leaf| !leaf.is_empty())
                        .map(str::to_string);
                    state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .unrecorded
                        .clear();
                    match rewind::rewind_claude(
                        &mut proc,
                        spec,
                        &parsed,
                        &cwd,
                        &spool_session_id,
                        record_target.as_ref(),
                        &state,
                        &turn_notify,
                        &activity,
                        &mode_sync_lock,
                        &child_pid,
                        &active_transport,
                        &process_gen,
                        leaf_id,
                    ) {
                        Ok(result) => {
                            activity.sync();
                            ep.ack(id, true, result, None);
                        }
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
                }
                "switch_to_cli" => {
                    let interrupt = params
                        .get("interrupt")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let (is_working, has_pending, sid, carry_model, carry_effort) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        let model = s.current_model.as_deref().map(|m| {
                            crate::agent_model_catalog::preserve_claude_1m_context(
                                Some(m),
                                m,
                                s.usage_window_size,
                            )
                        });
                        (
                            s.working,
                            !s.pending_requests.is_empty(),
                            s.native_session_id.clone(),
                            model,
                            s.current_effort.clone(),
                        )
                    };
                    if (is_working || has_pending) && !interrupt {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Claude is working on a turn. Wait or interrupt before switching to Terminal."),
                        );
                        continue;
                    }
                    cancel_all_pending_claude(&proc.transport, &state);
                    if is_working {
                        {
                            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                            if s.working {
                                s.last_turn_interrupted = true;
                                s.turn_interrupt_requested = true;
                            }
                        }
                        let _ = proc.transport.control_request(
                            json!({ "subtype": "interrupt" }),
                            Duration::from_secs(3),
                        );
                    }
                    shutting_down.store(true, Ordering::Release);
                    process_gen.fetch_add(1, Ordering::AcqRel);
                    stop_claude_gracefully(
                        &proc.transport,
                        &mut proc.child,
                        &mut proc.lifetime,
                        &child_pid,
                    );
                    ep.ack(
                        id,
                        true,
                        json!({
                            "switched": true,
                            "nativeSessionId": sid,
                            "model": carry_model,
                            "effort": carry_effort,
                        }),
                        None,
                    );
                    ep.close_channel();
                    switch_to_cli_requested = true;
                    chat_asks = params.get("chatAsks").and_then(Value::as_bool) == Some(true);
                    break;
                }
                other => {
                    ep.ack(
                        id,
                        false,
                        Value::Null,
                        Some(&format!("Unsupported Claude Native command: {other}")),
                    );
                }
            }
        }
    }

    background::shut_down(&state);
    if switch_to_cli_requested {
        drop(signal_guard);
        let (sid, approval_level, read_only, carry_model, carry_effort) = {
            let s = state.lock().unwrap_or_else(|p| p.into_inner());
            let model = s.current_model.as_deref().map(|m| {
                crate::agent_model_catalog::preserve_claude_1m_context(
                    Some(m),
                    m,
                    s.usage_window_size,
                )
            });
            (
                s.native_session_id.clone(),
                s.approval_level,
                s.read_only,
                model,
                s.current_effort.clone(),
            )
        };
        let mut profile = parsed.profile.clone();
        profile.chat_asks = chat_asks;
        return exec_interactive_cli(
            spec,
            parsed.cli_command.as_deref(),
            sid.as_deref(),
            approval_level,
            read_only,
            &profile,
            Some(&cwd),
            carry_model.as_deref(),
            carry_effort.as_deref(),
        );
    }

    shutting_down.store(true, Ordering::Release);
    process_gen.fetch_add(1, Ordering::AcqRel);
    stop_claude_gracefully(
        &proc.transport,
        &mut proc.child,
        &mut proc.lifetime,
        &child_pid,
    );
    if let Some(ep) = endpoint.as_ref() {
        ep.close_channel();
    }
    drop(signal_guard);
    0
}
