use crate::session_chat::*;
use serde_json::{json, Value};

fn row(
    id: String,
    role: SessionChatRole,
    blocks: Vec<SessionChatBlock>,
    time: Option<i64>,
    turn: Option<&str>,
) -> SessionChatMessage {
    SessionChatMessage {
        id,
        role,
        blocks,
        timestamp: time,
        source: SessionChatSource::Transcript,
        turn_id: turn.map(str::to_string),
        byte_offset: None,
        queued: false,
        async_questions: None,
        api_error: None,
        custom_message: None,
        compaction: None,
    }
}

fn text_block(text: &str) -> Vec<SessionChatBlock> {
    if text.is_empty() {
        Vec::new()
    } else {
        vec![SessionChatBlock::Text { text: text.into() }]
    }
}

fn error_text(error: &Value) -> String {
    error["message"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| error.to_string())
}

/// CDXC:SessionChat 2026-11-02 DECISION: User: "make opencode match how Claude Code's chat transcript works". OpenCode writes a short reasoning part for almost every step, so the chat keeps one growing Thought row for the user turn and lets the shared chat core group the calls under it, live and after the turn settles. A reply sentence ends that row, so a thought written after it starts a new row below it instead of joining a row drawn above it.
pub(crate) fn decode_messages(messages: &[Value]) -> Vec<SessionChatMessage> {
    let mut result = Vec::new();
    let mut turn: Option<String> = None;
    let mut reasoning_row: Option<usize> = None;
    let mut turn_error_shown = false;
    for message in messages {
        let Some(id) = message["id"].as_str() else {
            continue;
        };
        let timestamp = message["time"]["created"].as_i64();
        match message["type"].as_str().unwrap_or("") {
            "user" => {
                turn = Some(id.into());
                reasoning_row = None;
                turn_error_shown = false;
                let text = message["text"].as_str().unwrap_or("");
                let references = super::attachments::image_references(text);
                let mut blocks = text_block(text);
                for file in message["files"].as_array().into_iter().flatten() {
                    let mime = file["mime"].as_str().unwrap_or("");
                    if mime.starts_with("image/") {
                        // Numbered composer links already render the uploaded picture in place.
                        // OpenCode retains the same bytes separately for the model's vision input.
                        if file["name"].as_str().is_some_and(|name| {
                            references
                                .iter()
                                .any(|path| path.rsplit(['/', '\\']).next() == Some(name))
                        }) {
                            continue;
                        }
                        if let Some(data) = file["data"].as_str() {
                            blocks.push(SessionChatBlock::ImageRef {
                                path: None,
                                url: Some(format!("data:{mime};base64,{data}")),
                                alt: file["name"].as_str().map(str::to_string),
                            });
                        }
                    }
                }
                result.push(row(
                    id.into(),
                    SessionChatRole::User,
                    blocks,
                    timestamp,
                    turn.as_deref(),
                ));
            }
            "assistant" => {
                for (index, part) in message["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    let part_id = format!("{id}:part:{index}");
                    match part["type"].as_str().unwrap_or("") {
                        "reasoning" => {
                            let text = part["text"].as_str().unwrap_or("");
                            if text.is_empty() {
                                continue;
                            }
                            if let Some(index) = reasoning_row {
                                if let SessionChatBlock::Text { text: combined } =
                                    &mut result[index].blocks[0]
                                {
                                    if !combined.ends_with("\n\n") {
                                        if !combined.ends_with('\n') {
                                            combined.push('\n');
                                        }
                                        combined.push('\n');
                                    }
                                    combined.push_str(text.trim_start_matches('\n'));
                                }
                            } else {
                                reasoning_row = Some(result.len());
                                result.push(row(
                                    part_id,
                                    SessionChatRole::Reasoning,
                                    text_block(text),
                                    timestamp,
                                    turn.as_deref(),
                                ));
                            }
                        }
                        "text" => {
                            let blocks = text_block(part["text"].as_str().unwrap_or(""));
                            if !blocks.is_empty() {
                                reasoning_row = None;
                                result.push(row(
                                    part_id,
                                    SessionChatRole::Assistant,
                                    blocks,
                                    timestamp,
                                    turn.as_deref(),
                                ));
                            }
                        }
                        "tool" => {
                            let state = &part["state"];
                            let name = part["name"].as_str().unwrap_or("tool").to_string();
                            let input = state["input"]
                                .as_str()
                                .and_then(|text| serde_json::from_str(text).ok())
                                .unwrap_or_else(|| state["input"].clone());
                            result.push(row(
                                part_id.clone(),
                                SessionChatRole::Assistant,
                                vec![SessionChatBlock::ToolCall {
                                    name,
                                    input,
                                    call_id: None,
                                }],
                                timestamp,
                                turn.as_deref(),
                            ));
                            let is_failed = matches!(
                                state["status"].as_str(),
                                Some("error" | "failed" | "rejected" | "cancelled" | "canceled")
                            );
                            if state["status"] == "completed" || is_failed {
                                let mut output = Vec::new();
                                for content in state["content"].as_array().into_iter().flatten() {
                                    if let Some(text) = content["text"].as_str() {
                                        output.push(text.to_string());
                                    }
                                }
                                /*
                                CDXC:SessionChat 2026-11-28 WHY:
                                A `task` call's child session is `state.metadata.sessionId`, the id the
                                Subagents menu and the viewer open. OpenCode 1 printed it as the
                                result's first line (`task_id: ses_… (for resuming…)`); a result that
                                lacks it gets that line, so the row's chip opens the same child instead
                                of looking it up by the task's description.
                                */
                                if matches!(part["name"].as_str(), Some("task" | "subagent")) {
                                    if let Some(child) = state["metadata"]["sessionId"]
                                        .as_str()
                                        .or_else(|| state["metadata"]["sessionID"].as_str())
                                        .filter(|child| {
                                            crate::session_chat_opencode::safe_id(child)
                                        })
                                    {
                                        if !output.iter().any(|text| text.contains(child)) {
                                            output.insert(0, format!("task_id: {child}"));
                                        }
                                    }
                                }
                                if is_failed && !state["error"].is_null() {
                                    output.push(
                                        state["error"]["message"]
                                            .as_str()
                                            .map(str::to_string)
                                            .unwrap_or_else(|| state["error"].to_string()),
                                    );
                                }
                                result.push(row(
                                    format!("{part_id}:result"),
                                    SessionChatRole::Tool,
                                    vec![SessionChatBlock::ToolResult {
                                        output: output.join("\n"),
                                        is_error: Some(is_failed),
                                        call_id: None,
                                        patch: None,
                                    }],
                                    timestamp,
                                    turn.as_deref(),
                                ));
                            }
                        }
                        _ => {}
                    }
                }
                if !message["error"].is_null() {
                    // An interrupted step reads "Step interrupted"; chat draws gxserver's own
                    // interrupted row as the one "Agent was interrupted" marker every agent shares.
                    let text = if message["error"]["type"] == "aborted" {
                        INTERRUPTED_STATUS_TEXT.to_string()
                    } else {
                        super::with_neon_setup_help(error_text(&message["error"]))
                    };
                    turn_error_shown = true;
                    result.push(row(
                        format!("{id}:error"),
                        SessionChatRole::System,
                        text_block(&text),
                        timestamp,
                        turn.as_deref(),
                    ));
                }
            }
            // CDXC:SessionChat 2026-12-22 WHY:
            // A turn OpenCode could not start (an unknown model, a provider with no address) has no assistant message; the only trace is the `idle` row that ends it, so the chat showed the prompt and then nothing. Its error is shown unless the turn's own assistant message already was.
            "idle"
                if message["outcome"] == "failed"
                    && !message["error"].is_null()
                    && !turn_error_shown =>
            {
                result.push(row(
                    format!("{id}:error"),
                    SessionChatRole::System,
                    text_block(&super::with_neon_setup_help(error_text(&message["error"]))),
                    timestamp,
                    turn.as_deref(),
                ));
            }
            "compaction" if message["status"] == "completed" => {
                let tokens_before = message
                    .get("tokensBefore")
                    .or_else(|| message.get("preTokens"))
                    .and_then(Value::as_u64);
                let tokens_after = message
                    .get("tokensAfter")
                    .or_else(|| message.get("postTokens"))
                    .and_then(Value::as_u64);
                let mut item = row(
                    id.into(),
                    SessionChatRole::System,
                    text_block(CONTEXT_COMPACTED_STATUS_TEXT),
                    timestamp,
                    turn.as_deref(),
                );
                item.compaction = SessionChatCompaction::from_counts(tokens_before, tokens_after);
                result.push(item);
            }
            "system" => result.push(row(
                id.into(),
                SessionChatRole::System,
                text_block(
                    message["description"]
                        .as_str()
                        .or(message["text"].as_str())
                        .unwrap_or(""),
                ),
                timestamp,
                turn.as_deref(),
            )),
            "shell" => {
                result.push(row(
                    id.into(),
                    SessionChatRole::Assistant,
                    vec![SessionChatBlock::ToolCall {
                        name: "bash".into(),
                        input: json!({"command":message["command"]}),
                        call_id: None,
                    }],
                    timestamp,
                    turn.as_deref(),
                ));
                if let Some(output) = message["output"]["output"].as_str() {
                    result.push(row(
                        format!("{id}:result"),
                        SessionChatRole::Tool,
                        vec![SessionChatBlock::ToolResult {
                            output: output.into(),
                            is_error: Some(message["exit"].as_i64().is_some_and(|code| code != 0)),
                            call_id: None,
                            patch: None,
                        }],
                        timestamp,
                        turn.as_deref(),
                    ));
                }
            }
            _ => {}
        }
    }
    result
}

pub(crate) fn decode_line(line: &str, _: &str) -> Option<SessionChatMessage> {
    serde_json::from_str(line).ok()
}

pub(crate) fn decode_lifecycle(line: &str, _: &str) -> Option<SessionChatTurnLifecycle> {
    serde_json::from_value(serde_json::from_str::<Value>(line).ok()?["opencodeLifecycle"].clone())
        .ok()
}
