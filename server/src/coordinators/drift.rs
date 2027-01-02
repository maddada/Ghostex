//! Reminders on drift: the one-line reminder gxserver adds under the next message it delivers to a
//! coordinator whose last reply drifted from its playbook, and the note that sends a coordinator
//! back to its guide after a compaction its hooks could not report.
//!
//! CDXC:Coordinators 2026-11-13 DECISION:
//! User (Q2980 "Build it: auto-send + remind on drift"): when a coordinator's reply is missing the marked sections (while Marked handovers asks coordinators for them) or asks the user a question in plain text instead of an item ask, a form or a page, Ghostex adds a one-line reminder to the next message it delivers to that coordinator, at most once per `DRIFT_REMINDER_TURNS` turns so it doesn't nag; after a compaction it tells the coordinator to re-run `ghostex coordinator guide`. Then, through the coordinator: "the drift is mostly (1) the handover missing the correct marked sections, (2) questions asked in plain text instead of as a form (```questions block / item ask) or a page (inline HTML), and (3) rarer: the coordinator starting the work itself instead of starting threads", with a reminder that names each slip in one line ("Reminder: ask that as a form or an item ask, not in plain text; hand real work to a thread with start-thread; end with the marked sections.").
//! Detection is cheap and conservative, because a false reminder is worse than a missed one: the reply is judged once, when the next message is delivered (no hook or turn-end work), and only while the coordinator is not mid-turn; an unmarked reply counts only when it is longer than a short acknowledgement and holds no marker emoji at all; a question counts only when the reply's last paragraph ends with "?", outside code, with no form (```questions) or page in the reply, no ask tag named in it, and no item ask made since the coordinator's turn started; working itself counts only when the turn (from the prompt that started it, inside the transcript tail read) edited a file of its own project outside `docs/`, or ran a build or test command (cargo build/test, bun run, npm, xcodebuild and the like; never a `ghostex` call or `cargo xtask rebuild`, which coordinators run), and ran no `start-thread`. A turn is a new reply judged here. The compaction note is for the agents whose hooks cannot hand a coordinator its role again (Claude and Codex get it as SessionStart context, role.rs `coordinator_role_again`), read from the "Context compacted" row their transcript decoders write; the first look at a coordinator only notes the compaction it already had.
//! SEE-ALSO: server/src/session_chat_queue_runtime/send.rs (adds the notes and records them once delivered), packages/gx-chat-core/src/session/appended_notes.rs (the note texts every chat hides), server/src/coordinators/playbook/guide_reads.rs (`playbook_update_note`, the other note on the same seam).

use std::collections::{BTreeMap, HashSet};

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

use super::records::{now_iso, sql_error, SessionKey};
use crate::domain::DomainStateError;
use crate::session_chat::{SessionChatBlock, SessionChatMessage, SessionChatRole};
use ghostex_gx_chat_core::session::appended_notes::{
    drift_reminder, DriftSlip, CONTEXT_COMPACTED_NOTE,
};

/// At most one drift reminder per this many of the coordinator's turns.
pub const DRIFT_REMINDER_TURNS: u64 = 5;

/// Wall-clock cooldown (30 minutes) before repeating an unchanged Work items check or leftover
/// smoke-sessions note (CDXC:Coordinators 2026-12-23 Q1132 `dedupe-plus-backoff`).
const CHECK_REMINDER_COOLDOWN_MS: i64 = 30 * 60 * 1_000;

/// A reply shorter than this may go without its marked sections (short Inbox pointers in v2).
const MIN_UNMARKED_REPLY_CHARS: usize = 450;

/// Messages read from the transcript tail to find the newest reply and compaction.
const DRIFT_SCAN_LIMIT: usize = 60;

fn metadata_key(key: &SessionKey) -> String {
    format!("coordinatorDrift:{}:{}", key.0, key.1)
}

/// What gxserver remembers of a coordinator between deliveries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DriftRecord {
    /// The newest reply already judged (`<message id>:<length>`).
    judged: String,
    /// Replies judged so far: the coordinator's turns as this check counts them.
    turns: u64,
    /// The turn the last reminder went with.
    reminded_at_turn: Option<u64>,
    /// The newest compaction already handled.
    compaction: Option<String>,
    /// Digest of the last automatic work-items problem note sent (`work_problems_note`).
    problems_digest: Option<String>,
    /// The turn the last automatic work-items problem note went with.
    problems_reminded_at_turn: Option<u64>,
    /// Epoch ms when the last automatic work-items problem note went out (30m cooldown, Q1132).
    problems_reminded_at_ms: Option<i64>,
    /// Per-item cooldown timestamps keyed by `problem_cooldown_key` (`W12:unowned`, `W9:recheck`,
    /// etc.), so fixing 1 item, flipping `mine -> idle`, or a `mid_turn` delivery never wipes or
    /// bypasses the 30-minute cooldown for other items (CDXC:Coordinators 2026-12-27 WK-1).
    problems_by_item: BTreeMap<String, i64>,
    /// Digest of the last leftover smoke-session note sent (dedupe + 30m cooldown, Q1132).
    leftovers_digest: Option<String>,
    /// Epoch ms when the last leftover smoke-session note went out.
    leftovers_reminded_at_ms: Option<i64>,
    /// Set by `coordinator_compaction` when a Ghostex-initiated compaction completes so agents
    /// without `SessionStart(compact)` hooks (such as Native Codex) receive `compaction_summary`
    /// on the very first post-compaction turn even before the transcript marker row is flushed.
    pending_post_compact_summary: bool,
}

impl DriftDelivery {
    /// Whether the notes carry the whole guide, so no other note sends the coordinator to it.
    pub fn shows_rules(&self) -> bool {
        self.rules.is_some()
    }
}

impl DriftRecord {
    fn from_value(value: &Value) -> Self {
        Self {
            judged: value["judged"].as_str().unwrap_or_default().to_string(),
            turns: value["turns"].as_u64().unwrap_or_default(),
            reminded_at_turn: value["remindedAtTurn"].as_u64(),
            compaction: value["compaction"].as_str().map(str::to_string),
            problems_digest: value["problemsDigest"].as_str().map(str::to_string),
            problems_reminded_at_turn: value["problemsRemindedAtTurn"].as_u64(),
            problems_reminded_at_ms: value["problemsRemindedAtMs"].as_i64(),
            problems_by_item: value["problemsByItem"]
                .as_object()
                .map(|obj| {
                    obj.iter()
                        .filter_map(|(k, v)| v.as_i64().map(|ts| (k.clone(), ts)))
                        .collect()
                })
                .unwrap_or_default(),
            leftovers_digest: value["leftoversDigest"].as_str().map(str::to_string),
            leftovers_reminded_at_ms: value["leftoversRemindedAtMs"].as_i64(),
            pending_post_compact_summary: value["pendingPostCompactSummary"]
                .as_bool()
                .unwrap_or(false),
        }
    }

    fn to_value(&self) -> Value {
        json!({
            "judged": self.judged,
            "turns": self.turns,
            "remindedAtTurn": self.reminded_at_turn,
            "compaction": self.compaction,
            "problemsDigest": self.problems_digest,
            "problemsRemindedAtTurn": self.problems_reminded_at_turn,
            "problemsRemindedAtMs": self.problems_reminded_at_ms,
            "problemsByItem": self.problems_by_item,
            "leftoversDigest": self.leftovers_digest,
            "leftoversRemindedAtMs": self.leftovers_reminded_at_ms,
            "pendingPostCompactSummary": self.pending_post_compact_summary,
        })
    }
}

