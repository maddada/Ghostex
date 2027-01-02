//! Starts Claude Code and reads what it prints.

use super::*;

/// `get_settings` reads files already in Claude's memory; a Claude too busy to answer in this
/// time leaves the rules unknown, which asks more, never less.
pub(super) const CLAUDE_SETTINGS_TIMEOUT: Duration = Duration::from_secs(5);
/// How long one start of Claude may take, from the first look at its command line until it answers
/// `initialize`. On a loaded computer Claude Code can take about a minute to boot (plugins, MCP
/// servers, hooks) before it answers. A Claude that exits answers at once (the reader drops
/// pending requests), so this only bounds one that is slow or stuck.
///
/// CDXC:AgentProviders 2026-12-28 DECISION:
/// User, on the page "New chats that never open" (Q3253 B): Ghostex stops waiting for Claude after 2 minutes, however Claude is started. It was 3 minutes for `initialize` alone.
const CLAUDE_START_LIMIT: Duration = Duration::from_secs(120);

pub(super) struct ClaudeProcess {
    pub(super) child: Child,
    pub(super) lifetime: super::child_lifetime::ChildLifetime,
    pub(super) transport: Arc<ClaudeTransport>,
}

pub(super) fn spawn_and_init_claude(
    spec: &AcpAgentSpec,
    parsed: &HostArgs,
    cwd: &str,
    spool_session_id: &str,
    record_target: Option<&super::child_lifetime::ChildRecordTarget>,
    resume_session_id: Option<&str>,
    fork_session: bool,
    model: Option<&str>,
    effort: Option<&str>,
    read_only: bool,
    explicit_approval_level: Option<AcpApprovalLevel>,
    state: &Arc<Mutex<ClaudeState>>,
    turn_notify: &Arc<Condvar>,
    activity: &ClaudeActivityReporter,
    mode_sync_lock: &Arc<Mutex<()>>,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<ClaudeTransport>>>>,
    process_gen: &Arc<AtomicU64>,
    my_gen: u64,
) -> Result<ClaudeProcess, String> {
    let started = Instant::now();
    let ClaudeLaunch {
        acp_envs,
        prog,
        mut argv,
        prompt_suggestions,
        suggestions_on,
        explicit_approval_level,
    } = claude_launch(
        spec,
        parsed,
        cwd,
        resume_session_id,
        fork_session,
        model,
        effort,
        read_only,
        explicit_approval_level,
        state,
    )?;

    let (quick_compact_folder, stale_copy) = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        let rewound = s.resume_session_at.is_some() || s.fresh_session_id.is_some();
        // Background shells and agents end with the Claude that ran them.
        let stale = s.background.starting(rewound);
        let folder = background::add_plugin(&mut s.background, &prog, &mut argv);
        if folder.is_some() && !rewound && !fork_session {
            background::take_kept(&mut s, resume_session_id);
        }
        (folder, stale)
    };
    if let Some(copy) = stale_copy {
        copy.delete();
    }

    let mut command = Command::new(&prog);
    if let Some(folder) = &quick_compact_folder {
        command.env(super::claude_in_place_compaction::FOLDER_ENV, folder);
    }
    // A resumed session's first request otherwise goes out before its MCP servers connect, and
    // Claude Code tells the agent they disconnected. A value the user or the command set wins.
    let resuming = resume_session_id.is_some_and(|id| !id.trim().is_empty());
    if resuming
        && std::env::var_os("MCP_CONNECTION_NONBLOCKING").is_none()
        && !acp_envs
            .iter()
            .any(|(key, _)| key == "MCP_CONNECTION_NONBLOCKING")
    {
        command.env("MCP_CONNECTION_NONBLOCKING", "0");
    }
    command
        .env_remove(super::channel::ACP_CHANNEL_SECRET_ENV)
        .env_remove("CLAUDECODE")
        .envs(acp_envs);
    if prompt_suggestions {
        command.env(PROMPT_SUGGESTION_ENV, "1");
    } else if !suggestions_on {
        // Off in Ghostex: off whatever the account's own `promptSuggestionEnabled` says.
        command.env(PROMPT_SUGGESTION_ENV, "false");
    }
    let mut child = super::child_lifetime::end_with_host(&mut command)
        .args(&argv)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("Failed to start `{prog} {}`: {err}", argv.join(" ")))?;
    let mut lifetime = super::child_lifetime::ChildLifetime::attach(&child, record_target);
    child_pid.store(child.id(), Ordering::Release);
    state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = child.id();
    let Some(stdin) = child.stdin.take() else {
        super::child_lifetime::force_kill_child(&mut child);
        lifetime.cleanup();
        child_pid.store(0, Ordering::Release);
        state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
        return Err("Claude child stdin unavailable.".to_string());
    };
    let Some(stdout) = child.stdout.take() else {
        super::child_lifetime::force_kill_child(&mut child);
        lifetime.cleanup();
        child_pid.store(0, Ordering::Release);
        state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
        return Err("Claude child stdout unavailable.".to_string());
    };
    let stderr = child.stderr.take();
    let transport = Arc::new(ClaudeTransport::new(stdin, spool_session_id));
    *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = Some(transport.clone());

    let stderr_head: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    if let Some(stderr) = stderr {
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
        });
    }

    // Stdout NDJSON reader loop scoped to `my_gen`.
    {
        let t_out = transport.clone();
        let st_out = state.clone();
        let turn_notify_out = turn_notify.clone();
        let act_out = activity.clone();
        let mode_lock_out = mode_sync_lock.clone();
        let target_out = record_target.cloned();
        let grants_out = state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .gxserver
            .clone();
        let mut grants_cache: Option<(Instant, Vec<(PathBuf, bool)>)> = None;
        let gen_out = process_gen.clone();
        thread::spawn(move || {
            let _exit_guard = ClaudeExitGuard {
                state: st_out.clone(),
                turn_notify: turn_notify_out.clone(),
                process_gen: gen_out.clone(),
                my_gen,
            };
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                if gen_out.load(Ordering::Acquire) != my_gen {
                    break;
                }
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        return;
                    }
                    let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                        return;
                    };
                    t_out.spool_event(&msg);
                    super::screen_input::watch(&msg);
                    if gen_out.load(Ordering::Acquire) != my_gen {
                        return;
                    }
                    /*
                    CDXC:SessionIdentity 2026-12-03 WHY:
                    A fresh Claude prints its conversation id only once the first message reaches it, after the turn's `working` report already went out without one, and with Full permissions (or a turn without tools) nothing else reports until Stop. gxserver then had no transcript for the whole first turn, so the chat showed only the sent message and, after 30 s, called it "Not confirmed" (seen on Windows, a 69 s turn). Report the id the moment it is learned or changes.
                    */
                    let learned_session_id = {
                        let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                        s.last_event_at_ms = now_ms();
                        match msg
                            .get("session_id")
                            .and_then(Value::as_str)
                            .filter(|v| !v.is_empty())
                        {
                            Some(sid) if s.native_session_id.as_deref() != Some(sid) => {
                                s.native_session_id = Some(sid.to_string());
                                true
                            }
                            _ => false,
                        }
                    };
                    if learned_session_id {
                        act_out.sync();
                    }

                    let msg_type = msg.get("type").and_then(Value::as_str).unwrap_or_default();
                    /*
                    CDXC:AgentProviders 2026-11-28 WHY:
                    GitHub #791: a sub-agent's frames come on the lead's stream with
                    `parent_tool_use_id` set to the Agent call that started it (recorded with Claude
                    Code 2.1.332: whole `assistant` and `user` rows interleaved with the lead's own
                    turn, for foreground and background agents alike). Read as the lead's, they
                    swapped the chat's model for the sub-agent's, moved the context meter to the
                    sub-agent's context, and a sub-agent's API error failed the lead's turn; a build
                    that also forwards sub-agent `stream_event`s would stream its text into the
                    lead's live message. Only the lead's own frames feed the live state; the
                    sub-agent's text reaches the chat through its own transcript (the Subagents card
                    and viewer). Its permission requests are `control_request`s and still surface.
                    */
                    if matches!(msg_type, "stream_event" | "assistant")
                        && msg
                            .get("parent_tool_use_id")
                            .and_then(Value::as_str)
                            .is_some_and(|id| !id.is_empty())
                    {
                        return;
                    }
                    match msg_type {
                        "control_response" => {
                            if let Some(req_id) =
                                msg.pointer("/response/request_id").and_then(Value::as_str)
                            {
                                if let Some(tx) = t_out
                                    .pending
                                    .lock()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .remove(req_id)
                                {
                                    let _ = tx.send(msg);
                                }
                            }
                        }
                        "control_request" => {
                            let req_id = msg
                                .get("request_id")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            let req = msg.get("request").unwrap_or(&Value::Null);
                            let subtype = req
                                .get("subtype")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            if subtype == "can_use_tool" {
                                let tool_name = req
                                    .get("tool_name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("Tool")
                                    .to_string();
                                let input = req.get("input").cloned().unwrap_or(json!({}));
                                let tool_use_id = req
                                    .get("tool_use_id")
                                    .and_then(Value::as_str)
                                    .map(str::to_string);
                                let is_question = tool_name == "AskUserQuestion";
                                let is_plan_exit = tool_name == "ExitPlanMode";
                                let summary = claude_tool_summary(&tool_name, &input);

                                let mut reason = None;
                                if !is_question && !is_plan_exit {
                                    let (
                                        level,
                                        read_only,
                                        roots,
                                        cwd,
                                        native_bypass,
                                        shell_ask_rules,
                                    ) = {
                                        let s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                        (
                                            s.approval_level,
                                            s.read_only,
                                            s.writable_roots.clone(),
                                            s.cwd.clone(),
                                            claude_native_mode_to_approval_level(&s.native_mode)
                                                == AcpApprovalLevel::FullAccess,
                                            s.shell_ask_rules.clone(),
                                        )
                                    };
                                    // A `--read-only` thread hard-blocks direct file mutations
                                    // while still letting ExitPlanMode ask the user to leave plan
                                    // mode (CDXC:Coordinators 2026-12-27 SAF-3).
                                    if read_only && claude_tool_kind(&tool_name) == "edit" {
                                        let message = "This thread is read-only (`--read-only`), so file edits and writes are blocked. Return your review or findings without modifying files.";
                                        println!(
                                            "\r\n[Claude Native] Refused (read-only thread): {} ({})",
                                            tool_name, summary
                                        );
                                        let _ = std::io::stdout().flush();
                                        let _ = t_out.control_respond_deny(
                                            &req_id,
                                            message,
                                            false,
                                            tool_use_id.as_deref(),
                                        );
                                        return;
                                    }
                                    let synthetic =
                                        synthetic_acp_params_for_claude(&tool_name, &input);
                                    let opts = vec![
                                        AcpPermissionOption {
                                            option_id: "allow_once".to_string(),
                                            name: "Allow".to_string(),
                                            kind: "allow_once".to_string(),
                                        },
                                        AcpPermissionOption {
                                            option_id: "reject_once".to_string(),
                                            name: "Deny".to_string(),
                                            kind: "reject_once".to_string(),
                                        },
                                    ];
                                    let level_approves = matches!(
                                        evaluate_permission(level, &synthetic, &opts, &roots, &cwd,),
                                        PermissionDecision::AutoApprove { .. }
                                    );
                                    // What Claude itself flagged is asked or refused whatever
                                    // the level approves (claude_flagged.rs).
                                    let is_read =
                                        classify_tool_call(&synthetic) == ToolCategory::ReadOnly;
                                    let ask = ClaudeAsk::from_request(req);
                                    // A tool that runs a command; Ghostex's own reading of the
                                    // command is for a POSIX shell (claude_removal.rs).
                                    let command = input
                                        .get("command")
                                        .and_then(Value::as_str)
                                        .filter(|_| !is_read);
                                    let flag = ask.flag(command.is_some());
                                    // Read-only threads get a workspace read allowlist covering
                                    // `cwd`, sibling git worktrees, `agent-work`, and
                                    // `~/.cache/ghostex-builds` (never secret/private folders,
                                    // never bypassing ask rules or safety checks) (SAF-3).
                                    if read_only
                                        && is_read
                                        && matches!(
                                            flag,
                                            ClaudeFlag::None | ClaudeFlag::OutsideFolders
                                        )
                                        && read_only_workspace_read(&tool_name, &input, &cwd)
                                    {
                                        println!(
                                            "\r\n[Claude Native] Auto-approved (read-only allowlist): {} ({})",
                                            tool_name, summary
                                        );
                                        let _ = std::io::stdout().flush();
                                        let _ = t_out.control_respond_allow(
                                            &req_id,
                                            input,
                                            tool_use_id.as_deref(),
                                        );
                                        return;
                                    }
                                    let shell =
                                        command.filter(|_| tool_name == "Bash").map(|command| {
                                            let home = crate::resume_lookup::home_dir();
                                            ShellFacts {
                                                removal: scan_removal(
                                                    command,
                                                    &cwd,
                                                    home.is_absolute().then_some(home.as_path()),
                                                ),
                                                ask_rules: shell_ask_rules
                                                    .as_deref()
                                                    .map(|rules| check_ask_rules(command, rules)),
                                            }
                                        });
                                    // A file Ghostex itself gave this chat is read without
                                    // a card: one the user attached, a long connector answer
                                    // saved for this chat, or what its coordinator handed it
                                    // with its brief. Looked up per flagged read: the folders
                                    // appear with the first attachment or long answer, and a
                                    // brief can come with any message.
                                    let ghostex_file = is_read
                                        && flag == ClaudeFlag::OutsideFolders
                                        && handed_read(
                                            &tool_name,
                                            &input,
                                            &cwd,
                                            grants_out.as_ref(),
                                            &mut grants_cache,
                                        );
                                    match decide_claude_ask(
                                        level,
                                        native_bypass,
                                        flag,
                                        &ask,
                                        is_read,
                                        ghostex_file,
                                        level_approves,
                                        shell.as_ref(),
                                    ) {
                                        ClaudeAskDecision::Approve => {
                                            println!(
                                                "\r\n[Claude Native] Auto-approved ({}): {} ({})",
                                                level.label(),
                                                tool_name,
                                                summary
                                            );
                                            let _ = std::io::stdout().flush();
                                            let _ = t_out.control_respond_allow(
                                                &req_id,
                                                input,
                                                tool_use_id.as_deref(),
                                            );
                                            return;
                                        }
                                        ClaudeAskDecision::Refuse { message } => {
                                            println!(
                                                "\r\n[Claude Native] Refused ({}), stopped by Claude's safety check: {} ({})",
                                                level.label(),
                                                tool_name,
                                                summary
                                            );
                                            let _ = std::io::stdout().flush();
                                            let _ = t_out.control_respond_deny(
                                                &req_id,
                                                &message,
                                                false,
                                                tool_use_id.as_deref(),
                                            );
                                            return;
                                        }
                                        ClaudeAskDecision::Ask { note } => {
                                            reason = note;
                                        }
                                    }
                                }
                                println!(
                                    "\r\n[Claude Native] Waiting for {}: {} ({})",
                                    if is_question {
                                        "question answer"
                                    } else {
                                        "approval"
                                    },
                                    tool_name,
                                    summary
                                );
                                let _ = std::io::stdout().flush();
                                let pending = PendingClaudeRequest {
                                    request_id: req_id,
                                    tool_name,
                                    summary,
                                    tool_use_id,
                                    raw_input: input,
                                    reason,
                                    is_question,
                                    elicitation: None,
                                };
                                let was_empty = {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    let empty = s.pending_requests.is_empty();
                                    s.pending_requests.push_back(pending);
                                    empty
                                };
                                if was_empty {
                                    act_out.sync();
                                }
                            } else if let Some(input) = (subtype == "request_user_dialog"
                                && req.get("dialog_kind").and_then(Value::as_str)
                                    == Some(model_switch_question::DIALOG_KIND))
                            .then(|| req.get("payload"))
                            .flatten()
                            .and_then(|payload| {
                                let (again, chat) = {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    s.safety_stops += 1;
                                    (s.safety_stops > 1, s.native_session_id.clone())
                                };
                                let part = chat.and_then(|id| {
                                    model_switch_question::take_back::part_to_take_back(&id)
                                });
                                model_switch_question::card_input(payload, again, part.as_ref())
                            }) {
                                println!(
                                    "\r\n[Claude Native] A safety check stopped Claude. Waiting for the user to carry on with another model or stop."
                                );
                                let _ = std::io::stdout().flush();
                                let pending = PendingClaudeRequest {
                                    tool_use_id: Some(model_switch_question::tool_use_id(&req_id)),
                                    request_id: req_id,
                                    tool_name: "AskUserQuestion".to_string(),
                                    summary: String::new(),
                                    raw_input: input,
                                    reason: None,
                                    is_question: true,
                                    elicitation: None,
                                };
                                st_out
                                    .lock()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .pending_requests
                                    .push_back(pending);
                                act_out.sync();
                            } else if subtype == "elicitation" {
                                elicitation::on_request(&t_out, &st_out, &act_out, req_id, req);
                            } else {
                                let _ = t_out.write_json(&json!({
                                    "type": "control_response",
                                    "response": {
                                        "subtype": "error",
                                        "request_id": req_id,
                                        "error": format!("Unsupported control request: {subtype}"),
                                    }
                                }));
                            }
                        }
                        // Claude took back something it asked.
                        "control_cancel_request" => {
                            let withdrawn = msg.get("request_id").and_then(Value::as_str);
                            let changed = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let before = s.pending_requests.len();
                                s.pending_requests
                                    .retain(|p| Some(p.request_id.as_str()) != withdrawn);
                                s.pending_requests.len() != before
                            };
                            if changed {
                                act_out.sync();
                            }
                        }
                        "rate_limit_event" => super::live_rate_limits::claude_event(&msg),
                        "system" => {
                            let subtype = msg.get("subtype").and_then(Value::as_str);
                            if subtype == Some("elicitation_complete") {
                                elicitation::on_page_finished(&t_out, &st_out, &act_out, &msg);
                            }
                            if subtype == Some("init") {
                                let _mode_guard =
                                    mode_lock_out.lock().unwrap_or_else(|p| p.into_inner());
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                if let Some(model) = msg
                                    .get("model")
                                    .and_then(Value::as_str)
                                    .filter(|m| {
                                        !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(m)
                                    })
                                {
                                    let preserved =
                                        crate::agent_model_catalog::preserve_claude_1m_context(
                                            s.current_model.as_deref(),
                                            model,
                                            s.usage_window_size,
                                        );
                                    if s.current_model.as_deref() != Some(preserved.as_str()) {
                                        super::options_changed::notify();
                                    }
                                    s.current_model = Some(preserved);
                                }
                                if let Some(pm) = msg
                                    .get("permissionMode")
                                    .and_then(Value::as_str)
                                    .filter(|m| !m.is_empty())
                                {
                                    s.native_mode = pm.to_string();
                                    if !s.explicit_approval_level {
                                        s.approval_level = claude_native_mode_to_approval_level(pm);
                                    }
                                }
                            } else if subtype == Some("status") {
                                // Claude reports its permission mode on `system/status` too
                                // (a mode it switched by itself, such as leaving plan mode).
                                // Without this, `native_mode` goes stale and
                                // `apply_claude_approval_level` can skip a needed
                                // `set_permission_mode`, leaving Claude in a looser mode than
                                // the chat's approval level. No `mode_sync_lock` here: the sync
                                // holds it while it waits for this reader to deliver the
                                // `set_permission_mode` reply, and Claude may report the new
                                // mode on a status line first.
                                if let Some(pm) = msg
                                    .get("permissionMode")
                                    .and_then(Value::as_str)
                                    .filter(|m| !m.is_empty())
                                {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    s.native_mode = pm.to_string();
                                    if !s.explicit_approval_level {
                                        s.approval_level = claude_native_mode_to_approval_level(pm);
                                    }
                                }
                                let status = msg.get("status").and_then(Value::as_str);
                                if status == Some("requesting") {
                                    // When a mid-turn `user` message arrives just as a reply finishes
                                    // without another tool call, Claude emits `result` for turn 1 and
                                    // immediately begins a follow-up turn with `system/status: requesting`.
                                    // Track that follow-up turn so its `result` is not ignored and live
                                    // activity stays `working` until it finishes.
                                    let started = {
                                        let mut s =
                                            st_out.lock().unwrap_or_else(|p| p.into_inner());
                                        s.compacting = false;
                                        s.compacting_started_at = None;
                                        if !s.working {
                                            s.working = true;
                                            s.last_turn_interrupted = false;
                                            s.turn_interrupt_requested = false;
                                            s.turn_is_command = false;
                                            s.turn_ran_no_model = false;
                                            s.last_turn_stop_error = None;
                                            s.last_auth_error = None;
                                            s.last_error = None;
                                            s.turn_saw_auth_error = None;
                                            s.turn_saw_api_error = None;
                                            s.clear_live_turn_output();
                                            true
                                        } else {
                                            false
                                        }
                                    };
                                    if started {
                                        act_out.sync();
                                    }
                                } else if status == Some("compacting") {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    s.compacting = true;
                                    if s.compacting_started_at.is_none() {
                                        s.compacting_started_at = Some(now_iso_rfc3339());
                                    }
                                } else {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    s.compacting = false;
                                    s.compacting_started_at = None;
                                }
                            } else if subtype == Some("compact_boundary") {
                                let (how, stale_copy) = {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    s.compacting = false;
                                    s.compacting_started_at = None;
                                    // A subagent's own compaction names the call that started it.
                                    if msg.get("parent_tool_use_id").is_none_or(Value::is_null) {
                                        s.resumed_size = None;
                                        // Clear the stale pre-compact context size so
                                        // `context_tokens_in` does not re-read it and trigger a second
                                        // compaction minutes later (CDXC:Coordinators 2026-12-27 Q1135 RT-2).
                                        let used = s.usage_used_tokens.take();
                                        s.background.compacted(used)
                                    } else {
                                        (background::Compacted::default(), None)
                                    }
                                };
                                if let Some(copy) = stale_copy {
                                    copy.delete();
                                }
                                background::report_compaction(
                                    how,
                                    &msg["compact_metadata"],
                                    target_out.as_ref(),
                                    msg.get("uuid").and_then(Value::as_str),
                                );
                            } else if let Some(change) = msg.as_object().and_then(
                                crate::session_chat_claude_model_change::claude_model_change,
                            ) {
                                // Claude moved the chat to another model after a refusal: the chat
                                // box names it now, not only once a reply from it has landed.
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let model = crate::agent_model_catalog::preserve_claude_1m_context(
                                    s.current_model.as_deref(),
                                    &change.to,
                                    s.usage_window_size,
                                );
                                if s.current_model.as_deref() != Some(model.as_str()) {
                                    s.current_model = Some(model);
                                    super::options_changed::notify();
                                }
                            } else if subtype == Some("background_tasks_changed") {
                                let running = msg
                                    .get("tasks")
                                    .and_then(Value::as_array)
                                    .map_or(0, Vec::len);
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                s.background.running_tasks = running;
                            }
                        }
                        "stream_event" => {
                            let ev = msg.get("event").unwrap_or(&Value::Null);
                            let ev_type =
                                ev.get("type").and_then(Value::as_str).unwrap_or_default();
                            match ev_type {
                                "content_block_delta" => {
                                    let delta = ev.get("delta").unwrap_or(&Value::Null);
                                    let dtype = delta
                                        .get("type")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default();
                                    if dtype == "text_delta" {
                                        if let Some(text) =
                                            delta.get("text").and_then(Value::as_str)
                                        {
                                            let mut s =
                                                st_out.lock().unwrap_or_else(|p| p.into_inner());
                                            if s.live_stream_started_at.is_none() {
                                                s.live_stream_started_at = Some(now_iso_rfc3339());
                                            }
                                            append_bounded(
                                                &mut s.live_stream_text,
                                                text,
                                                LIVE_STREAM_MAX_CHARS,
                                            );
                                            s.live_tool_label = None;
                                            s.live_tool_detail = None;
                                            s.live_tool_started_at = None;
                                        }
                                    } else if dtype == "thinking_delta" {
                                        if let Some(thinking) =
                                            delta.get("thinking").and_then(Value::as_str)
                                        {
                                            let mut s =
                                                st_out.lock().unwrap_or_else(|p| p.into_inner());
                                            if s.live_thought_started_at.is_none() {
                                                s.live_thought_started_at = Some(now_iso_rfc3339());
                                            }
                                            append_bounded(
                                                &mut s.live_thought_text,
                                                thinking,
                                                LIVE_STREAM_MAX_CHARS,
                                            );
                                        }
                                    }
                                }
                                "content_block_start" => {
                                    let cb = ev.get("content_block").unwrap_or(&Value::Null);
                                    if cb.get("type").and_then(Value::as_str) == Some("tool_use") {
                                        if let Some(name) = cb.get("name").and_then(Value::as_str) {
                                            let mut s =
                                                st_out.lock().unwrap_or_else(|p| p.into_inner());
                                            end_live_segment!(s);
                                            s.live_tool_label = Some(name.to_string());
                                            s.live_tool_started_at = Some(now_iso_rfc3339());
                                        }
                                    }
                                }
                                "message_start" => {
                                    let started = {
                                        let mut s =
                                            st_out.lock().unwrap_or_else(|p| p.into_inner());
                                        // Each API response is a message of its own in the
                                        // transcript; the live message starts over with it.
                                        end_live_segment!(s);
                                        let flipped = if !s.working && !s.last_turn_interrupted {
                                            s.working = true;
                                            s.turn_is_command = false;
                                            s.turn_ran_no_model = false;
                                            s.turn_interrupt_requested = false;
                                            s.last_turn_stop_error = None;
                                            s.last_auth_error = None;
                                            s.last_error = None;
                                            s.turn_saw_auth_error = None;
                                            s.turn_saw_api_error = None;
                                            true
                                        } else {
                                            false
                                        };
                                        if let Some(usage) = ev.pointer("/message/usage") {
                                            let used = usage
                                                .get("input_tokens")
                                                .and_then(Value::as_u64)
                                                .unwrap_or(0)
                                                + usage
                                                    .get("cache_read_input_tokens")
                                                    .and_then(Value::as_u64)
                                                    .unwrap_or(0)
                                                + usage
                                                    .get("cache_creation_input_tokens")
                                                    .and_then(Value::as_u64)
                                                    .unwrap_or(0);
                                            if used > 0 {
                                                s.usage_used_tokens = Some(used);
                                            }
                                        }
                                        flipped
                                    };
                                    if started {
                                        act_out.sync();
                                    }
                                }
                                _ => {}
                            }
                        }
                        "assistant" => {
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            let options_before =
                                (s.current_model.clone(), s.current_effort.clone());
                            if let Some(model) = msg
                                .pointer("/message/model")
                                .and_then(Value::as_str)
                                .filter(|m| {
                                    *m != "<synthetic>"
                                        && !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(m)
                                })
                            {
                                let preserved =
                                    crate::agent_model_catalog::preserve_claude_1m_context(
                                        s.current_model.as_deref(),
                                        model,
                                        s.usage_window_size,
                                    );
                                s.current_model = Some(preserved);
                            }
                            // A typed `/model` is confirmed only by this synthetic reply; the
                            // turn's `init` named the model from before it (model_switch.rs).
                            if let Some(switch) = model_switch::switched(
                                s.current_model.as_deref(),
                                s.usage_window_size,
                                &msg,
                            ) {
                                s.current_model = Some(switch.model);
                                if let Some(effort) = switch.effort {
                                    s.current_effort = Some(effort);
                                }
                            }
                            if (s.current_model.clone(), s.current_effort.clone()) != options_before
                            {
                                super::options_changed::notify();
                            }
                            if let Some(usage) = msg.pointer("/message/usage") {
                                let used = usage
                                    .get("input_tokens")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0)
                                    + usage
                                        .get("cache_read_input_tokens")
                                        .and_then(Value::as_u64)
                                        .unwrap_or(0)
                                    + usage
                                        .get("cache_creation_input_tokens")
                                        .and_then(Value::as_u64)
                                        .unwrap_or(0);
                                if used > 0 {
                                    s.usage_used_tokens = Some(used);
                                }
                            }
                            let err_code = msg
                                .get("error")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|c| !c.is_empty())
                                .map(str::to_string);
                            // CDXC:AgentProviders 2026-11-26 WHY: GitHub #770: `isApiErrorMessage`
                            // is a transcript field; Claude Code's stream-json `assistant` row
                            // carries only `error` (`rate_limit`, `server_error`, ...), so a weekly
                            // limit's code was dropped and the turn read as a generic failure.
                            // `max_output_tokens` is left out: Claude Code continues past it.
                            if msg.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true)
                                || err_code
                                    .as_deref()
                                    .is_some_and(|code| code != "max_output_tokens")
                            {
                                let err_text = extract_claude_message_text(&msg);
                                if is_claude_auth_error(err_code.as_deref(), &err_text) {
                                    s.turn_saw_auth_error = Some(if err_text.is_empty() {
                                        "Failed to authenticate: OAuth session expired.".to_string()
                                    } else {
                                        err_text
                                    });
                                } else if !err_text.is_empty() || err_code.is_some() {
                                    s.turn_saw_api_error = Some((
                                        err_code,
                                        if err_text.is_empty() {
                                            "Claude API call failed.".to_string()
                                        } else {
                                            err_text
                                        },
                                    ));
                                }
                            }
                        }
                        "prompt_suggestion" => {
                            let suggestion = msg
                                .get("suggestion")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|text| !text.is_empty())
                                .map(str::to_string);
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            // A guess that lands after the next turn started is stale.
                            if !s.working && suggestion.is_some() {
                                s.prompt_suggestion = suggestion;
                                drop(s);
                                act_out.sync();
                            }
                        }
                        "result" => {
                            // Deterministic 1:1 turn correlation: `abort` and `send(interrupt)`
                            // never write a new `user` turn until the previous turn's `result`
                            // has arrived or the old process has been replaced by a new `my_gen`.
                            let (ignored, orphaned, retrying_auth): (
                                bool,
                                Vec<PendingClaudeRequest>,
                                bool,
                            ) = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                rewind::forget_rewind_resume_point(&mut s);
                                if let Some(cw) = msg
                                    .get("modelUsage")
                                    .and_then(Value::as_object)
                                    .and_then(|usage| {
                                        claude_main_context_window(
                                            usage,
                                            s.current_model.as_deref(),
                                        )
                                    })
                                {
                                    s.usage_window_size = Some(cw);
                                }
                                let turn_interrupt_requested = if s.working {
                                    std::mem::take(&mut s.turn_interrupt_requested)
                                } else {
                                    false
                                };
                                let terminal_reason =
                                    msg.get("terminal_reason").and_then(Value::as_str);
                                let api_error_status =
                                    msg.get("api_error_status").and_then(Value::as_u64);
                                let result_subtype = msg.get("subtype").and_then(Value::as_str);
                                let result_is_error =
                                    msg.get("is_error").and_then(Value::as_bool) == Some(true);
                                let result_text = extract_claude_message_text(&msg);
                                let result_error_code = msg
                                    .get("error")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|c| !c.is_empty())
                                    .map(str::to_string);
                                let result_interrupted =
                                    std::mem::take(&mut s.safety_stop_taken_back)
                                        || claude_result_is_interrupted(
                                            terminal_reason,
                                            result_subtype,
                                            api_error_status,
                                            result_error_code.as_deref(),
                                            result_is_error,
                                            turn_interrupt_requested,
                                        );
                                let saw_auth_error = s.turn_saw_auth_error.take();
                                let saw_api_error = s.turn_saw_api_error.take();
                                // Claude Code labels a 403 `authentication_failed` too, but signing
                                // in again cannot grant access the account lacks: show Claude's
                                // own text as an API error instead of restarting and asking the
                                // user to sign in. A revoked sign-in is the one 403 that signing
                                // in again does fix, so it keeps the sign-in path.
                                let permission_denied = !result_interrupted
                                    && api_error_status == Some(403)
                                    && !claude_text_says_token_revoked(&result_text)
                                    && !saw_auth_error
                                        .as_deref()
                                        .is_some_and(claude_text_says_token_revoked);
                                let denied_text = permission_denied.then(|| {
                                    if !result_text.is_empty() {
                                        result_text.clone()
                                    } else {
                                        saw_auth_error.clone().unwrap_or_else(|| {
                                            "Claude's API refused this request (403).".to_string()
                                        })
                                    }
                                });
                                let auth_error_text = if result_interrupted || permission_denied {
                                    None
                                } else {
                                    saw_auth_error
                                }
                                .or_else(|| {
                                    (!permission_denied
                                        && !result_interrupted
                                        && result_is_error
                                        && is_claude_auth_error(
                                            result_error_code.as_deref(),
                                            &result_text,
                                        ))
                                    .then(|| {
                                        if result_text.is_empty() {
                                            "Failed to authenticate: OAuth session expired."
                                                .to_string()
                                        } else {
                                            result_text.clone()
                                        }
                                    })
                                });
                                let api_error = if result_interrupted {
                                    None
                                } else {
                                    saw_api_error
                                        .or_else(|| {
                                            denied_text.map(|text| {
                                                (Some("api_error_403".to_string()), text)
                                            })
                                        })
                                        .or_else(|| {
                                            (result_is_error && auth_error_text.is_none()).then(
                                                || {
                                                    (
                                                        result_error_code,
                                                        if result_text.is_empty() {
                                                            "Claude API call failed.".to_string()
                                                        } else {
                                                            result_text.clone()
                                                        },
                                                    )
                                                },
                                            )
                                        })
                                        .or_else(|| {
                                            // Claude can end a turn it could not finish under a
                                            // `success` envelope with `is_error: false`; its
                                            // `terminal_reason` says so.
                                            if auth_error_text.is_some() {
                                                return None;
                                            }
                                            let reason = terminal_reason?;
                                            claude_terminal_reason_error(reason).map(|text| {
                                                (Some(reason.to_string()), text.to_string())
                                            })
                                        })
                                };
                                // A safety check stopped the reply: `error` only says `invalid_request`.
                                let refused = msg.get("stop_reason").and_then(Value::as_str)
                                    == Some("refusal");
                                let api_error = api_error.map(|(code, text)| {
                                    let refusal = ghostex_gx_chat_core::transcript::api_errors::REFUSAL_API_ERROR_CODE;
                                    (if refused { Some(refusal.to_string()) } else { code }, text)
                                });
                                if !s.working {
                                    (true, Vec::new(), false)
                                } else if let Some(auth_err) = auth_error_text {
                                    if !s.active_turn_auth_retried
                                        && s.active_turn_user_msg.is_some()
                                        && !claude_text_says_not_logged_in(&auth_err)
                                    {
                                        // Long-running Claude hosts can hold a stale in-memory
                                        // OAuth token even while cswap/disk holds a fresh one.
                                        // Restart the Claude subprocess once and replay this turn
                                        // silently before surfacing a sign-in error.
                                        s.active_turn_auth_retried = true;
                                        s.pending_auth_retry = s.active_turn_user_msg.take();
                                        s.compacting = false;
                                        s.compacting_started_at = None;
                                        s.clear_live_turn_output();
                                        (false, s.pending_requests.drain(..).collect(), true)
                                    } else {
                                        s.working = false;
                                        s.completed_turns = s.completed_turns.wrapping_add(1);
                                        s.compacting = false;
                                        s.compacting_started_at = None;
                                        s.active_turn_user_msg = None;
                                        s.last_auth_error = Some(auth_err);
                                        s.last_error = None;
                                        s.last_turn_stop_error =
                                            Some("authentication_failed".to_string());
                                        s.clear_live_turn_output();
                                        (false, s.pending_requests.drain(..).collect(), false)
                                    }
                                } else if let Some((code, err_text)) = api_error {
                                    s.working = false;
                                    s.completed_turns = s.completed_turns.wrapping_add(1);
                                    s.compacting = false;
                                    s.compacting_started_at = None;
                                    s.active_turn_user_msg = None;
                                    s.last_auth_error = None;
                                    s.last_turn_stop_error =
                                        Some(code.clone().unwrap_or_else(|| "unknown".to_string()));
                                    s.last_error = Some((code, err_text));
                                    s.clear_live_turn_output();
                                    (false, s.pending_requests.drain(..).collect(), false)
                                } else {
                                    s.working = false;
                                    s.completed_turns = s.completed_turns.wrapping_add(1);
                                    s.compacting = false;
                                    s.compacting_started_at = None;
                                    s.active_turn_user_msg = None;
                                    s.active_turn_auth_retried = false;
                                    s.last_auth_error = None;
                                    s.last_error = None;
                                    s.last_turn_stop_error = None;
                                    if result_interrupted {
                                        s.last_turn_interrupted = true;
                                    }
                                    // Claude counts no turns for a command it answers itself
                                    // (`/compact`, `/clear`, `/context`).
                                    s.turn_ran_no_model = s.turn_is_command
                                        && msg.get("num_turns").and_then(Value::as_u64) == Some(0);
                                    s.clear_live_turn_output();
                                    (false, s.pending_requests.drain(..).collect(), false)
                                }
                            };
                            if !ignored && !retrying_auth {
                                turn_notify_out.notify_all();
                            }
                            if ignored {
                                return;
                            }
                            for req in orphaned {
                                t_out.control_drop_request(&req, "Turn ended.");
                            }
                            if retrying_auth {
                                println!(
                                    "[Claude Native] OAuth error on turn; restarting Claude once to refresh credentials..."
                                );
                                let _ = std::io::stdout().flush();
                                return;
                            }
                            println!("[Claude Native] Turn finished.");
                            let _ = std::io::stdout().flush();
                            act_out.sync();
                        }
                        _ => {}
                    }
                }));
                if res.is_err() {
                    eprintln!("[Claude Native] Warning: recovered from panic in stdout reader.");
                }
            }
            // stdout closed (Claude exited) or this process generation was replaced: no
            // control response can come any more, so every waiting request returns at once
            // instead of waiting out its timeout.
            t_out
                .pending
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clear();
        });
    }

    // 1. Initialize Claude control protocol.
    let mut resolved_default_to_apply: Option<String> = None;
    let init_permission_mode: Option<String> = match transport.control_request(
        json!({
            "subtype": "initialize",
            "supportedDialogKinds": [model_switch_question::DIALOG_KIND],
        }),
        CLAUDE_START_LIMIT.saturating_sub(started.elapsed()),
    ) {
        Ok(init_resp) => {
            use ghostex_gx_chat_core::menus::catalog::{
                family_and_version, is_placeholder_model_label, is_placeholder_model_value,
            };
            let reported_mode = init_resp
                .get("current_permission_mode")
                .or_else(|| init_resp.get("permissionMode"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_string);
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(models) = init_resp.get("models").and_then(Value::as_array) {
                // Capture what Claude's "default" alias resolves to, but never emit the
                // "Default (recommended)" alias row itself into `availableModels`.
                let mut default_resolved: Option<String> = None;
                let mut mapped: Vec<Value> = Vec::new();
                for m in models {
                    let raw_val = m.get("value").and_then(Value::as_str).unwrap_or_default();
                    let raw_name = m
                        .get("displayName")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let resolved_id = m
                        .get("resolvedModel")
                        .and_then(Value::as_str)
                        .filter(|v| !is_placeholder_model_value(v));
                    if is_placeholder_model_value(raw_val) || is_placeholder_model_label(raw_name) {
                        if default_resolved.is_none() {
                            default_resolved = resolved_id.map(str::to_string);
                        }
                        continue;
                    }
                    let Some(id) = resolved_id
                        .or_else(|| (!is_placeholder_model_value(raw_val)).then_some(raw_val))
                    else {
                        continue;
                    };
                    // Prefer the versioned model name from description ("Opus 5.5 · ...") or
                    // transcript normalization over bare "Opus", and never a placeholder.
                    let desc_name = m
                        .get("description")
                        .and_then(Value::as_str)
                        .and_then(|d| d.split(" · ").next())
                        .map(str::trim)
                        .filter(|d| {
                            !d.is_empty() && !is_placeholder_model_label(d) && d.len() <= 40
                        });
                    let parsed_name =
                        crate::session_chat_options::claude_transcript_model_choice(id)
                            .map(|c| c.label)
                            .filter(|l| !is_placeholder_model_label(l));
                    let name = parsed_name
                        .or_else(|| desc_name.map(str::to_string))
                        .or_else(|| {
                            (!is_placeholder_model_label(raw_name)).then(|| raw_name.to_string())
                        })
                        .unwrap_or_else(|| id.to_string());
                    if mapped
                        .iter()
                        .any(|existing| existing.get("modelId").and_then(Value::as_str) == Some(id))
                    {
                        continue;
                    }
                    mapped.push(json!({
                        "modelId": id,
                        "name": name,
                        "supportedEffortLevels": m.get("supportedEffortLevels").cloned().unwrap_or(json!([])),
                    }));
                }
                let needs_model = s
                    .current_model
                    .as_deref()
                    .is_none_or(is_placeholder_model_value);
                if needs_model {
                    // Pick the newest Opus from the reported list; else what "default" resolved
                    // to; else the first concrete model; else the catalog default.
                    let newest_opus = mapped
                        .iter()
                        .filter_map(|entry| {
                            let id = entry.get("modelId").and_then(Value::as_str)?;
                            let name = entry.get("name").and_then(Value::as_str).unwrap_or(id);
                            let (fam, ver) =
                                family_and_version(name).or_else(|| family_and_version(id))?;
                            let words: Vec<&str> = fam.split_whitespace().collect();
                            words.contains(&"opus").then_some((id.to_string(), ver))
                        })
                        .max_by(|a, b| a.1.cmp(&b.1))
                        .map(|(id, _)| id);
                    let chosen = newest_opus
                        .or(default_resolved)
                        .or_else(|| {
                            mapped
                                .first()
                                .and_then(|m| m.get("modelId"))
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        })
                        .or_else(|| {
                            crate::agent_model_catalog::preferred_default_model("claude")
                                .map(|(v, _, _)| v)
                        });
                    if let Some(chosen) = chosen {
                        s.current_model = Some(chosen.clone());
                        resolved_default_to_apply = Some(chosen);
                    }
                }
                if s.current_effort.is_none() {
                    if let Some((_, _, Some(default_effort))) =
                        crate::agent_model_catalog::resolve_acp_model(
                            "claude",
                            s.current_model.as_deref(),
                            None,
                            Some(&mapped),
                        )
                    {
                        s.current_effort = Some(default_effort);
                    }
                }
                s.available_models = Value::Array(mapped);
            }
            reported_mode
        }
        Err(err) => {
            // Bump generation before stopping so the reader's `ClaudeExitGuard` does not mark
            // `child_exited = true` and tear down `acp-host` when a retry (e.g. turn-1 fresh
            // restart) can still recover.
            process_gen.fetch_add(1, Ordering::AcqRel);
            *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
            state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
            let exited = super::startup_error::exit_of_failed_start(&mut child, &err);
            stop_claude_gracefully(&transport, &mut child, &mut lifetime, child_pid);
            return Err(super::startup_error::startup_failure_message(
                "Claude Native",
                &err,
                exited,
                &stderr_head,
            ));
        }
    };
    if let Some(chosen_model) = resolved_default_to_apply {
        let _ = transport.control_request(
            json!({ "subtype": "set_model", "model": chosen_model }),
            CLAUDE_CTRL_TIMEOUT,
        );
    }

    refresh_claude_ask_rules(&transport, state);

    // 2. Sync approval level. When Ghostex enforces an explicit level (or `--read-only`), Claude
    // started in `"plan"` or `"default"` and we apply `target_level` (e.g. `set_permission_mode:
    // "auto"`). Under Keep default (`explicit_approval_level == None`), Claude resolved its own
    // `permissions.defaultMode` and reported it in `initialize.current_permission_mode`; keep it
    // untouched and mirror it into `approval_level` so the chat mode picker matches reality.
    if let Some(target_level) = explicit_approval_level {
        {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            s.native_mode = init_permission_mode
                .unwrap_or_else(|| if read_only { "plan" } else { "default" }.to_string());
        }
        if let Err(err) =
            apply_claude_approval_level(&transport, state, mode_sync_lock, target_level, false)
        {
            eprintln!("[Claude Native] Warning: could not sync approval level: {err}");
        }
    } else {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        let reported = init_permission_mode.unwrap_or_else(|| "default".to_string());
        s.approval_level = claude_native_mode_to_approval_level(&reported);
        s.native_mode = reported;
    }

    Ok(ClaudeProcess {
        child,
        lifetime,
        transport,
    })
}
