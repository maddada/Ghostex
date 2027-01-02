//! Native Muse Code (Meta) driver for `ghostex acp-host --agent muse`, over the Muse Session
//! Protocol (MSP) that `muse serve` speaks on stdio.
//!
//! CDXC:AgentProviders 2026-11-29 WHY: Muse Code has its own protocol (MSP, JSON-RPC 2.0), not ACP.
//! The driver runs inside gxserver's `acp-host` in Rust on Meta's own `muse-code-sdk` crate rather
//! than beside gxserver on their Node SDK: Ghostex ships and starts no JavaScript runtime for its
//! hosts, a Node helper would be a second process to package, pin and keep alive inside `zmx`, and
//! the crate is the same SDK (same release train, same schema fingerprint). It uses the crate's
//! public connection layer (framing, `initialize` handshake, request matching, wire types) and sends
//! the session methods itself, because the crate's high-level `Session` in 1.4.25 has no interrupt,
//! model or approval-mode calls and names itself instead of Ghostex in the handshake.
//! SEE-ALSO: server/src/session_chat_muse.rs (reads the transcript this driver writes),
//! server/src/acp/spec.rs (`MUSE_SPEC`), packages/shared/agent-cli-catalog.json (`muse`).

mod events;
pub(crate) mod mirror;
mod state;
mod wire;

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{json, Value};

use super::approval::AcpApprovalLevel;
use super::host::{
    exec_interactive_cli, now_ms, GxserverEndpoint, HostArgs, TerminationSignalGuard,
    POLL_RETRY_DELAY,
};
use super::spec::{build_acp_server_argv, AcpAgentSpec};

use events::{approve_once_choice, decide, reject_choice, spawn_event_loop};
use state::{MuseActivityReporter, MusePending, MuseState, MUSE_EFFORTS};
use wire::{spawn_muse_serve, MuseWire, MSP_REQUEST_TIMEOUT};

/// The MSP approval mode the session runs in for a Ghostex level (`None`: Muse Code's own).
///
/// CDXC:NativeApprovals 2026-11-29 WHY: Muse Code's default (`onRequest`, sandboxed) runs writes
/// and commands inside its sandbox without asking. Ask, Auto-edits and read-only need it to ask
/// first (`promptUnmatched`, Muse's "untrusted"), Auto keeps Muse's own judgement, and Full access
/// stops the asking while the sandbox stays. Keep default sends nothing, like the CLI.
fn msp_approval_mode(level: Option<AcpApprovalLevel>, read_only: bool) -> Option<&'static str> {
    if read_only {
        return Some("promptUnmatched");
    }
    match level? {
        AcpApprovalLevel::Ask | AcpApprovalLevel::AutoEdits => Some("promptUnmatched"),
        AcpApprovalLevel::Auto => Some("onRequest"),
        AcpApprovalLevel::FullAccess => Some("allowAll"),
    }
}

fn set_approval_mode(wire: &MuseWire, session_id: &str, mode: &str) {
    let params = json!({ "sessionId": session_id, "commandId": wire.command_id(), "mode": mode });
    if let Err(err) = wire.request("session/setApprovalMode", params, MSP_REQUEST_TIMEOUT) {
        eprintln!("[Native] Muse Code kept its own approval mode ({err}).");
    }
}

fn lock(state: &Arc<Mutex<MuseState>>) -> std::sync::MutexGuard<'_, MuseState> {
    state.lock().unwrap_or_else(|p| p.into_inner())
}

