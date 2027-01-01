use serde_json::{Map, Value};

use crate::session_chat::*;
use crate::session_chat_decode_claude::{claude_content_block, claude_content_blocks};
use crate::session_chat_sounds::{codex_call_sounds, tool_result_sounds, SoundsOf};

const CODEX_EVENT_TURN_STARTED: &str = "task_started";
const CODEX_EVENT_TURN_COMPLETE: &str = "task_complete";
const CODEX_EVENT_TURN_ABORTED: &str = "turn_aborted";
/// The start of the row a failed command inside a Codex `exec` script becomes; the exit code, ": ",
/// the command and `</system-reminder>` follow.
pub(crate) const CODEX_COMMAND_EXIT_PREFIX: &str = "<system-reminder>Command exited with code ";

/// A Codex rollout line as a chat row; a continued import's first message shows without its
/// handover lead-in (chat_import/continued.rs). Skips saving inline tool pictures.
pub fn decode_codex_transcript_line(line: &str, fallback_id: &str) -> Option<SessionChatMessage> {
    decode_codex_transcript_line_with_pictures(line, fallback_id, DecodePictures::Skip)
}

/// [`decode_codex_transcript_line`] saving inline tool pictures to `<data>/i/` (opened chats).
pub fn decode_codex_transcript_line_saving_pictures(
    line: &str,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    decode_codex_transcript_line_with_pictures(line, fallback_id, DecodePictures::Save)
}

/// [`decode_codex_transcript_line`] resolving only already-saved `<data>/i/` pictures.
pub fn decode_codex_transcript_line_existing_pictures(
    line: &str,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    decode_codex_transcript_line_with_pictures(line, fallback_id, DecodePictures::ExistingOnly)
}

fn decode_codex_transcript_line_with_pictures(
    line: &str,
    fallback_id: &str,
    pictures: DecodePictures,
) -> Option<SessionChatMessage> {
    let record = parse_json_object(line)?;
    decode_codex_transcript_record_with_pictures(&record, fallback_id, pictures)
}

/// Same as [`decode_codex_transcript_line`] for a record the caller already parsed.
#[allow(dead_code)]
pub(crate) fn decode_codex_transcript_record(
    record: &Map<String, Value>,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    decode_codex_transcript_record_with_pictures(record, fallback_id, DecodePictures::Skip)
}

/// Same as [`decode_codex_transcript_record`] with explicit picture handling.
pub(crate) fn decode_codex_transcript_record_with_pictures(
    record: &Map<String, Value>,
    fallback_id: &str,
    pictures: DecodePictures,
) -> Option<SessionChatMessage> {
    decode_codex_transcript_record_raw(record, fallback_id, pictures)
        .map(crate::chat_import::continued::hide_lead_in)
}

/// [`decode_codex_transcript_line`] with the lead-in left in, for reading which history a
/// rollout continues (session_chat_fork_stitch.rs).
pub(crate) fn decode_codex_transcript_line_raw(
    line: &str,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    let record = parse_json_object(line)?;
    decode_codex_transcript_record_raw(&record, fallback_id, DecodePictures::Skip)
}

fn decode_codex_transcript_record_raw(
    record: &Map<String, Value>,
    fallback_id: &str,
    pictures: DecodePictures,
) -> Option<SessionChatMessage> {
    let payload = as_record(record.get("payload"))?;
    let timestamp = parse_timestamp(record.get("timestamp"));
    let base_id = extract_string(payload.get("id")).unwrap_or_else(|| fallback_id.to_string());
    match record.get("type").and_then(Value::as_str) {
        Some("response_item") => codex_response_item(payload, base_id, timestamp, pictures),
        Some("event_msg") => codex_event_message(payload, base_id, timestamp),
        _ => None,
    }
}

