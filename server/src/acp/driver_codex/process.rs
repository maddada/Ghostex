//! Starting, restarting, interrupting and stopping the Codex process.

use super::*;

pub(super) struct CodexProcess {
    pub(super) agent: CodexAgent,
    pub(super) transport: Arc<CodexTransport>,
}

/// Only an operation on the conversation may bring it out of Codex's archive.
#[derive(Clone, Copy)]
pub(super) enum OpenReason {
    Maintenance,
    Continue,
}

pub(super) struct CodexSpawnConfig {
    pub(super) prog: String,
    pub(super) argv: Vec<String>,
    pub(super) acp_envs: Vec<(String, String)>,
    pub(super) cwd: String,
    pub(super) spool_session_id: String,
    pub(super) record_target: Option<super::child_lifetime::ChildRecordTarget>,
    /// Set for a chat that runs on Ghostex's deny profiles: what decides its list.
    pub(super) deny: Option<CodexDenyChat>,
    /// Set for a chat that may run in a Codex shared with others (codex_share/).
    pub(super) share: Option<CodexShare>,
}

/// How many times in a row the app-server may start again before one turn.
const MAX_SETTLE_RESTARTS: usize = 3;

/// [`restart_codex_process`] until the sandbox Codex asks for stops moving.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// Security review of PR #877, finding 4: a restart reads Codex's config, opens the thread and reads the config again, and that second read can change the answer once more (after a first read that failed and so started read-only: the reload opens on workspace-write, Codex then trusts the folder, and a project layer saying read-only turns on). The turn went ahead after one restart, so that one turn ran on the wider profile. A turn now starts only once a restart's own second read agrees with its first; if it still moves after a few restarts the turn is refused with a message, and the next one tries again.
#[allow(clippy::too_many_arguments)]
pub(super) fn restart_codex_until_settled(
    proc_opt: &mut Option<CodexProcess>,
    cfg: &CodexSpawnConfig,
    state: &Arc<Mutex<CodexState>>,
    activity: &CodexActivityReporter,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<CodexTransport>>>>,
    process_gen: &Arc<AtomicU64>,
) -> Result<(), String> {
    for _ in 0..MAX_SETTLE_RESTARTS {
        restart_codex_process(
            proc_opt,
            cfg,
            state,
            activity,
            child_pid,
            active_transport,
            process_gen,
            OpenReason::Continue,
        )?;
        if !state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pending_profile_reload
        {
            return Ok(());
        }
    }
    Err("Codex's sandbox setting for this folder kept changing while the chat restarted, so the message was not sent. Send it again, or pick a level under Mode in the model list.".to_string())
}

/// What every host asks of Codex, so one answer serves all chats of a shared one.
pub(in crate::acp) fn initialize_params(client: Value) -> Value {
    json!({
        "clientInfo": client,
        "capabilities": {
            "experimentalApi": true,
            // Nothing reads the whole-turn diff Codex re-sends after every file change; it
            // only grew the spool. Output deltas stay on: they keep `lastEventAtMs` fresh
            // through long commands.
            "optOutNotificationMethods": ["turn/diff/updated"],
        },
    })
}

/// Join or start a Codex (`start_codex`) and open the conversation there (`open_in_codex`).
///
/// CDXC:AgentProviders 2026-12-28 WHY:
/// A shared Codex that ends while this chat opens its conversation in it was perhaps ended by just that, so this chat must not take the next one down as well. It is also not this chat's own failure: the host gave up then, and the chat was gone with what it had to say about its unfinished reply. It opens once more in a Codex of its own.
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_and_init_codex(
    cfg: &CodexSpawnConfig,
    resume_thread_id: Option<&str>,
    fork_session: bool,
    reason: OpenReason,
    approval_level: AcpApprovalLevel,
    use_cli_default: bool,
    read_only: bool,
    profile: Option<&'static str>,
    state: &Arc<Mutex<CodexState>>,
    activity: &CodexActivityReporter,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<CodexTransport>>>>,
    process_gen: &Arc<AtomicU64>,
    my_gen: u64,
) -> Result<CodexProcess, String> {
    let first_start = my_gen == 1;
    let mut generation = my_gen;
    let mut ended_on_purpose = 0;
    loop {
        let deny_profiles = cfg.deny_profiles();
        let mut started = start_codex(cfg, deny_profiles.is_some())?;
        let shared = started.agent.is_shared();
        let stdin = std::mem::replace(&mut started.stdin, Box::new(std::io::sink()));
        let transport = Arc::new(CodexTransport::new(stdin, &cfg.spool_session_id, shared));
        let opened = open_in_codex(
            cfg,
            started,
            transport.clone(),
            deny_profiles,
            resume_thread_id,
            fork_session,
            reason,
            approval_level,
            use_cli_default,
            read_only,
            profile,
            state,
            activity,
            child_pid,
            active_transport,
            process_gen,
            generation,
            first_start,
        );
        match opened {
            Err(why) if shared && transport.has_ended() => {
                eprintln!("[Codex Native] The shared Codex ended while this chat opened in it ({why}); trying again.");
                let on_purpose = state
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .goodbye
                    .take()
                    .is_some();
                // Not for ever: what ends it on purpose may come back with every new one.
                ended_on_purpose += usize::from(on_purpose);
                if !on_purpose || ended_on_purpose > 2 {
                    cfg.stop_sharing();
                }
                generation = process_gen.fetch_add(1, Ordering::AcqRel) + 1;
            }
            opened => return opened,
        }
    }
}