/// Start a new session, or open `resume_id` again; `None` when Muse Code refused both.
fn open_session(
    wire: &MuseWire,
    state: &Arc<Mutex<MuseState>>,
    cwd: &str,
    resume_id: Option<&str>,
    fork_from: Option<&str>,
    model: Option<&str>,
    approval_mode: Option<&str>,
) -> Result<(String, bool), String> {
    if let Some(source) = fork_from.filter(|id| mirror::is_safe_session_id(id)) {
        let params = json!({
            "sessionId": source,
            "commandId": wire.command_id(),
            "excludeItems": true,
        });
        match wire.request("session/fork", params, wire::MSP_STARTUP_TIMEOUT) {
            Ok(result) => {
                let forked = result
                    .pointer("/session/sessionId")
                    .and_then(Value::as_str)
                    .filter(|id| mirror::is_safe_session_id(id))
                    .map(str::to_string);
                if let Some(id) = forked {
                    if let Some(session) = result.get("session") {
                        lock(state).apply_session(session);
                    }
                    mirror::copy_for_fork(source, &id);
                    return Ok((id, true));
                }
                eprintln!("[Native] Muse Code forked {source} without a new id; starting a new conversation...");
            }
            Err(err) => {
                eprintln!("[Native] Muse Code could not fork {source} ({err}); starting a new conversation...");
            }
        }
    }
    if let Some(id) = resume_id.filter(|id| mirror::is_safe_session_id(id)) {
        let params = json!({
            "sessionId": id,
            "commandId": wire.command_id(),
            "excludeItems": true,
        });
        match wire.request("session/resume", params, wire::MSP_STARTUP_TIMEOUT) {
            Ok(result) => {
                if let Some(session) = result.get("session") {
                    lock(state).apply_session(session);
                }
                return Ok((id.to_string(), true));
            }
            Err(err) => {
                eprintln!("[Native] Muse Code could not reopen {id} ({err}); starting a new conversation...");
            }
        }
    }
    let mut params = json!({
        "commandId": wire.command_id(),
        "workspaceRoot": cwd,
    });
    if let Some(model) = model {
        params["modelId"] = json!(model);
    }
    if let Some(mode) = approval_mode {
        params["approvalMode"] = json!(mode);
    }
    let result = wire.request("session/start", params, wire::MSP_STARTUP_TIMEOUT)?;
    let session = result
        .get("session")
        .ok_or_else(|| "Muse Code started no session.".to_string())?;
    lock(state).apply_session(session);
    session
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|id| mirror::is_safe_session_id(id))
        .map(|id| (id.to_string(), false))
        .ok_or_else(|| "Muse Code started a session without a usable id.".to_string())
}

/// Read the image attachments a chat message carries as MSP `image` parts.
fn image_parts(
    paths: &crate::paths::GxserverPaths,
    images: &[String],
) -> Result<Vec<Value>, String> {
    let mut parts = Vec::with_capacity(images.len());
    for raw in images {
        let (bytes, mime) = super::read_validated_acp_image(paths, raw)?;
        parts.push(json!({
            "type": "image",
            "mediaType": mime,
            "base64Data": base64::engine::general_purpose::STANDARD.encode(bytes),
        }));
    }
    Ok(parts)
}

/// `/compact` (with nothing after it) asks Muse Code to compact the conversation.
fn is_compact_command(text: &str) -> bool {
    text.trim().eq_ignore_ascii_case("/compact")
}