/// The notes for the message on its way to a coordinator, and the record to keep once it is
/// delivered ([`record_coordinator_drift`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriftDelivery {
    pub notes: Vec<String>,
    /// The notes tell the coordinator its context was compacted.
    pub compaction_noted: bool,
    /// The rules shown again after a compaction.
    rules: Option<super::playbook::RulesShown>,
    record: DriftRecord,
    /// The record changed (a reply was judged or a compaction seen), so it is written.
    changed: bool,
}

fn read_record(db: &Connection, key: &SessionKey) -> Option<DriftRecord> {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [metadata_key(key)],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    .map(|value| DriftRecord::from_value(&value))
}

/// Moves a coordinator's drift-reminder record from `from` to `to` inside the caller's write
/// transaction, replacing any stale row at `to` and removing `from`'s row.
pub fn carry_coordinator_drift(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
) -> Result<(), DomainStateError> {
    if from == to {
        return Ok(());
    }
    let from_key = metadata_key(from);
    let to_key = metadata_key(to);
    db.execute("DELETE FROM metadata WHERE key = ?1", [&to_key])
        .map_err(sql_error)?;
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) \
         SELECT ?2, value, ?3 FROM metadata WHERE key = ?1",
        rusqlite::params![&from_key, &to_key, now_iso()],
    )
    .map_err(sql_error)?;
    db.execute("DELETE FROM metadata WHERE key = ?1", [&from_key])
        .map_err(sql_error)?;
    Ok(())
}

/// Records that a Ghostex-initiated compaction just completed on `key`, ensuring the very next
/// delivered message carries `CONTEXT_COMPACTED_NOTE` and `compaction_summary` on agents whose
/// hooks do not inject post-compaction context (such as Native Codex, Q1115).
pub fn mark_compaction_needs_summary(db: &Connection, key: &SessionKey) {
    let mut record = read_record(db, key).unwrap_or_default();
    if record.pending_post_compact_summary {
        return;
    }
    record.pending_post_compact_summary = true;
    record.problems_digest = None;
    record.problems_reminded_at_turn = None;
    record.problems_by_item.clear();
    let _ = db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        rusqlite::params![metadata_key(key), record.to_value().to_string(), now_iso()],
    );
}

/// Keeps what a delivered message's notes were based on, so the same reply is not judged again
/// and the next reminder waits its turns.
pub fn record_coordinator_drift(db: &Connection, key: &SessionKey, delivery: &DriftDelivery) {
    if let Some(rules) = &delivery.rules {
        super::playbook::record_rules_shown(db, key, rules);
    }
    if !delivery.changed {
        return;
    }
    let _ = db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        rusqlite::params![
            metadata_key(key),
            delivery.record.to_value().to_string(),
            now_iso()
        ],
    );
}

pub(super) fn text_of(message: &SessionChatMessage) -> String {
    message
        .blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.trim()),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The transcript tail of a session, newest last; `None` when it cannot be read.
pub(super) fn transcript_tail(session: &Value) -> Option<Vec<SessionChatMessage>> {
    use crate::presentation::read_runtime_text;
    let agent = crate::session_chat::resolve_session_chat_transcript_agent(
        crate::session_chat_follower::session_chat_agent_for_session(session).as_deref(),
    )?;
    let path = crate::session_chat::resolve_session_chat_transcript_path_local(
        agent,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    )?;
    let page = crate::session_chat::read_session_chat_tail_page_local(
        agent,
        &path,
        DRIFT_SCAN_LIMIT,
        None,
    )
    .ok()?;
    match &*page {
        crate::session_chat::SessionChatTailPage::Page { messages, .. } => Some(messages.clone()),
        crate::session_chat::SessionChatTailPage::NotFound => None,
    }
}

/// The newest reply as `(identity, markdown, written at in epoch ms)`, only while it is the
/// transcript's newest text (a prompt after it means the next turn's reply is not written yet).
fn newest_reply(messages: &[SessionChatMessage]) -> Option<(String, String, Option<i64>)> {
    let (message, text) = messages
        .iter()
        .rev()
        .filter(|message| !message.queued && message.role != SessionChatRole::System)
        .map(|message| (message, text_of(message)))
        .find(|(_, text)| !text.is_empty())?;
    (message.role == SessionChatRole::Assistant).then(|| {
        (
            format!("{}:{}", message.id, text.len()),
            text,
            message.timestamp,
        )
    })
}

/// The newest "Context compacted" row's id.
fn newest_compaction(messages: &[SessionChatMessage]) -> Option<String> {
    messages
        .iter()
        .rev()
        .find(|message| {
            message.role == SessionChatRole::System
                && text_of(message) == crate::session_chat::CONTEXT_COMPACTED_STATUS_TEXT
        })
        .map(|message| message.id.clone())
}

/// The newest "Context compacted" row's id read from `session`'s transcript tail; `None` when the
/// transcript cannot be read or contains no compaction marker in the tail window.
pub(crate) fn newest_compaction_for_session(session: &Value) -> Option<String> {
    let messages = transcript_tail(session)?;
    newest_compaction(&messages)
}

/// `markdown` without its fenced code blocks.
pub(super) fn without_code(markdown: &str) -> String {
    let mut out = Vec::new();
    let mut fenced = false;
    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if !fenced {
            out.push(line);
        }
    }
    out.join("\n")
}

/// Whether `text` names an ask tag (`Q12`) or a work item (`W7`), as a reply pointing at an ask in
/// the dock does.
fn names_ask_tag(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| {
            let mut chars = word.chars();
            matches!(chars.next(), Some('Q' | 'W'))
                && word.len() > 1
                && chars.all(|c| c.is_ascii_digit())
        })
}

/// The reply ends on a question to the user written in its text, not a form or a page.
fn asks_in_text(reply: &str) -> bool {
    let lower = reply.to_ascii_lowercase();
    if lower.contains("```questions") || lower.contains("```html") || lower.contains("<html") {
        return false;
    }
    let prose = without_code(reply);
    let Some(last) = prose
        .split("\n\n")
        .map(str::trim)
        .filter(|paragraph| !paragraph.is_empty())
        .last()
    else {
        return false;
    };
    let Some(line) = last.lines().map(str::trim).rfind(|line| !line.is_empty()) else {
        return false;
    };
    if line.starts_with('>') {
        return false;
    }
    line.trim_end_matches(['*', '_', '`', ' ']).ends_with('?') && !names_ask_tag(last)
}

/// The reply goes without the marked sections it owes.
fn misses_marked_sections(reply: &str) -> bool {
    reply.chars().count() >= MIN_UNMARKED_REPLY_CHARS
        && !reply.contains("```questions")
        && !ghostex_gx_chat_core::transcript::marked_sections::has_any_marker(reply)
}

/// Whether the newest turn's triggering user prompt was an internal wake/report (not typed by
/// the user).
pub(super) fn turn_prompt_is_internal_wake(messages: &[SessionChatMessage]) -> bool {
    let Some(prompt) = messages.iter().rposition(|message| {
        message.role == SessionChatRole::User
            && !message.queued
            && message.blocks.iter().any(
                |block| matches!(block, SessionChatBlock::Text { text } if !text.trim().is_empty()),
            )
    }) else {
        return false;
    };
    let text = messages[prompt]
        .blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.trim()),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    super::is_internal_coordinator_wake_text(&text)
}

