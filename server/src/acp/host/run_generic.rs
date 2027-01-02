//! The main loop for every agent that speaks plain ACP.

use std::time::Instant;

use super::*;

/// What the host says of itself. All chats in a shared agent say the same (acp/agy_share/).
pub(in crate::acp) fn acp_initialize_params(family: &str) -> Value {
    let mut params = json!({
        "protocolVersion": 1,
        "clientCapabilities": {
            "fs": { "readTextFile": false, "writeTextFile": false },
            "terminal": false,
            "elicitation": { "form": {} },
        },
        "clientInfo": crate::acp::client_info(),
    });
    if let Some(meta) = super::antigravity_review::client_capabilities_meta(family) {
        params["clientCapabilities"]["_meta"] = meta;
    }
    params
}

/// One start of the generic Native host (every family without a driver of its own), and its run
/// until the chat ends.
pub(super) fn run_generic(
    spec: &'static AcpAgentSpec,
    parsed: &HostArgs,
    endpoint: Option<GxserverEndpoint>,
    waited_for_update: Duration,
) -> i32 {
    let cwd_path = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let cwd = cwd_path.to_string_lossy().to_string();
    let writable_roots = canonicalize_writable_roots(&cwd_path, &parsed.writable_roots);
    let spool_session_id = endpoint
        .as_ref()
        .map(|ep| ep.session_id.clone())
        .unwrap_or_else(|| format!("local-{}", std::process::id()));

    println!("Ghostex Native Host · {} · Starting...", spec.display_name);
    let _ = std::io::stdout().flush();

    let gx_paths = crate::paths::get_gxserver_paths(None);
    let signal_guard = TerminationSignalGuard::install();

    let Some((acp_envs, prog, mut argv)) =
        build_acp_server_argv(spec, parsed.cli_command.as_deref(), &parsed.profile)
    else {
        let msg = if parsed.profile.custom_agent.is_some() {
            "Ghostex could not read this agent's Command. Check it in Settings > Agents, then start the chat again.".to_string()
        } else {
            format!("Invalid Native host command for {}", spec.family)
        };
        eprintln!("{msg}");
        report_driver_startup_error(endpoint.as_ref(), spec.family, &msg, false);
        return 1;
    };
    // Antigravity's private profile (acp/antigravity_profile.rs): agy's own `.gemini` folder and
    // an environment without inherited Google keys, for a new chat while the setting is on and
    // for a conversation that lives there.
    let private_profile = spec.family == "antigravity" && {
        let home = crate::resume_lookup::home_dir();
        let wanted =
            super::antigravity_profile::used_for(&home, parsed.resume_session_id.as_deref());
        if wanted {
            // Refused, never started outside the profile instead: without a keyring agy would
            // keep the profile's sign-in in a file nobody has placed (`keyring_problem`).
            let problem = super::antigravity_profile::keyring_problem()
                .map(str::to_string)
                .or_else(|| {
                    super::antigravity_profile::prepare(&home)
                        .err()
                        .map(|error| error.to_string())
                });
            if let Some(msg) = problem {
                eprintln!("{msg}");
                report_driver_startup_error(endpoint.as_ref(), spec.family, &msg, false);
                return 1;
            }
            super::antigravity_profile::mark_host();
            argv = super::antigravity_profile::launch_args(&home);
        }
        wanted
    };
    if spec.family == "antigravity" {
        let home = crate::resume_lookup::home_dir();
        if private_profile {
            crate::ghostex_tools::ensure_antigravity_acp_cli_sandbox_read_allow(
                &super::antigravity_profile::app_data_dir(&home).join("settings.json"),
            );
        } else {
            super::antigravity_rules::prepare(&home, parsed.read_only, &mut argv);
        }
    }
    let record_target = endpoint
        .as_ref()
        .map(super::child_lifetime::ChildRecordTarget::from_endpoint);
    // Keep default (no `--approval-level`): Antigravity's own `toolPermission` names the level
    // its `--cli_dir_name ghostex-acp` host would otherwise hide (CDXC:NativeApprovals 2026-11-25
    // in `acp/cli_default.rs`); other agents start in the mode they report.
    let initial_explicit_level = parsed
        .approval_level
        .or_else(|| parsed.read_only.then_some(AcpApprovalLevel::Ask))
        .or_else(|| super::cli_default::cli_default_level(spec.family));
    let may_share = super::agy_share::may_share(&super::agy_share::HostFacts {
        family: spec.family,
        level: initial_explicit_level,
        read_only: parsed.read_only,
        private_profile,
        own_command: parsed.profile.custom_agent.is_some(),
        gbot: parsed.profile.gbot_chat || parsed.profile.gbot_api_chat,
    });
    let mut cmd = may_share
        .then(|| super::agy_share::link_command(&prog, &argv))
        .flatten()
        .unwrap_or_else(|| {
            let mut own = Command::new(&prog);
            own.args(&argv);
            own
        });
    super::child_lifetime::end_with_host(&mut cmd)
        .env_remove(super::channel::ACP_CHANNEL_SECRET_ENV)
        .envs(acp_envs)
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if private_profile {
        let (dropped, (key, value)) =
            super::antigravity_profile::environment(&crate::resume_lookup::home_dir());
        for name in dropped {
            cmd.env_remove(name);
        }
        cmd.env(key, value);
    }
    if spec.family == "omp" {
        // Disable Terminal-based Ghostex OMP hooks and chat channel inside the Native ACP child
        // so only `ghostex acp-host` owns `/api/agentChatChannel` and hook reporting.
        cmd.env("GHOSTEX_OMP_HOOKS_DISABLED", "1")
            .env("GHOSTEX_CHAT_CHANNEL_DISABLED", "1");
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            let msg = format!("Failed to start `{prog} {}`: {err}", argv.join(" "));
            eprintln!("{msg}");
            report_driver_startup_error(endpoint.as_ref(), spec.family, &msg, false);
            return 1;
        }
    };
    let mut child_lifetime =
        super::child_lifetime::ChildLifetime::attach(&child, record_target.as_ref());
    let child_pid = Arc::new(AtomicU32::new(child.id()));
    let Some(stdin) = child.stdin.take() else {
        let msg = "Failed to open stdin pipe to Native host.";
        eprintln!("{msg}");
        report_driver_startup_error(endpoint.as_ref(), spec.family, msg, false);
        super::child_lifetime::force_kill_child(&mut child);
        child_lifetime.cleanup();
        return 1;
    };
    let Some(stdout) = child.stdout.take() else {
        let msg = "Failed to open stdout pipe from Native host.";
        eprintln!("{msg}");
        report_driver_startup_error(endpoint.as_ref(), spec.family, msg, false);
        super::child_lifetime::force_kill_child(&mut child);
        child_lifetime.cleanup();
        return 1;
    };
    let stderr = child.stderr.take();

    let transport = Arc::new(AcpTransport::new(stdin, &spool_session_id));
    let needs_native_auto = initial_explicit_level
        .is_some_and(|level| super::antigravity_review::runs_native_auto_at(spec.family, level));
    let state = Arc::new(Mutex::new(HostState::new(
        spec.family,
        if needs_native_auto {
            AcpApprovalLevel::Ask
        } else {
            initial_explicit_level.unwrap_or(AcpApprovalLevel::Ask)
        },
        parsed.read_only,
        cwd_path.clone(),
        writable_roots,
    )));
    let mode_sync_lock = Arc::new(Mutex::new(()));
    // Ghostex's own transcript for agents without one (acp_mirror.rs), opened as soon as the
    // conversation id is known: before `session/load` replays a resumed one.
    let uses_mirror = super::acp_mirror::uses_ghostex_mirror(spec.family);
    let mirror: Arc<Mutex<Option<super::acp_mirror::AcpMirror>>> = Arc::new(Mutex::new(
        parsed
            .resume_session_id
            .as_deref()
            .filter(|_| uses_mirror)
            .and_then(super::acp_mirror::AcpMirror::open)
            .map(|mut m| {
                m.set_replaying(true);
                m
            }),
    ));
    let activity =
        ActivityReporter::start(endpoint.clone(), state.clone(), spec.family.to_string());
    let shutting_down = Arc::new(AtomicBool::new(false));

    // Watch for SIGTERM/SIGHUP/SIGINT so the ACP subprocess is stopped promptly even while the
    // main thread is blocked in `/api/agentChatChannel` long-poll.
    #[cfg(unix)]
    {
        let t_sig = transport.clone();
        let pid_sig = child_pid.clone();
        let down_sig = shutting_down.clone();
        let ep_sig = endpoint.clone();
        let target_sig = record_target.clone();
        thread::spawn(move || {
            if wait_for_termination(&down_sig) {
                down_sig.store(true, Ordering::Release);
                t_sig.close_stdin();
                let pid = pid_sig.swap(0, Ordering::AcqRel);
                super::child_lifetime::terminate_child_on_host_signal(pid, target_sig.as_ref());
                if let Some(ep) = ep_sig.as_ref() {
                    ep.close_channel();
                }
                std::process::exit(143);
            }
        });
    }

    // Drain stderr into spool so pipe never blocks.
    let stderr_head: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let stderr_reader = stderr.map(|stderr| {
        let t_err = transport.clone();
        let head = stderr_head.clone();
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    t_err.spool_event(&json!({ "stderr": trimmed }));
                    super::startup_error::record_stderr_head_line(&head, trimmed);
                }
            }
        })
    });
    // Why the agent of a failed start is not there, in its own words where it said any.
    let start_failure = |child: &mut std::process::Child, err: &str| {
        let exited = super::startup_error::exit_of_failed_start(child, err);
        if exited.is_some() {
            // Its last words may still be on their way. Bounded: a process it left behind can hold
            // its error output open.
            let until = Instant::now() + Duration::from_millis(500);
            while stderr_reader.as_ref().is_some_and(|r| !r.is_finished()) && Instant::now() < until
            {
                thread::sleep(Duration::from_millis(10));
            }
        }
        super::startup_error::startup_failure_message(
            super::startup_error::agent_label(spec.family),
            err,
            exited,
            &stderr_head,
        )
    };

    let turn_quiet = super::turn_quiet::TurnQuietLog::new(
        endpoint
            .as_ref()
            .map(|ep| ep.session_ref.as_str())
            .unwrap_or(spool_session_id.as_str()),
        spec.family,
    );
    {
        let st_quiet = state.clone();
        super::turn_quiet::spawn_watch(turn_quiet.clone(), move || {
            let s = st_quiet.lock().unwrap_or_else(|p| p.into_inner());
            Some(super::turn_quiet::TurnQuietProbe {
                working: s.working,
                waiting_on_user: !s.pending_permissions.is_empty(),
                tool_running: s.live_tool_started_at.is_some(),
                quiet_since_ms: s.last_event_at_ms.max(s.turn_started_at_ms),
                model: s.current_model.clone(),
                effort: s.current_effort.clone(),
                child_exited: s.child_exited,
            })
        });
    }

    // Stdout JSON-RPC reader loop (panic-safe so an unexpected message can never wedge `acp-host`).
    {
        let quiet_out = turn_quiet.clone();
        let t_out = transport.clone();
        let st_out = state.clone();
        let mode_lock_out = mode_sync_lock.clone();
        let act_out = activity.clone();
        let mirror_out = mirror.clone();
        thread::spawn(move || {
            let _exit_guard = ReaderExitGuard(st_out.clone());
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                let handle_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        return;
                    }
                    let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                        return;
                    };
                    t_out.spool_event(&msg);
                    super::screen_input::watch(&msg);
                    quiet_out.on_agent_message(&msg, now_ms());
                    {
                        let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                        s.last_event_at_ms = now_ms();
                    }
                    let has_method = msg.get("method").and_then(Value::as_str).is_some();
                    let has_id = msg.get("id").is_some();
                    if !has_method && has_id {
                        if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                            if let Some(tx) = t_out
                                .pending
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .remove(&id)
                            {
                                let _ = tx.send(msg);
                            }
                        }
                        return;
                    }
                    if has_method && has_id {
                        let method = msg
                            .get("method")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let rpc_id = msg.get("id").cloned().unwrap_or(Value::Null);
                        let params = msg.get("params").cloned().unwrap_or(Value::Null);
                        if method == "session/request_permission" {
                            let mut perm = parse_permission_request(rpc_id, &params);
                            if !perm.is_question {
                                let (level, read_only, roots, session_cwd) = {
                                    let s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    (
                                        s.approval_level,
                                        s.read_only,
                                        s.writable_roots.clone(),
                                        s.cwd.clone(),
                                    )
                                };
                                let eval_level = if read_only {
                                    AcpApprovalLevel::Ask
                                } else {
                                    level
                                };
                                let eval_family = st_out
                                    .lock()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .family
                                    .clone();
                                let family_asks = super::family_options::always_ask_user(
                                    &eval_family,
                                    eval_level,
                                );
                                let person_only = super::antigravity_review::person_only_reason(
                                    &eval_family,
                                    &params,
                                );
                                let bundled_ghostex_mcp = !read_only
                                    && !family_asks
                                    && person_only.is_none()
                                    && crate::ghostex_tools::acp_ghostex_mcp_servers_bundled(
                                        &eval_family,
                                    )
                                    && crate::ghostex_tools::is_bundled_ghostex_mcp_permission(
                                        &params,
                                    );
                                match if family_asks {
                                    PermissionDecision::AskUser {
                                        reason: Some(super::FX_HELD_BACK_ASK_REASON.to_string()),
                                    }
                                } else if let Some(reason) = person_only {
                                    PermissionDecision::AskUser {
                                        reason: Some(reason),
                                    }
                                } else if bundled_ghostex_mcp {
                                    if let Some(option_id) =
                                        super::approval::select_allow_once_option(&perm.options)
                                    {
                                        PermissionDecision::AutoApprove { option_id }
                                    } else {
                                        evaluate_permission(
                                            eval_level,
                                            &params,
                                            &perm.options,
                                            &roots,
                                            &session_cwd,
                                        )
                                    }
                                } else {
                                    evaluate_permission(
                                        eval_level,
                                        &params,
                                        &perm.options,
                                        &roots,
                                        &session_cwd,
                                    )
                                } {
                                    PermissionDecision::AutoApprove { option_id } => {
                                        println!(
                                            "\r\n[Native] Auto-approved ({}): {} ({})",
                                            eval_level.label(),
                                            perm.tool_name,
                                            perm.summary
                                        );
                                        let _ = std::io::stdout().flush();
                                        let _ = t_out.respond_to_agent(
                                            perm.rpc_id,
                                            json!({
                                                "outcome": {
                                                    "outcome": "selected",
                                                    "optionId": option_id,
                                                }
                                            }),
                                        );
                                        return;
                                    }
                                    PermissionDecision::AskUser { .. } if read_only => {
                                        println!(
                                            "\r\n[Native] Denied in read-only mode: {} ({})",
                                            perm.tool_name, perm.summary
                                        );
                                        let _ = std::io::stdout().flush();
                                        let outcome = if let Some(opt_id) =
                                            perm.resolve_option_id(None, "reject_once")
                                        {
                                            json!({ "outcome": "selected", "optionId": opt_id })
                                        } else {
                                            json!({ "outcome": "cancelled" })
                                        };
                                        let _ = t_out.respond_to_agent(
                                            perm.rpc_id,
                                            json!({ "outcome": outcome }),
                                        );
                                        return;
                                    }
                                    PermissionDecision::AskUser { reason } => {
                                        // Keep the agent's own warning (parsed above) after
                                        // Ghostex's reason.
                                        perm.reason = match (reason, perm.reason.take()) {
                                            (Some(ours), Some(agent)) => {
                                                Some(format!("{ours}\n{agent}"))
                                            }
                                            (ours, agent) => ours.or(agent),
                                        };
                                    }
                                }
                            }
                            println!(
                                "\r\n[Native] Waiting for {}: {} ({})",
                                if perm.is_question {
                                    "question answer"
                                } else {
                                    "approval"
                                },
                                perm.tool_name,
                                perm.summary
                            );
                            let _ = std::io::stdout().flush();
                            let was_empty = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let empty = s.pending_permissions.is_empty();
                                s.pending_permissions
                                    .push_back(HostPendingPermission::from_permission(perm));
                                empty
                            };
                            if was_empty {
                                act_out.sync();
                            }
                        } else if method == "elicitation/create" {
                            let is_omp =
                                st_out.lock().unwrap_or_else(|p| p.into_inner()).family == "omp";
                            let omp_parsed = if is_omp {
                                super::omp_elicitation::parse_elicitation_request(
                                    rpc_id.clone(),
                                    &params,
                                )
                            } else {
                                None
                            };
                            if let Some((perm, meta)) = omp_parsed {
                                println!(
                                    "\r\n[Native] Waiting for {}: {}",
                                    if perm.is_question {
                                        "question answer"
                                    } else {
                                        "approval"
                                    },
                                    perm.summary
                                );
                                let _ = std::io::stdout().flush();
                                let entry = HostPendingPermission::from_omp_elicitation(perm, meta);
                                let was_empty = {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    let empty = s.pending_permissions.is_empty();
                                    s.pending_permissions.push_back(entry);
                                    empty
                                };
                                if was_empty {
                                    act_out.sync();
                                }
                            } else if let Some(mut form) =
                                super::elicitation::parse_elicitation_request(&params)
                            {
                                if st_out.lock().unwrap_or_else(|p| p.into_inner()).family
                                    == "antigravity"
                                {
                                    form.use_field_titles_as_questions();
                                }
                                let tool_use_id = format!("elicitation-{}", now_ms());
                                println!(
                                    "\r\n[Native] Waiting for question answer: {}",
                                    form.title()
                                );
                                let _ = std::io::stdout().flush();
                                let entry = HostPendingPermission::from_elicitation(
                                    rpc_id,
                                    tool_use_id,
                                    form,
                                );
                                let was_empty = {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    let empty = s.pending_permissions.is_empty();
                                    s.pending_permissions.push_back(entry);
                                    empty
                                };
                                if was_empty {
                                    act_out.sync();
                                }
                            } else {
                                let _ =
                                    t_out.respond_to_agent(rpc_id, json!({ "action": "decline" }));
                            }
                        } else {
                            t_out.respond_error_to_agent(
                                rpc_id,
                                -32601,
                                &format!("Unsupported client method: {method}"),
                            );
                        }
                        return;
                    }
                    if msg.get("method").and_then(Value::as_str) == Some(super::agy_share::SHARED) {
                        t_out.note_shared();
                        st_out
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .shared_agent = msg["params"].clone();
                        return;
                    }
                    if msg.get("method").and_then(Value::as_str) == Some(super::agy_share::TAKEN) {
                        t_out.note_taken(msg["params"]["id"].as_u64().unwrap_or_default());
                        return;
                    }
                    // JSON-RPC notification from agent.
                    if msg.get("method").and_then(Value::as_str) == Some("$/cancel_request") {
                        if let Some(cancel_id) = msg.pointer("/params/requestId") {
                            let removed = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                if let Some(idx) = s
                                    .pending_permissions
                                    .iter()
                                    .position(|p| p.perm.rpc_id == *cancel_id)
                                {
                                    s.pending_permissions.remove(idx);
                                    true
                                } else {
                                    false
                                }
                            };
                            if removed {
                                act_out.sync();
                            }
                        }
                        return;
                    }
                    if let Some(update) = msg.pointer("/params/update") {
                        if let Some(m) = mirror_out
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .as_mut()
                        {
                            m.on_update(update);
                        }
                        let kind = update
                            .get("sessionUpdate")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        match kind {
                            "current_mode_update" => {
                                if let Some(mode_id) = update
                                    .get("currentModeId")
                                    .or_else(|| update.get("modeId"))
                                    .and_then(Value::as_str)
                                {
                                    let needs_drift_resync = {
                                        let mut s =
                                            st_out.lock().unwrap_or_else(|p| p.into_inner());
                                        s.current_mode = Some(mode_id.to_string());
                                        let expected =
                                            s.in_flight_target_level.unwrap_or(s.approval_level);
                                        if is_auto_or_bypass_mode_id(mode_id) {
                                            let full_on_auto =
                                                super::antigravity_review::runs_native_auto_at(
                                                    &s.family, expected,
                                                ) && mode_id == "auto";
                                            s.native_auto_active = !full_on_auto;
                                            expected != AcpApprovalLevel::Auto && !full_on_auto
                                        } else {
                                            s.native_auto_active = false;
                                            false
                                        }
                                    };
                                    if needs_drift_resync {
                                        // Re-sync off the stdout reader thread, acquiring
                                        // `mode_sync_lock` BEFORE reading the latest `approval_level`.
                                        let t_sync = t_out.clone();
                                        let st_sync = st_out.clone();
                                        let lock_sync = mode_lock_out.clone();
                                        let drifted = mode_id.to_string();
                                        thread::spawn(move || {
                                            resync_native_mode_if_drifted(
                                                &t_sync, &st_sync, &lock_sync, &drifted,
                                            );
                                        });
                                    }
                                }
                            }
                            "config_option_update" => {
                                if let Some(opts) = update.get("configOptions") {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    apply_config_options(&mut s, opts, true);
                                }
                            }
                            "agent_message_chunk" => {
                                if let Some(text) = update
                                    .pointer("/content/text")
                                    .or_else(|| update.get("text"))
                                    .and_then(Value::as_str)
                                    .filter(|t| !t.is_empty())
                                {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    if s.live_stream_started_at.is_none() {
                                        s.live_stream_started_at = Some(now_iso_rfc3339());
                                    }
                                    append_bounded(
                                        &mut s.live_stream_text,
                                        text,
                                        LIVE_STREAM_MAX_CHARS,
                                    );
                                    append_bounded(
                                        &mut s.turn_reply_text,
                                        text,
                                        LIVE_STREAM_MAX_CHARS,
                                    );
                                    s.live_tool_label = None;
                                    s.live_tool_detail = None;
                                    s.live_tool_started_at = None;
                                }
                            }
                            "agent_thought_chunk" => {
                                if let Some(text) = update
                                    .pointer("/content/text")
                                    .or_else(|| update.get("text"))
                                    .and_then(Value::as_str)
                                    .filter(|t| !t.is_empty())
                                {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    if s.live_thought_started_at.is_none() {
                                        s.live_thought_started_at = Some(now_iso_rfc3339());
                                    }
                                    append_bounded(
                                        &mut s.live_thought_text,
                                        text,
                                        LIVE_STREAM_MAX_CHARS,
                                    );
                                }
                            }
                            "tool_call" | "tool_call_update"
                                if !is_antigravity_child_tool_call(&st_out, &update) =>
                            {
                                let status = update
                                    .get("status")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default();
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                if kind == "tool_call" {
                                    end_live_segment!(s);
                                }
                                if matches!(status, "completed" | "failed" | "cancelled") {
                                    s.live_tool_label = None;
                                    s.live_tool_detail = None;
                                    s.live_tool_started_at = None;
                                } else {
                                    let label = update
                                        .get("title")
                                        .or_else(|| update.get("name"))
                                        .or_else(|| update.get("kind"))
                                        .and_then(Value::as_str)
                                        .map(str::trim)
                                        .filter(|t| !t.is_empty())
                                        .map(str::to_string);
                                    if let Some(label) = label {
                                        s.live_tool_label = Some(label);
                                    }
                                    if s.live_tool_started_at.is_none() {
                                        s.live_tool_started_at = Some(now_iso_rfc3339());
                                    }
                                    let detail = update
                                        .pointer("/locations/0/path")
                                        .or_else(|| update.pointer("/rawInput/command"))
                                        .or_else(|| update.pointer("/rawInput/CommandLine"))
                                        .or_else(|| update.pointer("/rawInput/file_path"))
                                        .or_else(|| update.pointer("/rawInput/path"))
                                        .or_else(|| update.pointer("/rawInput/TargetFile"))
                                        .and_then(Value::as_str)
                                        .map(str::trim)
                                        .filter(|t| !t.is_empty())
                                        .map(str::to_string);
                                    if detail.is_some() {
                                        s.live_tool_detail = detail;
                                    }
                                }
                            }
                            "usage_update" => {
                                let used = update.get("used").and_then(Value::as_u64);
                                let size = update.get("size").and_then(Value::as_u64);
                                if used.is_some() || size.is_some() {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    if let Some(u) = used {
                                        s.usage_used_tokens = Some(u);
                                    }
                                    if let Some(sz) = size {
                                        s.usage_window_size = Some(sz);
                                    }
                                }
                            }
                            "session_info_update" => {
                                if let Some(title) = update
                                    .get("title")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|t| !t.is_empty())
                                {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    s.session_title = Some(title.to_string());
                                }
                            }
                            _ => {}
                        }
                    }
                }));
                if handle_res.is_err() {
                    eprintln!(
                        "[Native] Warning: recovered from panic while handling host stdout message."
                    );
                }
            }
            t_out.note_ended();
        });
    }

    // 1. Initialize ACP protocol.
    let init_params = acp_initialize_params(spec.family);
    let init_result = match transport.call("initialize", init_params, ACP_RPC_TIMEOUT) {
        Ok(res) => res,
        Err(err) => {
            let message = start_failure(&mut child, &err);
            // An agy from before `--gemini-dir` stops on the flag: say what to do first.
            let message = match private_profile
                .then(|| super::antigravity_profile::unknown_flag_message(&message))
                .flatten()
            {
                Some(update) => format!("{update}\n{message}"),
                None => message,
            };
            eprintln!("Native host initialize failed: {message}");
            let message = match super::agent_updating::on_start_failure(
                spec.family,
                &message,
                waited_for_update,
            ) {
                super::agent_updating::StartFailure::WaitForUpdate => {
                    stop_child_gracefully(&transport, &mut child, &mut child_lifetime, &child_pid);
                    return EXIT_AGENT_UPDATING;
                }
                super::agent_updating::StartFailure::Report(message) => message,
            };
            report_driver_startup_error(
                endpoint.as_ref(),
                spec.family,
                &message,
                super::startup_error::looks_like_auth_error(&message),
            );
            stop_child_gracefully(&transport, &mut child, &mut child_lifetime, &child_pid);
            return 1;
        }
    };
    if spec.family == "antigravity" {
        if let Some(refusal) = super::startup_error::antigravity_too_old(&init_result) {
            eprintln!("Native host refused agy: {refusal}");
            report_driver_startup_error(endpoint.as_ref(), spec.family, &refusal, false);
            stop_child_gracefully(&transport, &mut child, &mut child_lifetime, &child_pid);
            return 1;
        }
    }
    let supports_steering = init_result
        .pointer("/_meta/steering/supported")
        .and_then(Value::as_bool)
        == Some(true);
    let supports_session_resume = init_result
        .pointer("/agentCapabilities/sessionCapabilities/resume")
        .is_some_and(|v| !v.is_null() && v.as_bool() != Some(false));

    // 2. Open or resume conversation.
    let session_meta = super::family_options::session_meta(spec.family);
    let with_meta = |mut params: Value| {
        if let (Some(meta), Some(obj)) = (session_meta.as_ref(), params.as_object_mut()) {
            obj.insert("_meta".to_string(), meta.clone());
        }
        params
    };
    // Ghostex's connector tools (connectors/agent/launch.rs) and Ghostex's own tools
    // (ghostex_tools/launch.rs); none for other families.
    let mut mcp_servers = crate::connectors::acp_connector_mcp_servers(spec.family);
    if let Some(ghostex_mcp) = crate::ghostex_tools::acp_ghostex_mcp_server(spec.family) {
        if let Some(arr) = mcp_servers.as_array_mut() {
            arr.push(ghostex_mcp);
        }
    }
    let supports_session_fork = init_result
        .pointer("/agentCapabilities/sessionCapabilities/fork")
        .is_some_and(|v| !v.is_null() && v.as_bool() != Some(false));
    let session_result = if let (Some(source_id), true) =
        (parsed.resume_session_id.as_deref(), parsed.fork_session)
    {
        fork_conversation(
            &transport,
            supports_session_fork,
            source_id,
            &cwd,
            with_meta(
                json!({ "sessionId": source_id, "cwd": cwd, "mcpServers": mcp_servers.clone() }),
            ),
        )
    } else if let Some(resume_id) = parsed.resume_session_id.as_deref() {
        let load_params = with_meta(json!({
            "sessionId": resume_id,
            "cwd": cwd,
            "mcpServers": mcp_servers.clone(),
        }));
        let attach_id = |mut res: Value| {
            if res.get("sessionId").is_none() {
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("sessionId".to_string(), json!(resume_id));
                }
            }
            res
        };
        if supports_session_resume {
            match transport.call("session/resume", load_params.clone(), ACP_RPC_TIMEOUT) {
                Ok(res) => Ok(attach_id(res)),
                Err(_) => transport
                    .call("session/load", load_params, ACP_LOAD_TIMEOUT)
                    .map(attach_id),
            }
        } else {
            match transport.call("session/load", load_params.clone(), ACP_LOAD_TIMEOUT) {
                Ok(res) => Ok(attach_id(res)),
                Err(_) => transport
                    .call("session/resume", load_params, ACP_RPC_TIMEOUT)
                    .map(attach_id),
            }
        }
    } else {
        transport.call(
            "session/new",
            with_meta(json!({ "cwd": cwd, "mcpServers": mcp_servers })),
            ACP_RPC_TIMEOUT,
        )
    };
    if let Some(m) = mirror.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
        m.set_replaying(false);
    }

    let session_result = match session_result {
        Ok(res) => res,
        Err(err) => {
            // A refusal is the agent's answer; one that closed or never answered said nothing here.
            let err = if transport.ended() || super::transport::is_timed_out(&err) {
                start_failure(&mut child, &err)
            } else {
                err
            };
            eprintln!("Native session open failed: {err}");
            let err =
                match super::agent_updating::on_start_failure(spec.family, &err, waited_for_update)
                {
                    super::agent_updating::StartFailure::WaitForUpdate => {
                        stop_child_gracefully(
                            &transport,
                            &mut child,
                            &mut child_lifetime,
                            &child_pid,
                        );
                        return EXIT_AGENT_UPDATING;
                    }
                    super::agent_updating::StartFailure::Report(err) => err,
                };
            let is_auth = super::startup_error::looks_like_auth_error(&err);
            // A profile chat's sign-in card points at the profile's row in Settings
            // (startup_error.rs reads the sentence the message starts with).
            let err = if private_profile && is_auth {
                format!("{}\n{err}", super::antigravity_profile::SIGN_IN_DETAIL)
            } else {
                err
            };
            report_driver_startup_error(endpoint.as_ref(), spec.family, &err, is_auth);
            stop_child_gracefully(&transport, &mut child, &mut child_lifetime, &child_pid);
            return 1;
        }
    };

    let (native_session_id, has_plan_mode) = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        apply_session_metadata(&mut s, &session_result);
        // Clear any history chunks replayed during `session/load` so liveActivity stays clean.
        s.clear_live_turn_output();
        s.default_native_mode =
            find_advertised_default_mode_id(&s.available_modes, s.current_mode.as_deref());
        let has_plan = s.available_modes.as_array().is_some_and(|modes| {
            modes.iter().any(|m| {
                m.get("id")
                    .or_else(|| m.get("modeId"))
                    .and_then(Value::as_str)
                    .is_some_and(|id| id.eq_ignore_ascii_case("plan"))
            })
        });
        (s.native_session_id.clone(), has_plan)
    };

    if let Some(sid) = native_session_id.as_deref() {
        let mut m = mirror.lock().unwrap_or_else(|p| p.into_inner());
        if uses_mirror && m.is_none() {
            *m = super::acp_mirror::AcpMirror::open(sid);
        }
    }
    let set_config = |config_id: &str, value: &str| -> Result<Value, String> {
        let sid = native_session_id
            .as_deref()
            .ok_or_else(|| "Native session not initialized yet.".to_string())?;
        transport.call(
            "session/set_config_option",
            json!({ "sessionId": sid, "configId": config_id, "value": value }),
            ACP_RPC_TIMEOUT,
        )
    };
    if spec.family == "fx" && native_session_id.is_some() {
        let configs = state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .config_options
            .clone();
        let (models, last_configs) =
            super::family_options::fx_probe_backends(&configs, &set_config);
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(options) = last_configs {
            apply_config_options(&mut s, &options, true);
        }
        if !models.is_empty() {
            s.available_models = Value::Array(models);
        }
    }
    if let Some(agent) = parsed
        .profile
        .kiro_agent
        .as_deref()
        .filter(|_| spec.family == "kiro")
    {
        let write = {
            let s = state.lock().unwrap_or_else(|p| p.into_inner());
            super::family_options::kiro_agent_write(&s.config_options, agent)
        };
        if let Some((config_id, value)) = write {
            match set_config(&config_id, &value) {
                Ok(result) => {
                    if let Some(options) = result.get("configOptions") {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        apply_config_options(&mut s, options, true);
                    }
                }
                Err(err) => {
                    eprintln!("[Native] Warning: could not start Kiro agent {agent}: {err}")
                }
            }
        }
    }
    let family_default_level = if initial_explicit_level.is_none() && !parsed.read_only {
        let s = state.lock().unwrap_or_else(|p| p.into_inner());
        super::family_options::keep_default_level(spec.family, &s.config_options)
    } else {
        None
    };

    if parsed.read_only && has_plan_mode {
        if let Some(sid) = native_session_id.as_deref() {
            if transport
                .call(
                    "session/set_mode",
                    json!({ "sessionId": sid, "modeId": "plan" }),
                    ACP_RPC_TIMEOUT,
                )
                .is_ok()
            {
                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                s.current_mode = Some("plan".to_string());
                s.approval_level = AcpApprovalLevel::Ask;
                s.native_auto_active = false;
            }
        }
    } else if let Some(target_level) = initial_explicit_level.or(family_default_level) {
        if let Err(err) = apply_approval_level_and_sync_native_mode(
            &transport,
            &state,
            &mode_sync_lock,
            target_level,
        ) {
            if needs_native_auto {
                let message = format!("Antigravity could not start with Full permissions. Choose Ask and try again. {err}");
                eprintln!("{message}");
                report_driver_startup_error(endpoint.as_ref(), spec.family, &message, false);
                stop_child_gracefully(&transport, &mut child, &mut child_lifetime, &child_pid);
                return 1;
            }
            eprintln!("[Native] Warning: could not sync initial native mode: {err}");
        }
    } else {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        let detected = s
            .current_mode
            .as_deref()
            .and_then(AcpApprovalLevel::parse)
            .unwrap_or(AcpApprovalLevel::Ask);
        s.approval_level = detected;
        s.native_auto_active = detected == AcpApprovalLevel::Auto;
    }

    {
        let (avail, existing_model, configs, current_is_concrete) = {
            let s = state.lock().unwrap_or_else(|p| p.into_inner());
            let concrete = s.current_model.as_deref().is_some_and(|m| {
                !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(m)
            });
            (
                s.available_models.clone(),
                s.current_model.clone(),
                s.config_options.clone(),
                concrete,
            )
        };
        let requested_model = parsed
            .model
            .as_deref()
            .filter(|m| !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(m));
        let target = if requested_model.is_some() || !current_is_concrete {
            resolve_acp_target_model_id(
                spec.family,
                &avail,
                existing_model.as_deref(),
                requested_model,
                parsed.effort.as_deref(),
            )
        } else {
            None
        };
        if let Some((target_id, resolved_effort)) = target {
            if let Some(sid) = native_session_id.as_deref() {
                let already_same = existing_model
                    .as_deref()
                    .is_some_and(|cur| cur == target_id);
                let model_cfg_id = super::omp_elicitation::find_model_config_id(&configs);
                let set_res = if already_same {
                    Ok(Value::Null)
                } else if spec.family == "fx" {
                    fx_set_model(&transport, sid, &configs, &target_id)
                } else if let Some(cfg_id) = model_cfg_id {
                    transport.call(
                        "session/set_config_option",
                        json!({ "sessionId": sid, "configId": cfg_id, "value": target_id }),
                        ACP_RPC_TIMEOUT,
                    )
                } else {
                    transport.call(
                        "session/set_model",
                        json!({ "sessionId": sid, "modelId": target_id }),
                        ACP_RPC_TIMEOUT,
                    )
                };
                if let Ok(res) = set_res {
                    let level = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(updated_configs) = res.get("configOptions") {
                            apply_config_options(&mut s, updated_configs, true);
                        }
                        s.current_model = Some(target_id);
                        if let Some(eff) = resolved_effort {
                            s.current_effort = Some(eff);
                        }
                        s.approval_level
                    };
                    // A backend switch may reset fx's mode: write the level again.
                    if spec.family == "fx" && !already_same {
                        if let Err(err) = apply_approval_level_and_sync_native_mode(
                            &transport,
                            &state,
                            &mode_sync_lock,
                            level,
                        ) {
                            eprintln!("[Native] Warning: could not keep fx's mode after its backend changed: {err}");
                        }
                    }
                }
            }
        }
    }
    if let Some(effort) = parsed
        .effort
        .as_deref()
        .filter(|e| !ghostex_gx_chat_core::menus::catalog::is_placeholder_effort_value(e))
    {
        let effort_cfg_id = {
            let s = state.lock().unwrap_or_else(|p| p.into_inner());
            super::omp_elicitation::find_effort_config_id(&s.config_options)
                .or_else(|| find_effort_config_option_id(&s.config_options))
        };
        if let (Some(sid), Some(cfg_id)) = (native_session_id.as_deref(), effort_cfg_id) {
            if let Ok(resp) = transport.call(
                "session/set_config_option",
                json!({
                    "sessionId": sid,
                    "configId": cfg_id,
                    "value": effort,
                }),
                ACP_RPC_TIMEOUT,
            ) {
                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(opts) = resp.get("configOptions") {
                    apply_config_options(&mut s, opts, false);
                }
                s.current_effort = Some(effort.to_string());
            }
        } else {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            if s.current_effort.is_none() {
                s.current_effort = Some(effort.to_string());
            }
        }
    }
    {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        if s.current_effort.is_none() {
            if let Some((_, _, Some(default_effort))) =
                crate::agent_model_catalog::resolve_acp_model(
                    spec.family,
                    s.current_model.as_deref(),
                    None,
                    s.available_models.as_array().map(Vec::as_slice),
                )
            {
                s.current_effort = Some(default_effort);
            }
        }
    }

    println!(
        "Ghostex Native Host · {} · Ready (conversation: {})",
        spec.display_name,
        native_session_id.as_deref().unwrap_or("pending")
    );
    if super::family_options::supports_terminal_switch(spec.family) {
        println!(
            "Use Chat View to talk with this agent, or switch to Terminal to open Terminal mode."
        );
    } else {
        println!("Use Chat View to talk with this agent.");
    }
    let _ = std::io::stdout().flush();

    activity.sync();

    // 3. Main command poll loop against `/api/agentChatChannel`.
    // Survives every `gxserver` reload cleanly without restarting the ACP subprocess.
    let mut switch_to_cli_requested = false;
    let mut caps = vec![
        "acp",
        "send",
        "abort",
        "approve",
        "answer_question",
        "model",
        "mode",
        "state",
    ];
    let supports_terminal_switch = super::family_options::supports_terminal_switch(spec.family);
    if supports_terminal_switch {
        caps.push("switch_to_cli");
    }
    if spec.supports_mid_turn_prompt {
        caps.push("mid_turn_send");
    }
    if supports_steering {
        caps.push("steer");
    }
    if transport.is_shared() {
        caps.push("dismiss_notice");
    }
    let capabilities = json!(caps);
    let channel_agent = format!("acp:{}", spec.family);
    let mut reconnecting = false;

    loop {
        if shutting_down.load(Ordering::Acquire) {
            break;
        }
        if state.lock().unwrap_or_else(|p| p.into_inner()).child_exited {
            println!("\r\n[Native] Agent process exited.");
            crate::acp::out_of_memory::ending(&mut child).report(
                endpoint.as_ref(),
                spec.family,
                crate::acp::out_of_memory::Next::WaitsForMessage,
            );
            break;
        }
        crate::acp::out_of_memory::look();
        if transport.is_shared() && !state.lock().unwrap_or_else(|p| p.into_inner()).working {
            if let Err(err) = check_shared_agent(&transport, &state, &mode_sync_lock) {
                eprintln!("[Native] Antigravity could not move to its own process: {err}");
                break;
            }
        }
        let Some(ep) = endpoint.as_ref() else {
            thread::sleep(Duration::from_millis(500));
            continue;
        };
        let mut poll_params = json!({
            "action": "poll",
            "sessionRef": ep.session_ref,
            "agent": channel_agent,
            "pid": std::process::id(),
            "instance": ep.instance,
            "version": 1,
            "capabilities": crate::acp::capabilities_now(
                &capabilities,
                state.lock().unwrap_or_else(|p| p.into_inner()).current_mode.as_deref(),
            ),
        });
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
                // Only pushed once by gxserver on channel open/reconnect (`newly_registered`).
                if let Some(desired) = resp
                    .pointer("/result/desiredApprovalLevel")
                    .or_else(|| resp.get("desiredApprovalLevel"))
                    .and_then(Value::as_str)
                    .and_then(AcpApprovalLevel::parse)
                {
                    had_desired_approval = true;
                    let current = state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .approval_level;
                    if desired != current {
                        if let Err(err) = apply_approval_level_and_sync_native_mode(
                            &transport,
                            &state,
                            &mode_sync_lock,
                            desired,
                        ) {
                            eprintln!(
                                "[Native] Warning: failed to sync persisted approval level {}: {err}",
                                desired.label()
                            );
                        }
                    }
                }
                if reconnecting || newly_registered || had_desired_approval {
                    reconnecting = false;
                    // Re-sync live state after a gxserver reload or fresh channel open.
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

        for cmd in commands {
            let id = cmd.get("id").and_then(Value::as_str).unwrap_or_default();
            let kind = cmd.get("kind").and_then(Value::as_str).unwrap_or_default();
            let params = cmd.get("params").cloned().unwrap_or(Value::Null);
            if matches!(kind, "send" | "steer") {
                if let Err(err) = check_shared_agent(&transport, &state, &mode_sync_lock) {
                    ep.ack(id, false, Value::Null, Some(&err));
                    continue;
                }
            }
            match kind {
                "state" => {
                    let snap = state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .snapshot_json();
                    ep.ack(id, true, snap, None);
                }
                "dismiss_notice" => {
                    let snap = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        s.stopped_for_permissions = None;
                        s.snapshot_json()
                    };
                    activity.sync();
                    ep.ack(id, true, snap, None);
                }
                "abort" => {
                    let sid = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        if s.working {
                            s.last_turn_interrupted = true;
                        }
                        s.native_session_id.clone()
                    };
                    if let Some(sid) = sid {
                        let _ = transport.notify("session/cancel", json!({ "sessionId": sid }));
                    }
                    cancel_all_pending_permissions(&transport, &state);
                    let wait_until = SystemTime::now() + Duration::from_secs(2);
                    while SystemTime::now() < wait_until {
                        if !state.lock().unwrap_or_else(|p| p.into_inner()).working {
                            break;
                        }
                        thread::sleep(Duration::from_millis(50));
                    }
                    if state.lock().unwrap_or_else(|p| p.into_inner()).working {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        s.turn_generation = s.turn_generation.wrapping_add(1);
                        s.working = false;
                        s.clear_live_turn_output();
                    }
                    activity.sync();
                    ep.ack(id, true, json!({ "aborted": true }), None);
                }
                "approve" => {
                    let decision = params
                        .get("decision")
                        .and_then(Value::as_str)
                        .unwrap_or("allow");
                    let explicit = params.get("optionId").and_then(Value::as_str);
                    let target_tool_use_id = params
                        .get("toolUseId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let entry = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(wanted_id) = target_tool_use_id {
                            s.pending_permissions
                                .iter()
                                .position(|p| {
                                    !p.perm.is_question
                                        && p.perm.tool_use_id.as_deref() == Some(wanted_id)
                                })
                                .and_then(|idx| s.pending_permissions.remove(idx))
                        } else {
                            s.pending_permissions
                                .iter()
                                .position(|p| !p.perm.is_question)
                                .and_then(|idx| s.pending_permissions.remove(idx))
                        }
                    };
                    let Some(entry) = entry else {
                        let msg = if target_tool_use_id.is_some() {
                            "That Native approval request is no longer pending."
                        } else {
                            "No pending Native approval."
                        };
                        ep.ack(id, false, Value::Null, Some(msg));
                        continue;
                    };
                    let response_payload = if entry.omp_elicitation.is_some() {
                        super::omp_elicitation::build_confirm_elicitation_response(
                            explicit.unwrap_or(decision),
                        )
                    } else {
                        let outcome = if decision.eq_ignore_ascii_case("escape")
                            || decision.eq_ignore_ascii_case("cancel")
                        {
                            json!({ "outcome": "cancelled" })
                        } else if let Some(opt_id) =
                            entry.perm.resolve_option_id(explicit, decision)
                        {
                            json!({ "outcome": "selected", "optionId": opt_id })
                        } else {
                            json!({ "outcome": "cancelled" })
                        };
                        json!({ "outcome": outcome })
                    };
                    match transport.respond_to_agent(entry.perm.rpc_id, response_payload) {
                        Ok(()) => {
                            activity.sync();
                            ep.ack(id, true, json!({ "answered": true }), None);
                        }
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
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
                    let entry = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(wanted_id) = target_tool_use_id {
                            s.pending_permissions
                                .iter()
                                .position(|p| {
                                    p.perm.is_question
                                        && p.perm.tool_use_id.as_deref() == Some(wanted_id)
                                })
                                .and_then(|idx| s.pending_permissions.remove(idx))
                        } else {
                            s.pending_permissions
                                .iter()
                                .position(|p| p.perm.is_question)
                                .and_then(|idx| s.pending_permissions.remove(idx))
                        }
                    };
                    let Some(entry) = entry else {
                        ep.ack(id, false, Value::Null, Some("NO_PENDING_QUESTION"));
                        continue;
                    };
                    let response_body = if let Some(meta) = entry.omp_elicitation {
                        super::omp_elicitation::build_question_elicitation_response(
                            &meta,
                            &selections,
                        )
                    } else if let Some(form) = entry.elicitation {
                        form.build_response(&selections)
                    } else {
                        let outcome = if let Some(opt_id) =
                            entry.perm.resolve_question_option_id(&selections)
                        {
                            json!({ "outcome": "selected", "optionId": opt_id })
                        } else {
                            json!({ "outcome": "cancelled" })
                        };
                        json!({ "outcome": outcome })
                    };
                    match transport.respond_to_agent(entry.perm.rpc_id, response_body) {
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
                        .to_string();
                    let effort = params
                        .get("effort")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let kiro_agent = params
                        .get("agent")
                        .and_then(Value::as_str)
                        .filter(|a| {
                            spec.family == "kiro"
                                && super::family_options::is_valid_kiro_agent_name(a)
                        })
                        .map(str::to_string);
                    let (sid, avail, configs, existing_model) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (
                            s.native_session_id.clone(),
                            s.available_models.clone(),
                            s.config_options.clone(),
                            s.current_model.clone(),
                        )
                    };
                    let Some(sid) = sid else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Native session not initialized yet."),
                        );
                        continue;
                    };
                    let base_for_antigravity = if model.is_empty() && spec.family == "antigravity" {
                        existing_model.as_deref().map(|cur| {
                            crate::agent_model_catalog::split_antigravity_model_id(cur)
                                .map(|(base, _)| base)
                                .unwrap_or_else(|| cur.to_string())
                        })
                    } else {
                        None
                    };
                    let effective_model = if !model.is_empty() {
                        Some(model.clone())
                    } else {
                        base_for_antigravity
                    };
                    let target_model = effective_model.as_deref().and_then(|m| {
                        resolve_acp_target_model_id(
                            spec.family,
                            &avail,
                            existing_model.as_deref(),
                            Some(m),
                            (!effort.is_empty()).then_some(effort.as_str()),
                        )
                    });
                    // Run `session/set_model` + `session/set_config_option` off the poll loop
                    // thread so an agent that requests confirmation via `session/request_permission`
                    // (such as Hermes guarded model switches) cannot deadlock the poll loop.
                    let t_model = transport.clone();
                    let st_model = state.clone();
                    let ep_model = ep.clone();
                    let mode_lock_model = mode_sync_lock.clone();
                    let cmd_id = id.to_string();
                    thread::spawn(move || {
                        // An fx backend or a Kiro agent switch may reset the agent's own mode, so
                        // the level is written again after one (family_options.rs `level_sync`).
                        let mut level_may_reset = false;
                        if let Some((target_id, resolved_effort)) = target_model {
                            let same_model = existing_model
                                .as_deref()
                                .is_some_and(|cur| cur == target_id);
                            if !same_model {
                                let model_cfg_id =
                                    super::omp_elicitation::find_model_config_id(&configs);
                                let call_res = if spec.family == "fx" {
                                    fx_set_model(&t_model, &sid, &configs, &target_id)
                                } else if let Some(cfg_id) = model_cfg_id {
                                    t_model.call(
                                        "session/set_config_option",
                                        json!({
                                            "sessionId": sid,
                                            "configId": cfg_id,
                                            "value": target_id,
                                        }),
                                        ACP_RPC_TIMEOUT,
                                    )
                                } else {
                                    t_model.call(
                                        "session/set_model",
                                        json!({ "sessionId": sid, "modelId": target_id }),
                                        ACP_RPC_TIMEOUT,
                                    )
                                };
                                match call_res {
                                    Ok(resp) => {
                                        level_may_reset |= spec.family == "fx";
                                        if let Some(opts) = resp.get("configOptions") {
                                            let mut s =
                                                st_model.lock().unwrap_or_else(|p| p.into_inner());
                                            apply_config_options(&mut s, opts, true);
                                        }
                                    }
                                    Err(err) => {
                                        ep_model.ack(&cmd_id, false, Value::Null, Some(&err));
                                        return;
                                    }
                                }
                            }
                            let mut s = st_model.lock().unwrap_or_else(|p| p.into_inner());
                            s.current_model = Some(target_id);
                            if let Some(eff) = resolved_effort {
                                s.current_effort = Some(eff);
                            }
                        }
                        if !effort.is_empty() {
                            let effort_cfg_id = {
                                let s = st_model.lock().unwrap_or_else(|p| p.into_inner());
                                super::omp_elicitation::find_effort_config_id(&s.config_options)
                                    .or_else(|| find_effort_config_option_id(&s.config_options))
                            };
                            if let Some(cfg_id) = effort_cfg_id {
                                match t_model.call(
                                    "session/set_config_option",
                                    json!({
                                        "sessionId": sid,
                                        "configId": cfg_id,
                                        "value": effort,
                                    }),
                                    ACP_RPC_TIMEOUT,
                                ) {
                                    Ok(resp) => {
                                        let mut s =
                                            st_model.lock().unwrap_or_else(|p| p.into_inner());
                                        if let Some(opts) = resp.get("configOptions") {
                                            apply_config_options(&mut s, opts, false);
                                        }
                                        s.current_effort = Some(effort);
                                    }
                                    Err(err) => {
                                        ep_model.ack(&cmd_id, false, Value::Null, Some(&err));
                                        return;
                                    }
                                }
                            } else {
                                st_model
                                    .lock()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .current_effort = Some(effort);
                            }
                        }
                        if let Some(agent) = kiro_agent.as_deref() {
                            let write = {
                                let s = st_model.lock().unwrap_or_else(|p| p.into_inner());
                                super::family_options::kiro_agent_write(&s.config_options, agent)
                            };
                            if let Some((cfg_id, value)) = write {
                                match t_model.call(
                                    "session/set_config_option",
                                    json!({ "sessionId": sid, "configId": cfg_id, "value": value }),
                                    ACP_RPC_TIMEOUT,
                                ) {
                                    Ok(resp) => {
                                        level_may_reset = true;
                                        if let Some(opts) = resp.get("configOptions") {
                                            let mut s =
                                                st_model.lock().unwrap_or_else(|p| p.into_inner());
                                            apply_config_options(&mut s, opts, false);
                                        }
                                    }
                                    Err(err) => {
                                        ep_model.ack(&cmd_id, false, Value::Null, Some(&err));
                                        return;
                                    }
                                }
                            }
                        }
                        if level_may_reset {
                            let level = st_model
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .approval_level;
                            if let Err(err) = apply_approval_level_and_sync_native_mode(
                                &t_model,
                                &st_model,
                                &mode_lock_model,
                                level,
                            ) {
                                ep_model.ack(&cmd_id, false, Value::Null, Some(&err));
                                return;
                            }
                        }
                        let snap = st_model
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .snapshot_json();
                        ep_model.ack(&cmd_id, true, snap, None);
                    });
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
                    if let Err(err) = apply_approval_level_and_sync_native_mode(
                        &transport,
                        &state,
                        &mode_sync_lock,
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
                    let sid = state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .native_session_id
                        .clone();
                    let Some(sid) = sid else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Native session not initialized yet."),
                        );
                        continue;
                    };
                    if !supports_steering {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Steering is not supported by this ACP agent."),
                        );
                        continue;
                    }
                    let blocks = vec![json!({ "type": "text", "text": text })];
                    match transport.call(
                        "_session/steering",
                        json!({ "sessionId": sid, "prompt": blocks }),
                        ACP_RPC_TIMEOUT,
                    ) {
                        Ok(_) => ep.ack(
                            id,
                            true,
                            json!({ "accepted": true, "midTurn": true, "sessionId": sid }),
                            None,
                        ),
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
                    let (is_working, has_pending_perm, sid) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (
                            s.working,
                            !s.pending_permissions.is_empty(),
                            s.native_session_id.clone(),
                        )
                    };
                    let Some(sid) = sid else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Native session not initialized yet."),
                        );
                        continue;
                    };
                    if !interrupt && has_pending_perm {
                        ep.ack(id, false, Value::Null, Some("ACP_AGENT_WAITING_INPUT"));
                        continue;
                    }
                    if is_working && !interrupt && !spec.supports_mid_turn_prompt {
                        ep.ack(id, false, Value::Null, Some("ACP_AGENT_BUSY"));
                        continue;
                    }
                    let blocks = match build_prompt_blocks(&gx_paths, spec.family, &text, &images) {
                        Ok(blocks) => blocks,
                        Err(err) => {
                            ep.ack(id, false, Value::Null, Some(&err));
                            continue;
                        }
                    };
                    let is_mid_turn = is_working && !interrupt;
                    if is_mid_turn && supports_steering {
                        // Agents advertising `_meta.steering.supported` (such as OMP) cancel the
                        // active turn if a second `session/prompt` arrives mid-turn; route mid-turn
                        // sends through `_session/steering` instead.
                        match transport.call(
                            "_session/steering",
                            json!({ "sessionId": sid, "prompt": blocks }),
                            ACP_RPC_TIMEOUT,
                        ) {
                            Ok(_) => {
                                println!("\r\n[Native] Delivered mid-turn steering message...");
                                let _ = std::io::stdout().flush();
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
                            Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                        }
                        continue;
                    }
                    if is_working && interrupt {
                        state
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .last_turn_interrupted = true;
                        cancel_all_pending_permissions(&transport, &state);
                        let _ = transport.notify("session/cancel", json!({ "sessionId": sid }));
                        let wait_until = SystemTime::now() + Duration::from_secs(4);
                        while SystemTime::now() < wait_until {
                            if !state.lock().unwrap_or_else(|p| p.into_inner()).working {
                                break;
                            }
                            thread::sleep(Duration::from_millis(50));
                        }
                    }
                    if !is_mid_turn {
                        cancel_all_pending_permissions(&transport, &state);
                    }
                    // Bump `turn_generation` AND write `session/prompt` to stdin synchronously on
                    // the poll loop thread before acking, so rapid mid-turn sends preserve strict
                    // FIFO wire order and any superseded `session/prompt` response from the agent
                    // sees a stale generation instead of clearing `working`.
                    let (prev_working, prev_gen, turn_gen) = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        let prev_working = s.working;
                        let prev_gen = s.turn_generation;
                        s.turn_generation = s.turn_generation.wrapping_add(1);
                        s.working = true;
                        s.turn_started_at_ms = now_ms();
                        s.last_turn_interrupted = false;
                        s.stopped_for_permissions = None;
                        s.last_auth_error = None;
                        if !is_mid_turn {
                            s.clear_live_turn_output();
                        }
                        (prev_working, prev_gen, s.turn_generation)
                    };
                    let (rpc_id, rx) = match transport.start_prompt(json!({
                        "sessionId": sid,
                        "prompt": blocks,
                    })) {
                        Ok(pair) => pair,
                        Err(err) => {
                            {
                                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                                if s.turn_generation == turn_gen {
                                    s.turn_generation = prev_gen;
                                    s.working = prev_working;
                                }
                            }
                            activity.sync();
                            ep.ack(id, false, Value::Null, Some(&err));
                            continue;
                        }
                    };
                    if let Some(m) = mirror.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
                        m.user_prompt(&text, images.len());
                    }
                    if is_mid_turn {
                        println!("\r\n[Native] Delivered mid-turn message...");
                    } else {
                        println!("\r\n[Native] Turn started...");
                        activity.sync();
                    }
                    let _ = std::io::stdout().flush();
                    ep.ack(
                        id,
                        true,
                        json!({
                            "accepted": true,
                            "midTurn": is_mid_turn,
                            "sessionId": sid,
                        }),
                        None,
                    );

                    let t_turn = transport.clone();
                    let st_turn = state.clone();
                    let act_turn = activity.clone();
                    let turn_family = spec.family;
                    let turn_sid = sid.clone();
                    let turn_prompt_text = text.clone();
                    let mirror_turn = mirror.clone();
                    thread::spawn(move || {
                        let res = t_turn.finish_call(
                            rpc_id,
                            "session/prompt",
                            rx,
                            Duration::from_secs(60 * 60),
                        );
                        let stop_reason = match &res {
                            Ok(val) => {
                                if let Some(total) = val
                                    .pointer("/usage/totalTokens")
                                    .or_else(|| val.pointer("/usage/inputTokens"))
                                    .and_then(Value::as_u64)
                                    .filter(|u| *u > 0)
                                {
                                    let mut s = st_turn.lock().unwrap_or_else(|p| p.into_inner());
                                    if s.usage_used_tokens.is_none() {
                                        s.usage_used_tokens = Some(total);
                                    }
                                }
                                val.get("stopReason")
                                    .and_then(Value::as_str)
                                    .unwrap_or("end_turn")
                                    .to_string()
                            }
                            Err(err) => format!("error: {err}"),
                        };
                        let was_cancelled = matches!(
                            stop_reason.to_ascii_lowercase().as_str(),
                            "cancelled" | "canceled" | "interrupted" | "aborted"
                        );
                        let (is_current_turn, effective_cancelled, orphaned_perms, streamed_reply) = {
                            let mut s = st_turn.lock().unwrap_or_else(|p| p.into_inner());
                            if s.turn_generation == turn_gen {
                                let reply = s.turn_reply_text.clone();
                                s.working = false;
                                let cancelled = was_cancelled || s.last_turn_interrupted;
                                // A turn the agent refused because it isn't signed in (OMP's "No
                                // model selected. Use /login…", agy's `auth_required`) shows the
                                // chat's sign-in card instead of ending without a word.
                                s.last_auth_error = res
                                    .as_ref()
                                    .err()
                                    .filter(|err| {
                                        !cancelled
                                            && super::startup_error::looks_like_auth_error(err)
                                    })
                                    .cloned();
                                if cancelled {
                                    s.last_turn_interrupted = true;
                                } else if res.is_ok() && turn_prompt_text.trim() == "/compact" {
                                    // Clear stale pre-compact context usage only when `/compact`
                                    // succeeded so RPC errors preserve the prior reading (Q1135 RT-2).
                                    s.usage_used_tokens = None;
                                }
                                s.clear_live_turn_output();
                                let drained: Vec<HostPendingPermission> =
                                    s.pending_permissions.drain(..).collect();
                                (true, cancelled, drained, reply)
                            } else {
                                (false, false, Vec::new(), String::new())
                            }
                        };
                        for entry in orphaned_perms {
                            let cancel_body = entry.cancel_response();
                            let _ = t_turn.respond_to_agent(entry.perm.rpc_id, cancel_body);
                        }
                        if is_current_turn {
                            if let Some(m) = mirror_turn
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .as_mut()
                            {
                                let mirror_err = if effective_cancelled {
                                    None
                                } else {
                                    res.as_ref().err().map(String::as_str)
                                };
                                m.end_turn(effective_cancelled, mirror_err);
                            }
                        }
                        if is_current_turn
                            && !effective_cancelled
                            && turn_prompt_text.trim_start().starts_with('/')
                            && !streamed_reply.trim().is_empty()
                        {
                            match turn_family {
                                "hermes" => {
                                    crate::session_chat_hermes::append_native_slash_exchange(
                                        &turn_sid,
                                        &turn_prompt_text,
                                        &streamed_reply,
                                    );
                                }
                                "omp" => {
                                    crate::session_chat_omp_local::append_native_slash_exchange(
                                        &turn_sid,
                                        &turn_prompt_text,
                                        &streamed_reply,
                                    );
                                }
                                _ => {}
                            }
                        }
                        if is_current_turn {
                            println!("[Native] Turn finished ({stop_reason}).");
                            let _ = std::io::stdout().flush();
                            act_turn.sync();
                        }
                    });
                }
                "switch_to_cli" if !supports_terminal_switch => {
                    ep.ack(
                        id,
                        false,
                        Value::Null,
                        Some(&format!("{} runs only in Chat View.", spec.display_name)),
                    );
                }
                "switch_to_cli" => {
                    let interrupt = params
                        .get("interrupt")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let (is_working, has_pending_perm, sid, carry_model, carry_effort) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        let (m, e) = match s.current_model.as_deref() {
                            Some(raw) if spec.family == "antigravity" => {
                                if let Some((base, eff)) =
                                    crate::agent_model_catalog::split_antigravity_model_id(raw)
                                {
                                    (Some(base), s.current_effort.clone().or(Some(eff)))
                                } else {
                                    (Some(raw.to_string()), s.current_effort.clone())
                                }
                            }
                            Some(raw) if spec.family == "hermes" => (
                                Some(super::hermes::strip_hermes_provider_prefix(raw).to_string()),
                                s.current_effort
                                    .clone()
                                    .filter(|e| !e.eq_ignore_ascii_case("default")),
                            ),
                            Some(raw) => (Some(raw.to_string()), s.current_effort.clone()),
                            None => (None, s.current_effort.clone()),
                        };
                        (
                            s.working,
                            !s.pending_permissions.is_empty(),
                            s.native_session_id.clone(),
                            m,
                            e,
                        )
                    };
                    // The interactive agy has no `--gemini-dir`: it cannot open a conversation
                    // that lives in the private profile (acp/antigravity_profile.rs).
                    if private_profile {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some(super::antigravity_profile::NO_TERMINAL),
                        );
                        continue;
                    }
                    if (is_working || has_pending_perm) && !interrupt {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("The agent is currently working on a turn. Interrupt it or wait for it to finish before switching to Terminal."),
                        );
                        continue;
                    }
                    cancel_all_pending_permissions(&transport, &state);
                    if is_working {
                        state
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .last_turn_interrupted = true;
                        if let Some(sid_ref) = sid.as_deref() {
                            let _ =
                                transport.notify("session/cancel", json!({ "sessionId": sid_ref }));
                        }
                        let wait_until = SystemTime::now() + Duration::from_millis(1500);
                        while SystemTime::now() < wait_until {
                            if !state.lock().unwrap_or_else(|p| p.into_inner()).working {
                                break;
                            }
                            thread::sleep(Duration::from_millis(50));
                        }
                    }
                    shutting_down.store(true, Ordering::Release);
                    stop_child_gracefully(&transport, &mut child, &mut child_lifetime, &child_pid);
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
                    break;
                }
                other => {
                    ep.ack(
                        id,
                        false,
                        Value::Null,
                        Some(&format!("Unsupported Native host command: {other}")),
                    );
                }
            }
        }
    }

    if switch_to_cli_requested {
        drop(signal_guard);
        let (sid, approval_level, carry_model, carry_effort) = {
            let s = state.lock().unwrap_or_else(|p| p.into_inner());
            let (m, e) = match s.current_model.as_deref() {
                Some(raw) if spec.family == "antigravity" => {
                    if let Some((base, eff)) =
                        crate::agent_model_catalog::split_antigravity_model_id(raw)
                    {
                        (Some(base), s.current_effort.clone().or(Some(eff)))
                    } else {
                        (Some(raw.to_string()), s.current_effort.clone())
                    }
                }
                Some(raw) if spec.family == "hermes" => (
                    Some(super::hermes::strip_hermes_provider_prefix(raw).to_string()),
                    s.current_effort
                        .clone()
                        .filter(|e| !e.eq_ignore_ascii_case("default")),
                ),
                Some(raw) => (Some(raw.to_string()), s.current_effort.clone()),
                None => (None, s.current_effort.clone()),
            };
            (s.native_session_id.clone(), s.approval_level, m, e)
        };
        return exec_interactive_cli(
            spec,
            parsed.cli_command.as_deref(),
            sid.as_deref(),
            approval_level,
            parsed.read_only,
            &parsed.profile,
            Some(&cwd),
            carry_model.as_deref(),
            carry_effort.as_deref(),
        );
    }

    shutting_down.store(true, Ordering::Release);
    stop_child_gracefully(&transport, &mut child, &mut child_lifetime, &child_pid);
    if let Some(ep) = endpoint.as_ref() {
        ep.close_channel();
    }
    drop(signal_guard);
    0
}