/*
CDXC:SessionChat 2026-08-01:
The `message` response item is DELIBERATELY not decoded. A Codex rollout carries
every visible turn twice: once as `event_msg`/`user_message`+`agent_message` and
once as `response_item`/`message`. Measured over 4,881 local rollouts spanning
2026-03..2026-08, `response_item` assistant messages equal `event_msg`
agent_messages one-for-one in EVERY file, and `response_item` user messages are
always a superset of `event_msg` user_messages whose extra rows are exclusively
harness-injected envelopes (AGENTS.md instructions, `<environment_context>`,
`<recommended_plugins>`, `<skill>`) plus `developer` system prompts. So the
event lane loses no human/assistant text and additionally carries the prompt
WITHOUT the injected preamble, while decoding both lanes would double every
turn. The two are redundant, never complementary.

2026-08-07 update: newer Codex builds indeed stopped writing that event lane,
but replaced it with `event_msg`/`item_completed` (UserMessage/AgentMessage
items) rather than promoting this `message` lane — see codex_event_message.
This arm therefore STAYS undecoded: the `message` lane is still the duplicate,
envelope-carrying twin in both old- and new-style rollouts.

2026-09-08 update: the duplicate `shell.user_command` message also stays
undecoded. Its structured `item_completed`/`CommandExecution` twin carries both
the command and formatted output without the pseudo-XML ambiguity of this lane.
*/
fn codex_response_item(
    payload: &Map<String, Value>,
    id: String,
    timestamp: Option<i64>,
    pictures: DecodePictures,
) -> Option<SessionChatMessage> {
    let turn_id = extract_string(payload.get("turn_id"));
    let transcript_message = |role, blocks| SessionChatMessage {
        id: id.clone(),
        role,
        blocks,
        timestamp,
        source: SessionChatSource::Transcript,
        turn_id: turn_id.clone(),
        byte_offset: None,
        async_questions: None,
        queued: false,
        api_error: None,
        custom_message: None,
        compaction: None,
    };
    match payload.get("type").and_then(Value::as_str) {
        Some("reasoning") => {
            let text = extract_string(payload.get("text"))
                .or_else(|| codex_summary_text(payload.get("summary")))?;
            Some(transcript_message(
                SessionChatRole::Reasoning,
                vec![text_block(text)],
            ))
        }
        /*
        `custom_tool_call` is how current Codex records its freeform tool lane
        (`exec`, `apply_patch`, …): `name` plus a raw `input` STRING instead of
        `arguments` JSON. It is as frequent as `function_call` in real rollouts
        and used to decode to nothing at all, taking its paired output with it.
        */
        Some("function_call" | "local_shell_call" | "custom_tool_call") => {
            let name = extract_string(payload.get("name")).unwrap_or_else(|| "tool".to_string());
            Some(transcript_message(
                SessionChatRole::Assistant,
                vec![SessionChatBlock::ToolCall {
                    name,
                    input: codex_call_input(payload),
                    call_id: extract_string(payload.get("call_id")),
                }],
            ))
        }
        Some("function_call_output" | "custom_tool_call_output") => {
            let mut result = codex_tool_result(payload.get("output"));
            if let SessionChatBlock::ToolResult { call_id, .. } = &mut result {
                *call_id = extract_string(payload.get("call_id"));
            }
            let output = payload.get("output");
            let content = output
                .and_then(Value::as_object)
                .and_then(|record| record.get("content"))
                .or(output);
            let mut blocks = vec![result];
            blocks.extend(tool_result_pictures(content, pictures));
            blocks.extend(tool_result_sounds(content, SoundsOf::Codex, timestamp));
            Some(transcript_message(SessionChatRole::Tool, blocks))
        }
        // Hosted-tool lanes: the call carries no name field of its own.
        Some("web_search_call") => Some(transcript_message(
            SessionChatRole::Assistant,
            vec![SessionChatBlock::ToolCall {
                name: "web_search".to_string(),
                input: codex_call_input(payload),
                call_id: None,
            }],
        )),
        Some("tool_search_call") => Some(transcript_message(
            SessionChatRole::Assistant,
            vec![SessionChatBlock::ToolCall {
                name: "tool_search".to_string(),
                input: codex_call_input(payload),
                call_id: None,
            }],
        )),
        Some("tool_search_output") => Some(transcript_message(
            SessionChatRole::Tool,
            vec![SessionChatBlock::ToolResult {
                output: codex_tool_search_output(payload.get("tools")),
                is_error: None,
                call_id: None,
                patch: None,
            }],
        )),
        /*
        CDXC:SessionChat 2026-09-06 DECISION:
        User: the bare "Message Type: MESSAGE Task name: /root Sender: /root/core Payload:" rows must not appear in the Codex chat.
        Multi-agent traffic is one agent's message to another; its body is `encrypted_content`, so the readable `input_text` header carries no payload and says nothing the fleet strip does not already show.
        The row survives only when the payload itself is readable, and then names its sender.
        */
        Some("agent_message") => {
            let blocks = claude_content_blocks(payload.get("content"));
            if blocks.is_empty() {
                return None;
            }
            let text = blocks
                .iter()
                .filter_map(|block| match block {
                    SessionChatBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            let Some((sender, body)) = codex_agent_message_envelope(&text) else {
                return Some(transcript_message(SessionChatRole::System, blocks));
            };
            if body.is_empty() {
                return None;
            }
            let sender = extract_string(payload.get("author")).unwrap_or(sender);
            Some(transcript_message(
                SessionChatRole::System,
                vec![text_block(format!("Message from {sender}\n\n{body}"))],
            ))
        }
        _ => None,
    }
}

/// `tool_search_output` lists discovered tool namespaces rather than text.
fn codex_tool_search_output(tools: Option<&Value>) -> String {
    let Some(Value::Array(items)) = tools else {
        return String::new();
    };
    if items.is_empty() {
        return "No tools found".to_string();
    }
    let names: Vec<String> = items
        .iter()
        .filter_map(|item| extract_string(item.as_object().and_then(|inner| inner.get("name"))))
        .collect();
    if names.is_empty() {
        ghostex_gx_protocol::plural(items.len(), "tool", "tools")
    } else {
        names.join("\n")
    }
}

fn codex_event_message(
    payload: &Map<String, Value>,
    id: String,
    timestamp: Option<i64>,
) -> Option<SessionChatMessage> {
    let turn_id = extract_string(payload.get("turn_id"));
    let transcript_message = |role, blocks| SessionChatMessage {
        id: id.clone(),
        role,
        blocks,
        timestamp,
        source: SessionChatSource::Transcript,
        turn_id: turn_id.clone(),
        byte_offset: None,
        async_questions: None,
        queued: false,
        api_error: None,
        custom_message: None,
        compaction: None,
    };
    match payload.get("type").and_then(Value::as_str) {
        Some(CODEX_EVENT_TURN_ABORTED) => Some(transcript_message(
            SessionChatRole::System,
            vec![text_block(INTERRUPTED_STATUS_TEXT)],
        )),
        Some("user_message") => extract_string(payload.get("message")).map(|text| {
            transcript_message(
                SessionChatRole::User,
                vec![text_block(codex_question_reply_text(&text).unwrap_or(text))],
            )
        }),
        Some("agent_message") => extract_string(payload.get("message"))
            .map(|text| transcript_message(SessionChatRole::Assistant, vec![text_block(text)])),
        // How a chat with Codex's older history format holds an MCP call; as in the item below,
        // only its sounds are read here.
        Some("mcp_tool_call_end") => {
            let call = crate::session_chat_sounds::codex_call_of_event(payload);
            let blocks = codex_call_sounds(&call, timestamp);
            let call_id = extract_string(payload.get("call_id"));
            (!blocks.is_empty()).then(|| SessionChatMessage {
                id: call_id.map_or(id.clone(), |id| format!("{id}:sounds")),
                ..transcript_message(SessionChatRole::Assistant, blocks)
            })
        }
        /*
        CDXC:SessionChat 2026-08-07:
        Newer Codex builds (observed with gpt-5.6 rollouts, 2026-08) STOPPED
        writing the `user_message`/`agent_message` event lane entirely; visible
        turns instead arrive as `item_completed` events whose `item` is a
        `UserMessage`/`AgentMessage`. Without this arm every human/assistant
        message in a new-style rollout decoded to nothing — chat showed only
        reasoning summaries and tool calls, while the terminal showed the full
        final answer. The two lanes are mutually exclusive per file (measured
        over the 60 most recent local rollouts: 46 old-lane-only, 9
        new-lane-only, 0 both), so decoding both cannot double a turn. Like the
        old event lane, `item_completed` UserMessages carry only the visible
        typed prompt — never the harness-injected AGENTS.md/environment
        envelopes. Reasoning/McpToolCall (but for its sounds)/FileChange items and ordinary agent
        CommandExecutions are deliberately NOT decoded here: new-style
        rollouts still write their `response_item` twins, which remain the sole
        source for those lanes. A `source=user_shell` CommandExecution is the
        exception because it is a user-visible local command, not an agent tool;
        an agent's CommandExecution that exited non-zero is decoded only as the
        exit-code row below, never as a second tool row.
        */
        Some("item_completed") => {
            let item = as_record(payload.get("item"))?;
            let item_type = item.get("type").and_then(Value::as_str);
            if item_type == Some("CommandExecution")
                && item.get("source").and_then(Value::as_str) == Some("user_shell")
            {
                let command = item
                    .get("command")
                    .and_then(Value::as_array)
                    .and_then(|parts| parts.last())
                    .and_then(Value::as_str)?;
                let formatted_output = item.get("formatted_output").and_then(Value::as_str)?;
                let output = if formatted_output.trim().is_empty() {
                    format!(
                        "Exit code: {}",
                        item.get("exit_code")
                            .and_then(Value::as_i64)
                            .unwrap_or_default()
                    )
                } else {
                    formatted_output.trim_end().to_string()
                };
                return Some(SessionChatMessage {
                    id: extract_string(item.get("id")).unwrap_or(id),
                    role: SessionChatRole::User,
                    blocks: vec![
                        text_block(codex_user_shell_marker("bash-input", command)),
                        text_block(codex_user_shell_marker("bash-stdout", &output)),
                    ],
                    timestamp,
                    source: SessionChatSource::Transcript,
                    turn_id,
                    byte_offset: None,
                    async_questions: None,
                    queued: false,
                    api_error: None,
                    custom_message: None,
                    compaction: None,
                });
            }
            /*
            CDXC:SessionChat 2026-10-28 WHY:
            A Codex code-mode `exec` script that prints only a command's output
            (`text(r.output)`) leaves its result with no exit code, so a failed
            `cargo build` read as a success. The command's own outcome is this
            `CommandExecution` item, written between the `exec` call and its
            output, with no call id linking it to either. A non-zero exit becomes
            a system row that names the code and the command; the chat core
            pairs it with the `exec` call whose script ran that command and marks
            the result failed (gx-chat-core `transcript/command_exits.rs`). The
            row is a `<system-reminder>` so a core without that pass hides it
            instead of breaking the run of tool rows around it.
            SEE-ALSO: packages/gx-chat-core/src/transcript/command_exits.rs
            (`COMMAND_EXIT_PREFIX`, which must match `CODEX_COMMAND_EXIT_PREFIX`).
            */
            if item_type == Some("CommandExecution")
                && item.get("source").and_then(Value::as_str) != Some("user_shell")
            {
                let exit_code = item.get("exit_code").and_then(Value::as_i64)?;
                if exit_code == 0 {
                    return None;
                }
                let command = item
                    .get("command")
                    .and_then(Value::as_array)
                    .and_then(|parts| parts.last())
                    .and_then(Value::as_str)
                    .or_else(|| {
                        item.get("parsed_cmd")
                            .and_then(Value::as_array)
                            .and_then(|parts| parts.first())
                            .and_then(|part| part.get("cmd"))
                            .and_then(Value::as_str)
                    })?;
                return Some(SessionChatMessage {
                    id: extract_string(item.get("id")).unwrap_or(id),
                    role: SessionChatRole::System,
                    blocks: vec![text_block(format!(
                        "{CODEX_COMMAND_EXIT_PREFIX}{exit_code}: {command}</system-reminder>"
                    ))],
                    timestamp,
                    source: SessionChatSource::Transcript,
                    turn_id,
                    byte_offset: None,
                    async_questions: None,
                    queued: false,
                    api_error: None,
                    custom_message: None,
                    compaction: None,
                });
            }
            /*
            Codex's image generator is an Extension item rather than a tool
            call or an AgentMessage. The TUI renders it as `Generated Image`
            with the revised prompt and saved file; decoding the native event
            preserves that same information and gives the shared image viewer
            the local file path for its thumbnail. The multi-megabyte inline
            `result` stays in the rollout and never crosses the websocket.
            */
            if item_type == Some("Extension")
                && item.get("kind").and_then(Value::as_str) == Some("image_gen.generation")
                && item.get("status").and_then(Value::as_str) == Some("completed")
            {
                let generation_id = extract_string(item.get("id"))?;
                let path = extract_string(item.get("savedPath"))
                    .map(std::path::PathBuf::from)
                    .filter(|candidate| candidate.is_file());
                let revised_prompt = extract_string(item.get("revisedPrompt"));
                let mut detail = revised_prompt.unwrap_or_default();
                if let Some(path) = path.as_ref() {
                    if !detail.is_empty() {
                        detail.push_str("\n\n");
                    }
                    detail.push_str("Saved to: file://");
                    detail.push_str(&path.to_string_lossy());
                }
                let mut blocks = Vec::new();
                if let Some(path) = path {
                    blocks.push(SessionChatBlock::ImageRef {
                        path: Some(path.to_string_lossy().into_owned()),
                        url: None,
                        alt: Some("Generated image".to_string()),
                    });
                }
                blocks.push(SessionChatBlock::ToolCall {
                    name: "Generated Image".to_string(),
                    input: Value::String(detail),
                    call_id: None,
                });
                return Some(SessionChatMessage {
                    id: generation_id,
                    role: SessionChatRole::Assistant,
                    blocks,
                    timestamp,
                    source: SessionChatSource::Transcript,
                    turn_id,
                    byte_offset: None,
                    async_questions: None,
                    queued: false,
                    api_error: None,
                    custom_message: None,
                    compaction: None,
                });
            }
            // An MCP call's own output is the `response_item` above; only its sounds are read here,
            // which a code-mode script may never print.
            if item_type == Some("McpToolCall") {
                let blocks = codex_call_sounds(item, timestamp);
                if blocks.is_empty() {
                    return None;
                }
                return Some(SessionChatMessage {
                    id: extract_string(item.get("id")).map_or(id, |id| format!("{id}:sounds")),
                    role: SessionChatRole::Assistant,
                    blocks,
                    timestamp,
                    source: SessionChatSource::Transcript,
                    turn_id,
                    byte_offset: None,
                    async_questions: None,
                    queued: false,
                    api_error: None,
                    custom_message: None,
                    compaction: None,
                });
            }
            /*
            CDXC:SessionChat 2026-08-23:
            Compaction is a thread item, not a message, and it carries no
            content of its own — the whole record is its type. Codex keeps the
            summarised turns in the rollout, so without this row the chat gives
            the reader nothing at all to explain why the agent stopped knowing
            what it just did; the TUI prints `• Context compacted` at exactly
            this point. Read from the transcript rather than the screen so past
            compactions are still there when the user scrolls back, and so an
            AUTOMATIC one (`compact_token_budget`, no command typed) is marked
            too. It is the only `item_completed` variant decoded here that is
            not a visible message.
            */
            if item_type == Some("ContextCompaction") {
                let tokens_before = item
                    .get("pre_tokens")
                    .or_else(|| item.get("preTokens"))
                    .or_else(|| item.get("tokens_before"))
                    .or_else(|| item.get("tokensBefore"))
                    .and_then(Value::as_u64);
                let tokens_after = item
                    .get("post_tokens")
                    .or_else(|| item.get("postTokens"))
                    .or_else(|| item.get("tokens_after"))
                    .or_else(|| item.get("tokensAfter"))
                    .and_then(Value::as_u64);
                return Some(SessionChatMessage {
                    id: extract_string(item.get("id")).unwrap_or(id),
                    role: SessionChatRole::System,
                    blocks: vec![text_block(CONTEXT_COMPACTED_STATUS_TEXT)],
                    timestamp,
                    source: SessionChatSource::Transcript,
                    turn_id,
                    byte_offset: None,
                    async_questions: None,
                    queued: false,
                    api_error: None,
                    custom_message: None,
                    compaction: SessionChatCompaction::from_counts(tokens_before, tokens_after),
                });
            }
            // CDXC:SessionChat 2026-09-29 WHY:
            // Plan mode ends its turn with a `Plan` item instead of an AgentMessage (the `<proposed_plan>` message lane stays undecoded), so without this arm the chat showed "Implement this plan?" with no plan above it while the TUI printed `• Proposed Plan`.
            if item_type == Some("Plan") {
                let text = extract_string(item.get("text"))?;
                return Some(SessionChatMessage {
                    id: extract_string(item.get("id")).unwrap_or(id),
                    role: SessionChatRole::Assistant,
                    blocks: vec![text_block(text.trim_end().to_string())],
                    timestamp,
                    source: SessionChatSource::Transcript,
                    turn_id,
                    byte_offset: None,
                    async_questions: None,
                    queued: false,
                    api_error: None,
                    custom_message: None,
                    compaction: None,
                });
            }
            let role = match item_type {
                Some("UserMessage") => SessionChatRole::User,
                Some("AgentMessage") => SessionChatRole::Assistant,
                _ => return None,
            };
            let mut blocks = codex_item_content_blocks(item.get("content"));
            if role == SessionChatRole::User {
                for block in &mut blocks {
                    if let SessionChatBlock::Text { text } = block {
                        if let Some(framed) = codex_question_reply_text(text) {
                            *text = framed;
                        }
                    }
                }
            }
            if blocks.is_empty() {
                return None;
            }
            // CDXC:SessionChat 2026-09-14 WHY:
            // Async questions complete their tool call immediately; only the AgentMessage item carries the question UI. Submit through Codex's question editor so it retires the card before delivering the framed user message.
            let async_questions = if item_type == Some("AgentMessage") {
                item.get("questions")
                    .and_then(|value| {
                        serde_json::from_value::<Vec<SessionChatAsyncQuestion>>(value.clone()).ok()
                    })
                    .filter(|questions| {
                        !questions.is_empty()
                            && questions.iter().all(|question| {
                                !question.title.trim().is_empty()
                                    && question.options.as_ref().is_none_or(|options| {
                                        !options.is_empty()
                                            && options
                                                .iter()
                                                .all(|option| !option.trim().is_empty())
                                    })
                            })
                    })
            } else {
                None
            };
            Some(SessionChatMessage {
                id: extract_string(item.get("id")).unwrap_or(id),
                role,
                blocks,
                timestamp,
                source: SessionChatSource::Transcript,
                turn_id,
                byte_offset: None,
                async_questions,
                queued: false,
                api_error: None,
                custom_message: None,
                compaction: None,
            })
        }
        _ => None,
    }
}

/// CDXC:SessionChat 2026-09-24 WHY:
/// Codex 0.156 records an answer to an asynchronous question as a `<send_user_message_question_reply>` JSON envelope instead of 0.154's `> title\n\nanswer` text. Reframing it here keeps the chat bubble readable and lets every client retire the answered question by the same prefix.
fn codex_question_reply_text(text: &str) -> Option<String> {
    let body = text
        .trim()
        .strip_prefix("<send_user_message_question_reply>")?
        .strip_suffix("</send_user_message_question_reply>")?;
    let replies: Vec<Value> = serde_json::from_str(body.trim()).ok()?;
    let framed: Vec<String> = replies
        .iter()
        .filter_map(|reply| {
            let question = reply.get("question")?.as_str()?;
            let answer = reply.get("answer")?.as_str()?;
            Some(format!(
                "{}{answer}",
                crate::session_chat_async_questions::answer_prefix(question)
            ))
        })
        .collect();
    (!framed.is_empty()).then(|| framed.join("\n\n"))
}

fn codex_user_shell_marker(tag: &str, body: &str) -> String {
    // Same escaped-markup contract the archived slash commands replay with, so
    // one client rule decodes both.
    crate::session_chat_local_command::escaped_marker(tag, body)
}

/*
`item_completed` content blocks use their own spellings: `Text` (capitalized)
in AgentMessages, `text` in UserMessages, and `skill` for a slash-skill
invocation chip (`{type:"skill",name,path}`). The skill chip decodes to
NOTHING: the typed text already carries the `$name` mention (codex-cli 0.149
keeps the composer's `[$name](path)` link verbatim), and folding the chip into
the turn as extra text made the decoded user turn differ from the chat
composer's optimistic echo — the echo was then never consumed and the sent
message stayed duplicated at the bottom of the chat. Anything else falls
through to the shared mapper so future image/attachment blocks render like
Claude's.
*/
fn codex_item_content_blocks(content: Option<&Value>) -> Vec<SessionChatBlock> {
    let Some(Value::Array(items)) = content else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|entry| {
            let record = entry.as_object()?;
            match record.get("type").and_then(Value::as_str) {
                Some("Text") => extract_string(record.get("text")).map(text_block),
                Some("skill") => None,
                // CDXC:SessionChat 2026-11-24 WHY: A picture attached in a Native Codex chat is recorded as `{"type":"local_image","path":…}` in the UserMessage item, which the shared mapper does not know, so the user's own message showed without its picture and an image-only message vanished (found testing Native Codex on Linux).
                Some("local_image") => crate::session_chat::image_ref_block(record),
                _ => claude_content_block(record),
            }
        })
        .collect()
}

/// `custom_tool_call` carries its whole input as a raw string, which reaches the
/// same megabyte sizes tool OUTPUTS do, so the input takes the same display
/// bound (`bounded_tool_call_input`). Structured inputs pass through untouched.
fn codex_call_input(payload: &Map<String, Value>) -> Value {
    let raw = if let Some(arguments) = payload.get("arguments") {
        arguments.clone()
    } else {
        payload
            .get("input")
            .filter(|value| !value.is_null())
            .or_else(|| payload.get("action").filter(|value| !value.is_null()))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let mut input = bounded_tool_call_input(raw);
    scrub_encrypted_strings(&mut input);
    input
}

/// `Message Type: … Task name: … Sender: … Payload:` header of an inter-agent
/// message: the sender and whatever readable text follows the header.
fn codex_agent_message_envelope(text: &str) -> Option<(String, String)> {
    let text = text.trim_start();
    if !text.starts_with("Message Type:") {
        return None;
    }
    let mut sender = String::new();
    let mut lines = text.lines();
    let mut body: Option<String> = None;
    for line in lines.by_ref() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Sender:") {
            sender = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("Payload:") {
            body = Some(rest.trim().to_string());
            break;
        }
    }
    let mut body = body?;
    let rest = lines.collect::<Vec<_>>().join("\n");
    if !rest.trim().is_empty() {
        if !body.is_empty() {
            body.push('\n');
        }
        body.push_str(rest.trim());
    }
    Some((sender, body))
}

/// CDXC:SessionChat 2026-09-06 WHY:
/// Codex encrypts the bodies of its collaboration tool calls (`send_message`, `followup_task`), so their arguments carry an opaque Fernet token that filled the tool row with base64.
/// The token is replaced with a marker wherever it appears in a tool input; everything readable around it stays.
fn scrub_encrypted_strings(value: &mut Value) {
    match value {
        Value::String(text) => {
            if text.contains(ENCRYPTED_TOKEN_PREFIX) {
                *text = replace_encrypted_tokens(text);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(scrub_encrypted_strings),
        Value::Object(map) => map.values_mut().for_each(scrub_encrypted_strings),
        _ => {}
    }
}

const ENCRYPTED_TOKEN_PREFIX: &str = "gAAAAA";
const ENCRYPTED_TOKEN_MIN_LEN: usize = 60;

fn replace_encrypted_tokens(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(ENCRYPTED_TOKEN_PREFIX) {
        out.push_str(&rest[..start]);
        let candidate = &rest[start..];
        let len = candidate
            .char_indices()
            .find(|(_, ch)| !(ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '=')))
            .map(|(index, _)| index)
            .unwrap_or(candidate.len());
        if len >= ENCRYPTED_TOKEN_MIN_LEN {
            out.push_str("[encrypted]");
        } else {
            out.push_str(&candidate[..len]);
        }
        rest = &candidate[len..];
    }
    out.push_str(rest);
    out
}

/// CDXC:SessionChat 2026-10-17 WHY:
/// Codex records a call the user denied or stopped as an ordinary output with no failure flag: "aborted by user after 28.7s" (a code-mode `exec` running `tools.apply_patch`), "Wall time: … seconds\naborted by user", "patch rejected by user", "exec command rejected by user" or "patch rejected: <reason>" (codex-rs core/src/tools/parallel.rs, events.rs and apply_patch.rs, 0.163.0). Read as a success, a denied edit showed as "Edited 1 file" with its diff while the file never changed. The output's last line is matched exactly, so a command that merely prints these words is not a failure.
fn is_codex_refused_tool_output(output: &str) -> bool {
    let last = output.trim_end().lines().last().unwrap_or_default().trim();
    last == "aborted by user"
        || last
            .strip_prefix("aborted by user after ")
            .is_some_and(|rest| rest.ends_with('s'))
        || matches!(
            last,
            "patch rejected by user" | "exec command rejected by user" | "rejected by user"
        )
        || (output.trim_start().starts_with("patch rejected: ") && !output.contains('\n'))
}

/// CDXC:SessionChat 2026-10-17 WHY:
/// Codex 0.163 runs commands through its code-mode `exec` tool, whose result is a "Script completed\nWall time … seconds\nOutput:" header followed by `text(r)` of the `exec_command` reply: a JSON object `{"chunk_id", "wall_time_seconds", "exit_code", "original_token_count", "output"}`. Shown as recorded, a command's Result was that JSON with its escapes, literal `\r\n` on Windows. When the script printed such replies, the result is their `output` text with CRLF folded (the header goes, since the row shows its own duration), and a non-zero `exit_code` marks the call failed and leads its output as "Exit code N" (2026-10-24: the failed row said "ok add", its first printed line). Anything else the script printed stays as it was.
fn codex_exec_command_output(content: &Value) -> Option<(String, bool)> {
    let texts: Vec<String> = match content {
        Value::Array(items) => items
            .iter()
            .filter_map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .or_else(|| item.get("text").and_then(Value::as_str).map(str::to_string))
            })
            .collect(),
        Value::String(text) => match text.split_once("\nOutput:\n") {
            Some((header, rest)) => vec![format!("{header}\nOutput:\n"), rest.to_string()],
            None => vec![text.clone()],
        },
        _ => return None,
    };
    let is_header = |text: &str| {
        text.starts_with("Script ")
            && text.contains("\nWall time ")
            && text.trim_end().ends_with("Output:")
    };
    let envelope = |text: &str| -> Option<(String, bool)> {
        let value: Value = serde_json::from_str(text.trim()).ok()?;
        let record = value.as_object()?;
        if !record.contains_key("chunk_id") && !record.contains_key("exit_code") {
            return None;
        }
        let output = record.get("output")?.as_str()?;
        let output = output.replace("\r\n", "\n").trim_end().to_string();
        // A failed command leads with its exit code, as Claude's Bash results do, so its row
        // says "Exit code 1" rather than the first line the command printed.
        match record.get("exit_code").and_then(Value::as_i64) {
            Some(code) if code != 0 => Some((
                format!("Exit code {code}\n{output}").trim_end().to_string(),
                true,
            )),
            _ => Some((output, false)),
        }
    };
    if !texts.iter().any(|text| envelope(text).is_some()) {
        return None;
    }
    let mut failed = false;
    let mut parts = Vec::new();
    for (index, text) in texts.iter().enumerate() {
        if index == 0 && is_header(text) {
            continue;
        }
        match envelope(text) {
            Some((output, command_failed)) => {
                failed |= command_failed;
                if !output.is_empty() {
                    parts.push(output);
                }
            }
            None if !text.trim().is_empty() => parts.push(text.trim_end().to_string()),
            None => {}
        }
    }
    Some((parts.join("\n"), failed))
}