/// Run `initialize`/`initialized` with the Codex just started or joined, populate
/// models if needed, and open/resume/fork the thread under the requested profile. Never falls back
/// to a deny-dropping `sandboxPolicy`: a failed resume stops the child and returns `Err`.
#[allow(clippy::too_many_arguments)]
fn open_in_codex(
    cfg: &CodexSpawnConfig,
    started: StartedCodex,
    transport: Arc<CodexTransport>,
    deny_profiles: Option<CodexDenyProfiles>,
    resume_thread_id: Option<&str>,
    fork_session: bool,
    reason: OpenReason,
    approval_level: AcpApprovalLevel,
    use_cli_default: bool,
    read_only: bool,
    profile: Option<&'static str>,
    state: &Arc<Mutex<CodexState>>,
    activity: &CodexActivityReporter,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<CodexTransport>>>>,
    process_gen: &Arc<AtomicU64>,
    my_gen: u64,
    first_start: bool,
) -> Result<CodexProcess, String> {
    let StartedCodex {
        mut agent,
        stdout,
        stderr,
        ..
    } = started;
    child_pid.store(agent.child_pid(), Ordering::Release);
    {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.child_pid = agent.child_pid();
        s.shared_agent = agent.shared_json();
    }
    *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = Some(transport.clone());

    // The first lines Codex prints on stderr, kept for a start that fails before `initialize`.
    let stderr_head: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    // Closed when Codex's stderr ends, so a start that fails can wait for the last lines.
    let (stderr_done_tx, stderr_done) = mpsc::channel::<()>();
    if let Some(stderr) = stderr {
        let t_err = transport.clone();
        let head = stderr_head.clone();
        thread::spawn(move || {
            let _done = stderr_done_tx;
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    t_err.spool_event(&json!({ "stderr": trimmed }));
                    super::startup_error::record_stderr_head_line(&head, trimmed);
                }
            }
        });
    } else {
        drop(stderr_done_tx);
    }

    spawn_codex_stdout_reader(
        stdout,
        transport.clone(),
        state.clone(),
        activity.clone(),
        process_gen.clone(),
        my_gen,
    );

    if let Err(err) = transport.call(
        "initialize",
        initialize_params(crate::acp::client_info()),
        CODEX_RPC_TIMEOUT,
    ) {
        // Bump generation before stopping so the reader's `CodexExitGuard` does not mark
        // `child_exited = true` and kill `acp-host` (keeping `fatalError` visible and
        // Switch to Terminal working).
        process_gen.fetch_add(1, Ordering::AcqRel);
        *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
        state.lock().unwrap_or_else(|p| p.into_inner()).no_agent();
        let exited = agent.exit_of_failed_start(&err);
        stop_codex_gracefully(&transport, &mut agent, child_pid);
        // Codex has stopped; its last stderr lines may still be on their way.
        let _ = stderr_done.recv_timeout(Duration::from_secs(2));
        let said = super::startup_error::stderr_head_text(&stderr_head);
        // CDXC:AgentProviders 2026-11-30 WHY:
        // Review of PR #904: every Codex release before 0.136.0 refuses `--stdio` and exits before `initialize`, so the "Codex needs an update" card (keyed on `CODEX_TOO_OLD_TAIL`) was never reached on a real old Codex; those chats showed "Codex couldn't start". Such a start now ends with the too-old message, which only picks the card: the start has already failed. `--stdio` stays on the command line: the host only runs a Codex that takes it (0.136.0 and newer), and the profile check after the thread opens relies on what those releases report.
        if codex_refused_stdio(&said) {
            eprintln!("[Codex Native] This Codex is too old for the chat: {said}");
            return Err(codex_too_old_message("for this chat"));
        }
        return Err(startup_failure_message(&err, exited, &said));
    }
    let _ = transport.notify("initialized", json!({}));

    // CDXC:AgentProviders 2026-11-30 WHY:
    // A signed-out Codex opened its thread and failed only on the first message ("unauthorized"). `account/read` says so at start (`account: null`, `requiresOpenaiAuth: true`), so the chat shows its sign-in card before anything is sent and the message waits for the sign-in (session_chat_agent_sign_in.rs). Only the first start asks: a restart mid-chat keeps today's path. A Codex that can't answer `account/read` starts as before.
    if first_start && codex_signed_out(&transport) {
        process_gen.fetch_add(1, Ordering::AcqRel);
        *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
        state.lock().unwrap_or_else(|p| p.into_inner()).no_agent();
        stop_codex_gracefully(&transport, &mut agent, child_pid);
        return Err(CODEX_SIGNED_OUT_MESSAGE.to_string());
    }

    let need_models = state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .available_models
        .as_array()
        .is_none_or(Vec::is_empty);
    if need_models {
        // `model/list` is paged: follow `nextCursor` (bounded) so models past the first page
        // reach the picker.
        let mut pages: Vec<Value> = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..10 {
            let params = match cursor.as_deref() {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let Ok(page) = transport.call("model/list", params, CODEX_RPC_TIMEOUT) else {
                break;
            };
            if let Some(data) = page.get("data").and_then(Value::as_array) {
                pages.extend(data.iter().cloned());
            }
            cursor = page
                .get("nextCursor")
                .and_then(Value::as_str)
                .filter(|c| !c.is_empty())
                .map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        if !pages.is_empty() {
            let data = &pages;
            {
                use ghostex_gx_chat_core::menus::catalog::{
                    is_placeholder_model_label, is_placeholder_model_value,
                };
                let mapped: Vec<Value> = data
                    .iter()
                    .filter_map(|m| {
                        let id = m
                            .get("model")
                            .or_else(|| m.get("id"))
                            .and_then(Value::as_str)
                            .filter(|v| !is_placeholder_model_value(v))?;
                        let raw_name = m
                            .get("displayName")
                            .and_then(Value::as_str)
                            .unwrap_or(id);
                        let name = if is_placeholder_model_label(raw_name) {
                            id
                        } else {
                            raw_name
                        };
                        Some(json!({
                            "modelId": id,
                            "name": name,
                            "supportedReasoningEfforts": m.get("supportedReasoningEfforts").cloned().unwrap_or(json!([])),
                            "defaultReasoningEffort": m.get("defaultReasoningEffort").cloned().unwrap_or(Value::Null),
                        }))
                    })
                    .collect();
                state
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .available_models = Value::Array(mapped);
            }
        }
    }

    let (roots, model, dev_instr) = {
        use ghostex_gx_chat_core::menus::catalog::{
            family_and_version, is_placeholder_model_value,
        };
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        if resume_thread_id.is_none()
            && s.current_model
                .as_deref()
                .is_none_or(is_placeholder_model_value)
        {
            let avail = s.available_models.as_array();
            let newest_sol = avail.and_then(|models| {
                models
                    .iter()
                    .filter_map(|m| {
                        let id = m.get("modelId").and_then(Value::as_str)?;
                        let name = m.get("name").and_then(Value::as_str).unwrap_or(id);
                        let (fam, ver) =
                            family_and_version(name).or_else(|| family_and_version(id))?;
                        let words: Vec<&str> = fam.split_whitespace().collect();
                        words.contains(&"sol").then_some((id.to_string(), ver))
                    })
                    .max_by(|a, b| a.1.cmp(&b.1))
                    .map(|(id, _)| id)
            });
            let resolved = newest_sol
                .or_else(|| {
                    avail
                        .and_then(|models| models.first())
                        .and_then(|m| m.get("modelId"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .or_else(|| {
                    crate::agent_model_catalog::preferred_default_model("codex").map(|(v, _, _)| v)
                });
            if let Some(chosen) = resolved {
                s.current_model = Some(chosen);
            }
        }
        (
            s.writable_roots.clone(),
            s.current_model.clone(),
            s.developer_instructions.clone(),
        )
    };
    let keep_cli_default = use_cli_default && !read_only;
    let deny_mode = state.lock().unwrap_or_else(|p| p.into_inner()).deny_mode;
    // Under Keep default with a deny profile, the profile is the Ghostex one as tight as the
    // sandbox Codex's own config asks for in this folder (driver_codex_keep_default.rs).
    let keep_sandbox = (keep_cli_default && deny_mode != CodexDenyMode::None)
        .then(|| read_codex_own_sandbox(&transport, &cfg.cwd));
    // A read that failed starts the chat read-only, and so does a profile of the user's own that
    // cannot be used (below): the chat says which (driver_codex_notices.rs).
    let mut read_only_start = keep_sandbox
        .as_ref()
        .and_then(|(_, failed)| failed.clone())
        .map(notices::ReadOnlyStart::Unreadable);
    // What Codex's config asks for, as read (compared again once the thread is open), and what
    // the chat runs on, which is read-only when a profile of the user's own cannot be run with
    // the deny list in force.
    let keep_sandbox = keep_sandbox.map(|(pick, _)| pick);
    let mut keep_pick = keep_sandbox.clone();
    let keep_api = deny_mode == CodexDenyMode::GbotApi;
    let keep_deny_paths = deny_profiles
        .as_ref()
        .map_or(&[][..], |profiles| profiles.deny_paths.as_slice());
    // The folders a chat on `ghostex-keep` holds in place, and the folders looked at for that
    // (driver_codex_keep_default.rs, `keep_profile_held`).
    let mut keep_held: Vec<String> = Vec::new();
    let mut keep_candidates: Vec<std::path::PathBuf> = Vec::new();
    let mut keep_unread: Option<String> = None;
    let keep_parent = match keep_sandbox.as_ref().map(|pick| &pick.sandbox) {
        Some(keep_default::CodexOwnSandbox::Custom(parent)) if !keep_api => Some(parent.clone()),
        _ => None,
    };
    {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        if s.keep_blocked
            .as_ref()
            .is_some_and(|(parent, _)| Some(parent) != keep_parent.as_ref())
        {
            s.keep_blocked = None;
        }
    }
    if let (Some(parent), true) = (keep_parent.as_deref(), cfg!(target_os = "linux")) {
        let blocked = state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .keep_blocked
            .as_ref()
            .map(|(_, sentence)| sentence.clone());
        let read = match blocked {
            Some(sentence) => Err(KeepUnheld::Unfit(sentence)),
            None => read_keep_held(&transport, &cfg.cwd, parent, keep_deny_paths),
        };
        match read {
            Ok((held, candidates)) => {
                keep_held = held;
                keep_candidates = candidates;
            }
            // Codex ran no command on the profile. A profile Codex cannot load fails the open
            // below as it does in Codex, and a thread that comes back read-only needs nothing
            // held; any other answer starts the chat again read-only.
            Err(KeepUnheld::Unread(why)) => keep_unread = Some(why),
            Err(KeepUnheld::Unfit(sentence)) => {
                eprintln!("[Codex Native] The chat starts read-only. {sentence}");
                read_only_start = Some(notices::ReadOnlyStart::ProfileNotUsed(sentence));
                if let Some(pick) = keep_pick.as_mut() {
                    pick.sandbox = keep_default::CodexOwnSandbox::ReadOnly;
                }
            }
        }
    }
    state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .notices
        .set_read_only_start(read_only_start, &now_iso_rfc3339());
    // The profile the thread opens on, and its table when it is not one of the written ones: a
    // Keep default chat whose own Codex setting is a profile of the user's, or the workspace level
    // with what the user's `[sandbox_workspace_write]` adds (`codex_workspace_extras`).
    let mut keep_workspace_roots: Option<crate::agents::CodexProfileRoots> = None;
    let (effective_profile, own_table) = match keep_pick.as_ref() {
        Some(pick) => {
            let (plain, mut table) = keep_default::keep_default_thread_config(
                &pick.sandbox,
                keep_api,
                keep_deny_paths,
                &keep_held,
            );
            if plain == "ghostex-ws" && pick.workspace != Default::default() {
                let roots = crate::agents::codex_workspace_roots_with(
                    Some(&cfg.cwd),
                    keep_deny_paths,
                    cfg!(target_os = "linux"),
                    &pick.workspace,
                );
                table = crate::agents::codex_profile_table(
                    &crate::agents::codex_workspace_profile(&roots, keep_deny_paths, true),
                );
                keep_workspace_roots = Some(roots);
            }
            (Some(plain), table)
        }
        None => (profile, None),
    };
    let profile_table = match effective_profile {
        Some(plain) => {
            let table = own_table.or_else(|| {
                deny_profiles
                    .as_ref()
                    .and_then(|profiles| profiles.table(plain))
            });
            let Some(table) = table else {
                process_gen.fetch_add(1, Ordering::AcqRel);
                *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
                state.lock().unwrap_or_else(|p| p.into_inner()).no_agent();
                stop_codex_gracefully(&transport, &mut agent, child_pid);
                return Err(format!(
                    "Ghostex could not write the sandbox profile {plain} for this chat, so it was not started."
                ));
            };
            Some((plain, table))
        }
        None => None,
    };
    // Every request that opens a thread defines the profile under a name made for that request
    // alone (`keep_default::thread_profile_config`): the retry after an unarchive and the new
    // thread after a resume that found no saved one each get their own. The thread runs on the
    // name of the last request sent, the one that was answered.
    let skip_project_doc = crate::coordinators::launched_as_v2_coordinator();
    let sent_profile_name: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
    // In a shared Codex the flags and variables of this chat go with its conversation.
    let per_chat = cfg.share.as_ref().filter(|_| agent.is_shared());
    let thread_config = || -> Option<Value> {
        let mut config = Map::new();
        if let Some((plain, table)) = profile_table.as_ref() {
            let name = keep_default::profile_name(plain, &keep_default::fresh_profile_suffix());
            let profile = keep_default::thread_profile_config(&name, table.clone());
            *sent_profile_name.borrow_mut() = Some(name);
            config.extend(profile.as_object().cloned().unwrap_or_default());
        }
        if let Some(share) = per_chat {
            config.extend(share.config.clone());
        }
        if skip_project_doc {
            config.insert("project_doc_max_bytes".to_string(), json!(0));
        }
        (!config.is_empty()).then_some(Value::Object(config))
    };
    // In a shared Codex every conversation has a config, so there only a profile takes its place.
    let names_sandbox = |has_config: bool| {
        let has_other = if per_chat.is_some() {
            profile_table.is_some()
        } else {
            has_config
        };
        !has_other && !keep_cli_default
    };
    let (init_approval, init_reviewer, _) = codex_turn_policies(approval_level, read_only, &roots);
    let init_sandbox_mode = match approval_level {
        AcpApprovalLevel::FullAccess => "danger-full-access",
        AcpApprovalLevel::Ask if read_only => "read-only",
        AcpApprovalLevel::Ask | AcpApprovalLevel::AutoEdits | AcpApprovalLevel::Auto => {
            "workspace-write"
        }
    };

    // Every thread this start opens or resumes also carries the session's standing role.
    let thread_instr = standing_role::thread_instructions(dev_instr.as_deref());
    let open_fresh_thread = || -> Result<Value, String> {
        let mut start_params = Map::new();
        start_params.insert("cwd".to_string(), json!(cfg.cwd));
        if !keep_cli_default {
            start_params.insert("approvalPolicy".to_string(), init_approval.clone());
            start_params.insert("approvalsReviewer".to_string(), json!(init_reviewer));
        }
        let config = thread_config();
        let names_sandbox = names_sandbox(config.is_some());
        if let Some(config) = config {
            start_params.insert("config".to_string(), config);
        }
        if names_sandbox {
            start_params.insert("sandbox".to_string(), json!(init_sandbox_mode));
        }
        if let Some(m) = model
            .as_deref()
            .filter(|s| !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(s))
        {
            start_params.insert("model".to_string(), json!(m));
        }
        if let Some(instr) = thread_instr.as_deref() {
            start_params.insert("developerInstructions".to_string(), json!(instr));
        }
        transport.call(
            "thread/start",
            Value::Object(start_params),
            CODEX_RPC_TIMEOUT,
        )
    };

    let thread_res =
        if let Some(resume_id) = resume_thread_id.map(str::trim).filter(|s| !s.is_empty()) {
            let method = if fork_session {
                "thread/fork"
            } else {
                "thread/resume"
            };
            let resume_params = || -> Value {
                let mut req_params = Map::new();
                req_params.insert("threadId".to_string(), json!(resume_id));
                // Resume may apply the model without a thread/settings/updated event.
                if !fork_session {
                    if let Some(m) = model.as_deref().filter(|m| {
                        !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(m)
                    }) {
                        req_params.insert("model".to_string(), json!(m));
                    }
                }
                req_params.insert("cwd".to_string(), json!(cfg.cwd));
                // We never read `thread.turns` from this reply (the transcript comes from the rollout
                // file), and full-history hydration can make a long thread miss `CODEX_RPC_TIMEOUT`.
                req_params.insert("excludeTurns".to_string(), json!(true));
                if !keep_cli_default {
                    req_params.insert("approvalPolicy".to_string(), init_approval.clone());
                    req_params.insert("approvalsReviewer".to_string(), json!(init_reviewer));
                }
                let config = thread_config();
                let names_sandbox = names_sandbox(config.is_some());
                if let Some(config) = config {
                    req_params.insert("config".to_string(), config);
                }
                if names_sandbox {
                    req_params.insert("sandbox".to_string(), json!(init_sandbox_mode));
                }
                if let Some(instr) = thread_instr.as_deref() {
                    req_params.insert("developerInstructions".to_string(), json!(instr));
                }
                Value::Object(req_params)
            };
            let first = match transport.call(method, resume_params(), CODEX_RPC_TIMEOUT) {
                Err(err)
                    if matches!(reason, OpenReason::Continue)
                        && codex_thread_is_archived_error(&err) =>
                {
                    match transport.call(
                        "thread/unarchive",
                        json!({ "threadId": resume_id }),
                        CODEX_RPC_TIMEOUT,
                    ) {
                        Ok(reply)
                            if reply.pointer("/thread/id").and_then(Value::as_str)
                                == Some(resume_id) =>
                        {
                            transport.call(method, resume_params(), CODEX_RPC_TIMEOUT)
                        }
                        _ => Err(err),
                    }
                }
                other => other,
            };
            match first {
            Ok(res)
                if !fork_session
                    && res.pointer("/thread/id").and_then(Value::as_str) != Some(resume_id) =>
            {
                Err(
                    "Codex did not return the requested conversation. Your message was not sent."
                        .to_string(),
                )
            }
            other => other,
        }
        } else {
            open_fresh_thread()
        };

    let thread_res = match thread_res {
        Ok(res) => res,
        Err(err) => {
            process_gen.fetch_add(1, Ordering::AcqRel);
            *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
            state.lock().unwrap_or_else(|p| p.into_inner()).no_agent();
            stop_codex_gracefully(&transport, &mut agent, child_pid);
            if err == super::codex_share::NOT_STOPPED {
                return Err(err);
            }
            return Err(format!(
                "Codex thread open/resume failed: {}",
                shown_codex_error(&err)
            ));
        }
    };

    let live_profile_name = sent_profile_name.into_inner();
    // CDXC:AgentSandbox 2026-11-30 WHY:
    // Review of PR #904: the reply's sandbox shape alone does not say which profile the thread runs on (a `readOnly` reply fits every profile, and the denied folders are not in it). So the reply's `activePermissionProfile.id` must be the name of the answered request, the profile the request defined. Every release from 0.136.0 reports it on `thread/start`, `thread/resume` and `thread/fork` (measured on 0.136.0 to 0.172.0; a resume in a fresh app-server reports the new request's name), and only those take `--stdio`, so a reply without it is not an old Codex: it is a Codex that opened the thread on its own sandbox instead, which an administrator's limit does (`allowed_sandbox_modes = ["read-only"]` makes 0.140.0 to 0.172.0 open a writable profile's thread plain read-only and name no profile). Both a missing and a different name are refused; a missing one says the computer's Codex settings do not allow the level, without Update Codex, which cannot help.
    if let Some(name) = live_profile_name.as_deref() {
        let refusal = match thread_res
            .pointer("/activePermissionProfile/id")
            .and_then(Value::as_str)
        {
            Some(reported) if reported == name => None,
            Some(reported) => {
                eprintln!(
                    "[Codex Native] The thread was refused: it runs on the profile {reported}, not on {name}, the one its request defined."
                );
                Some(
                    "Codex opened this chat on a different sandbox profile than the one Ghostex asked for, so it was not started. A config file may be choosing the profile: check the .codex/config.toml files in this folder, then try again.".to_string(),
                )
            }
            None => {
                eprintln!(
                    "[Codex Native] The thread was refused: Codex did not open it on the profile {name}; it named no profile (a managed limit such as allowed_sandbox_modes does this). Codex reported: {}",
                    thread_res
                        .get("sandbox")
                        .map(Value::to_string)
                        .unwrap_or_else(|| "no sandbox".to_string())
                );
                // Every level a Native chat can pick is writable, so the way that works is a chat
                // on Keep default, which follows Codex's own settings (measured under
                // `allowed_sandbox_modes = ["read-only"]`: it starts read-only).
                Some(if keep_sandbox.is_some() {
                    "Codex's settings on this computer don't allow the access this folder's Codex config asks for, so the chat was not started. Ask whoever manages Codex here, then try again.".to_string()
                } else {
                    "Codex's settings on this computer don't allow this level, so the chat was not started. Start a new chat on Keep default instead.".to_string()
                })
            }
        };
        if let Some(refusal) = refusal {
            process_gen.fetch_add(1, Ordering::AcqRel);
            *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
            state.lock().unwrap_or_else(|p| p.into_inner()).no_agent();
            stop_codex_gracefully(&transport, &mut agent, child_pid);
            return Err(refusal);
        }
    }

    // A thread on `ghostex-keep`: the folders it was asked to hold must be in force, and its other
    // writable folders must be ones that stay where they are (`keep_default::keep_reply_roots`).
    let mut keep_block_now: Option<(String, String)> = None;
    if let (Some(keep_default::KEEP_CUSTOM_PROFILE), Some(parent), true) = (
        effective_profile,
        keep_parent.as_deref(),
        cfg!(target_os = "linux"),
    ) {
        let read_only =
            thread_res.pointer("/sandbox/type").and_then(Value::as_str) == Some("readOnly");
        let roots = match keep_unread.as_ref() {
            Some(_) if read_only => keep_default::KeepReplyRoots::AsAsked,
            Some(why) => keep_default::KeepReplyRoots::ReadOnly(format!(
                "Ghostex could not read which folders the Codex profile {parent} lets commands write ({why})."
            )),
            None => match keep_default::keep_reply_roots(&thread_res, &keep_held, &keep_candidates) {
                keep_default::KeepReplyRoots::ReadOnly(reason) => {
                    keep_default::KeepReplyRoots::ReadOnly(format!(
                        "The Codex profile {parent} cannot be run with your secret folders kept closed: {reason}."
                    ))
                }
                other => other,
            },
        };
        match roots {
            keep_default::KeepReplyRoots::AsAsked => {}
            keep_default::KeepReplyRoots::NotApplied(what) => {
                eprintln!(
                    "[Codex Native] The thread opened on ghostex-keep was refused ({what}); Codex reported: {}",
                    thread_res
                        .get("sandbox")
                        .map(Value::to_string)
                        .unwrap_or_else(|| "none".to_string())
                );
                process_gen.fetch_add(1, Ordering::AcqRel);
                *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
                state.lock().unwrap_or_else(|p| p.into_inner()).no_agent();
                stop_codex_gracefully(&transport, &mut agent, child_pid);
                return Err(format!(
                    "Codex opened this chat without a folder Ghostex asked it to keep in place ({what}), so it was not started. Try again."
                ));
            }
            keep_default::KeepReplyRoots::ReadOnly(sentence) => {
                eprintln!("[Codex Native] The chat starts again read-only: {sentence}");
                keep_block_now = Some((parent.to_string(), sentence));
            }
        }
    }

    // The thread must show exactly what the profile it was opened on gives (`check_thread_reply`):
    // a config file that adds to that profile is refused here.
    if let Some(plain) = effective_profile {
        let shown = || {
            thread_res
                .get("sandbox")
                .map(Value::to_string)
                .unwrap_or_else(|| "none".to_string())
        };
        let no_roots = crate::agents::CodexProfileRoots::default();
        let roots = keep_workspace_roots
            .as_ref()
            .filter(|_| plain == "ghostex-ws")
            .or_else(|| {
                deny_profiles
                    .iter()
                    .flat_map(|profiles| profiles.roots.iter())
                    .find(|(name, _)| *name == plain)
                    .map(|(_, roots)| roots)
            })
            .unwrap_or(&no_roots);
        match keep_default::check_thread_reply(
            plain,
            &thread_res,
            roots,
            crate::accounts::launch::home().ok().as_deref(),
        ) {
            keep_default::ThreadReplyCheck::AsAsked => {}
            keep_default::ThreadReplyCheck::NotChecked(why) => {
                eprintln!(
                    "[Codex Native] The thread's sandbox was not compared with {plain} ({why}); Codex reported: {}",
                    shown()
                );
            }
            keep_default::ThreadReplyCheck::Wider(extra) => {
                eprintln!(
                    "[Codex Native] The thread opened on {plain} was refused ({extra}); Codex reported: {}",
                    shown()
                );
                process_gen.fetch_add(1, Ordering::AcqRel);
                *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
                state.lock().unwrap_or_else(|p| p.into_inner()).no_agent();
                stop_codex_gracefully(&transport, &mut agent, child_pid);
                return Err(format!(
                    "Codex opened this chat with more access than Ghostex asked for ({extra}), so it was not started. A config file may be adding to Ghostex's sandbox profile: check the .codex/config.toml files in this folder, then try again."
                ));
            }
        }
    }
    // The second look: no config file may hold a table under the name the thread was opened on
    // (`keep_default::profile_named_in_files`).
    if let Some(name) = live_profile_name.as_deref() {
        match transport.call_with_code(
            "config/read",
            json!({ "cwd": cfg.cwd, "includeLayers": false }),
            CODEX_RPC_TIMEOUT,
        ) {
            Ok(config) => {
                if let Some(keys) = keep_default::profile_named_in_files(&config, name) {
                    eprintln!(
                        "[Codex Native] The thread was refused: Codex's config files add to its sandbox profile ({keys})."
                    );
                    process_gen.fetch_add(1, Ordering::AcqRel);
                    *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
                    state.lock().unwrap_or_else(|p| p.into_inner()).no_agent();
                    stop_codex_gracefully(&transport, &mut agent, child_pid);
                    return Err(
                        "A Codex config file adds to the sandbox profile Ghostex wrote for this chat, so it was not started. Check the .codex/config.toml files in this folder and in your home folder, then try again.".to_string(),
                    );
                }
            }
            // No answer is no look, so the thread is not used either way. A Codex that does not
            // know the request is an old one, and the card says so
            // (`startup_error::CODEX_TOO_OLD_TAIL`).
            Err(err) if codex_lacks_method(&err, "config/read") => {
                eprintln!(
                    "[Codex Native] The thread was refused: this Codex has no config/read, so its config files could not be compared with the thread's sandbox profile."
                );
                process_gen.fetch_add(1, Ordering::AcqRel);
                *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
                state.lock().unwrap_or_else(|p| p.into_inner()).no_agent();
                stop_codex_gracefully(&transport, &mut agent, child_pid);
                return Err(codex_too_old_message(
                    "for Ghostex to check this chat's sandbox settings",
                ));
            }
            // With the default Codex was started on, the config that just opened a thread reads
            // again, so any other failure is not an ordinary one.
            Err(err) => {
                let err = shown_codex_error(&err.message);
                eprintln!(
                    "[Codex Native] The thread was refused: Codex's config files could not be compared with its sandbox profile ({err})."
                );
                process_gen.fetch_add(1, Ordering::AcqRel);
                *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
                state.lock().unwrap_or_else(|p| p.into_inner()).no_agent();
                stop_codex_gracefully(&transport, &mut agent, child_pid);
                return Err(format!(
                    "Ghostex could not check Codex's config files against this chat's sandbox profile ({err}), so it was not started. Try again."
                ));
            }
        }
    }

    let thread_id = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        let tid = thread_res
            .pointer("/thread/id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                if fork_session {
                    None
                } else {
                    resume_thread_id.map(str::to_string)
                }
            });
        s.unprompted = resume_thread_id.is_none();
        s.thread_id = tid.clone();
        s.thread_path = thread_res
            .pointer("/thread/path")
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Some(actual) = thread_res
            .get("model")
            .and_then(Value::as_str)
            .filter(|m| !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(m))
        {
            if s.current_model
                .as_deref()
                .is_none_or(ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value)
                || (!fork_session
                    && resume_thread_id.is_some()
                    && thread_res.pointer("/thread/id").and_then(Value::as_str) == resume_thread_id)
            {
                s.current_model = Some(actual.to_string());
            }
        }
        if s.current_effort.is_none() {
            s.current_effort = thread_res
                .get("reasoningEffort")
                .and_then(Value::as_str)
                .filter(|e| !e.trim().is_empty())
                .map(str::to_string)
                .or_else(|| {
                    let cur = s.current_model.as_deref()?;
                    s.available_models.as_array()?.iter().find_map(|m| {
                        (m.get("modelId").and_then(Value::as_str) == Some(cur))
                            .then(|| m.get("defaultReasoningEffort").and_then(Value::as_str))
                            .flatten()
                            .filter(|e| !e.trim().is_empty())
                            .map(str::to_string)
                    })
                })
                .or_else(|| {
                    crate::agent_model_catalog::resolve_acp_model(
                        "codex",
                        s.current_model.as_deref(),
                        None,
                        s.available_models.as_array().map(Vec::as_slice),
                    )
                    .and_then(|(_, _, effort)| effort)
                });
        }
        s.turn_options.thread_service_tier = thread_res
            .get("serviceTier")
            .and_then(Value::as_str)
            .map(str::to_string);
        if keep_cli_default {
            s.approval_level = codex_thread_policy_to_approval_level(
                thread_res.get("approvalPolicy"),
                thread_res.get("approvalsReviewer").and_then(Value::as_str),
                thread_res.get("sandbox"),
            );
        }
        s.active_profile = effective_profile;
        s.pending_profile_reload = false;
        s.fatal_error = None;
        s.child_exited = false;
        tid
    };

    // Opening a thread can make Codex trust the folder, which turns its project config on. If
    // that changed the sandbox Codex asks for, the app-server starts again on the matching profile
    // before the next turn runs (`pending_profile_reload`), so no turn runs on the earlier one.
    if let Some(before) = keep_sandbox.as_ref() {
        if &read_codex_own_sandbox(&transport, &cfg.cwd).0 != before {
            state
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .pending_profile_reload = true;
        }
    }
    // A profile of the user's own that cannot be run with the deny list in force: the chat starts
    // again read-only before a turn runs (`keep_blocked`).
    if let Some(blocked) = keep_block_now {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.keep_blocked = Some(blocked);
        s.pending_profile_reload = true;
    }

    if fork_session && thread_id.is_none() {
        process_gen.fetch_add(1, Ordering::AcqRel);
        *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
        state.lock().unwrap_or_else(|p| p.into_inner()).no_agent();
        stop_codex_gracefully(&transport, &mut agent, child_pid);
        return Err("Codex thread/fork did not return a forked thread id.".to_string());
    }

    Ok(CodexProcess { agent, transport })
}

/// Wait briefly if `turn/start` is still in flight so `active_turn_id` can arrive, then cancel
/// any pending approvals, send `turn/interrupt`, and wait within a single shared budget for
/// `turn/completed`.
pub(super) fn interrupt_active_codex_turn(
    proc_opt: &Option<CodexProcess>,
    state: &Arc<Mutex<CodexState>>,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let id_wait_until = (Instant::now() + Duration::from_secs(1)).min(deadline);
    while Instant::now() < id_wait_until {
        let s = state.lock().unwrap_or_else(|p| p.into_inner());
        if !s.working || s.active_turn_id.is_some() || !s.awaiting_turn_start {
            break;
        }
        drop(s);
        thread::sleep(Duration::from_millis(25));
    }
    if let Some(proc) = proc_opt.as_ref() {
        cancel_all_pending_codex(&proc.transport, state);
        let (tid_opt, turn_id_opt, still_working) = {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            if s.working {
                s.last_turn_interrupted = true;
                if s.recovery.take().is_some_and(|r| r.waiting()) {
                    s.working = false;
                    s.clear_live_turn_output();
                }
            }
            (s.thread_id.clone(), s.active_turn_id.clone(), s.working)
        };
        if still_working {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let interrupted_ok = if let (Some(tid_int), Some(turn_id)) = (tid_opt, turn_id_opt) {
                if let Err(err) = proc.transport.call(
                    "turn/interrupt",
                    json!({ "threadId": tid_int, "turnId": turn_id }),
                    remaining.min(Duration::from_secs(3)),
                ) {
                    eprintln!("[Codex Native] Warning: turn/interrupt failed: {err}");
                    false
                } else {
                    true
                }
            } else {
                false
            };
            // Even when `turn/interrupt` returns an error (for example because the turn finished
            // just before the RPC arrived), wait briefly for `turn/completed` to clear `working`
            // before forcing a process restart.
            let wait_until = if interrupted_ok {
                deadline
            } else {
                (Instant::now() + Duration::from_millis(400)).min(deadline)
            };
            while Instant::now() < wait_until {
                if !state.lock().unwrap_or_else(|p| p.into_inner()).working {
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
        }
    }
}

/// Stop the current `codex app-server` (if running) under a new generation and restart + resume
/// the thread with the current server-generated approval level and deny profile. Fails closed: if
/// restarting/resuming fails, `*proc_opt` stays `None` and `s.fatal_error` records the error so
/// the session errors visibly rather than running under a looser profile.
#[allow(clippy::too_many_arguments)]
pub(super) fn restart_codex_process(
    proc_opt: &mut Option<CodexProcess>,
    cfg: &CodexSpawnConfig,
    state: &Arc<Mutex<CodexState>>,
    activity: &CodexActivityReporter,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<CodexTransport>>>>,
    process_gen: &Arc<AtomicU64>,
    reason: OpenReason,
) -> Result<(), String> {
    let new_gen = process_gen.fetch_add(1, Ordering::AcqRel) + 1;
    *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
    if let Some(mut old) = proc_opt.take() {
        cancel_all_pending_codex(&old.transport, state);
        stop_codex_gracefully(&old.transport, &mut old.agent, child_pid);
    }
    let (resume_id, level, use_cli_default, read_only, next_profile, cut_off) = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        let cut_off = std::mem::take(&mut s.cut_off);
        s.working = false;
        s.compacting = false;
        s.compacting_started_at = None;
        s.no_agent();
        s.recovery = None;
        s.child_exited = false;
        s.fatal_error = None;
        s.last_error = None;
        s.last_turn_stop_error = None;
        s.awaiting_turn_start = false;
        s.active_turn_id = None;
        s.file_change_items.clear();
        s.pending_requests.clear();
        s.clear_live_turn_output();
        // Before Codex starts, so the chat hears it also when that fails.
        if cut_off {
            s.tell_cut_off();
        }
        s.goodbye = None;
        s.notices.set_not_stopped(None);
        let prof = desired_codex_profile(s.deny_mode, s.approval_level, s.read_only);
        (
            s.thread_id.clone().filter(|_| !s.unprompted),
            s.approval_level,
            s.use_cli_default,
            s.read_only,
            prof,
            cut_off,
        )
    };
    if cut_off {
        activity.sync();
    }
    match spawn_and_init_codex(
        cfg,
        resume_id.as_deref(),
        false,
        reason,
        level,
        use_cli_default,
        read_only,
        next_profile,
        state,
        activity,
        child_pid,
        active_transport,
        process_gen,
        new_gen,
    ) {
        Ok(next_proc) => {
            *proc_opt = Some(next_proc);
            activity.sync();
            Ok(())
        }
        Err(err) => {
            {
                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                if err == super::codex_share::NOT_STOPPED {
                    s.notices.set_not_stopped(Some(&now_iso_rfc3339()));
                } else {
                    s.fatal_error = Some(err.clone());
                }
                s.working = false;
            }
            activity.sync();
            Err(err)
        }
    }
}