/// Whether the turn that `messages` end with was an internal wake's alone, with no message of the
/// user in it.
///
/// CDXC:Coordinators 2026-12-30 WHY: the newest prompt alone decided this, so a thread's report that landed while the coordinator worked on the user's message took the turn over, and the coordinator was told off for answering the user: 172 of 301 "reply only `ok`" reminders in a week of real chats. That taught it to leave the next question unanswered. A turn that began before `messages` counts as the user's, since a false reminder is worse than a missed one.
fn turn_was_an_internal_wake(messages: &[SessionChatMessage], session: &Value) -> bool {
    if !turn_prompt_is_internal_wake(messages) || super::stop_guard::asked_for_answer(messages) {
        return false;
    }
    let reply = messages.iter().rposition(|message| {
        message.role == SessionChatRole::Assistant
            && !message.queued
            && !text_of(message).is_empty()
    });
    reply.is_some_and(|at| {
        let since = crate::session_status::working_started_ms(
            session.pointer("/runtimeSettings/agentActivity"),
        );
        !crate::session_chat_joined_report::turn_before_ack(
            messages,
            at,
            since,
            true,
            super::is_internal_coordinator_wake_text,
        )
        .users
    })
}

/// Whether the newest turn invoked `start-thread`.
fn turn_ran_start_thread(messages: &[SessionChatMessage]) -> bool {
    turn_tool_calls(messages).is_some_and(|calls| {
        calls.iter().any(|(name, input)| {
            shell_command(name, input).is_some_and(|cmd| cmd.contains("start-thread"))
        })
    })
}

/// Whether the coordinator ran direct `gh pr ...` commands in the newest turn instead of
/// delegating PR inspection, CI waits, and merges to a worker thread (CDXC:Coordinators
/// 2026-12-27 SAF-4).
fn turn_ran_direct_gh_pr(messages: &[SessionChatMessage]) -> bool {
    let Some(calls) = turn_tool_calls(messages) else {
        return false;
    };
    calls.iter().any(|(name, input)| {
        shell_command(name, input).is_some_and(|cmd| {
            cmd.split(['\n', ';', '|', '&']).any(|part| {
                let part = part.trim();
                !part.starts_with("ghostex")
                    && (part.starts_with("gh pr ") || part.contains(" gh pr "))
            })
        })
    })
}

/// Whether the coordinator ran a polling or sleep-wait loop inside its own shell (SAF-4).
fn turn_ran_polling_shell(messages: &[SessionChatMessage]) -> bool {
    let Some(calls) = turn_tool_calls(messages) else {
        return false;
    };
    calls.iter().any(|(name, input)| {
        shell_command(name, input).is_some_and(|cmd| {
            let lower = cmd.to_ascii_lowercase();
            (lower.contains("gh run watch") || lower.contains("gh pr checks --watch"))
                || ((lower.contains("while ") || lower.contains("for "))
                    && lower.contains("sleep "))
        })
    })
}

/// Whether `reply` pastes a bare raw local Live page URL (`http://127.0.0.1:.../visual/...` or
/// `http://localhost:.../visual/...`) in chat prose outside fenced code blocks and Markdown links
/// (SAF-4).
fn has_bare_local_visual_url(reply: &str) -> bool {
    let prose = without_code(reply);
    for needle in ["http://127.0.0.1:", "http://localhost:"] {
        let mut rest = prose.as_str();
        while let Some(idx) = rest.find(needle) {
            let prefix = &rest[..idx];
            let after = &rest[idx..];
            let url_end = after
                .find(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"' | '\''))
                .unwrap_or(after.len());
            let url = &after[..url_end];
            // Markdown `[title](http://...)` is preceded by `](`; bare URLs are not.
            let in_markdown_link = prefix.ends_with("](");
            if !in_markdown_link && url.contains("/visual/") {
                return true;
            }
            rest = &after[url_end..];
        }
    }
    false
}

/// Detects Coordinator v2 chat replies that echo Inbox bucket headings (`Needs you:`, `Blocked:`,
/// `Done:`, `In progress:`, `Kicked off:`, `Since last time:`) or legacy marked-section emojis.
fn has_v2_inbox_echo_section(reply: &str) -> bool {
    if ghostex_gx_chat_core::transcript::marked_sections::has_any_marker(reply) {
        return true;
    }
    let mut in_code = false;
    for raw in reply.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_code = !in_code;
            continue;
        }
        if in_code || trimmed.is_empty() {
            continue;
        }
        let cleaned = trimmed
            .trim_start_matches(['#', '*', '_', '-', ' '])
            .trim_end_matches(['*', '_'])
            .trim()
            .to_ascii_lowercase();
        for prefix in [
            "needs you:",
            "needs you",
            "blocked:",
            "done:",
            "in progress:",
            "kicked off:",
            "since last time:",
            "also since last time:",
        ] {
            if cleaned == prefix
                || (prefix.ends_with(':') && cleaned.starts_with(prefix))
                || (cleaned.starts_with(prefix) && cleaned[prefix.len()..].starts_with(':'))
            {
                return true;
            }
        }
    }
    false
}

/// The tool calls of the newest turn: those after the last prompt in `messages`. `None` when the
/// tail read holds no prompt (a turn longer than the tail), so a part of a turn is never judged.
fn turn_tool_calls(messages: &[SessionChatMessage]) -> Option<Vec<(&str, &Value)>> {
    let prompt = messages.iter().rposition(|message| {
        message.role == SessionChatRole::User
            && message.blocks.iter().any(
                |block| matches!(block, SessionChatBlock::Text { text } if !text.trim().is_empty()),
            )
    })?;
    Some(
        messages[prompt + 1..]
            .iter()
            .flat_map(|message| message.blocks.iter())
            .filter_map(|block| match block {
                SessionChatBlock::ToolCall { name, input, .. } => Some((name.as_str(), input)),
                _ => None,
            })
            .collect(),
    )
}

/// The shell command a tool call runs, for the agents' shell tools (Claude's `Bash`, Codex's
/// `exec_command` and `shell`, and the like).
fn shell_command(name: &str, input: &Value) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if !(lower.contains("bash")
        || lower.contains("shell")
        || lower.contains("exec")
        || lower.contains("terminal")
        || lower == "run_command")
    {
        return None;
    }
    let command = input
        .get("command")
        .or_else(|| input.get("cmd"))
        .unwrap_or(input);
    match command {
        Value::String(text) => Some(text.clone()),
        Value::Array(parts) => Some(
            parts
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "),
        ),
        _ => None,
    }
}

/// The files a tool call edits: Claude's `Edit`, `MultiEdit`, `Write` and `NotebookEdit`, and
/// the files an `apply_patch` names.
fn edited_files(name: &str, input: &Value) -> Vec<String> {
    let lower = name.to_ascii_lowercase();
    if lower == "apply_patch" || lower.ends_with("apply_patch") {
        let patch = input
            .get("input")
            .or_else(|| input.get("patch"))
            .and_then(Value::as_str)
            .or_else(|| input.as_str())
            .unwrap_or_default();
        return patch
            .lines()
            .filter_map(|line| {
                ["*** Update File: ", "*** Add File: ", "*** Delete File: "]
                    .iter()
                    .find_map(|prefix| line.strip_prefix(prefix))
            })
            .map(|path| path.trim().to_string())
            .collect();
    }
    if !matches!(
        lower.as_str(),
        "edit"
            | "multiedit"
            | "write"
            | "notebookedit"
            | "str_replace_editor"
            | "write_file"
            | "edit_file"
    ) {
        return Vec::new();
    }
    ["file_path", "path", "notebook_path", "filePath"]
        .iter()
        .find_map(|key| input.get(*key).and_then(Value::as_str))
        .map(|path| vec![path.to_string()])
        .unwrap_or_default()
}

/// A file of the coordinator's own project (its `cwd`) outside `docs/`: real work, not notes.
fn is_project_file(path: &str, cwd: Option<&str>) -> bool {
    let path = path.trim();
    let relative = if path.starts_with('/') || path.starts_with('~') {
        let Some(cwd) = cwd
            .map(|cwd| cwd.trim_end_matches('/'))
            .filter(|cwd| !cwd.is_empty())
        else {
            return false;
        };
        match path
            .strip_prefix(cwd)
            .and_then(|rest| rest.strip_prefix('/'))
        {
            Some(rest) => rest,
            None => return false,
        }
    } else {
        path.trim_start_matches("./")
    };
    !relative.is_empty()
        && !relative.starts_with("docs/")
        && !relative.starts_with("..")
        && !relative.contains("agent-work")
}

