//! One-click "Rewind last message" action on an `inputRejected` notice card
//! (`SESSION_CHAT_NOTICE_ACTION_REWIND_LAST_MESSAGE`).

use super::*;
use crate::session_chat_send::SessionChatSendTarget;

const ACP_STATE_CHECK_TIMEOUT: Duration = Duration::from_secs(3);

/// Handles clicking "Rewind last message" on an `inputRejected` error card.
/// Verifies that the rejected-input notice is still active and belongs to the latest prompt (so a
/// stale card on another device cannot rewind an unrelated later message), resolves the newest
/// rewindable user message, and delegates to [`rewind_session_chat`].
pub(crate) async fn rewind_last_message_for_input_rejected(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let target = resolve_session_chat_send_target(state, params, "rewindLastMessage")?;
    let is_acp = crate::acp::session_is_acp(&target.session);

    let terminal_notice_identity = if is_acp {
        let acp_state = crate::acp::channel::request(
            &target.project_id,
            &target.session_id,
            "state",
            json!({}),
            ACP_STATE_CHECK_TIMEOUT,
        )
        .await
        .ok();
        let still_active = crate::session_chat_options::acp_terminal_notice(
            acp_state.as_ref(),
            Some(&target.session),
        )
        .is_some_and(|notice| {
            notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_INPUT_REJECTED
        });
        if !still_active {
            return Err(DomainStateError {
                code: "invalidState",
                message: "That rejected-input error is already gone, so nothing was rewound."
                    .to_string(),
            });
        }
        None
    } else {
        let agent = crate::session_chat_composer::session_chat_composer_agent_id(&target.session);
        // Force a fresh capture + transcript progress refresh so an error already answered by a
        // newer reply or already cleared by rewind is never mistaken for active.
        let detection = crate::session_chat_options::SessionChatOptionDetector::new(state)
            .detect(
                &target.project_id,
                &target.session_id,
                agent.as_deref(),
                true,
            )
            .await;
        let Some(notice) = detection.notice.filter(|notice| {
            notice.kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_INPUT_REJECTED
        }) else {
            return Err(DomainStateError {
                code: "invalidState",
                message: "That rejected-input error is already gone, so nothing was rewound."
                    .to_string(),
            });
        };
        let check_session = target.session.clone();
        let check_notice = notice.clone();
        let superseded = crate::server::blocking_section(move || {
            crate::session_chat_notice_progress::terminal_input_rejected_superseded_by_newer_prompt(
                &check_session,
                &check_notice,
            )
        })
        .await;
        if superseded {
            return Err(DomainStateError {
                code: "invalidState",
                message: "A newer message was sent after that error, so nothing was rewound."
                    .to_string(),
            });
        }
        Some(notice.identity())
    };

    let project_id = target.project_id.clone();
    let session_id = target.session_id.clone();
    let message_id =
        crate::server::blocking_section(move || latest_user_message_id_for_rewind(&target)).await?;

    let mut rewind_params = Map::new();
    rewind_params.insert("projectId".to_string(), json!(project_id));
    rewind_params.insert("sessionId".to_string(), json!(session_id));
    rewind_params.insert("messageId".to_string(), json!(message_id));

    let result = rewind_session_chat(state, &rewind_params).await?;
    if let Some(identity) = terminal_notice_identity {
        crate::session_chat_notice_progress::mark_input_rejected_rewound(
            &project_id,
            &session_id,
            identity,
        );
    }
    if let Some(warning) = result
        .get("warning")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|warning| !warning.is_empty())
    {
        return Err(DomainStateError {
            code: "rewindWarning",
            message: warning.to_string(),
        });
    }
    Ok(())
}

