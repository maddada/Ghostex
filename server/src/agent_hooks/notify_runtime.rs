use std::{
    env, fs,
    io::{Read, Write},
    net::ToSocketAddrs,
    path::Path,
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use serde_json::{json, Map, Value};

use crate::{
    constants::{GXSERVER_PROTOCOL_HEADER, GXSERVER_PROTOCOL_VERSION},
    domain::DomainStateError,
};

use super::event_mapping::{
    activity_for_hook_event, claude_notification_is_idle_input, env_string, first_path,
    first_string, is_prompt_event, nested_get, normalized_hook_agent_key, update_hook_status,
};
use super::hook_store::write_hook_store;
use super::probing::{
    decode_base64_text, expand_home_path, insert_json_string, io_error, normalize_prompt_text,
    now_iso, parse_global_session_ref, temp_path_for,
};

/*
CDXC:AgentHooks 2026-06-21-19:26:
The Rust hook artifact must perform the same work as TypeScript gxserver's installed notify script: normalize provider lifecycle events, update the local sidecar for legacy clients, persist hook-session identity for restore, capture the first user prompt for gxserver-owned auto-title jobs, and post authenticated hook events back to gxserver. The shell wrapper calls this hidden helper so Rust does not depend on a random system Node runtime.
*/
pub fn run_notify_hook(args: Vec<String>) -> Result<Option<String>, DomainStateError> {
    /*
    CDXC:Coordinators 2026-10-03 WHY:
    The helper's return carries the coordinator context gxserver answered a ZCode SessionStart
    with. The bash wrapper captures this process's stdout, so the `agent-hook-notify` dispatcher
    prints it; the native Windows wrapper prints the returned value itself, in place of its
    canned response. Every other event returns None.
    */
    let state_path = args.first().map(String::as_str).unwrap_or_default();
    let input_arg = args.get(1).cloned().unwrap_or_else(|| {
        let mut input = String::new();
        let _ = std::io::stdin().read_to_string(&mut input);
        input
    });
    let hook_state_dir = expand_home_path(
        args.get(2)
            .map(String::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("~/.ghostexterm"),
    );
    let has_state_path = !state_path.trim().is_empty();
    let mut state = if has_state_path {
        read_hook_state(Path::new(state_path))
    } else {
        Map::new()
    };
    let payload = serde_json::from_str::<Value>(&input_arg)
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));

    let explicit_agent_name = first_string([payload.get("agent")])
        .or_else(|| env_string("GHOSTEX_AGENT"))
        .or_else(|| env_string("ghostex_AGENT"));
    let agent_name = explicit_agent_name
        .clone()
        .or_else(|| env_string("VSMUX_AGENT"))
        .or_else(|| read_state_string(&state, "agent"))
        .unwrap_or_else(|| "codex".to_string());
    let agent_key = normalized_hook_agent_key(&agent_name);
    /*
    CDXC:AgentHooks 2026-10-06 DECISION:
    "The notify hook drops any event whose environment has `EMPRYO_PROJECT_DIR` set while its agent isn't `empryo`." Empryo also runs the hooks in `~/.claude/settings.json` and `~/.codex/hooks.json`, which would report every Empryo event as Claude's and as Codex's too. Empryo's shell tool runs without EMPRYO_PROJECT_DIR, so this guard never drops an agent started from it.
    */
    if agent_key == "empryo" {
        super::ancestor_session::adopt_ancestor_session_routing();
    } else if env_string("EMPRYO_PROJECT_DIR").is_some() {
        return Ok(None);
    }
    // A conversation Claude hosts in its own daemon reports to the terminal attached to it, never
    // to the session its inherited environment names (claude_daemon.rs).
    let daemon_hosted = match super::claude_daemon::route_claude_daemon_hook(&agent_key) {
        super::claude_daemon::ClaudeDaemonHook::Unattached => return Ok(None),
        super::claude_daemon::ClaudeDaemonHook::Attached => true,
        super::claude_daemon::ClaudeDaemonHook::NotDaemonHosted => false,
    };
    let has_state_path = has_state_path && !daemon_hosted;
    if daemon_hosted {
        state = Map::new();
    }
    let event_name = first_string([
        payload.get("hook_event_name"),
        payload.get("hookEventName"),
        payload.get("event"),
    ])
    .or_else(|| {
        (agent_key == "antigravity")
            .then(|| super::event_mapping::antigravity_hook_event_name(&payload))
            .flatten()
            .map(str::to_string)
    })
    .unwrap_or_default();
    let session_id = first_string([
        payload.get("session_id"),
        payload.get("sessionId"),
        payload.get("conversation_id"),
        payload.get("conversationId"),
        payload.get("thread_id"),
        payload.get("threadId"),
        nested_get(&payload, &["session", "id"]),
        nested_get(&payload, &["thread", "id"]),
        nested_get(&payload, &["properties", "sessionID"]),
        nested_get(&payload, &["properties", "sessionId"]),
        nested_get(&payload, &["properties", "session_id"]),
        nested_get(&payload, &["properties", "info", "id"]),
    ]);
    let transcript_path = if agent_key == "zcode" {
        if session_id
            .as_deref()
            .is_some_and(|id| id.starts_with("sess_subagent"))
        {
            return Ok(None);
        }
        Some(
            crate::session_chat_zcode::zcode_database_path(None)
                .to_string_lossy()
                .into_owned(),
        )
    } else if agent_key == "empryo" {
        empryo_session_log_path(session_id.as_deref())
    } else {
        first_path([
            payload.get("transcript_path"),
            payload.get("transcriptPath"),
            payload.get("log_path"),
            payload.get("logPath"),
        ])
    };
    if agent_key == "codex"
        && super::resolution::is_codex_subagent_transcript(transcript_path.as_deref())
    {
        return Ok(None);
    }
    if agent_key == "antigravity" && event_name.eq_ignore_ascii_case("PreToolUse") {
        if let Some(refusal) = crate::acp::antigravity_message_to_another_chat(&payload) {
            return Ok(Some(
                json!({ "decision": "deny", "reason": refusal }).to_string(),
            ));
        }
    }
    if agent_key == "antigravity" && antigravity_subagent_hook(&payload) {
        return Ok(None);
    }
    // A terminal parked on a daemon conversation reports under its own old id (claude_daemon.rs).
    let (session_id, transcript_path) =
        if !daemon_hosted && super::claude_daemon::terminal_is_parked(&agent_key) {
            (None, None)
        } else {
            (session_id, transcript_path)
        };
    /*
    CDXC:SessionIdentity 2026-09-27 WHY:
    Claude runs a fork (the side question card's Fork, or opening a forked agent) as a background session in its own daemon: `claude --session-id <fork> --fork-session --resume <parent>`, marked `CLAUDE_CODE_SESSION_KIND=bg` and still carrying the terminal's GHOSTEX_SESSION_ID. Its hooks rebound the Ghostex session to the fork's conversation, which holds no messages of its own, so the thread vanished from chat and resuming it could not bring the original back (observed 2026-09-27, session G8z2s). A background session's hooks never replace the conversation the terminal owns; like a Codex subagent, it is not the session's agent.
    */
    if matches!(agent_key.as_str(), "claude" | "openclaude")
        && env_string("CLAUDE_CODE_SESSION_KIND").as_deref() == Some("bg")
        && session_id.as_deref() != read_state_string(&state, "agentSessionId").as_deref()
    {
        return Ok(None);
    }
    // See CDXC:SessionIdentity 2026-10-11 and 2026-10-30 in nested_agent.rs: an agent another agent started from its tool, or a headless Claude (`claude -p`, the Agent SDK) any program started, is not the session's agent. A Claude background session runs outside the daemon and keeps the rule above.
    if !daemon_hosted
        && env_string("CLAUDE_CODE_SESSION_KIND").as_deref() != Some("bg")
        && (super::nested_agent::hook_agent_runs_headless(&agent_key)
            || super::nested_agent::hook_agent_is_nested(&agent_key))
    {
        return Ok(None);
    }
    /*
    CDXC:SessionChat 2026-10-10 WHY:
    Claude Code runs side queries (the prompt suggestion that predicts the user's next message, compaction, memory extraction) as forked queries inside the session's own process. A fork gets a fresh agent_id but no agent_type, writes no transcript, and still fires PreToolUse under the session's id. Observed 2026-10-10 in the Main Coordinator (fa846d8e): the suggestion fork called AskUserQuestion ("Suggestion mode is asking me to predict your next message; I'll stay silent rather than guess. Anything you want next?"), Claude denied the call so it never reached the terminal or the transcript, but its PreToolUse stored a question card, and the user's answer went to the agent as a real message. The main thread's hooks carry no agent_id, and a real subagent's always carry its agent_type (its foreground questions and approvals do wait in this terminal), so an agent_id without an agent_type is a fork, and none of its events belong to the session.
    */
    if matches!(agent_key.as_str(), "claude" | "openclaude")
        && first_string([payload.get("agent_id")]).is_some()
        && first_string([payload.get("agent_type")]).is_none()
    {
        return Ok(None);
    }
    /*
    CDXC:SessionIdentity 2026-09-27 WHY:
    Hermes runs a delegate_task subagent inside the terminal's own process, and its terminal tool can start another `hermes` run; both fire this terminal's hooks under their own session id, without the parent's. Each one rebound the Ghostex session to the child: chat showed the child's transcript, the row took the child's title ("Subagent: …"), and the child's end marked the session idle mid-turn (observed 2026-09-27 in the Dobby bot, sessions G26an and G30nd). Hermes marks every process it starts for a subagent with `HERMES_DELEGATED_CHILD_CONTEXT` and starts terminal-tool commands in a new session with no controlling terminal, so neither is the session's agent. A nested run is dropped; a subagent keeps only its approval prompt, which waits in this terminal, and never names the conversation.
    */
    let hermes = agent_key == "hermes-agent";
    // A turn Hermes 0.22 runs in its shared gateway reports to the terminal showing it (hermes_gateway.rs).
    let hermes_route = if hermes {
        super::hermes_gateway::route_hermes_hook(session_id.as_deref(), &payload)
    } else {
        super::hermes_gateway::HermesHookRoute::InTerminal
    };
    let gateway_subagent = match hermes_route {
        super::hermes_gateway::HermesHookRoute::Unattached => return Ok(None),
        super::hermes_gateway::HermesHookRoute::Attached { subagent } => {
            state = Map::new();
            subagent
        }
        super::hermes_gateway::HermesHookRoute::InTerminal => false,
    };
    let has_state_path = has_state_path
        && !matches!(
            hermes_route,
            super::hermes_gateway::HermesHookRoute::Attached { .. }
        );
    let hermes_subagent =
        hermes && (gateway_subagent || env_string("HERMES_DELEGATED_CHILD_CONTEXT").is_some());
    if hermes_subagent
        && !matches!(
            event_name.as_str(),
            "pre_approval_request" | "post_approval_response"
        )
    {
        return Ok(None);
    }
    let session_id = session_id.filter(|_| !hermes_subagent);
    let transcript_path = transcript_path.filter(|_| !hermes_subagent);
    let prompt = submitted_prompt(&payload);
    /*
    CDXC:AgentProviders 2026-09-03:
    Antigravity's hook payloads name no event and carry no prompt: every event
    is `{conversationId, transcriptPath, modelName, …}` plus a `toolCall` or an
    `invocationNum`. The step log it names already holds the submitted prompt
    by the time the first hook fires, so the prompt is read from there, and
    its presence is what marks the event as a prompt event.
    */
    let prompt = prompt.or_else(|| {
        (agent_key == "antigravity")
            .then(|| {
                transcript_path
                    .as_deref()
                    .and_then(crate::agent_transcripts::first_antigravity_user_prompt)
            })
            .flatten()
    });
    let prompt_event =
        is_prompt_event(&event_name) || (agent_key == "antigravity" && prompt.is_some());

    /*
    CDXC:AgentHooks 2026-09-28 WHY:
    A zmx pane carries no GHOSTEX_SESSION_STATE_FILE, so the hook starts from an empty state. Seeding idle there invented a status that gxserver applied to every event its mapping leaves unset, blinking a working session idle mid-turn (Hermes post_tool_call, Cursor afterShellExecution, Claude's auto PostCompact; a replayed made-up event idled a working Hermes session within 20ms on 2026-09-28). Without a state file the posted status comes only from activity_for_hook_event.
    */
    if has_state_path {
        ensure_state_default(&mut state, "status", "idle");
    }
    if read_state_string(&state, "statusUpdatedAt").is_none() {
        if let Some(last_activity_at) = read_state_string(&state, "lastActivityAt") {
            state.insert("statusUpdatedAt".to_string(), json!(last_activity_at));
        }
    }
    if explicit_agent_name.is_some() || read_state_string(&state, "agent").is_none() {
        state.insert("agent".to_string(), json!(agent_key.clone()));
    }
    if let Some(session_id) = session_id.clone() {
        // CDXC:SessionIdentity 2026-09-24 WHY:
        // A new conversation id must not inherit the previous conversation's transcript path; the pair let an unwritten Claude id pass the transcript guard as if it were the old conversation.
        if transcript_path.is_none()
            && read_state_string(&state, "agentSessionId").as_deref() != Some(session_id.as_str())
        {
            state.remove("agentSessionPath");
        }
        state.insert("agentSessionId".to_string(), json!(session_id.clone()));
        write_hook_store(
            &hook_state_dir,
            &agent_key,
            &session_id,
            transcript_path.as_deref(),
            &payload,
        );
    }
    if let Some(transcript_path) = transcript_path.clone() {
        state.insert("agentSessionPath".to_string(), json!(transcript_path));
    }
    /*
    CDXC:SessionTitles 2026-11-02 WHY:
    The OpenCode TUI plugin names its conversation in the hook payload (`title`, read from
    OpenCode's own session record), but this runtime posted only the title remembered in the
    sidecar state, and nothing ever wrote a payload title there. Every OpenCode title was
    therefore dropped (no state file) or replaced by the first one it had (stale state), so the
    sidebar kept its placeholder or an old name. Keep the payload's title; the sidecar stays the
    source only for agents whose payload carries none.
    */
    if let Some(title) = first_string([payload.get("title")]) {
        state.insert("title".to_string(), json!(title));
    }

    let notification_is_idle_input = matches!(agent_key.as_str(), "claude" | "openclaude")
        && event_name.to_ascii_lowercase().contains("notification")
        && claude_notification_is_idle_input(&payload);
    if let Some(next_activity) = activity_for_hook_event(&agent_key, &event_name, &payload) {
        /*
        CDXC:SessionChat 2026-08-24:
        Claude's 60s "waiting for your input" reminder means the CLI is idle at
        its input prompt. It is not a completion, permission, or approval
        event, so it must always settle to idle regardless of the prior state.
        Genuine permission notifications do not match notification_is_idle_input
        and retain their attention transition.
        */
        let next_activity = if notification_is_idle_input && next_activity == "attention" {
            "idle".to_string()
        } else {
            next_activity
        };
        update_hook_status(&mut state, &next_activity);
    }

    if prompt_event {
        if let Some(prompt) = prompt
            .clone()
            .filter(|prompt| is_actual_user_message_prompt(prompt))
        {
            if read_state_string(&state, "firstUserMessageBase64").is_none() {
                state.insert(
                    "firstUserMessageBase64".to_string(),
                    json!(BASE64_STANDARD.encode(prompt.as_bytes())),
                );
            }
            if read_state_string(&state, "lastActivityAt").is_none() {
                state.insert("lastActivityAt".to_string(), json!(now_iso()));
            }
            if !matches!(agent_key.as_str(), "claude" | "cursor")
                && !matches!(
                    read_state_string(&state, "autoTitleFromFirstPrompt").as_deref(),
                    Some("1" | "true" | "TRUE" | "True")
                )
                && read_state_string(&state, "pendingFirstPromptAutoRenamePrompt").is_none()
            {
                let first_prompt = normalize_prompt_text(
                    decode_base64_text(
                        read_state_string(&state, "firstUserMessageBase64")
                            .as_deref()
                            .unwrap_or_default(),
                    )
                    .as_str(),
                );
                let current_prompt = normalize_prompt_text(&prompt);
                let pending = if !first_prompt.is_empty() && first_prompt != current_prompt {
                    normalize_prompt_text(&format!("{first_prompt}\n{current_prompt}"))
                } else {
                    current_prompt
                };
                if !pending.is_empty() {
                    state.insert(
                        "pendingFirstPromptAutoRenamePrompt".to_string(),
                        json!(pending),
                    );
                }
            }
        }
    }

    let decoded_first_prompt = decode_base64_text(
        read_state_string(&state, "firstUserMessageBase64")
            .as_deref()
            .unwrap_or_default(),
    );
    /*
    CDXC:SessionTitles 2026-09-04 WHY:
    `prompt` is read from the payload's `message` field too, which on a Claude
    Notification is the notification text. Forwarding it as the first user
    message on a non-prompt event recorded "Claude is waiting for your input"
    as the first prompt of 447 sessions and armed auto-title on it. Only a
    prompt event may fall back to the payload prompt.
    */
    let first_user_message = read_state_string(&state, "pendingFirstPromptAutoRenamePrompt")
        .or_else(|| (!decoded_first_prompt.is_empty()).then_some(decoded_first_prompt))
        .or_else(|| {
            prompt_event
                .then(|| prompt.filter(|prompt| is_actual_user_message_prompt(prompt)))
                .flatten()
        });
    let response = post_gxserver_hook_event(
        &agent_key,
        session_id.as_deref(),
        transcript_path.as_deref(),
        first_user_message.as_deref(),
        &event_name,
        &state,
        &payload,
    );
    if has_state_path {
        write_hook_state(Path::new(state_path), &state)?;
    }
    // A coordinator's question tool call (Needs you ping) or built-in subagent tool call is
    // refused through PreToolUse with a reason the agent reads (coordinators/question_ping.rs).
    if event_name.eq_ignore_ascii_case("PreToolUse") {
        if matches!(agent_key.as_str(), "claude" | "openclaude") {
            let denial =
                response_result_text(&response, crate::coordinators::QUESTION_PING_RESULT_KEY)
                    .or_else(|| {
                        response_result_text(
                            &response,
                            crate::coordinators::COORDINATOR_TOOL_REFUSAL_RESULT_KEY,
                        )
                    });
            if let Some(reason) = denial {
                let answer = json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PreToolUse",
                        "permissionDecision": "deny",
                        "permissionDecisionReason": reason,
                    },
                });
                return Ok(Some(serde_json::to_string(&answer).map_err(|error| {
                    DomainStateError::bad_request(format!(
                        "Could not serialize the PreToolUse refusal: {error}"
                    ))
                })?));
            }
        } else if agent_key == "antigravity" {
            if let Some(reason) = response_result_text(
                &response,
                crate::coordinators::COORDINATOR_TOOL_REFUSAL_RESULT_KEY,
            ) {
                let answer = json!({
                    "decision": "deny",
                    "reason": reason,
                });
                return Ok(Some(serde_json::to_string(&answer).map_err(|error| {
                    DomainStateError::bad_request(format!(
                        "Could not serialize the Antigravity PreToolUse refusal: {error}"
                    ))
                })?));
            }
        }
    }
    // A coordinator or thread Stop guard blocked the turn so it puts a long reply on a Live page
    // (coordinators/stop_guard.rs). Claude, OpenClaude and Codex read `{"decision":"block","reason":...}`.
    if event_name.eq_ignore_ascii_case("Stop")
        && matches!(agent_key.as_str(), "claude" | "openclaude" | "codex")
    {
        if let Some(reason) =
            response_result_text(&response, crate::coordinators::STOP_BLOCK_RESULT_KEY)
        {
            let answer = json!({
                "decision": "block",
                "reason": reason,
            });
            return Ok(Some(serde_json::to_string(&answer).map_err(|error| {
                DomainStateError::bad_request(format!(
                    "Could not serialize the stop block: {error}"
                ))
            })?));
        }
    }
    // Broadcast mode's one-line note with each prompt (agents/broadcast_note.rs): Claude Code,
    // OpenClaude and Codex add a UserPromptSubmit hook's `additionalContext` to the turn.
    if event_name.eq_ignore_ascii_case("UserPromptSubmit")
        && matches!(agent_key.as_str(), "claude" | "openclaude" | "codex")
        && crate::agents::broadcast_note::broadcast_note_due()
    {
        let answer = json!({
            "hookSpecificOutput": {
                "hookEventName": "UserPromptSubmit",
                "additionalContext": crate::agents::broadcast_note::BROADCAST_NOTE,
            },
        });
        return Ok(Some(serde_json::to_string(&answer).map_err(|error| {
            DomainStateError::bad_request(format!(
                "Could not serialize the Broadcast mode note: {error}"
            ))
        })?));
    }
    let session_start = event_name.eq_ignore_ascii_case("SessionStart")
        || (agent_key == "kiro" && event_name.eq_ignore_ascii_case("agentSpawn"));
    if session_start {
        if let Some(context) = coordinator_additional_context(&response) {
            // Kiro adds a successful `agentSpawn` hook's plain stdout to the agent's context.
            if agent_key == "kiro" {
                return Ok(Some(context));
            }
            // ZCode reads a bare `additionalContext`; Claude and Codex read SessionStart's
            // `hookSpecificOutput` (a coordinator's role after /clear, coordinators/role.rs
            // `coordinator_role_again`), as CodeBuddy and Qoder do; Antigravity injects a system
            // message (the Ghostex note, agents/activity.rs `SESSION_START_NOTE_AGENTS`).
            let answer = match agent_key.as_str() {
                "zcode" => Some(json!({ "additionalContext": context })),
                "antigravity" => {
                    let context = crate::ghostex_tools::note_for_this_chat(context);
                    Some(json!({
                        "injectSteps": [{ "systemMessage": { "systemMessage": context } }],
                    }))
                }
                "claude" | "codex" | "codebuddy" | "qoder" => Some(json!({
                    "continue": true,
                    "hookSpecificOutput": {
                        "hookEventName": "SessionStart",
                        "additionalContext": context,
                    },
                })),
                _ => None,
            };
            if let Some(answer) = answer {
                return Ok(Some(serde_json::to_string(&answer).map_err(|error| {
                    DomainStateError::bad_request(format!(
                        "Could not serialize the coordinator session context: {error}"
                    ))
                })?));
            }
        }
    }
    Ok(None)
}