/// A shell command that builds or tests (cargo build/test, bun run, npm, xcodebuild and the like).
/// A `ghostex` call never counts; `cargo xtask` is exempt on v1 coordinators, while v2 coordinators
/// offload local rebuilds/builds (`cargo xtask rebuild|start|build|test`) to a reusable worker
/// thread (`Q1095 offload-linux-rebuilds`).
fn builds_or_tests_for(command: &str, is_v2: bool) -> bool {
    const BUILDS: [&str; 16] = [
        "cargo build",
        "cargo test",
        "cargo check",
        "cargo clippy",
        "cargo run",
        "bun run",
        "bun test",
        "npm ",
        "pnpm ",
        "yarn ",
        "xcodebuild",
        "swift build",
        "swift test",
        "gradlew",
        "go build",
        "go test",
    ];
    const V2_XTASK_BUILDS: [&str; 5] = [
        "cargo xtask rebuild",
        "cargo xtask start",
        "cargo xtask build",
        "cargo xtask test",
        "cargo xtask typecheck",
    ];
    command.split(['\n', ';', '|', '&']).any(|part| {
        let part = part.trim();
        if part.starts_with("ghostex") {
            return false;
        }
        if is_v2
            && V2_XTASK_BUILDS
                .iter()
                .any(|build| part.starts_with(build) || part.contains(&format!(" {build}")))
        {
            return true;
        }
        !part.contains("cargo xtask")
            && BUILDS
                .iter()
                .any(|build| part.starts_with(build) || part.contains(&format!(" {build}")))
    })
}

/// The newest turn did the work itself: it edited its project's files or ran a build or test, and
/// started no thread.
fn worked_itself(messages: &[SessionChatMessage], session: &Value, is_v2: bool) -> bool {
    let Some(calls) = turn_tool_calls(messages) else {
        return false;
    };
    let cwd = session.get("cwd").and_then(Value::as_str);
    let mut worked = false;
    for (name, input) in calls {
        if let Some(command) = shell_command(name, input) {
            if command.contains("start-thread") {
                return false;
            }
            worked |= builds_or_tests_for(&command, is_v2);
        }
        worked |= edited_files(name, input)
            .iter()
            .any(|path| is_project_file(path, cwd));
    }
    worked
}

/// Whether the newest turn started a thread (`start-thread`) without touching any work item in the
/// same turn (`item add`, `item now`, `item edit`), risking an untracked ask (Card 1).
#[cfg(test)]
fn started_thread_without_item(messages: &[SessionChatMessage]) -> bool {
    let Some(calls) = turn_tool_calls(messages) else {
        return false;
    };
    let mut started = false;
    let mut touched_item = false;
    for (name, input) in calls {
        let Some(command) = shell_command(name, input) else {
            continue;
        };
        if command.contains("start-thread") {
            started = true;
        }
        if command.contains("item add")
            || command.contains("item now")
            || command.contains("item edit")
            || command.contains("item link")
        {
            touched_item = true;
        }
    }
    started && !touched_item
}

/// Whether the coordinator's last turn wrote or edited a side rules file (`standing-rules.md`,
/// `coordinator-rules.md`, `user-rules.md`, `rules.md`, excluding `AGENTS.md`/`CLAUDE.md`)
/// without calling `coordinator remember` or `playbook --add-override` (work-items review Card 8).
fn wrote_side_rules_file(messages: &[SessionChatMessage]) -> bool {
    let Some(calls) = turn_tool_calls(messages) else {
        return false;
    };
    let mut touched_side_file = false;
    let mut updated_memory = false;
    for (name, input) in calls {
        if let Some(command) = shell_command(name, input) {
            if command.contains("coordinator remember")
                || command.contains("orchestrator remember")
                || command.contains("--add-override")
                || command.contains("--replace-override")
            {
                updated_memory = true;
            }
        }
        for path in edited_files(name, input) {
            let file = path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if matches!(
                file.as_str(),
                "standing-rules.md"
                    | "standing_rules.md"
                    | "coordinator-rules.md"
                    | "coordinator_rules.md"
                    | "user-rules.md"
                    | "user_rules.md"
                    | "rules.md"
            ) {
                touched_side_file = true;
            }
        }
    }
    touched_side_file && !updated_memory
}

/// Whether the coordinator's last turn ran a smoke or test command that can leave Ghostex sessions
/// or test servers open (work-items review Card 8).
fn turn_ran_smoke_or_test(messages: &[SessionChatMessage]) -> bool {
    let Some(calls) = turn_tool_calls(messages) else {
        return false;
    };
    calls.into_iter().any(|(name, input)| {
        shell_command(name, input).is_some_and(|cmd| {
            let lower = cmd.to_ascii_lowercase();
            lower.contains("test-server")
                || lower.contains("smoke")
                || lower.contains("create-agent")
                || lower.contains("create-session")
                || lower.contains("agents create")
        })
    })
}

/// The coordinator made an item ask in its current turn (since its last recorded turn start), or,
/// with no turn start known, has any ask open.
fn asked_this_turn(db: &Connection, key: &SessionKey) -> bool {
    let start = super::turns::read_turn_starts(db)
        .remove(&format!("{}:{}", key.0, key.1))
        .and_then(|(_, current)| chrono::DateTime::parse_from_rfc3339(&current).ok());
    let Ok(items) = super::work::list_work_items(db, key) else {
        return true;
    };
    items
        .iter()
        .flat_map(|item| item.asks.iter())
        .any(|ask| match start {
            Some(start) => chrono::DateTime::parse_from_rfc3339(&ask.asked_at)
                .map_or(true, |asked| asked >= start),
            None => ask.is_open(),
        })
}

/// CDXC:Coordinators 2026-11-28 DECISION:
/// User, to a coordinator: "For anything that needs me or is blocked YOU MUST HAVE A PING. Please
/// fix this for all coordinators!!!!!" Its replies listed ❓ Needs you bullets (top up credits, say
/// "do it" in another app, clean up a test machine, pick a colour) while `needs-you list` was empty,
/// so the user had nothing to tap or answer. A reply with a ❓ Needs you or 🛑 Blocked section
/// (gx-chat-core `waits_on_reader`, read the way the chat draws it) while nothing the coordinator
/// asked waits on the user ([`had_ping_since`]) now earns the `Unpinged` reminder with the next
/// message, and that slip is not held back by `DRIFT_REMINDER_TURNS`: it is cheap to tell (a
/// section and an empty list) and the user asked for it every time. A reply that carries its own
/// form (```questions) or Live page card (```visual) is its own ping. It reminds, never blocks:
/// the reply has already been sent. The reply is judged when the next message arrives, often the
/// user's answer to the very ask it pointed at, so a ping counts when it was open as the reply was
/// written: still open, or settled (answered, done, withdrawn) or dismissed since. Only a
/// coordinator with no ping at all is reminded; a section that names one open ask while another
/// bullet has none is not caught.
/// The reply's ❓ Needs you or 🛑 Blocked section has no ping behind it: nothing the coordinator
/// asked waited on the user when it was written (`written_at`, epoch ms; unknown never reminds),
/// and the reply carries no form or page of its own.
/// Whether a reply opened a plain-bold or Markdown-heading "Needs you" or "Blocked" section
/// without its emoji marker (e.g. `**Needs you**`, `## Needs you:`, `**Blocked:**`), with at
/// least one real line underneath (not just "Nothing." or "None."). Catches post-compaction
/// unpinged sections that drifted off the emoji markers.
fn plain_waits_on_reader(reply: &str) -> bool {
    let lines: Vec<&str> = reply.lines().collect();
    let mut fenced = false;
    let mut index = 0;
    while index < lines.len() {
        let trimmed = lines[index].trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            index += 1;
            continue;
        }
        if fenced {
            index += 1;
            continue;
        }
        let heading = trimmed.trim_start_matches('#').trim();
        let is_heading_or_bold = trimmed.starts_with('#')
            || (heading.starts_with("**")
                && (heading.ends_with("**") || heading.ends_with("**:"))
                && heading.len() > 4);
        let label = heading
            .trim_end_matches(':')
            .trim_matches(['*', '_', ' '])
            .trim_end_matches(':')
            .trim()
            .to_ascii_lowercase();
        let is_wait_section =
            is_heading_or_bold && matches!(label.as_str(), "needs you" | "blocked");
        if is_wait_section {
            let mut next = index + 1;
            while next < lines.len() {
                let body = lines[next].trim();
                if body.is_empty() {
                    next += 1;
                    continue;
                }
                if body.starts_with('#') || body.starts_with("**") || body.starts_with("```") {
                    break;
                }
                let item = body
                    .trim_start_matches(['-', '*', '+', ' '])
                    .trim_end_matches(['.', '!', ' '])
                    .to_ascii_lowercase();
                if !item.is_empty() && !matches!(item.as_str(), "nothing" | "none" | "n/a") {
                    return true;
                }
                next += 1;
            }
        }
        index += 1;
    }
    false
}