fn latest_user_message_id_for_rewind(
    target: &SessionChatSendTarget,
) -> Result<String, DomainStateError> {
    let is_acp = crate::acp::session_is_acp(&target.session);
    let agent = crate::session_chat_follower::session_chat_agent_for_session(&target.session);
    let effective = if is_acp {
        crate::acp::resolve_native_family_for_session(&target.session).or(agent)
    } else {
        agent
    };
    let no_message = || {
        message_not_found(
            "There is no earlier message to rewind in this chat. Send /clear or start a new chat instead.",
        )
    };
    match effective.as_deref() {
        Some("codex") => {
            let path = crate::session_chat::resolve_session_chat_transcript_path(
                SessionChatTranscriptAgent::Codex,
                read_runtime_text(&target.session, "agentSessionId").as_deref(),
                read_runtime_text(&target.session, "agentSessionPath").as_deref(),
            )
            .ok_or_else(no_message)?;
            let prompts = codex::prompts(&path)?;
            prompts
                .first()
                .map(|(id, _)| id.clone())
                .ok_or_else(no_message)
        }
        Some("claude" | "openclaude") => {
            let path = claude_transcript_path(&target.session).map_err(|_| no_message())?;
            let returned_row = (!is_acp)
                .then(|| {
                    crate::session_chat_returned_prompt::session_chat_returned_prompt_row(
                        &target.project_id,
                        &target.session_id,
                    )
                })
                .flatten();
            let claude_started_ms = (!is_acp)
                .then(|| {
                    target
                        .session
                        .pointer("/runtimeSettings/sessionChatClaudeStartedAt")
                        .and_then(Value::as_str)
                        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                        .map(|at| at.timestamp_millis())
                })
                .flatten();
            latest_claude_prompt_id(&path, returned_row.as_deref(), claude_started_ms)?
                .ok_or_else(no_message)
        }
        Some("opencode") => {
            if !is_acp {
                let id = crate::session_chat_opencode::session_id(&target.session)?;
                let snap = crate::session_chat_opencode::snapshot(&id)?;
                return snap
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m["type"] == "user")
                    .and_then(|m| m["id"].as_str())
                    .filter(|id| !id.is_empty())
                    .map(str::to_string)
                    .ok_or_else(no_message);
            }
            latest_tail_user_message_id(SessionChatTranscriptAgent::OpenCode, &target.session)?
                .ok_or_else(no_message)
        }
        Some("pi") if is_acp => {
            latest_tail_user_message_id(SessionChatTranscriptAgent::Pi, &target.session)?
                .ok_or_else(no_message)
        }
        _ => Err(unsupported_agent()),
    }
}

fn latest_claude_prompt_id(
    path: &Path,
    returned_row: Option<&str>,
    claude_started_ms: Option<i64>,
) -> Result<Option<String>, DomainStateError> {
    let file_len = std::fs::metadata(path)
        .map_err(|error| {
            session_not_running(format!(
                "This chat's Claude history could not be read: {error}"
            ))
        })?
        .len();
    let rows = read_claude_transcript_rows(path).map_err(|error| {
        session_not_running(format!(
            "This chat's Claude history could not be read: {error}"
        ))
    })?;
    let leaf = active_leaf_id(path, &rows, file_len);
    let chain = active_conversation(&rows, leaf.as_deref(), claude_started_ms);
    Ok(chain
        .into_iter()
        .rev()
        .find(|row| row.prompt_text.is_some() && returned_row != Some(row.lineage.id.as_str()))
        .map(|row| row.lineage.id.clone()))
}

fn latest_tail_user_message_id(
    agent: SessionChatTranscriptAgent,
    session: &Value,
) -> Result<Option<String>, DomainStateError> {
    let Some(path) = crate::session_chat::resolve_session_chat_transcript_path(
        agent,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    ) else {
        return Ok(None);
    };
    let mut cursor = None;
    loop {
        let page = crate::session_chat_fork_stitch::read_session_chat_tail_page_stitched(
            agent, &path, 500, cursor,
        )
        .map_err(|error| {
            message_not_found(format!("This chat's history could not be read: {error}"))
        })?;
        let crate::session_chat_tail::SessionChatTailPage::Page {
            messages,
            has_more,
            before_offset,
            ..
        } = page.page
        else {
            return Ok(None);
        };
        if let Some(found) = messages
            .into_iter()
            .rev()
            .find(|message| message.role == SessionChatRole::User && !message.queued)
            .map(|message| message.id)
        {
            return Ok(Some(found));
        }
        if !has_more || cursor == Some(before_offset) {
            return Ok(None);
        }
        cursor = Some(before_offset);
    }
}