fn apply_model_and_effort(
    wire: &MuseWire,
    state: &Arc<Mutex<MuseState>>,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<(), String> {
    let session_id = lock(state).native_session_id.clone().unwrap_or_default();
    if let Some(wanted) = model.map(str::trim).filter(|m| {
        !m.is_empty() && !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(m)
    }) {
        let target = lock(state).resolve_model(wanted);
        let (model_id, label, provider) = match target {
            Some(m) => (m.id, Some(m.label), m.provider),
            None => (wanted.to_string(), None, None),
        };
        let mut selection = json!({ "modelId": model_id });
        if let Some(label) = label {
            selection["displayLabel"] = json!(label);
        }
        if let Some(provider) = provider {
            selection["providerId"] = json!(provider);
        }
        let params = json!({
            "sessionId": session_id,
            "commandId": wire.command_id(),
            "model": selection,
        });
        wire.request("session/setModel", params, MSP_REQUEST_TIMEOUT)?;
        let mut s = lock(state);
        s.current_model = Some(model_id);
        s.usage_window_size = s.current_model_row().and_then(|m| m.context_window);
    }
    if let Some(effort) = effort.map(str::trim).filter(|e| !e.is_empty()) {
        let lower = effort.to_ascii_lowercase();
        if ghostex_gx_chat_core::menus::catalog::is_placeholder_effort_value(&lower) {
            lock(state).current_effort = None;
        } else if MUSE_EFFORTS.contains(&lower.as_str()) {
            lock(state).current_effort = Some(lower);
        } else {
            return Err(format!("Muse Code has no {effort} effort."));
        }
    }
    Ok(())
}

/// Wait up to `timeout` for the running turn to settle.
fn wait_idle(state: &Arc<Mutex<MuseState>>, timeout: Duration) {
    let until = Instant::now() + timeout;
    while Instant::now() < until {
        if !lock(state).working {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn interrupt(wire: &MuseWire, state: &Arc<Mutex<MuseState>>) {
    let (session_id, turn) = {
        let mut s = lock(state);
        if s.working || s.is_compacting {
            s.last_turn_interrupted = true;
        }
        (s.native_session_id.clone(), s.active_turn_id.clone())
    };
    let Some(session_id) = session_id else {
        return;
    };
    let mut params = json!({ "sessionId": session_id, "commandId": wire.command_id() });
    if let Some(turn) = turn {
        params["turnId"] = json!(turn);
    }
    if let Err(err) = wire.request("turn/interrupt", params, Duration::from_secs(5)) {
        eprintln!("[Native] Muse Code did not stop the turn: {err}");
    }
}

pub(super) fn run(spec: &'static AcpAgentSpec, parsed: HostArgs) -> i32 {
    let cwd_path = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let cwd = cwd_path.to_string_lossy().to_string();
    let endpoint = GxserverEndpoint::from_env_or_secret_file(parsed.channel_secret_file.as_deref());
    let gx_paths = crate::paths::get_gxserver_paths(None);

    println!("Ghostex Native Host · {} · Starting...", spec.display_name);
    let _ = std::io::stdout().flush();

    let signal_guard = TerminationSignalGuard::install();
    let Some((envs, prog, base_argv)) =
        build_acp_server_argv(spec, parsed.cli_command.as_deref(), &parsed.profile)
    else {
        let msg = "Invalid Native host command for Muse Code";
        eprintln!("{msg}");
        super::host::report_driver_startup_error(endpoint.as_ref(), spec.family, msg, false);
        return 1;
    };
    let record_target = endpoint
        .as_ref()
        .map(super::child_lifetime::ChildRecordTarget::from_endpoint);

    let (mut child, mut child_lifetime, wire) =
        match spawn_muse_serve(&prog, &base_argv, &envs, &cwd, record_target.as_ref()) {
            Ok(parts) => parts,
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
    if let Some(warning) = wire.fingerprint_warning.as_deref() {
        eprintln!(
            "[Native] Muse Code {} speaks a newer protocol than Ghostex knows ({warning}).",
            wire.server_version.as_deref().unwrap_or("?")
        );
    }
    if let Some(stderr) = child.stderr.take() {
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if !line.trim().is_empty() {
                    eprintln!("[muse] {}", line.trim_end());
                }
            }
        });
    }

    // Keep default (no `--approval-level`) leaves Muse Code's own approval mode alone and shows
    // the user whatever it asks about (CDXC:NativeApprovals 2026-11-25 in `acp/cli_default.rs`).
    let initial_level = parsed
        .approval_level
        .or_else(|| parsed.read_only.then_some(AcpApprovalLevel::Ask));
    let state = Arc::new(Mutex::new(MuseState::new(
        initial_level,
        parsed.read_only,
        child.id(),
    )));
    let activity = MuseActivityReporter::start(endpoint.clone(), state.clone());
    spawn_event_loop(wire.clone(), state.clone(), activity.clone());

    let approval_mode = msp_approval_mode(initial_level, parsed.read_only);
    let source_id = parsed
        .resume_session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let resume_id = source_id.filter(|_| !parsed.fork_session);
    let fork_from = source_id.filter(|_| parsed.fork_session);
    let (session_id, carried_over) = match open_session(
        &wire,
        &state,
        &cwd,
        resume_id,
        fork_from,
        parsed.model.as_deref(),
        approval_mode,
    ) {
        Ok(opened) => opened,
        Err(err) => {
            eprintln!("Muse Code could not start a session: {err}");
            super::host::report_driver_startup_error(
                endpoint.as_ref(),
                spec.family,
                &err,
                super::startup_error::looks_like_auth_error(&err),
            );
            wire.close();
            super::child_lifetime::force_kill_child(&mut child);
            child_lifetime.cleanup();
            return 1;
        }
    };
    lock(&state).transcript_path = Some(mirror::mirror_path(&session_id));
    let model = lock(&state).current_model.clone();
    mirror::note_session(&mirror::mirror_path(&session_id), &cwd, model.as_deref());
    if carried_over {
        if let Some(mode) = approval_mode {
            set_approval_mode(&wire, &session_id, mode);
        }
        // Cards that were waiting when the host last stopped.
        if let Ok(pending) = wire.request(
            "approval/listPending",
            json!({ "sessionId": session_id }),
            MSP_REQUEST_TIMEOUT,
        ) {
            let mut s = lock(&state);
            for approval in pending["approvals"].as_array().into_iter().flatten() {
                s.pending.push_back(MusePending::Approval(approval.clone()));
            }
            for question in pending["userInputs"].as_array().into_iter().flatten() {
                s.pending.push_back(MusePending::Question(question.clone()));
            }
        }
    }
    if let Ok(models) = wire.request(
        "model/list",
        json!({ "sessionId": session_id }),
        MSP_REQUEST_TIMEOUT,
    ) {
        lock(&state).apply_model_list(&models);
    }
    if carried_over && parsed.model.is_some() {
        if let Err(err) = apply_model_and_effort(&wire, &state, parsed.model.as_deref(), None) {
            eprintln!("[Native] Warning: could not apply the Muse Code model: {err}");
        }
    }
    if let Err(err) = apply_model_and_effort(&wire, &state, None, parsed.effort.as_deref()) {
        eprintln!("[Native] Warning: {err}");
    }

    println!(
        "Ghostex Native Host · {} · Ready (conversation: {session_id})",
        spec.display_name
    );
    println!("Use Chat View to talk with this agent, or switch to Terminal to open Terminal mode.");
    let _ = std::io::stdout().flush();
    activity.sync();

    let shutting_down = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    {
        let down = shutting_down.clone();
        let ep_sig = endpoint.clone();
        let target_sig = record_target.clone();
        let pid = child.id();
        thread::spawn(move || {
            if super::host::wait_for_termination(&down) {
                down.store(true, Ordering::Release);
                super::child_lifetime::terminate_child_on_host_signal(pid, target_sig.as_ref());
                if let Some(ep) = ep_sig.as_ref() {
                    ep.close_channel();
                }
                std::process::exit(143);
            }
        });
    }

    let capabilities = json!([
        "acp",
        "send",
        "steer",
        "abort",
        "interrupt_only",
        "approve",
        "answer_question",
        "model",
        "mode",
        "state",
        "switch_to_cli",
        "mid_turn_send",
    ]);
    let mut switch_to_cli_requested = false;
    let mut reconnecting = false;

    loop {
        if shutting_down.load(Ordering::Acquire) {
            break;
        }
        if lock(&state).child_exited || matches!(child.try_wait(), Ok(Some(_))) {
            println!("\r\n[Native] Muse Code exited.");
            {
                let s = lock(&state);
                // Seen here before its output ended (events.rs).
                if !s.child_exited {
                    crate::acp::out_of_memory::agent_output_ended(s.working);
                }
            }
            crate::acp::out_of_memory::ending(&mut child).report(
                endpoint.as_ref(),
                spec.family,
                crate::acp::out_of_memory::Next::WaitsForMessage,
            );
            break;
        }
        crate::acp::out_of_memory::look();
        let Some(ep) = endpoint.as_ref() else {
            thread::sleep(Duration::from_millis(500));
            continue;
        };
        let mut poll_params = json!({
            "action": "poll",
            "sessionRef": ep.session_ref,
            "agent": "acp:muse",
            "pid": std::process::id(),
            "instance": ep.instance,
            "version": 1,
            "capabilities": capabilities,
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
                let desired = resp
                    .pointer("/result/desiredApprovalLevel")
                    .or_else(|| resp.get("desiredApprovalLevel"))
                    .and_then(Value::as_str)
                    .and_then(AcpApprovalLevel::parse);
                if let Some(level) = desired {
                    let changed = lock(&state).approval_level != Some(level);
                    if changed {
                        lock(&state).approval_level = Some(level);
                        if let Some(mode) = msp_approval_mode(Some(level), parsed.read_only) {
                            set_approval_mode(&wire, &session_id, mode);
                        }
                    }
                }
                if reconnecting || newly_registered || desired.is_some() {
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

        for cmd in commands {
            let id = cmd.get("id").and_then(Value::as_str).unwrap_or_default();
            let kind = cmd.get("kind").and_then(Value::as_str).unwrap_or_default();
            let params = cmd.get("params").cloned().unwrap_or(Value::Null);
            match kind {
                "state" => {
                    let snap = lock(&state).snapshot_json();
                    ep.ack(id, true, snap, None);
                }
                "abort" | "interrupt_only" => {
                    interrupt(&wire, &state);
                    if kind == "interrupt_only" {
                        ep.ack(id, true, json!({ "requested": true }), None);
                        continue;
                    }
                    wait_idle(&state, Duration::from_secs(3));
                    {
                        let mut s = lock(&state);
                        s.working = false;
                        s.is_compacting = false;
                        s.clear_live_turn_output();
                    }
                    activity.sync();
                    ep.ack(id, true, json!({ "aborted": true }), None);
                }
                "approve" => {
                    let wanted = params
                        .get("toolUseId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let pending = {
                        let mut s = lock(&state);
                        s.pending
                            .iter()
                            .position(|p| {
                                !p.is_question() && wanted.is_none_or(|w| p.item_id() == Some(w))
                            })
                            .and_then(|idx| s.pending.remove(idx))
                    };
                    let Some(MusePending::Approval(request)) = pending else {
                        let msg = if wanted.is_some() {
                            "That Native approval request is no longer pending."
                        } else {
                            "No pending Native approval."
                        };
                        ep.ack(id, false, Value::Null, Some(msg));
                        continue;
                    };
                    let offered = |choice: &str| {
                        request["availableChoices"]
                            .as_array()
                            .is_some_and(|all| all.iter().any(|c| c["choiceId"] == choice))
                    };
                    let explicit = params
                        .get("optionId")
                        .and_then(Value::as_str)
                        .filter(|choice| offered(choice))
                        .map(str::to_string);
                    let decision = params
                        .get("decision")
                        .and_then(Value::as_str)
                        .unwrap_or("allow")
                        .trim()
                        .to_ascii_lowercase();
                    let choice = explicit.or_else(|| match decision.as_str() {
                        "allow" | "allow_once" | "1" | "y" | "yes" => approve_once_choice(&request),
                        "always" | "allow_always" | "2" => events::session_choice(&request)
                            .or_else(|| approve_once_choice(&request)),
                        _ => reject_choice(&request),
                    });
                    let Some(choice) = choice else {
                        lock(&state)
                            .pending
                            .push_front(MusePending::Approval(request));
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Muse Code offered no such answer."),
                        );
                        continue;
                    };
                    let feedback = params.get("feedback").and_then(Value::as_str);
                    decide(&wire, &request, &choice, feedback);
                    activity.sync();
                    ep.ack(id, true, json!({ "answered": true }), None);
                }
                "answer_question" => {
                    let wanted = params
                        .get("toolUseId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let pending = {
                        let mut s = lock(&state);
                        s.pending
                            .iter()
                            .position(|p| {
                                p.is_question() && wanted.is_none_or(|w| p.item_id() == Some(w))
                            })
                            .and_then(|idx| s.pending.remove(idx))
                    };
                    let Some(MusePending::Question(request)) = pending else {
                        ep.ack(id, false, Value::Null, Some("NO_PENDING_QUESTION"));
                        continue;
                    };
                    let answers = question_answers(&request, &params);
                    let body = json!({
                        "sessionId": request.get("sessionId"),
                        "commandId": wire.command_id(),
                        "userInputId": request.get("userInputId"),
                        "answers": answers,
                    });
                    match wire.request("userInput/answer", body, MSP_REQUEST_TIMEOUT) {
                        Ok(_) => {
                            activity.sync();
                            ep.ack(id, true, json!({ "answered": true }), None);
                        }
                        Err(err) => {
                            lock(&state)
                                .pending
                                .push_front(MusePending::Question(request));
                            ep.ack(id, false, Value::Null, Some(&err));
                        }
                    }
                }
                "model" => {
                    let model = params.get("model").and_then(Value::as_str);
                    let effort = params.get("effort").and_then(Value::as_str);
                    match apply_model_and_effort(&wire, &state, model, effort) {
                        Ok(()) => {
                            let snap = lock(&state).snapshot_json();
                            ep.ack(id, true, snap, None);
                        }
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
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
                    lock(&state).approval_level = Some(level);
                    if let Some(msp_mode) = msp_approval_mode(Some(level), parsed.read_only) {
                        set_approval_mode(&wire, &session_id, msp_mode);
                    }
                    let snap = lock(&state).snapshot_json();
                    ep.ack(id, true, snap, None);
                }
                "steer" | "send" => {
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
                    let interrupt_first = kind == "send"
                        && params.get("interrupt").and_then(Value::as_bool) == Some(true);
                    let (working, waiting) = {
                        let s = lock(&state);
                        (s.working, !s.pending.is_empty())
                    };
                    if kind == "send" && !interrupt_first && waiting {
                        ep.ack(id, false, Value::Null, Some("ACP_AGENT_WAITING_INPUT"));
                        continue;
                    }
                    if images.is_empty() && is_compact_command(&text) {
                        let body =
                            json!({ "sessionId": session_id, "commandId": wire.command_id() });
                        match wire.request("session/compact", body, MSP_REQUEST_TIMEOUT) {
                            Ok(_) => {
                                activity.sync();
                                ep.ack(
                                    id,
                                    true,
                                    json!({ "accepted": true, "sessionId": session_id }),
                                    None,
                                );
                            }
                            Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                        }
                        continue;
                    }
                    let mut input = match image_parts(&gx_paths, &images) {
                        Ok(parts) => parts,
                        Err(err) => {
                            ep.ack(id, false, Value::Null, Some(&err));
                            continue;
                        }
                    };
                    if !text.trim().is_empty() {
                        input.insert(0, json!({ "type": "text", "text": text }));
                    }
                    if input.is_empty() {
                        ep.ack(id, false, Value::Null, Some("Nothing to send."));
                        continue;
                    }
                    if working && interrupt_first {
                        interrupt(&wire, &state);
                        wait_idle(&state, Duration::from_secs(3));
                    }
                    let mid_turn = working && !interrupt_first;
                    let mut body = json!({
                        "sessionId": session_id,
                        "commandId": wire.command_id(),
                        "input": input,
                    });
                    // A message sent while Muse Code works joins the running turn (`steer`).
                    if mid_turn {
                        body["ifBusy"] = json!("steer");
                    }
                    if let Some(effort) = lock(&state).current_effort.clone() {
                        body["reasoningEffort"] = json!(effort);
                    }
                    {
                        let mut s = lock(&state);
                        s.working = true;
                        s.last_error = None;
                        if !mid_turn {
                            s.last_turn_interrupted = false;
                            s.clear_live_turn_output();
                        }
                    }
                    match wire.request("turn/start", body, MSP_REQUEST_TIMEOUT) {
                        Ok(result) => {
                            if !mid_turn {
                                if let Some(turn) = result.get("turnId").and_then(Value::as_str) {
                                    let mut s = lock(&state);
                                    if s.active_turn_id.is_none() {
                                        s.active_turn_id = Some(turn.to_string());
                                    }
                                }
                                println!("\r\n[Native] Turn started...");
                            } else {
                                println!("\r\n[Native] Delivered mid-turn message...");
                            }
                            let _ = std::io::stdout().flush();
                            activity.sync();
                            ep.ack(
                                id,
                                true,
                                json!({ "accepted": true, "midTurn": mid_turn, "sessionId": session_id }),
                                None,
                            );
                        }
                        Err(err) => {
                            {
                                let mut s = lock(&state);
                                if !mid_turn {
                                    s.working = false;
                                }
                                s.last_error = Some(err.clone());
                            }
                            activity.sync();
                            ep.ack(id, false, Value::Null, Some(&err));
                        }
                    }
                }
                "switch_to_cli" => {
                    let interrupt_first = params
                        .get("interrupt")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let (busy, model, effort) = {
                        let s = lock(&state);
                        (
                            s.working || s.is_compacting || !s.pending.is_empty(),
                            s.current_model.clone(),
                            s.current_effort.clone(),
                        )
                    };
                    if busy && !interrupt_first {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("The agent is currently working on a turn. Interrupt it or wait for it to finish before switching to Terminal."),
                        );
                        continue;
                    }
                    if busy {
                        interrupt(&wire, &state);
                        wait_idle(&state, Duration::from_secs(3));
                    }
                    shutting_down.store(true, Ordering::Release);
                    stop_muse(&wire, &mut child, &mut child_lifetime);
                    ep.ack(
                        id,
                        true,
                        json!({
                            "switched": true,
                            "nativeSessionId": session_id,
                            "model": model,
                            "effort": effort,
                        }),
                        None,
                    );
                    ep.close_channel();
                    switch_to_cli_requested = true;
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
            if switch_to_cli_requested {
                break;
            }
        }
        if switch_to_cli_requested {
            break;
        }
    }

    shutting_down.store(true, Ordering::Release);
    let (level, model, effort) = {
        let s = lock(&state);
        (s.level(), s.current_model.clone(), s.current_effort.clone())
    };
    if !switch_to_cli_requested {
        stop_muse(&wire, &mut child, &mut child_lifetime);
    }
    if switch_to_cli_requested {
        drop(signal_guard);
        return exec_interactive_cli(
            spec,
            parsed.cli_command.as_deref(),
            Some(session_id.as_str()),
            level,
            parsed.read_only,
            &parsed.profile,
            Some(&cwd),
            model.as_deref(),
            effort.as_deref(),
        );
    }
    if let Some(ep) = endpoint.as_ref() {
        ep.close_channel();
    }
    drop(signal_guard);
    0
}

/// Close stdin so `muse serve` drains and exits; kill it if it is still there after 3 seconds.
fn stop_muse(
    wire: &MuseWire,
    child: &mut std::process::Child,
    lifetime: &mut super::child_lifetime::ChildLifetime,
) {
    wire.close();
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => break,
            Ok(None) if Instant::now() >= until => {
                super::child_lifetime::force_kill_child(child);
                break;
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
        }
    }
    lifetime.cleanup();
}

/// MSP `userInput/answer` answers from Ghostex's question selections (per question: chosen
/// option indices and/or typed text).
fn question_answers(request: &Value, params: &Value) -> Vec<Value> {
    let selections = params
        .get("selections")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let questions = request
        .get("questions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    questions
        .iter()
        .enumerate()
        .filter_map(|(index, question)| {
            let question_id = question.get("id").and_then(Value::as_str)?;
            let selection = selections.get(index);
            let labels: Vec<String> = selection
                .and_then(|s| s.get("indices"))
                .and_then(Value::as_array)
                .map(|indices| {
                    indices
                        .iter()
                        .filter_map(Value::as_u64)
                        .filter_map(|i| {
                            question["options"]
                                .get(i as usize)
                                .and_then(|o| o.get("label"))
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let typed = selection
                .and_then(|s| s.get("other"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.chars().take(500).collect::<String>());
            let multi = question
                .get("selection")
                .and_then(Value::as_str)
                .is_some_and(|s| s.starts_with("multi"));
            let mut answer = json!({ "questionId": question_id });
            if multi && !labels.is_empty() {
                answer["selectedLabels"] = json!(labels);
            } else if let Some(first) = labels.first() {
                answer["selectedLabel"] = json!(first);
            }
            if let Some(text) = typed {
                answer["freeText"] = json!(text);
            }
            Some(answer)
        })
        .collect()
}