/// Maximum tags expanded from a single range (`Q640–Q672`) when checking phantom Q-tag claims.
const MAX_Q_RANGE_SPAN: u64 = 50;

/// Strips inline backtick spans from a line so quoted examples like `` `Q640` `` are ignored.
fn strip_inline_code(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_code = false;
    for ch in line.chars() {
        if ch == '`' {
            in_code = !in_code;
            out.push(' ');
        } else if !in_code {
            out.push(ch);
        }
    }
    out
}

/// Parses a `Q<digits>` token into its number (`Q640` -> `640`).
fn parse_q_number(token: &str) -> Option<u64> {
    let rest = token
        .strip_prefix('Q')
        .or_else(|| token.strip_prefix('q'))?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse::<u64>().ok().filter(|n| *n > 0)
}

/// Extracts every `Q<n>` tag and `Q<n>–Q<m>` / `Q<n>-Q<m>` / `Q<n> to Q<m>` range from `line`.
fn extract_q_tags_from_line(line: &str, out: &mut Vec<u64>) {
    let clean = strip_inline_code(line);
    // Normalize range separators between Q tokens into spaces with a sentinel `..` token.
    let bytes: Vec<char> = clean.chars().collect();
    let mut tokens: Vec<String> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i];
        if ch.is_ascii_alphanumeric() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
                i += 1;
            }
            tokens.push(bytes[start..i].iter().collect());
        } else if matches!(ch, '-' | '\u{2013}' | '\u{2014}') {
            tokens.push("-".to_string());
            i += 1;
        } else if ch == '.' && i + 1 < bytes.len() && bytes[i + 1] == '.' {
            tokens.push("-".to_string());
            i += 2;
        } else {
            i += 1;
        }
    }
    let mut idx = 0;
    while idx < tokens.len() {
        if let Some(start_num) = parse_q_number(&tokens[idx]) {
            if idx + 2 < tokens.len()
                && matches!(tokens[idx + 1].as_str(), "-" | "to" | "through" | "thru")
            {
                if let Some(end_num) = parse_q_number(&tokens[idx + 2]) {
                    if end_num >= start_num && end_num - start_num <= MAX_Q_RANGE_SPAN {
                        for n in start_num..=end_num {
                            out.push(n);
                        }
                        idx += 3;
                        continue;
                    }
                }
            }
            out.push(start_num);
        }
        idx += 1;
    }
}

/// Whether `line` opens a Needs you or Blocked section (marked emoji or plain heading/bold/prefix).
fn is_needs_you_or_blocked_header(trimmed: &str) -> (bool, Option<&str>) {
    let without_marker = trimmed
        .strip_prefix('\u{2753}')
        .or_else(|| trimmed.strip_prefix('\u{1f6d1}'))
        .map(str::trim);
    if let Some(rest) = without_marker {
        // Inline `❓ Needs you: Q640–Q672` carries tags on the same line too.
        let inline = rest.split_once(':').map(|(_, tail)| tail.trim());
        return (true, inline);
    }
    let heading = trimmed.trim_start_matches('#').trim();
    let cleaned_prefix = heading
        .trim_start_matches(['*', '_', ' '])
        .to_ascii_lowercase();
    for prefix in ["needs you:", "blocked:"] {
        if let Some(rest) = cleaned_prefix.strip_prefix(prefix) {
            let offset = heading.len().saturating_sub(rest.len());
            let tail = heading.get(offset..).unwrap_or_default().trim_matches('*');
            return (true, Some(tail));
        }
    }
    let is_heading_or_bold = trimmed.starts_with('#')
        || (heading.starts_with("**")
            && (heading.ends_with("**") || heading.ends_with("**:"))
            && heading.len() > 4);
    let label = heading
        .trim_end_matches(':')
        .trim_matches(['*', '_', ' '])
        .trim_end_matches(':')
        .trim()
        .to_ascii_lowercase();
    if is_heading_or_bold && matches!(label.as_str(), "needs you" | "blocked") {
        return (true, None);
    }
    (false, None)
}

/// Whether `trimmed` opens another section (ending a Needs you / Blocked section).
fn is_other_section_header(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return false;
    }
    let has_other_marker = [
        "\u{2705}",
        "\u{1f680}",
        "\u{1f4e3}",
        "\u{1f6eb}",
        "\u{1f504}",
        "\u{23f8}",
        "\u{1f4e6}",
        "\u{1f9ea}",
        "\u{26a0}",
        "\u{1f4a1}",
    ]
    .iter()
    .any(|m| trimmed.starts_with(m));
    if has_other_marker {
        return true;
    }
    let heading = trimmed.trim_start_matches('#').trim();
    trimmed.starts_with('#')
        || (heading.starts_with("**")
            && (heading.ends_with("**") || heading.ends_with("**:"))
            && heading.len() > 4)
}

/// All `Q<n>` tags cited inside a reply's Needs you or Blocked sections (outside fenced code blocks).
fn cited_needs_you_tags(reply: &str) -> Vec<String> {
    let mut numbers: Vec<u64> = Vec::new();
    let mut fenced = false;
    let mut in_wait_section = false;
    for line in reply.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let (is_wait, inline) = is_needs_you_or_blocked_header(trimmed);
        if is_wait {
            in_wait_section = true;
            if let Some(tail) = inline {
                extract_q_tags_from_line(tail, &mut numbers);
            }
            continue;
        }
        if in_wait_section && is_other_section_header(trimmed) {
            in_wait_section = false;
            continue;
        }
        if in_wait_section {
            extract_q_tags_from_line(trimmed, &mut numbers);
        }
    }
    numbers.sort_unstable();
    numbers.dedup();
    numbers.into_iter().map(|n| format!("Q{n}")).collect()
}

/// Tags asked directly inside `reply` itself (pasted ```visual page blocks or ```questions forms).
fn tags_asked_in_reply(reply: &str) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    for block in crate::visual_pages::page_blocks(reply) {
        for tag in block.questions() {
            out.insert(tag.to_ascii_uppercase());
        }
    }
    for (_, body) in ghostex_gx_chat_core::transcript::question_forms::form_fences(reply) {
        let form = ghostex_gx_chat_core::transcript::question_forms::parse_form(&body);
        for q in form.questions {
            if !q.tag.is_empty() {
                out.insert(q.tag.to_ascii_uppercase());
            }
        }
    }
    out
}