/*
CDXC:SessionTitles 2026-08-28:
`/model`, `/effort`, and other slash or meta submissions are commands, not the
user's first message. Capturing one as `firstUserMessageBase64` did double
damage: it armed the first-prompt auto-title flow while the conversation held
nothing but the command (a bare `/rename` then makes Claude name the session
after it — "set-default-model-opus"), and because the slot is written only
once, it also blocked the real first prompt from ever arming auto-title later.
The first-message slot must wait for an actual message.
*/
fn is_actual_user_message_prompt(prompt: &str) -> bool {
    let Some(normalized) =
        crate::agents::activity::normalize_first_prompt_title_claim_prompt(Some(prompt))
    else {
        return false;
    };
    !crate::agents::activity::is_first_prompt_claim_meta_prompt(&normalized)
        && !crate::agents::activity::is_first_prompt_claim_slash_command(Some(prompt), &normalized)
}

/// CDXC:SessionIdentity 2026-12-03 WHY:
/// GitHub #1048: Antigravity runs an `invoke_subagent` child conversation inside the lead's own
/// `agy` process, so the child fires the same hooks with the lead's GHOSTEX_* environment and the
/// process-tree rule (nested_agent.rs) cannot tell them apart. Each child hook rebound the session
/// to the child's conversation (the thread's report then read the child's transcript, so the
/// lead's real end of turn was never reported), the child's Stop (`fullyIdle: true`) reported the
/// thread as finished while the lead still waited on it, and the child's SessionStart got the
/// coordinator and handover notes meant for the lead. Every agy hook payload names its own
/// `conversationId` and the `rootConversationId` it belongs to (agy 1.5.22, print and ACP alike);
/// only the root conversation is the session's agent. `ANTIGRAVITY_CONVERSATION_ID` in the hook's
/// environment is not used: agy set the child's id on some of the lead's own hooks. A payload
/// without both ids (an older agy) keeps today's behaviour.
fn antigravity_subagent_hook(payload: &Value) -> bool {
    let conversation = first_string([payload.get("conversationId")]);
    let root = first_string([payload.get("rootConversationId")]);
    matches!((conversation, root), (Some(conversation), Some(root)) if conversation != root)
}