fn codex_tool_result(output: Option<&Value>) -> SessionChatBlock {
    let record = output.and_then(Value::as_object);
    let is_error = record.is_some_and(|inner| {
        inner.get("success") == Some(&Value::Bool(false))
            || inner.get("is_error") == Some(&Value::Bool(true))
    });
    let content = record
        .and_then(|inner| inner.get("content").or_else(|| inner.get("output")))
        .or(output);
    let (output, failed_command) = match content.and_then(codex_exec_command_output) {
        Some((output, failed)) => (bounded_tool_payload(output), failed),
        None => (tool_result_output(content), false),
    };
    let is_error = is_error || failed_command || is_codex_refused_tool_output(&output);
    SessionChatBlock::ToolResult {
        output,
        is_error: if is_error { Some(true) } else { None },
        call_id: None,
        patch: None,
    }
}

fn codex_summary_text(summary: Option<&Value>) -> Option<String> {
    let Some(Value::Array(items)) = summary else {
        return None;
    };
    let parts: Vec<String> = items
        .iter()
        .filter_map(|item| {
            extract_string(item.as_object().and_then(|inner| inner.get("text")))
                .or_else(|| extract_string(Some(item)))
        })
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

// ---------------------------------------------------------------------------
// Grok decoder (grok's ACP session-update log)
// ---------------------------------------------------------------------------

/*
CDXC:AgentProviders 2026-08-22:
Grok keeps two logs per session and chat follows the SECOND one.

`chat_history.jsonl` is the persisted conversation, rewritten only when a model
call finishes. A turn that spends a minute reasoning, or answers in one long
message, therefore lands in that file all at once: measured 43s of total silence
for a no-tool answer, and a 78s gap inside a real session's turn, during which
the chat pane sat on the user's prompt while the terminal streamed the reply.
That is the "chat is stuck on my message until I switch away and back" report —
switching remounts and re-reads the file, which by then has the whole turn.

`updates.jsonl` is the ACP session-update stream the TUI itself renders from,
appended block by block: the prompt, every thought, every assistant message,
each tool call and its completion, and a `turn_completed` boundary. It holds the
whole conversation for resumed AND forked sessions (a fork replays the parent's
turns into it), so it is a complete transcript, not just a live tail. It is also
the path grok's own hooks report, so `agentSessionPath` now needs no rewriting.

Two things come free with it: grok gets real turn boundaries (it had no
lifecycle decoder at all, which left the prompt queue's readiness rule guessing),
and the bootstrap rows chat_history keeps — the `<user_info>`/`<rules>` context
block and the `<system-reminder>` envelopes, which chat rendered as the user's
own first messages — do not exist in the update stream at all.

Transcript EXPORT deliberately still reads `chat_history.jsonl`: it is a
one-shot render of a finished conversation, where the persisted form is the
better source. See `resolve_export_transcript_path`.
*/

pub fn decode_codex_turn_lifecycle(
    line: &str,
    fallback_id: &str,
) -> Option<SessionChatTurnLifecycle> {
    decode_codex_turn_lifecycle_record(&parse_json_object(line)?, fallback_id)
}

/// Same as [`decode_codex_turn_lifecycle`] for a record the caller already parsed.
pub(crate) fn decode_codex_turn_lifecycle_record(
    record: &Map<String, Value>,
    fallback_id: &str,
) -> Option<SessionChatTurnLifecycle> {
    if record.get("type").and_then(Value::as_str) != Some("event_msg") {
        return None;
    }
    let payload = as_record(record.get("payload"))?;
    let state = match payload.get("type").and_then(Value::as_str) {
        Some(CODEX_EVENT_TURN_STARTED) => SessionChatTurnLifecycleState::Working,
        Some(CODEX_EVENT_TURN_ABORTED) => SessionChatTurnLifecycleState::Interrupted,
        Some(CODEX_EVENT_TURN_COMPLETE) => SessionChatTurnLifecycleState::Completed,
        _ => return None,
    };
    Some(SessionChatTurnLifecycle {
        state,
        turn_id: extract_string(payload.get("turn_id")).unwrap_or_else(|| fallback_id.to_string()),
        timestamp: parse_timestamp(record.get("timestamp")),
    })
}
