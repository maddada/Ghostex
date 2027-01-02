//! The host's main loop: prompts, commands and changes from the chat.

use super::*;

/// Two crashes of the shared Codex this close together end the sharing for a chat
/// (`CodexSpawnConfig::stop_sharing`).
const SHARED_CRASH_WINDOW: Duration = Duration::from_secs(600);

/// A host that is told to end lets its conversation go first, so the next one can open it: a
/// Codex of its own is killed for that, a shared one needs a moment to stop the turn.
#[cfg(unix)]
fn wait_until_shared_codex_let_go(state: &Mutex<CodexState>) {
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        {
            let s = state.lock().unwrap_or_else(|p| p.into_inner());
            if s.shared_agent.is_none() || s.child_exited {
                return;
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// CDXC:AgentProviders 2026-12-13 WHY: Codex 0.177.3 holds an exclusive writer from thread/resume until its app-server exits, even when idle. Restoring the host to show history must neither block ChatGPT's Archive nor unarchive a thread. Send, steer and rewind open it on demand. Fresh sessions and explicit forks still need their new identity immediately.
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
    }
    let spool_session_id = endpoint
        .as_ref()
        .map(|ep| ep.session_id.clone())
        .unwrap_or_else(|| format!("local-{}", std::process::id()));

    println!("Ghostex Native Host · {} · Starting...", spec.display_name);
    let _ = std::io::stdout().flush();

    let signal_guard = TerminationSignalGuard::install();

    let Some((mut acp_envs, prog, mut argv)) =
        build_acp_server_argv(spec, parsed.cli_command.as_deref(), &parsed.profile)
    else {
        let msg = "Invalid Codex Native command.";
        eprintln!("{msg}");
        super::host::report_driver_startup_error(endpoint.as_ref(), spec.family, msg, false);
        return 1;
    };
    // What follows is this chat's alone; a shared Codex starts with what stands here.
    let common = argv.len();
    let mut connector_envs = Vec::new();
    // Synthesize Ghostex's own server-side Codex flags strictly from `parsed.profile` and Ghostex
    // settings (never from untrusted command strings).
    for (k, v) in &parsed.profile.connector_envs {
        if is_allowed_connector_env_key(k) {
            connector_envs.push((k.clone(), v.clone()));
            argv.push("-c".to_string());
            argv.push(format!(
                "shell_environment_policy.set.{k}={}",
                serde_json::to_string(v).unwrap_or_default()
            ));
        }
    }
    if parsed.profile.gbot_computer_use_off {
        let codex_home = acp_envs
            .iter()
            .find(|(k, _)| k == "CODEX_HOME")
            .map(|(_, v)| PathBuf::from(v));
        for srv in crate::agents::codex_disabled_screen_servers(codex_home.as_deref()) {
            argv.push("-c".to_string());
            argv.push(format!("mcp_servers.{srv}.enabled=false"));
        }
    }
    if parsed.profile.lean_worker {
        for feat in crate::agents::lean_codex_disabled_features_if_enabled() {
            argv.push("--disable".to_string());
            argv.push(feat);
        }
    }
    // A coordinator's Codex starts without native subagents (multi_agent / multi_agent_v2) so it
    // starts Ghostex worker threads instead; worker threads keep their subagents
    // (CDXC:Coordinators 2026-12-09 in coordinators/question_ping.rs). Coordinator v2 also drops
    // unused lean Codex features to slim its context floor (Q1094).
    if crate::coordinators::launched_as_coordinator() {
        let disabled = if crate::coordinators::launched_as_v2_coordinator() {
            crate::agents::coordinator_v2_codex_disabled_features()
        } else {
            crate::agents::coordinator_codex_disabled_features()
        };
        for feat in disabled {
            if !argv
                .windows(2)
                .any(|pair| pair[0] == "--disable" && pair[1] == feat)
            {
                argv.push("--disable".to_string());
                argv.push(feat);
            }
        }
        if crate::coordinators::launched_as_v2_coordinator()
            && !argv.iter().any(|arg| arg.contains("project_doc_max_bytes"))
        {
            argv.push("-c".to_string());
            argv.push(crate::coordinators::CODEX_SKIP_PROJECT_DOC_CONFIG.to_string());
        }
    }
    if super::driver_claude::background_compaction_enabled() {
        let codex_home = acp_envs
            .iter()
            .find(|(k, _)| k == "CODEX_HOME")
            .map(|(_, v)| PathBuf::from(v))
            .or_else(|| {
                std::env::var_os("CODEX_HOME")
                    .filter(|home| !home.is_empty())
                    .map(PathBuf::from)
            });
        argv.extend(
            crate::agents::codex_lean::codex_background_compaction_flags(
                codex_home.as_deref(),
                super::driver_claude::background_compaction_saved_on(),
            ),
        );
    }
    argv.extend(crate::connectors::native_connector_tool_args("codex"));
    argv.extend(crate::connectors::when_used_args(
        "codex",
        &parsed.profile,
        &acp_envs,
        &argv,
        &cwd_path,
    ));
    // A GBot chat opened through its API gets none: strangers write its messages.
    if !parsed.profile.gbot_api_chat {
        argv.extend(crate::ghostex_tools::native_tool_args("codex"));
    }
    // Last, so what is read from the normal Codex folder above is, and the flags win.
    let chat = parsed.resume_session_id.as_deref();
    let mut shared_argv = argv[..common].to_vec();
    let chat_flags = argv[common..].to_vec();
    if argv.first().is_some_and(|word| word == "run") {
        for (key, value) in crate::codex_workers::through_account(chat, account_codex_bin()) {
            acp_envs.retain(|(name, _)| *name != key);
            acp_envs.push((key, value));
        }
    } else {
        let before = argv.len();
        crate::codex_workers::apply(&mut acp_envs, &prog, &mut argv, chat);
        // The workers' history is the program's: it says where Codex keeps its database.
        shared_argv.extend_from_slice(&argv[before..]);
    }

    let use_cli_default = parsed.approval_level.is_none() && !parsed.read_only;
    let initial_approval_level = if parsed.read_only {
        AcpApprovalLevel::Ask
    } else {
        parsed.approval_level.unwrap_or(AcpApprovalLevel::Ask)
    };
    // Whether the chat runs on Ghostex's deny profiles. The profiles themselves are written at
    // each start of Codex (`CodexSpawnConfig::deny_profiles`).
    let deny_chat = crate::agents::codex_deny_paths_for_session(
        Some(&cwd),
        parsed.profile.gbot_chat,
        parsed.profile.gbot_api_chat,
    )
    .map(|(is_api, _)| {
        (
            if is_api {
                CodexDenyMode::GbotApi
            } else {
                CodexDenyMode::HomeOrGbot
            },
            CodexDenyChat {
                gbot_chat: parsed.profile.gbot_chat,
                gbot_api_chat: parsed.profile.gbot_api_chat,
            },
        )
    });
    let (deny_mode, init_profile, deny_chat) = match deny_chat {
        Some((mode, chat)) => {
            // CDXC:AgentSandbox 2026-11-30 WHY:
            // 12.5.0 smoke on Linux (2026-11-28): `codex app-server` (codex-cli 0.172.0, macOS too)
            // exits at once with "config defines `[permissions]` profiles but does not set
            // `default_permissions`" when profiles come on its command line without a default, so
            // the starting profile was the launch default as well. Since the profiles moved into
            // the thread open (`keep_default::thread_profile_config`) the command line carries no
            // profile, only a built-in default (`keep_default::LAUNCH_DEFAULT_FLAG`);
            // `thread/start`, `thread/resume` and `thread/fork` define and pick the profile.
            let prof = desired_codex_profile(mode, initial_approval_level, parsed.read_only);
            (mode, prof, Some(chat))
        }
        None => (CodexDenyMode::None, None, None),
    };

    let record_target = endpoint
        .as_ref()
        .map(super::child_lifetime::ChildRecordTarget::from_endpoint);
    let share = share_of_chat(
        &codex_share::ChatFacts {
            turned_on: codex_share::turned_on(),
            prog: &prog,
            argv: &shared_argv,
            envs: &acp_envs,
            deny_profile: deny_chat.is_some(),
            gbot_api_chat: parsed.profile.gbot_api_chat,
        },
        &chat_flags,
        &connector_envs,
    );
    let spawn_cfg = CodexSpawnConfig {
        prog,
        share,
        argv,
        acp_envs,
        cwd: cwd.clone(),
        spool_session_id,
        record_target: record_target.clone(),
        deny: deny_chat,
    };

    let file_instructions = parsed
        .profile
        .append_system_prompt_file
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| text.trim().to_string())
        .filter(|s| !s.is_empty());
    let combined_developer_instructions = match (
        parsed
            .profile
            .developer_instructions
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        file_instructions.as_deref(),
    ) {
        (Some(inline), Some(file_text)) => Some(format!("{inline}\n\n{file_text}")),
        (Some(inline), None) => Some(inline.to_string()),
        (None, Some(file_text)) => Some(file_text.to_string()),
        (None, None) => None,
    };

    let state = Arc::new(Mutex::new(CodexState::new(
        initial_approval_level,
        use_cli_default,
        parsed.read_only,
        deny_mode,
        init_profile,
        combined_developer_instructions,
        cwd_path.clone(),
        writable_roots,
        parsed.model.clone(),
        parsed.effort.clone(),
    )));
    let activity = CodexActivityReporter::start(endpoint.clone(), state.clone());
    let shutting_down = Arc::new(AtomicBool::new(false));
    let child_pid = Arc::new(AtomicU32::new(0));
    let active_transport: Arc<Mutex<Option<Arc<CodexTransport>>>> = Arc::new(Mutex::new(None));
    // A restored host can answer state and preference requests from the saved identity.
    // Keep generation one (including its sign-in check) for the first actual child.
    let deferred = parsed
        .resume_session_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty() && !parsed.fork_session && !parsed.open_now);
    let process_gen = Arc::new(AtomicU64::new(u64::from(deferred.is_none())));

    let mut proc_opt = if let Some(id) = deferred {
        state.lock().unwrap_or_else(|p| p.into_inner()).thread_id = Some(id.to_owned());
        None
    } else {
        match spawn_and_init_codex(
            &spawn_cfg,
            parsed.resume_session_id.as_deref(),
            parsed.fork_session,
            OpenReason::Continue,
            initial_approval_level,
            use_cli_default,
            parsed.read_only,
            init_profile,
            &state,
            &activity,
            &child_pid,
            &active_transport,
            &process_gen,
            1,
        ) {
            Ok(proc) => Some(proc),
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
                wait_until_shared_codex_let_go(&state_sig);
                super::child_lifetime::terminate_child_on_host_signal(pid, target_sig.as_ref());
                if let Some(ep) = ep_sig.as_ref() {
                    ep.close_channel();
                }
                std::process::exit(143);
            }
        });
    }

    let thread_id = state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .thread_id
        .clone();
    println!(
        "Ghostex Native Host · {} · Ready (thread: {})",
        spec.display_name,
        thread_id.as_deref().unwrap_or("pending")
    );
    let _ = std::io::stdout().flush();
    activity.sync();

    // 4. Main `/api/agentChatChannel` long-poll loop.
    let mut switch_to_cli_requested = false;
    let capabilities = json!([
        "acp",
        "send",
        "mid_turn_send",
        "steer",
        "abort",
        "interrupt_only",
        "approve",
        "answer_question",
        "model",
        "mode",
        "state",
        "switch_to_cli",
        "rewind",
        "turn_options",
        "dismiss_notice",
        "open"
    ]);
    let channel_agent = format!("acp:{}", spec.family);
    let mut reconnecting = false;
    let mut crash_restarts: VecDeque<Instant> = VecDeque::new();
    let mut last_shared_crash: Option<Instant> = None;

    'host: loop {
        if shutting_down.load(Ordering::Acquire) {
            break;
        }
        if state.lock().unwrap_or_else(|p| p.into_inner()).child_exited {
            let now = Instant::now();
            let goodbye = state
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .goodbye
                .clone();
            let on_purpose = goodbye.is_some();
            if !on_purpose || goodbye.as_deref() == Some(codex_share::ENDED_BY_KERNEL) {
                while crash_restarts
                    .front()
                    .is_some_and(|at| now.duration_since(*at) > Duration::from_secs(60))
                {
                    crash_restarts.pop_front();
                }
                if crash_restarts.len() >= 3 {
                    println!("\r\n[Codex Native] Agent process exited repeatedly; stopping host.");
                    break;
                }
                crash_restarts.push_back(now);
            }
            let crashed = !on_purpose
                && proc_opt
                    .as_ref()
                    .is_some_and(|proc| proc.agent.shared_codex_ended());
            if crashed
                && last_shared_crash
                    .replace(now)
                    .is_some_and(|before| now.duration_since(before) < SHARED_CRASH_WINDOW)
            {
                spawn_cfg.stop_sharing();
            }
            println!("\r\n[Codex Native] Agent process exited unexpectedly; restarting...");
            let _ = std::io::stdout().flush();
            thread::sleep(Duration::from_millis(500));
            let ending = proc_opt
                .as_mut()
                .map(|proc| proc.agent.ending(goodbye.as_deref()))
                .unwrap_or_default();
            match restart_codex_process(
                &mut proc_opt,
                &spawn_cfg,
                &state,
                &activity,
                &child_pid,
                &active_transport,
                &process_gen,
                OpenReason::Maintenance,
            ) {
                Ok(()) => {
                    println!(
                        "\r\n[Codex Native] Agent process restarted and conversation resumed."
                    );
                    let _ = std::io::stdout().flush();
                    activity.sync();
                    ending.report(
                        endpoint.as_ref(),
                        "codex",
                        crate::acp::out_of_memory::Next::StartedAgain,
                    );
                    continue;
                }
                // The chat says so, and its next message tries again.
                Err(err) if err == codex_share::NOT_STOPPED => continue,
                Err(err) => {
                    eprintln!("[Codex Native] Failed to restart crashed agent process: {err}");
                    ending.report(
                        endpoint.as_ref(),
                        "codex",
                        crate::acp::out_of_memory::Next::WaitsForMessage,
                    );
                    break;
                }
            }
        }
        crate::acp::out_of_memory::look();
        if let Some(proc) = proc_opt.as_ref() {
            recovery::poll(proc, &state, &activity);
        }
        let stalled_retry_message = {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            match s.retry_started_at {
                Some(at) if s.working && at.elapsed() >= CODEX_RETRY_BUDGET => {
                    let said = s
                        .retry_message
                        .take()
                        .unwrap_or_else(|| "Codex could not reach the model.".to_string());
                    s.retry_started_at = None;
                    let msg = format!("Codex kept retrying for 10 minutes and gave up: {said}");
                    s.last_turn_stop_error = Some("error".to_string());
                    s.last_error = Some((None, msg.clone()));
                    Some(msg)
                }
                Some(_) if !s.working => {
                    s.retry_started_at = None;
                    s.retry_message = None;
                    None
                }
                _ => None,
            }
        };
        if let Some(stalled_message) = stalled_retry_message {
            eprintln!("[Codex Native] Retries ran past the budget; ending the turn.");
            interrupt_active_codex_turn(&proc_opt, &state);
            if state.lock().unwrap_or_else(|p| p.into_inner()).working {
                if let Err(err) = restart_codex_process(
                    &mut proc_opt,
                    &spawn_cfg,
                    &state,
                    &activity,
                    &child_pid,
                    &active_transport,
                    &process_gen,
                    OpenReason::Maintenance,
                ) {
                    eprintln!("[Codex Native] Failed to restart after stalled retries: {err}");
                }
            }
            // A failed turn, not one the user stopped: re-apply the stalled-retry error after
            // interrupt/restart cleared interrupted-turn errors.
            {
                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                s.last_turn_interrupted = false;
                s.last_turn_stop_error = Some("error".to_string());
                s.last_error = Some((None, stalled_message));
            }
            activity.sync();
        }
        let Some(ep) = endpoint.as_ref() else {
            thread::sleep(Duration::from_millis(500));
            continue;
        };
        let is_working_now = state.lock().unwrap_or_else(|p| p.into_inner()).working;
        let mut poll_params = json!({
            "action": "poll",
            "sessionRef": ep.session_ref,
            "agent": channel_agent,
            "pid": std::process::id(),
            "instance": ep.instance,
            "version": 1,
            "capabilities": capabilities,
        });
        if is_working_now {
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
                    let (current, is_cli_default) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (s.approval_level, s.use_cli_default)
                    };
                    if desired != current || is_cli_default {
                        if let Err(err) = apply_codex_approval_level(
                            &mut proc_opt,
                            &spawn_cfg,
                            &state,
                            &activity,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                            desired,
                        ) {
                            eprintln!(
                                "[Codex Native] Warning: could not sync approval level: {err}"
                            );
                        }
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
            // The first deferred launch is still startup. A signed-out host must
            // hand the queued prompt to the normal sign-in flow, then stop polling
            // (another poll would clear the startup error).
            let first_open = process_gen.load(Ordering::Acquire) == 0;
            // Whether the host ends. Not while the chat's last reply still runs in the shared Codex:
            // the chat says so, and its next message tries again.
            let mut open_failed = |err: &str| -> bool {
                let ends = first_open && err != codex_share::NOT_STOPPED;
                if ends {
                    let auth = super::startup_error::looks_like_auth_error(err);
                    ep.close_channel();
                    ep.report_startup_error(spec.family, err, auth);
                    ep.defer_batched_commands_on_restart(cmd_iter.by_ref());
                    if auth && matches!(kind, "send" | "steer") {
                        ep.ack(id, false, Value::Null, Some("ACP_AGENT_RESTARTING"));
                        return ends;
                    }
                }
                ep.ack(id, false, Value::Null, Some(err));
                ends
            };
            match kind {
                "state" => {
                    let snap = state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .snapshot_json();
                    ep.ack(id, true, snap, None);
                }
                "abort" | "interrupt_only" => {
                    interrupt_active_codex_turn(&proc_opt, &state);
                    if kind == "interrupt_only" {
                        ep.ack(id, true, json!({ "requested": true }), None);
                        continue;
                    }
                    let needs_restart = state.lock().unwrap_or_else(|p| p.into_inner()).working;
                    if needs_restart {
                        process_gen.fetch_add(1, Ordering::AcqRel);
                        *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
                        if let Some(mut old) = proc_opt.take() {
                            cancel_all_pending_codex(&old.transport, &state);
                            stop_codex_gracefully(&old.transport, &mut old.agent, &child_pid);
                        }
                        {
                            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                            s.working = false;
                            s.compacting = false;
                            s.compacting_started_at = None;
                            s.last_turn_interrupted = true;
                            s.last_error = None;
                            s.last_turn_stop_error = None;
                            s.no_agent();
                            s.awaiting_turn_start = false;
                            s.active_turn_id = None;
                            s.file_change_items.clear();
                            s.pending_requests.clear();
                            s.clear_live_turn_output();
                        }
                    }
                    activity.sync();
                    ep.ack(id, true, json!({ "aborted": true }), None);
                    if needs_restart {
                        ep.defer_batched_commands_on_restart(cmd_iter.by_ref());
                        if let Err(err) = restart_codex_process(
                            &mut proc_opt,
                            &spawn_cfg,
                            &state,
                            &activity,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                            OpenReason::Maintenance,
                        ) {
                            eprintln!(
                                "[Codex Native] Warning: could not restart Codex after stop: {err}"
                            );
                        }
                        break;
                    }
                }
                "approve" => {
                    let Some(proc) = proc_opt.as_ref() else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Codex process is not running."),
                        );
                        continue;
                    };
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
                                    !p.is_question() && p.tool_use_id.as_deref() == Some(wanted)
                                })
                                .and_then(|idx| s.pending_requests.remove(idx))
                        } else {
                            s.pending_requests
                                .iter()
                                .position(|p| !p.is_question())
                                .and_then(|idx| s.pending_requests.remove(idx))
                        }
                    };
                    let Some(req) = req else {
                        ep.ack(id, false, Value::Null, Some("No pending Codex approval."));
                        continue;
                    };
                    let norm = decision.trim().to_ascii_lowercase();
                    let is_deny = matches!(
                        norm.as_str(),
                        "deny"
                            | "reject"
                            | "reject_once"
                            | "reject_always"
                            | "decline"
                            | "escape"
                            | "cancel"
                            | "\x1b"
                            | "n"
                            | "no"
                    );
                    let res = match req.kind {
                        CodexRequestKind::CommandApproval
                        | CodexRequestKind::FileChangeApproval => {
                            let val = if is_deny { "decline" } else { "accept" };
                            proc.transport
                                .respond(req.rpc_id, json!({ "decision": val }))
                        }
                        CodexRequestKind::PermissionsApproval { permissions } => {
                            if is_deny {
                                proc.transport
                                    .respond(req.rpc_id, json!({ "permissions": {} }))
                            } else {
                                proc.transport.respond(
                                    req.rpc_id,
                                    json!({ "permissions": permissions, "scope": "turn" }),
                                )
                            }
                        }
                        CodexRequestKind::McpElicitation { .. } => {
                            let action = if is_deny { "decline" } else { "accept" };
                            proc.transport
                                .respond(req.rpc_id, json!({ "action": action }))
                        }
                        CodexRequestKind::UserInput { .. } => {
                            proc.transport.respond(req.rpc_id, json!({ "answers": {} }))
                        }
                    };
                    match res {
                        Ok(()) => {
                            activity.sync();
                            ep.ack(id, true, json!({ "answered": true }), None);
                        }
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
                }
                "answer_question" => {
                    let Some(proc) = proc_opt.as_ref() else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Codex process is not running."),
                        );
                        continue;
                    };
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
                                    p.is_question() && p.tool_use_id.as_deref() == Some(wanted)
                                })
                                .and_then(|idx| s.pending_requests.remove(idx))
                        } else {
                            s.pending_requests
                                .iter()
                                .position(|p| p.is_question())
                                .and_then(|idx| s.pending_requests.remove(idx))
                        }
                    };
                    let Some(req) = req else {
                        ep.ack(id, false, Value::Null, Some("NO_PENDING_QUESTION"));
                        continue;
                    };
                    let body = match req.kind {
                        CodexRequestKind::UserInput { questions } => {
                            build_codex_user_input_answers(&questions, &selections)
                        }
                        CodexRequestKind::McpElicitation { fields, questions } => {
                            build_mcp_elicitation_response(&fields, &questions, &selections)
                        }
                        _ => json!({ "answers": {} }),
                    };
                    match proc.transport.respond(req.rpc_id, body) {
                        Ok(()) => {
                            activity.sync();
                            ep.ack(id, true, json!({ "answered": true }), None);
                        }
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
                }
                "model" => {
                    let model = params
                        .get("model")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    let effort = params
                        .get("effort")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    let invalid_model = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        if !model.is_empty()
                            && !codex_model_is_available(&s.available_models, &model)
                        {
                            true
                        } else {
                            if !model.is_empty() {
                                s.current_model = Some(model.clone());
                            }
                            if !effort.is_empty() {
                                s.current_effort = Some(effort);
                            }
                            false
                        }
                    };
                    if invalid_model {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some(&format!("Unsupported Codex model: {model}")),
                        );
                        continue;
                    }
                    let snap = state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .snapshot_json();
                    ep.ack(id, true, snap, None);
                }
                "dismiss_notice" => {
                    let snap = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(at) = params.get("detectedAt").and_then(Value::as_str) {
                            s.notices.close(at);
                        }
                        s.snapshot_json()
                    };
                    activity.sync();
                    ep.ack(id, true, snap, None);
                }
                "turn_options" => {
                    let snap = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        s.turn_options.apply(&params);
                        s.snapshot_json()
                    };
                    activity.sync();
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
                    if let Err(err) = apply_codex_approval_level(
                        &mut proc_opt,
                        &spawn_cfg,
                        &state,
                        &activity,
                        &child_pid,
                        &active_transport,
                        &process_gen,
                        level,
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
                "steer" => {
                    let text = params
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let (is_working, tid_initial, turn_id) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (s.working, s.thread_id.clone(), s.active_turn_id.clone())
                    };
                    let input = vec![json!({ "type": "text", "text": text })];
                    if is_working {
                        if let (Some(proc), Some(tid_ref), Some(active_tid)) = (
                            proc_opt.as_ref(),
                            tid_initial.as_deref(),
                            turn_id.as_deref(),
                        ) {
                            if proc
                                .transport
                                .call(
                                    "turn/steer",
                                    json!({
                                        "threadId": tid_ref,
                                        "expectedTurnId": active_tid,
                                        "input": input,
                                    }),
                                    Duration::from_secs(10),
                                )
                                .is_ok()
                            {
                                ep.ack(id, true, json!({ "steered": true }), None);
                                continue;
                            }
                        }
                        interrupt_active_codex_turn(&proc_opt, &state);
                        if state.lock().unwrap_or_else(|p| p.into_inner()).working {
                            if let Err(err) = restart_codex_process(
                                &mut proc_opt,
                                &spawn_cfg,
                                &state,
                                &activity,
                                &child_pid,
                                &active_transport,
                                &process_gen,
                                OpenReason::Maintenance,
                            ) {
                                ep.ack(id, false, Value::Null, Some(&err));
                                continue;
                            }
                        }
                    }
                    // Apply any pending profile reload (from a mid-turn upgrade) or recover at
                    // the turn boundary before starting the next turn.
                    let need_reload = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        proc_opt.is_none() || s.pending_profile_reload || s.fatal_error.is_some()
                    };
                    if need_reload {
                        if let Err(err) = restart_codex_until_settled(
                            &mut proc_opt,
                            &spawn_cfg,
                            &state,
                            &activity,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                        ) {
                            if open_failed(&err) {
                                break 'host;
                            }
                            continue;
                        }
                    }
                    let Some(proc) = proc_opt.as_ref() else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Codex process is not running."),
                        );
                        continue;
                    };
                    let (
                        tid,
                        level,
                        use_cli_default,
                        read_only,
                        use_profile_sandbox,
                        roots,
                        model,
                        effort,
                    ) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (
                            s.thread_id.clone(),
                            s.approval_level,
                            s.use_cli_default,
                            s.read_only,
                            s.deny_mode != CodexDenyMode::None,
                            s.writable_roots.clone(),
                            s.current_model.clone(),
                            s.current_effort.clone(),
                        )
                    };
                    let Some(tid) = tid else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Codex thread not initialized."),
                        );
                        continue;
                    };
                    if text.trim().eq_ignore_ascii_case("/compact") {
                        {
                            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                            s.working = true;
                            s.compacting = true;
                            s.compacting_started_at = Some(now_iso_rfc3339());
                            s.last_turn_interrupted = false;
                            s.last_turn_stop_error = None;
                            s.last_error = None;
                            s.awaiting_turn_start = false;
                            s.active_turn_id = None;
                            s.clear_live_turn_output();
                        }
                        activity.sync();
                        println!("\r\n[Codex Native] Compacting thread...");
                        let _ = std::io::stdout().flush();
                        match proc.transport.call(
                            "thread/compact/start",
                            json!({ "threadId": tid }),
                            CODEX_RPC_TIMEOUT,
                        ) {
                            Ok(_) => {
                                ep.ack(
                                    id,
                                    true,
                                    json!({ "accepted": true, "compacting": true, "sessionId": tid }),
                                    None,
                                );
                            }
                            Err(err) => {
                                {
                                    let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                                    s.working = false;
                                    s.compacting = false;
                                    s.compacting_started_at = None;
                                    s.last_turn_stop_error = Some("error".to_string());
                                    s.last_error = Some((None, err.clone()));
                                }
                                activity.sync();
                                ep.ack(id, false, Value::Null, Some(&err));
                            }
                        }
                        continue;
                    }
                    let mut turn_params = Map::new();
                    turn_params.insert("threadId".to_string(), json!(tid));
                    turn_params.insert("input".to_string(), Value::Array(input));
                    turn_params.insert("cwd".to_string(), json!(cwd));
                    if !(use_cli_default && !read_only) {
                        let (approval_policy, reviewer, sandbox_policy) =
                            codex_turn_policies(level, read_only, &roots);
                        turn_params.insert("approvalPolicy".to_string(), approval_policy);
                        turn_params.insert("approvalsReviewer".to_string(), json!(reviewer));
                        if !use_profile_sandbox {
                            turn_params.insert("sandboxPolicy".to_string(), sandbox_policy);
                        }
                    }
                    if let Some(m) = model.as_deref().filter(|v| !v.is_empty()) {
                        turn_params.insert("model".to_string(), json!(m));
                    }
                    if let Some(e) = effort.as_deref().filter(|v| !v.is_empty()) {
                        turn_params.insert("effort".to_string(), json!(e));
                    }
                    state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .turn_options
                        .add_to_turn(&mut turn_params, model.as_deref(), effort.as_deref());
                    match recovery::start(proc, &state, &activity, turn_params, false) {
                        Ok(()) => ep.ack(
                            id,
                            true,
                            json!({ "accepted": true, "sessionId": tid }),
                            None,
                        ),
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
                }
                // A restored host opens its conversation with the first message. A chat that comes
                // back to Codex asks for it at once, so a Codex that is signed out or can't start is
                // known before the chat leaves the agent it has (joined_chat/switch.rs).
                "open" => {
                    if proc_opt.is_none() {
                        if let Err(err) = restart_codex_until_settled(
                            &mut proc_opt,
                            &spawn_cfg,
                            &state,
                            &activity,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                        ) {
                            if open_failed(&err) {
                                break 'host;
                            }
                            continue;
                        }
                    }
                    ep.ack(id, true, json!({ "opened": true }), None);
                }
                "rewind" => {
                    let message_id = params
                        .get("messageId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or_default()
                        .to_string();
                    if !message_id.is_empty() && proc_opt.is_none() {
                        if let Err(err) = restart_codex_until_settled(
                            &mut proc_opt,
                            &spawn_cfg,
                            &state,
                            &activity,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                        ) {
                            if open_failed(&err) {
                                break 'host;
                            }
                            continue;
                        }
                    }
                    let Some(proc) = proc_opt.as_ref().filter(|_| !message_id.is_empty()) else {
                        ep.ack(id, false, Value::Null, Some("REWIND_NOT_FOUND"));
                        continue;
                    };
                    match rewind::rewind_codex_thread(&proc.transport, &state, &message_id) {
                        Ok(result) => {
                            activity.sync();
                            ep.ack(id, true, result, None);
                        }
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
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
                    if clear::is_clear_command(&text, &images) {
                        match clear::start_new_thread(
                            &mut proc_opt,
                            &spawn_cfg,
                            &state,
                            &activity,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                        ) {
                            Ok(result) => ep.ack(id, true, result, None),
                            Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                        }
                        continue;
                    }
                    let mut input = Vec::new();
                    let mut img_err = None;
                    for raw in &images {
                        match super::validate_acp_image_path(&gx_paths, raw) {
                            Ok((canonical, _)) => {
                                input.push(json!({
                                    "type": "localImage",
                                    "path": canonical.to_string_lossy().to_string(),
                                }));
                            }
                            Err(err) => {
                                img_err = Some(err);
                                break;
                            }
                        }
                    }
                    if let Some(err) = img_err {
                        ep.ack(id, false, Value::Null, Some(&err));
                        continue;
                    }
                    if !text.trim().is_empty() || input.is_empty() {
                        input.push(json!({
                            "type": "text",
                            "text": text,
                        }));
                    }
                    if !interrupt {
                        // Wait briefly if `turn/start` is still returning `active_turn_id`.
                        let wait_until = Instant::now() + Duration::from_secs(2);
                        while Instant::now() < wait_until {
                            let awaiting = {
                                let s = state.lock().unwrap_or_else(|p| p.into_inner());
                                s.working && s.awaiting_turn_start && s.active_turn_id.is_none()
                            };
                            if !awaiting {
                                break;
                            }
                            thread::sleep(Duration::from_millis(25));
                        }
                        let (is_working, has_pending, tid_mid, active_turn_id) = {
                            let s = state.lock().unwrap_or_else(|p| p.into_inner());
                            (
                                s.working,
                                !s.pending_requests.is_empty(),
                                s.thread_id.clone(),
                                s.active_turn_id.clone(),
                            )
                        };
                        if has_pending {
                            ep.ack(id, false, Value::Null, Some("ACP_AGENT_WAITING_INPUT"));
                            continue;
                        }
                        if is_working {
                            let steer_result = match (
                                proc_opt.as_ref(),
                                tid_mid.as_deref(),
                                active_turn_id.as_deref(),
                            ) {
                                (Some(proc), Some(tid_ref), Some(active_tid)) => {
                                    Some(proc.transport.call(
                                        "turn/steer",
                                        json!({
                                            "threadId": tid_ref,
                                            "expectedTurnId": active_tid,
                                            "input": input.clone(),
                                        }),
                                        Duration::from_secs(10),
                                    ))
                                }
                                _ => None,
                            };
                            match steer_result {
                                Some(Ok(_)) => {
                                    println!("\r\n[Codex Native] Steered active turn...");
                                    let _ = std::io::stdout().flush();
                                    ep.ack(
                                        id,
                                        true,
                                        json!({
                                            "accepted": true,
                                            "midTurn": true,
                                            "steered": true,
                                            "sessionId": tid_mid,
                                        }),
                                        None,
                                    );
                                    continue;
                                }
                                Some(Err(err)) => {
                                    // If the turn just completed as we called `turn/steer`, wait
                                    // briefly for `turn/completed` to settle and fall through to
                                    // `turn/start`; if the turn is still running, never cancel it.
                                    let settle_until = Instant::now() + Duration::from_millis(300);
                                    while Instant::now() < settle_until {
                                        if !state.lock().unwrap_or_else(|p| p.into_inner()).working
                                        {
                                            break;
                                        }
                                        thread::sleep(Duration::from_millis(25));
                                    }
                                    let (still_working, now_pending) = {
                                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                                        (s.working, !s.pending_requests.is_empty())
                                    };
                                    if now_pending {
                                        ep.ack(
                                            id,
                                            false,
                                            Value::Null,
                                            Some("ACP_AGENT_WAITING_INPUT"),
                                        );
                                        continue;
                                    }
                                    if still_working {
                                        eprintln!(
                                            "[Codex Native] Warning: turn/steer failed while turn active: {err}"
                                        );
                                        ep.ack(id, false, Value::Null, Some("ACP_AGENT_BUSY"));
                                        continue;
                                    }
                                }
                                None => {
                                    if state.lock().unwrap_or_else(|p| p.into_inner()).working {
                                        ep.ack(id, false, Value::Null, Some("ACP_AGENT_BUSY"));
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                    let is_working = state.lock().unwrap_or_else(|p| p.into_inner()).working;
                    if is_working && interrupt {
                        // Interrupt-and-send ALWAYS calls `turn/interrupt` and waits for
                        // `turn/completed` (restarting app-server if it does not stop in time) so
                        // the new turn runs strictly under the current approval level and profile.
                        interrupt_active_codex_turn(&proc_opt, &state);
                        if state.lock().unwrap_or_else(|p| p.into_inner()).working {
                            if let Err(err) = restart_codex_process(
                                &mut proc_opt,
                                &spawn_cfg,
                                &state,
                                &activity,
                                &child_pid,
                                &active_transport,
                                &process_gen,
                                OpenReason::Maintenance,
                            ) {
                                ep.ack(id, false, Value::Null, Some(&err));
                                continue;
                            }
                        }
                    }
                    // Apply any pending profile reload (from a mid-turn upgrade) or fail-closed
                    // recovery deterministically at the turn boundary before `turn/start`.
                    let need_reload = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        proc_opt.is_none() || s.pending_profile_reload || s.fatal_error.is_some()
                    };
                    if need_reload {
                        if let Err(err) = restart_codex_until_settled(
                            &mut proc_opt,
                            &spawn_cfg,
                            &state,
                            &activity,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                        ) {
                            if open_failed(&err) {
                                break 'host;
                            }
                            continue;
                        }
                    }
                    let Some(proc) = proc_opt.as_ref() else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Codex process is not running."),
                        );
                        continue;
                    };
                    cancel_all_pending_codex(&proc.transport, &state);
                    let (
                        tid,
                        level,
                        use_cli_default,
                        read_only,
                        use_profile_sandbox,
                        roots,
                        model,
                        effort,
                    ) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (
                            s.thread_id.clone(),
                            s.approval_level,
                            s.use_cli_default,
                            s.read_only,
                            s.deny_mode != CodexDenyMode::None,
                            s.writable_roots.clone(),
                            s.current_model.clone(),
                            s.current_effort.clone(),
                        )
                    };
                    let Some(tid) = tid else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Codex thread not initialized."),
                        );
                        continue;
                    };
                    if images.is_empty() && text.trim().eq_ignore_ascii_case("/compact") {
                        {
                            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                            s.working = true;
                            s.compacting = true;
                            s.compacting_started_at = Some(now_iso_rfc3339());
                            s.last_turn_interrupted = false;
                            s.last_turn_stop_error = None;
                            s.last_error = None;
                            s.awaiting_turn_start = false;
                            s.active_turn_id = None;
                            s.clear_live_turn_output();
                        }
                        activity.sync();
                        println!("\r\n[Codex Native] Compacting thread...");
                        let _ = std::io::stdout().flush();
                        match proc.transport.call(
                            "thread/compact/start",
                            json!({ "threadId": tid }),
                            CODEX_RPC_TIMEOUT,
                        ) {
                            Ok(_) => {
                                ep.ack(
                                    id,
                                    true,
                                    json!({ "accepted": true, "compacting": true, "sessionId": tid }),
                                    None,
                                );
                            }
                            Err(err) => {
                                {
                                    let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                                    s.working = false;
                                    s.compacting = false;
                                    s.compacting_started_at = None;
                                    s.last_turn_stop_error = Some("error".to_string());
                                    s.last_error = Some((None, err.clone()));
                                }
                                activity.sync();
                                ep.ack(id, false, Value::Null, Some(&err));
                            }
                        }
                        continue;
                    }
                    let mut turn_params = Map::new();
                    turn_params.insert("threadId".to_string(), json!(tid));
                    turn_params.insert("input".to_string(), Value::Array(input));
                    turn_params.insert("cwd".to_string(), json!(cwd));
                    if !(use_cli_default && !read_only) {
                        let (approval_policy, reviewer, sandbox_policy) =
                            codex_turn_policies(level, read_only, &roots);
                        turn_params.insert("approvalPolicy".to_string(), approval_policy);
                        turn_params.insert("approvalsReviewer".to_string(), json!(reviewer));
                        if !use_profile_sandbox {
                            turn_params.insert("sandboxPolicy".to_string(), sandbox_policy);
                        }
                    }
                    if let Some(m) = model.as_deref().filter(|v| !v.is_empty()) {
                        turn_params.insert("model".to_string(), json!(m));
                    }
                    if let Some(e) = effort.as_deref().filter(|v| !v.is_empty()) {
                        turn_params.insert("effort".to_string(), json!(e));
                    }
                    state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .turn_options
                        .add_to_turn(&mut turn_params, model.as_deref(), effort.as_deref());
                    println!("\r\n[Codex Native] Turn started...");
                    let _ = std::io::stdout().flush();
                    match recovery::start(proc, &state, &activity, turn_params, false) {
                        Ok(()) => ep.ack(
                            id,
                            true,
                            json!({ "accepted": true, "sessionId": tid }),
                            None,
                        ),
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
                }
                "switch_to_cli" => {
                    let interrupt = params
                        .get("interrupt")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let (is_working, has_pending, tid, turn_id, carry_model, carry_effort) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (
                            s.working,
                            !s.pending_requests.is_empty(),
                            s.thread_id.clone(),
                            s.active_turn_id.clone(),
                            s.current_model.clone(),
                            s.current_effort.clone(),
                        )
                    };
                    if (is_working || has_pending) && !interrupt {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Codex is working on a turn. Wait or interrupt before switching to Terminal."),
                        );
                        continue;
                    }
                    if let Some(proc) = proc_opt.as_ref() {
                        cancel_all_pending_codex(&proc.transport, &state);
                        if is_working {
                            state
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .last_turn_interrupted = true;
                            if let (Some(tid_ref), Some(turn_id_ref)) =
                                (tid.as_deref(), turn_id.as_deref())
                            {
                                let _ = proc.transport.call(
                                    "turn/interrupt",
                                    json!({ "threadId": tid_ref, "turnId": turn_id_ref }),
                                    Duration::from_secs(3),
                                );
                            }
                        }
                    }
                    shutting_down.store(true, Ordering::Release);
                    process_gen.fetch_add(1, Ordering::AcqRel);
                    if let Some(mut old) = proc_opt.take() {
                        stop_codex_gracefully(&old.transport, &mut old.agent, &child_pid);
                    }
                    ep.ack(
                        id,
                        true,
                        json!({
                            "switched": true,
                            "nativeSessionId": tid,
                            "model": carry_model,
                            "effort": carry_effort,
                        }),
                        None,
                    );
                    ep.close_channel();
                    switch_to_cli_requested = true;
                    break;
                }
                other => {
                    ep.ack(
                        id,
                        false,
                        Value::Null,
                        Some(&format!("Unsupported Codex Native command: {other}")),
                    );
                }
            }
        }
    }

    if switch_to_cli_requested {
        drop(signal_guard);
        let (tid, approval_level, read_only, carry_model, carry_effort) = {
            let s = state.lock().unwrap_or_else(|p| p.into_inner());
            (
                s.thread_id.clone(),
                s.approval_level,
                s.read_only,
                s.current_model.clone(),
                s.current_effort.clone(),
            )
        };
        return exec_interactive_cli(
            spec,
            parsed.cli_command.as_deref(),
            tid.as_deref(),
            approval_level,
            read_only,
            &parsed.profile,
            Some(&cwd),
            carry_model.as_deref(),
            carry_effort.as_deref(),
        );
    }

    shutting_down.store(true, Ordering::Release);
    process_gen.fetch_add(1, Ordering::AcqRel);
    if let Some(mut old) = proc_opt.take() {
        stop_codex_gracefully(&old.transport, &mut old.agent, &child_pid);
    }
    if let Some(ep) = endpoint.as_ref() {
        ep.close_channel();
    }
    drop(signal_guard);
    0
}