/// CDXC:AgentHooks 2026-10-06 DECISION:
/// "The notify hook derives `<EMPRYO_PROJECT_DIR>/.empryo/sessions/<session_id>/session.jsonl` and posts it as the session path. Empryo sends no `transcript_path`, and the file may appear only after the first prompt."
fn empryo_session_log_path(session_id: Option<&str>) -> Option<String> {
    let session_id = session_id?;
    let project_dir = env_string("EMPRYO_PROJECT_DIR")?;
    Some(
        Path::new(&project_dir)
            .join(".empryo/sessions")
            .join(session_id)
            .join("session.jsonl")
            .to_string_lossy()
            .into_owned(),
    )
}

pub(crate) fn read_hook_state(path: &Path) -> Map<String, Value> {
    let mut state = Map::new();
    let Ok(text) = fs::read_to_string(path) else {
        return state;
    };
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = if matches!(key, "firstUserMessageBase64" | "agentSessionPath") {
            value.trim().to_string()
        } else {
            normalize_prompt_text(value)
        };
        if !value.is_empty() {
            state.insert(key.to_string(), Value::String(value));
        }
    }
    state
}

fn write_hook_state(path: &Path, state: &Map<String, Value>) -> Result<(), DomainStateError> {
    let keys = [
        "status",
        "statusUpdatedAt",
        "attentionEventId",
        "attentionAcknowledgedAt",
        "attentionAcknowledgedEventId",
        "agent",
        "agentSessionId",
        "agentSessionPath",
        "firstUserMessageBase64",
        "frozenAt",
        "autoTitleFromFirstPrompt",
        "historyBase64",
        "lastActivityAt",
        "pendingFirstPromptAutoRenamePrompt",
        "title",
    ];
    let mut text = String::new();
    for key in keys {
        text.push_str(key);
        text.push('=');
        text.push_str(read_state_string(state, key).as_deref().unwrap_or_default());
        text.push('\n');
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io_error)?;
    }
    let temp_path = temp_path_for(path);
    fs::write(&temp_path, text).map_err(io_error)?;
    fs::rename(&temp_path, path).map_err(io_error)
}