/// Whether `key` is a Ghostex-wide coordinator (Chief of Staff / Ghostex AI, or a coordinator
/// created in the system no-project container), which legitimately relays real open `Q` tags owned
/// by project coordinators (GitHub #1459 Part B, Q1066 `fix-relay-tag-nag`).
fn is_wide_coordinator(db: &Connection, key: &SessionKey) -> bool {
    if crate::chief::read_record(db).is_some_and(|record| record.key() == *key) {
        return true;
    }
    crate::domain::DomainRepository::new(db, "")
        .get_project(&key.0)
        .ok()
        .flatten()
        .is_some_and(|project| crate::no_project::is_no_project_project(&project))
}

fn collect_valid_question_tags_for(
    root_dir: &std::path::Path,
    db: &Connection,
    key: &SessionKey,
    session: Option<&Value>,
    written_at: Option<i64>,
    valid: &mut std::collections::HashSet<String>,
) {
    let settled_since = |at: &str| {
        written_at.is_some_and(|since_ms| {
            chrono::DateTime::parse_from_rfc3339(at)
                .map_or(true, |at| at.timestamp_millis() >= since_ms)
        })
    };
    if let Ok(items) = super::work::list_work_items(db, key) {
        for item in items.iter().filter(|item| item.dropped_at.is_none()) {
            for ask in &item.asks {
                if !ask.tag.is_empty()
                    && (ask.is_open() || ask.settled_at.as_deref().is_some_and(settled_since))
                {
                    valid.insert(ask.tag.to_ascii_uppercase());
                }
            }
        }
    }
    if let Some(session) = session {
        for tag in crate::session_needs_you::open_or_recent_todo_tags(session, written_at) {
            valid.insert(tag);
        }
    }
    for (tag, settled) in crate::session_chat_open_questions::asked_question_tags(&key.0, &key.1) {
        if !settled {
            valid.insert(tag.to_ascii_uppercase());
        }
    }
    for (tag, (answered, _, _)) in
        crate::session_chat_open_questions::published_page_tags(root_dir, db, key)
    {
        if !answered {
            valid.insert(tag.to_ascii_uppercase());
        }
    }
    for name in crate::session_chat_dismissed::untold(db, &key.0, &key.1) {
        let mut nums = Vec::new();
        extract_q_tags_from_line(&name, &mut nums);
        for n in nums {
            valid.insert(format!("Q{n}"));
        }
    }
}

fn collect_other_coordinators_valid_tags(
    root_dir: &std::path::Path,
    db: &Connection,
    wide_key: &SessionKey,
    written_at: Option<i64>,
    valid: &mut std::collections::HashSet<String>,
) {
    let Ok(coordinators) = super::records::list_coordinators(db) else {
        return;
    };
    let repository = crate::domain::DomainRepository::new(db, "");
    for coord in coordinators {
        let other_key = (coord.project_id, coord.session_id);
        if other_key == *wide_key || super::v2_rollout::is_v1_silenced(db, &other_key) {
            continue;
        }
        let other_session = repository
            .get_session(&other_key.0, &other_key.1)
            .ok()
            .flatten();
        collect_valid_question_tags_for(
            root_dir,
            db,
            &other_key,
            other_session.as_ref(),
            written_at,
            valid,
        );
    }
}

/// Q tags cited under Needs you / Blocked in `reply` that do not exist in the user's real Needs
/// you (no open/recently-settled ask, to-do, form, or active published page holds them) (Q675).
/// For a Ghostex-wide coordinator (Chief of Staff / Ghostex AI), real open/recent tags held by
/// active project coordinators also count so relaying a child coordinator's tag never triggers
/// false phantom-tag reminders (GitHub #1459 Part B, Q1066).
pub fn phantom_question_tags(
    reply: &str,
    written_at: Option<i64>,
    root_dir: &std::path::Path,
    db: &Connection,
    key: &SessionKey,
    session: &Value,
) -> Vec<String> {
    let cited = cited_needs_you_tags(reply);
    if cited.is_empty() {
        return Vec::new();
    }
    let mut valid: std::collections::HashSet<String> = tags_asked_in_reply(reply);
    collect_valid_question_tags_for(root_dir, db, key, Some(session), written_at, &mut valid);
    if cited.iter().any(|tag| !valid.contains(tag)) && is_wide_coordinator(db, key) {
        collect_other_coordinators_valid_tags(root_dir, db, key, written_at, &mut valid);
    }
    cited
        .into_iter()
        .filter(|tag| !valid.contains(tag))
        .collect()
}

/// Human-readable `<ghostex-system>` correction note naming phantom Q tags claimed in a reply.
pub fn phantom_tags_note(missing: &[String]) -> Option<String> {
    phantom_tags_note_for(missing, false)
}

/// Same as [`phantom_tags_note`], without telling v2 coordinators to paste a ```` ```visual ```` block.
pub fn phantom_tags_note_for(missing: &[String], is_v2: bool) -> Option<String> {
    if missing.is_empty() {
        return None;
    }
    let range = ghostex_gx_chat_core::transcript::open_questions::tag_range(missing);
    let page_hint = if is_v2 {
        "or publish a page with `ghostex show`"
    } else {
        "or paste the `ghostex show` ```visual block"
    };
    Some(format!(
        "Reminder: your last reply listed {range} under Needs you/Blocked, but no open ask, to-do, form, or Live page in the user's Needs you holds {verb} {noun}. Create real pings (`ghostex coordinator item ask`, `ghostex needs-you add`, {page_hint}), or correct your reply.",
        verb = if missing.len() == 1 { "that" } else { "those" },
        noun = if missing.len() == 1 { "tag" } else { "tags" },
    ))
}

fn unpinged_needs_you(
    reply: &str,
    written_at: Option<i64>,
    root_dir: &std::path::Path,
    db: &Connection,
    key: &SessionKey,
    session: &Value,
) -> bool {
    let Some(written_at) = written_at else {
        return false;
    };
    let unpinged = (ghostex_gx_chat_core::transcript::marked_sections::waits_on_reader(reply)
        || plain_waits_on_reader(reply))
        && !reply.contains("```questions")
        && !reply.contains("```visual")
        && !had_ping_since(root_dir, db, key, session, written_at);
    if !unpinged {
        return false;
    }
    // GitHub #1459 Part B (Q1066): if a Ghostex-wide coordinator cites explicit Q tags under
    // Needs you / Blocked that all belong to real active project coordinators, do not fire an
    // unpinged-section false positive when it relays them.
    let cited = cited_needs_you_tags(reply);
    if !cited.is_empty() && is_wide_coordinator(db, key) {
        let mut child_tags = std::collections::HashSet::new();
        collect_other_coordinators_valid_tags(root_dir, db, key, Some(written_at), &mut child_tags);
        if cited.iter().all(|tag| child_tags.contains(tag)) {
            return false;
        }
    }
    true
}

/// Whether anything the coordinator `key` asked waited on the user at `since_ms`: an ask on one of
/// its work items (its threads' to-dos land there too) open now or settled since, a to-do of its
/// own (`ghostex needs-you add`, snoozed ones included) open now or settled since, a form or page
/// question open in its chat, or a question the user dismissed that the coordinator has not been
/// told of yet. An unreadable work list counts as a ping, so a read error never sends a false
/// reminder.
fn had_ping_since(
    root_dir: &std::path::Path,
    db: &Connection,
    key: &SessionKey,
    session: &Value,
    since_ms: i64,
) -> bool {
    let settled_since = |at: &str| {
        chrono::DateTime::parse_from_rfc3339(at)
            .map_or(true, |at| at.timestamp_millis() >= since_ms)
    };
    let asks = super::work::list_work_items(db, key).map_or(true, |items| {
        items
            .iter()
            .filter(|item| item.dropped_at.is_none())
            .flat_map(|item| item.asks.iter())
            .any(|ask| ask.settled_at.as_deref().map_or(true, settled_since))
    });
    let open_published_page =
        crate::session_chat_open_questions::published_page_tags(root_dir, db, key)
            .values()
            .any(|(answered, _, _)| !*answered);
    asks || open_published_page
        || crate::session_needs_you::had_open_todo_since(session, since_ms)
        || crate::session_chat_open_questions::open_question_count(session) > 0
        || !crate::session_chat_dismissed::untold(db, &key.0, &key.1).is_empty()
}