fn ensure_state_default(state: &mut Map<String, Value>, key: &str, value: &str) {
    if read_state_string(state, key).is_none() {
        state.insert(key.to_string(), Value::String(value.to_string()));
    }
}

pub(crate) fn read_state_string(state: &Map<String, Value>, key: &str) -> Option<String> {
    state
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

#[allow(clippy::too_many_arguments)]
fn post_gxserver_hook_event(
    agent_key: &str,
    session_id: Option<&str>,
    transcript_path: Option<&str>,
    first_user_message: Option<&str>,
    event_name: &str,
    state: &Map<String, Value>,
    payload: &Value,
) -> String {
    let base_url = match env_string("GHOSTEX_GXSERVER_BASE_URL") {
        Some(value) => value.trim_end_matches('/').to_string(),
        None => return String::new(),
    };
    let (Some(project_id), Some(surface_id)) = parse_global_session_ref(
        env::var("GHOSTEX_GLOBAL_SESSION_REF")
            .unwrap_or_default()
            .as_str(),
    ) else {
        return String::new();
    };
    let token = read_gxserver_auth_token();
    if token.is_empty() {
        return String::new();
    }
    let protocol_version = env_string("GHOSTEX_GXSERVER_PROTOCOL_VERSION")
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(GXSERVER_PROTOCOL_VERSION as i64);
    let mut params = Map::new();
    if agent_key == "mastra" {
        for key in ["stop_reason", "reason", "decision"] {
            if let Some(value) = payload.get(key) {
                params.insert(key.to_string(), value.clone());
            }
        }
    }
    // CDXC:Notifications 2026-09-15 SEE-ALSO:
    // The server re-derives Stop activity, so it needs the same background-work evidence as activity_for_hook_event.
    if matches!(agent_key, "claude" | "openclaude" | "codex")
        && event_name.trim().eq_ignore_ascii_case("stop")
    {
        if matches!(agent_key, "claude" | "openclaude") {
            if let Some(tasks) = payload
                .get("background_tasks")
                .filter(|value| value.is_array())
            {
                params.insert("background_tasks".to_string(), tasks.clone());
            }
        }
        // Forward Stop-guard fields (coordinators/stop_guard.rs): `canBlockStop` tells gxserver
        // this Stop came from a real blocking CLI hook (never from Native Chat or an observer),
        // `stop_hook_active` prevents retry loops, and `last_assistant_message` lets the server
        // inspect the reply immediately.
        params.insert("canBlockStop".to_string(), json!(true));
        if let Some(active) = payload
            .get("stop_hook_active")
            .or_else(|| payload.get("stopHookActive"))
            .and_then(Value::as_bool)
        {
            params.insert("stopHookActive".to_string(), json!(active));
        }
        if let Some(message) = payload
            .get("last_assistant_message")
            .or_else(|| payload.get("lastAssistantMessage"))
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
        {
            const MAX_STOP_MESSAGE_BYTES: usize = 64 * 1024;
            let capped = if message.len() > MAX_STOP_MESSAGE_BYTES {
                let mut end = MAX_STOP_MESSAGE_BYTES;
                while end > 0 && !message.is_char_boundary(end) {
                    end -= 1;
                }
                &message[..end]
            } else {
                message
            };
            params.insert("lastAssistantMessage".to_string(), json!(capped));
        }
    }
    // The server re-derives a Copilot or Grok Notification's activity from why it fired
    // (CDXC:Notifications 2026-10-17 and 2026-12-03 in event_mapping.rs).
    if matches!(agent_key, "copilot" | "grok") {
        if let Some(kind) = first_string([
            payload.get("notification_type"),
            payload.get("notificationType"),
        ]) {
            params.insert("notificationType".to_string(), json!(kind));
        }
    }
    if matches!(agent_key, "claude" | "openclaude")
        && crate::model_switch_question::notification_tells_of_menu(payload)
    {
        params.insert(
            crate::model_switch_question::TERMINAL_MENU_PARAM.to_string(),
            json!(true),
        );
    }
    // The server re-derives a Cursor stop's activity from how the loop ended
    // (CDXC:Notifications 2026-10-17 in event_mapping.rs); `status` is taken by the posted status.
    if agent_key == "cursor" && event_name.trim().eq_ignore_ascii_case("stop") {
        if let Some(status) = first_string([payload.get("status")]) {
            params.insert("stopStatus".to_string(), json!(status));
        }
    }
    insert_turn_params(&mut params, agent_key, event_name, payload);
    // The server re-derives an Antigravity event's activity from whether background work will wake
    // the agent again and which tool it calls (CDXC:AgentHooks 2026-10-23 in event_mapping.rs).
    if agent_key == "antigravity" {
        for key in ["fullyIdle", "terminationReason"] {
            if let Some(value) = payload.get(key) {
                params.insert(key.to_string(), value.clone());
            }
        }
        if let Some(tool) = first_string([nested_get(&payload, &["toolCall", "name"])]) {
            let mut call = Map::new();
            call.insert("name".to_string(), json!(tool));
            if tool == "swarm" {
                if let Some(action) =
                    first_string([nested_get(&payload, &["toolCall", "args", "action"])])
                {
                    call.insert("action".to_string(), json!(action));
                }
            }
            params.insert("toolCall".to_string(), Value::Object(call));
        }
    }
    params.insert("agentName".to_string(), json!(agent_key));
    params.insert("eventName".to_string(), json!(event_name));
    params.insert("projectId".to_string(), json!(project_id));
    params.insert("rawEventName".to_string(), json!(event_name));
    if matches!(agent_key, "codex" | "claude" | "codebuddy" | "qoder") {
        if let Some(source) = payload.get("source").and_then(Value::as_str) {
            params.insert("hookSource".to_string(), json!(source));
        }
    }
    params.insert("sessionId".to_string(), json!(surface_id));
    insert_json_string(&mut params, "agentSessionId", session_id);
    insert_json_string(&mut params, "agentSessionPath", transcript_path);
    insert_json_string(&mut params, "firstUserMessage", first_user_message);
    insert_json_string(
        &mut params,
        "status",
        read_state_string(state, "status").as_deref(),
    );
    insert_json_string(
        &mut params,
        "statusUpdatedAt",
        read_state_string(state, "statusUpdatedAt").as_deref(),
    );
    insert_json_string(
        &mut params,
        "title",
        read_state_string(state, "title").as_deref(),
    );
    /*
    CDXC:SessionChat 2026-07-31:
    Session Chat interactive-prompt capture needs the hook payload's tool
    identity: gxserver derives question/approval cards from
    AskUserQuestion-ish tool_input and PermissionRequest tool names at
    ingestion. Forward them verbatim; absent fields stay absent.
    */
    if let Some(tool_name) = first_string([payload.get("tool_name"), payload.get("toolName")]) {
        params.insert("toolName".to_string(), json!(tool_name));
    }
    // The call id pairs a PostToolUse with the PreToolUse that stored a
    // question/approval card, so only the asking call's completion retires it
    // (CDXC:AgentScreenDetection 2026-09-03).
    if let Some(tool_use_id) = first_string([payload.get("tool_use_id"), payload.get("toolUseId")])
    {
        params.insert("toolUseId".to_string(), json!(tool_use_id));
    }
    /*
    CDXC:SessionChat 2026-08-24:
    gxserver's own event mapping outranks the posted sidecar status, so the
    idle-input distinction must travel with the event: without it the server
    re-derives Notification → attention and re-creates the stuck-attention
    state this hook just avoided.
    */
    if matches!(agent_key, "claude" | "openclaude")
        && event_name.to_ascii_lowercase().contains("notification")
        && claude_notification_is_idle_input(payload)
    {
        params.insert("notificationKind".to_string(), json!("idleInput"));
    }
    if let Some(tool_input) = payload
        .get("tool_input")
        .or_else(|| payload.get("toolInput"))
        .filter(|value| !value.is_null())
    {
        params.insert("toolInput".to_string(), tool_input.clone());
    }
    let body = json!({
        "protocolVersion": protocol_version,
        "params": params,
    });
    post_json(
        &base_url,
        "/api/ingestAgentHookEvent",
        &token,
        protocol_version,
        &body,
    )
    .unwrap_or_default()
}

/// The text an agent's prompt event carries, where its payload has one.
fn submitted_prompt(payload: &Value) -> Option<String> {
    first_string([
        payload.get("user_message"),
        payload.get("prompt"),
        payload.get("text"),
        payload.get("message"),
        payload.get("input"),
        nested_get(payload, &["prompt", "text"]),
    ])
}

/// The server tells a failed turn's error apart (CDXC:Notifications 2026-10-31 in
/// server/src/notification_feed/failure.rs): Claude Code names it in `StopFailure`'s `error`
/// (forwarded as `stopError`, since `status` is the posted status), and Copilot says whether an
/// `ErrorOccurred` recovered. A prompt-submit event forwards the digest of its prompt
/// (`promptDigest`, never the text), so the server can tell the continuation it typed itself from
/// a prompt the user submitted (`end_failure_episode` in server/src/accounts/api_errors.rs).
fn insert_turn_params(
    params: &mut Map<String, Value>,
    agent_key: &str,
    event_name: &str,
    payload: &Value,
) {
    let event = event_name
        .trim()
        .to_ascii_lowercase()
        .replace(['_', '-', '.'], "");
    if matches!(agent_key, "claude" | "openclaude" | "empryo") && event == "stopfailure" {
        if let Some(error) = first_string([payload.get("error")]) {
            params.insert("stopError".to_string(), json!(error));
        }
    }
    if agent_key == "copilot" && event == "erroroccurred" {
        if let Some(recoverable) = crate::agent_hooks::event_mapping::payload_boolean(
            payload,
            &[
                "recoverable",
                "metadata.recoverable",
                "properties.recoverable",
            ],
        ) {
            params.insert("recoverable".to_string(), json!(recoverable));
        }
    }
    if matches!(event.as_str(), "userpromptsubmit" | "beforesubmitprompt") {
        if let Some(prompt) = submitted_prompt(payload) {
            params.insert(
                "promptDigest".to_string(),
                json!(crate::accounts::api_errors::prompt_digest(&prompt)),
            );
        }
    }
}

/// CDXC:AgentHooks 2026-10-09 WHY:
/// Standard DNS resolution has no deadline and socket timeouts apply to each operation, so only resolution runs off-thread and every socket operation uses the remaining hook budget; a late DNS answer cannot send a hook event.
///
/// A gxserver still starting is waited out inside the same budget, so a hook event fired during a restart still arrives (packages/gx-protocol/src/starting.rs).
fn post_json(
    base_url: &str,
    path: &str,
    token: &str,
    protocol_version: i64,
    body: &Value,
) -> std::io::Result<String> {
    let deadline = Instant::now() + Duration::from_millis(1500);
    crate::http_client::wait_out_server_starting(
        deadline,
        |_| post_json_once(deadline, base_url, path, token, protocol_version, body),
        |response| {
            let (head, body) = response.as_ref().ok()?.split_once("\r\n\r\n")?;
            let status = head
                .lines()
                .next()?
                .split_whitespace()
                .nth(1)?
                .parse()
                .ok()?;
            ghostex_gx_protocol::server_starting_retry_after(status, body)
        },
    )
}

fn post_json_once(
    deadline: Instant,
    base_url: &str,
    path: &str,
    token: &str,
    protocol_version: i64,
    body: &Value,
) -> std::io::Result<String> {
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|duration| !duration.is_zero())
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::TimedOut, "Agent hook request timed out")
            })
    };
    let Ok(url) = url::Url::parse(base_url) else {
        return Ok(String::new());
    };
    if url.scheme() != "http" {
        return Ok(String::new());
    }
    let Some(host) = url.host_str() else {
        return Ok(String::new());
    };
    let port = url.port_or_known_default().unwrap_or(80);
    ghostex_paths::loopback_owner::check_host_port(host, port)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::PermissionDenied, error))?;
    let address = format!("{host}:{port}");
    let resolve_address = address.clone();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::Builder::new().spawn(move || {
        let _ = sender.send(
            resolve_address
                .to_socket_addrs()
                .map(|addresses| addresses.collect::<Vec<_>>()),
        );
    })?;
    let addresses = receiver
        .recv_timeout(remaining()?)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::TimedOut, error))??;
    let mut connection = Err(std::io::Error::new(
        std::io::ErrorKind::AddrNotAvailable,
        "Agent hook host resolved to no addresses",
    ));
    for address in addresses {
        connection = ghostex_paths::loopback_connect::connect_timeout(&address, remaining()?);
        if connection.is_ok() {
            break;
        }
    }
    let mut stream = connection?;
    let body = serde_json::to_string(body).unwrap_or_else(|_| "{}".to_string());
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\n{GXSERVER_PROTOCOL_HEADER}: {protocol_version}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let mut pending = request.as_bytes();
    while !pending.is_empty() {
        stream.set_write_timeout(Some(remaining()?))?;
        match stream.write(pending) {
            Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
            Ok(written) => pending = &pending[written..],
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    let mut response = Vec::new();
    let mut buffer = [0; 8192];
    while let Ok(timeout) = remaining() {
        stream.set_read_timeout(Some(timeout))?;
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => response.extend_from_slice(&buffer[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    Ok(String::from_utf8_lossy(&response).into_owned())
}

/// The `additionalContext` gxserver answered with, when the response carries one. The hook prints
/// it only for a SessionStart of ZCode, Antigravity, Kiro, CodeBuddy or Qoder (the Ghostex note, a coordinator's guide
/// pointer, the Marked handovers note), Claude or Codex (a coordinator's role after /clear), so every other event keeps the wrapper's
/// canned response and every other agent sees an empty helper stdout.
fn coordinator_additional_context(response: &str) -> Option<String> {
    let body = response.split_once("\r\n\r\n")?.1;
    let value = serde_json::from_str::<Value>(body.trim()).ok()?;
    // CDXC:Coordinators 2026-11-11 WHY: gxserver answers `{ok, result: {…}}`, and this read only
    // the top level, so no context ever reached an agent (ZCode's guide pointer included) until
    // GitHub #570 tried to use it for Claude and Codex. The top level stays a fallback.
    value
        .pointer("/result/additionalContext")
        .or_else(|| value.get("additionalContext"))
        .and_then(Value::as_str)
        .filter(|context| !context.trim().is_empty())
        .map(str::to_string)
}

/// A non-empty text field of gxserver's `{ok, result: {…}}` answer.
fn response_result_text(response: &str, key: &str) -> Option<String> {
    let body = response.split_once("\r\n\r\n")?.1;
    let value = serde_json::from_str::<Value>(body.trim()).ok()?;
    value
        .pointer(&format!("/result/{key}"))
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_string)
}

fn read_gxserver_auth_token() -> String {
    let Some(token_file) = env_string("GHOSTEX_GXSERVER_AUTH_TOKEN_FILE") else {
        return String::new();
    };
    fs::read_to_string(expand_home_path(&token_file))
        .unwrap_or_default()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forwarded(agent_key: &str, event_name: &str, payload: Value) -> Map<String, Value> {
        let mut params = Map::new();
        insert_turn_params(&mut params, agent_key, event_name, &payload);
        params
    }

    #[test]
    fn a_failed_turns_error_reaches_the_server() {
        // Claude Code 2.1's StopFailure input: `error`, `error_details`, `last_assistant_message`.
        let claude = json!({
            "hook_event_name": "StopFailure",
            "error": "authentication_failed",
            "error_details": "401 invalid credentials",
            "last_assistant_message": "API Error: 401",
        });
        assert_eq!(
            forwarded("claude", "StopFailure", claude.clone()),
            json!({ "stopError": "authentication_failed" })
                .as_object()
                .cloned()
                .unwrap()
        );
        // Only the error's name travels, never its details or the agent's text.
        assert!(forwarded("claude", "Stop", claude).is_empty());
        assert_eq!(
            forwarded(
                "copilot",
                "errorOccurred",
                json!({ "metadata": { "recoverable": true } })
            )["recoverable"],
            json!(true)
        );
        assert!(forwarded("copilot", "errorOccurred", json!({})).is_empty());
        assert!(forwarded("codex", "StopFailure", json!({ "error": "server_error" })).is_empty());
    }

    #[test]
    fn a_submitted_prompt_reaches_the_server_only_as_its_digest() {
        // Claude Code's and Codex's UserPromptSubmit input carries the prompt as `prompt`.
        for agent in ["claude", "codex"] {
            let params = forwarded(
                agent,
                "UserPromptSubmit",
                json!({ "hook_event_name": "UserPromptSubmit", "prompt": "Fix  the\nflaky tests" }),
            );
            assert_eq!(
                params,
                json!({ "promptDigest": crate::accounts::api_errors::prompt_digest("Fix the flaky tests") })
                    .as_object()
                    .cloned()
                    .unwrap(),
                "{agent}"
            );
            assert!(!Value::Object(params).to_string().contains("flaky"));
        }
        // Cursor's beforeSubmitPrompt too; a prompt event without text forwards nothing.
        assert!(
            forwarded("cursor", "beforeSubmitPrompt", json!({ "prompt": "Go" }))
                .contains_key("promptDigest")
        );
        assert!(forwarded("amp", "UserPromptSubmit", json!({})).is_empty());
    }
}