/// The drift reminder and compaction note for the next message to the coordinator `key` (its
/// session row `session`), with the record to keep once it is delivered; `None` for a session that
/// is not a coordinator.
pub fn coordinator_drift_delivery(
    db: &Connection,
    paths: &crate::paths::GxserverPaths,
    key: &SessionKey,
    session: &Value,
) -> Option<DriftDelivery> {
    super::records::read_coordinator(db, &key.0, &key.1)
        .ok()
        .flatten()?;
    let stored = read_record(db, key);
    let first_look = stored.is_none();
    let mut record = stored.unwrap_or_default();
    let mut notes = Vec::new();
    let mut changed = first_look;
    let messages = transcript_tail(session).unwrap_or_default();

    let mut rules = None;
    let mut compaction_noted = false;
    // Claude gets its role back from its SessionStart hook (which also carries
    // `compaction_summary`). Codex and other agents receive both notes here on the first message
    // after compaction; on every agent, a compaction clears the problem-digest dedupe so
    // unresolved work-item problems resurface on the next turn.
    let hook_hands_role_back = crate::agents::standing_role::hook_hands_role_back(session);
    let mut summary_digest: Option<String> = None;
    let mut summary_problem_keys: Vec<String> = Vec::new();
    let newest_comp = newest_compaction(&messages);
    let saw_new_transcript_compaction = newest_comp
        .as_deref()
        .is_some_and(|id| record.compaction.as_deref() != Some(id));
    let pending_from_supervisor = record.pending_post_compact_summary;
    if saw_new_transcript_compaction || pending_from_supervisor {
        if saw_new_transcript_compaction {
            super::compaction_policy::record_compaction_observed(db, key, newest_comp.as_deref());
        }
        if !first_look || pending_from_supervisor {
            record.problems_digest = None;
            record.problems_reminded_at_turn = None;
            record.problems_by_item.clear();
            // Every agent gets its rules here: a hook's text is capped at 10,000 characters.
            rules = super::playbook::rules_after_compaction(db, paths, key, session);
            compaction_noted = rules.is_some() || !hook_hands_role_back;
            if let Some(rules) = &rules {
                notes.push(rules.note.clone());
            } else if !hook_hands_role_back {
                notes.push(CONTEXT_COMPACTED_NOTE.to_string());
            }
            if !hook_hands_role_back {
                if let Some((summary, digest, keys)) =
                    super::work::compaction_summary_with_keys(db, key)
                {
                    notes.push(summary);
                    summary_digest = digest;
                    summary_problem_keys = keys;
                }
            }
        }
        if let Some(compaction) = newest_comp {
            record.compaction = Some(compaction);
        }
        record.pending_post_compact_summary = false;
        changed = true;
    }

    // What a compaction hands back is not a reminder; the project's Coordinator reminders switch
    // (project_checks.rs) drops every note after these.
    let compaction_notes = notes.len();
    let mid_turn = crate::session_chat_follower::session_chat_hook_working(session);
    if let Some((identity, reply, written_at)) = newest_reply(&messages).filter(|_| !mid_turn) {
        if identity != record.judged {
            record.judged = identity;
            record.turns += 1;
            changed = true;
            let due = record
                .reminded_at_turn
                .is_none_or(|at| record.turns >= at + DRIFT_REMINDER_TURNS);
            let is_v2 = super::v2_rollout::is_coordinator_v2(db, key);
            let mut slips = Vec::new();
            if due {
                if asks_in_text(&reply) && !asked_this_turn(db, key) {
                    slips.push(DriftSlip::AskedInText);
                }
                if worked_itself(&messages, session, is_v2) {
                    let server_id = session
                        .get("serverId")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let repo = crate::domain::DomainRepository::new(db, server_id);
                    if !is_v2 || !super::playbook::overrides_self_work_rule(db, &repo, key) {
                        slips.push(DriftSlip::WorkedItself);
                    }
                }
                // GBots and Coordinator v2 sessions reply in plain short sentences
                // (gbots/playbook.md "How you reply", Q1096 `plain-short-replies`); only v1
                // coordinators still use legacy Marked handovers sections.
                if !is_v2
                    && crate::agents::coordinator_marks_replies(paths)
                    && !crate::agents::is_gbot_chat(
                        session.get("runtimeSettings").and_then(Value::as_object),
                    )
                    && misses_marked_sections(&reply)
                {
                    slips.push(DriftSlip::Unmarked);
                }
            }
            // Only the paced slips wait their turns; the unpinged one goes every time it happens
            // (CDXC:Coordinators 2026-11-28 at `unpinged_needs_you`).
            let paced = !slips.is_empty();
            let v2_inbox_echo = is_v2 && has_v2_inbox_echo_section(&reply);
            if !is_v2 && unpinged_needs_you(&reply, written_at, &paths.root_dir, db, key, session) {
                slips.push(DriftSlip::Unpinged);
            }
            if let Some(reminder) = drift_reminder(&slips) {
                notes.push(reminder);
                if paced {
                    record.reminded_at_turn = Some(record.turns);
                }
            }
            if v2_inbox_echo {
                // CDXC:Coordinators 2026-12-18 DECISION (Q1125 `stop-needs-you-loop`):
                // Forbid `Needs you:` / `Done:` / `In progress:` / `Since last time:` chat
                // footers on Coordinator v2 instead of nudging with legacy phantom-tag reminders.
                notes.push(
                    "Reminder: never write `Needs you:`, `Blocked:`, `Done:`, `In progress:`, or `Since last time:` sections in chat (Inbox already tracks them). Keep start replies to 1 line and internal wakes to `ok`.".to_string(),
                );
            } else if !is_v2 && !slips.contains(&DriftSlip::Unpinged) {
                // Q675: also catch replies naming specific phantom Q tags even when another unrelated
                // ask is open (where `unpinged_needs_you` stays silent).
                let missing =
                    phantom_question_tags(&reply, written_at, &paths.root_dir, db, key, session);
                if let Some(note) = phantom_tags_note_for(&missing, is_v2) {
                    notes.push(note);
                }
            }
            // CDXC:Coordinators 2026-12-18 DECISION (Q1123/Q1124/Q1125):
            // Enforce v2 Inbox-first chat discipline across BOTH CLI and Native Chat (ACP):
            // (1) internal wakes (thread reports/notes/pipeline/peer messages) must reply only `ok`
            //     in chat (routing any user-facing result to Inbox);
            // (2) start-thread turns keep chat to 1 short line (putting catches in Inbox > Pings);
            // (3) an answer is up to four short lines, with a Live page for the rest (Q4006,
            //     2026-12-30).
            if is_v2 {
                let server_id = session
                    .get("serverId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let repo = crate::domain::DomainRepository::new(db, server_id);
                let checks = super::control::checks(paths, &repo, &key.0, &key.1);
                if checks.reply_length_check {
                    let internal_wake = turn_was_an_internal_wake(&messages, session);
                    if internal_wake && !super::is_quiet_ack_text(&reply) {
                        notes.push(
                            "Reminder: your last turn replied in chat to an internal wake/report instead of replying `ok`. Never narrate merges, releases, or thread updates in chat; put user-facing results into Inbox (`item done`, `ghostex coordinator answer`, `item ask`, or `ghostex show`) and reply only `ok`.".to_string(),
                        );
                    } else if !internal_wake
                        && !v2_inbox_echo
                        && !reply.contains("```visual")
                        && !reply.contains("```questions")
                        && super::stop_guard::is_long_reply_without_page_for_v2(
                            &reply,
                            super::stop_guard::StopRole::Coordinator,
                        )
                    {
                        if turn_ran_start_thread(&messages) {
                            notes.push(
                                "Reminder: after starting work, reply in 1 crisp line naming what started (no brief recap, bullet plan, or W<n>); put any catch, offline computer, or needed approval in Inbox > Pings (`item ask` / `needs-you add`).".to_string(),
                            );
                        } else {
                            notes.push(
                                "Reminder: answer the user in at most four short lines, the answer and its reason. Put the rest, and any pictures, on a Live page and say in the answer that it is coming. Never repeat the same text in chat and an Inbox card.".to_string(),
                            );
                        }
                    }
                }
                if turn_ran_direct_gh_pr(&messages) {
                    notes.push(
                        "Reminder: delegate PR inspection, CI polling, and merges (`gh pr ...`) to a worker thread instead of running `gh pr` in the coordinator; once the worker reports the PR/CI result, clear any `--on pr:<num>` wait with `ghostex coordinator item delivered pr <num>`.".to_string(),
                    );
                }
                if turn_ran_polling_shell(&messages) {
                    notes.push(
                        "Reminder: never poll or sleep in a shell inside the coordinator; use `ghostex coordinator item wait <W> --on ...` or let a worker thread wait.".to_string(),
                    );
                }
                if has_bare_local_visual_url(&reply) {
                    notes.push(
                        "Reminder: never paste raw local Live page URLs (`http://127.0.0.1:.../visual/...`) in chat; `ghostex show` already delivers the Live page card to the user's Inbox.".to_string(),
                    );
                }
            }
            // Coordinators v2: `start-thread` auto-attaches or auto-creates a `moving` work item
            // in gxserver unless `--no-item` is passed, so reminding about missing manual
            // `item add --thread` after `start-thread` is a stale false positive.
            if wrote_side_rules_file(&messages) {
                notes.push(
                    "Reminder: save project/user facts into coordinator memory (`ghostex coordinator remember [--shared] [--replaces M<n>] \"<fact>\"`) and recurring habits or triggers into Standing Rules (`ghostex coordinator rule add [--shared] --when <trigger> \"<rule>\"`), never in side files.".to_string(),
                );
            }
            if turn_ran_smoke_or_test(&messages) {
                let server_id = session
                    .get("serverId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let repo = crate::domain::DomainRepository::new(db, server_id);
                if let Some(leftover) = super::smoke_sessions::leftover_sessions_note(&repo, key) {
                    let now_ms = chrono::Utc::now().timestamp_millis();
                    let same_leftovers =
                        record.leftovers_digest.as_deref() == Some(leftover.as_str());
                    let cooldown_elapsed = record
                        .leftovers_reminded_at_ms
                        .is_none_or(|at| now_ms.saturating_sub(at) >= CHECK_REMINDER_COOLDOWN_MS);
                    if !same_leftovers || cooldown_elapsed {
                        notes.push(leftover.clone());
                        record.leftovers_digest = Some(leftover);
                        record.leftovers_reminded_at_ms = Some(now_ms);
                        changed = true;
                    }
                } else if record.leftovers_digest.is_some()
                    || record.leftovers_reminded_at_ms.is_some()
                {
                    record.leftovers_digest = None;
                    record.leftovers_reminded_at_ms = None;
                    changed = true;
                }
            }
        }
    }

    // Push open work-item problems automatically (work-items review Card 7), deduplicated per item
    // with a 30-minute cooldown (WK-1):
    // - `mine` and `idle` share the `unowned` family key so turning `mine -> idle` does not re-nag.
    // - Fixing 1 item or a `mid_turn` skip never wipes cooldowns for untouched items.
    // - Only items whose own cooldown elapsed (or that are brand-new) are included in the note.
    let now_ms = chrono::Utc::now().timestamp_millis();
    if summary_digest.is_some() || !summary_problem_keys.is_empty() {
        record.problems_digest = summary_digest;
        record.problems_reminded_at_turn = Some(record.turns);
        record.problems_reminded_at_ms = Some(now_ms);
        for item_key in summary_problem_keys {
            record.problems_by_item.insert(item_key, now_ms);
        }
        changed = true;
    } else {
        let problems = super::work::work_problems_list(db, key, !mid_turn);
        let active_keys: HashSet<String> = problems
            .iter()
            .map(super::work::problem_cooldown_key)
            .collect();
        let due_problems: Vec<super::work::WorkProblem> = problems
            .into_iter()
            .filter(|problem| {
                let item_key = super::work::problem_cooldown_key(problem);
                record
                    .problems_by_item
                    .get(&item_key)
                    .is_none_or(|at| now_ms.saturating_sub(*at) >= CHECK_REMINDER_COOLDOWN_MS)
            })
            .collect();
        if !due_problems.is_empty() {
            notes.push(super::work::format_work_problems_note(&due_problems));
            for problem in &due_problems {
                record
                    .problems_by_item
                    .insert(super::work::problem_cooldown_key(problem), now_ms);
            }
            record.problems_reminded_at_turn = Some(record.turns);
            record.problems_reminded_at_ms = Some(now_ms);
            changed = true;
        }
        // Prune only entries whose 30-minute cooldown has already elapsed and that are no longer
        // active; never wipe unexpired entries during `mid_turn` or brief status flickers.
        let before_len = record.problems_by_item.len();
        record.problems_by_item.retain(|item_key, at| {
            active_keys.contains(item_key)
                || now_ms.saturating_sub(*at) < CHECK_REMINDER_COOLDOWN_MS
        });
        if record.problems_by_item.len() != before_len {
            changed = true;
        }
    }

    let server_id = session
        .get("serverId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let repo = crate::domain::DomainRepository::new(db, server_id);
    if !super::control::checks(paths, &repo, &key.0, &key.1).reminders {
        notes.truncate(compaction_notes);
    }

    Some(DriftDelivery {
        compaction_noted,
        rules,
        notes,
        record,
        changed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_that_joins_the_users_turn_does_not_make_it_a_wake() {
        let wake = |entries: &[(&str, &str)]| {
            let rows: Vec<SessionChatMessage> = entries
                .iter()
                .enumerate()
                .map(|(at, (role, text))| {
                    serde_json::from_value(json!({
                        "id": format!("row{at}"), "role": role, "source": "transcript",
                        "timestamp": at as i64 * 1_000, "byteOffset": at * 100,
                        "blocks": [{"type": "text", "text": text}],
                    }))
                    .expect("row")
                })
                .collect();
            turn_was_an_internal_wake(&rows, &Value::Null)
        };
        let asked = ("user", "How far is the lake page?");
        let answer = ("assistant", "The lake page is half done.");
        let report = ("user", "Ghostex thread report: finished its turn.");
        assert!(!wake(&[asked, answer]));
        assert!(!wake(&[asked, report, answer]), "the user's own answer");
        assert!(wake(&[asked, answer, report, answer]));

        // Sent back to answer, its words are for the user.
        let note = super::super::stop_guard::still_waits_note(asked.1);
        assert!(!wake(&[
            asked,
            ("assistant", "ok"),
            ("user", &note),
            answer
        ]));
    }
}
