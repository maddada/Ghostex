//! Reminders on drift: the one-line reminder gxserver adds under the next message it delivers to a
//! coordinator whose last reply drifted from its playbook, and the note that sends a coordinator
//! back to its guide after a compaction its hooks could not report.
//!
//! CDXC:Coordinators 2026-11-13 DECISION:
//! User (Q2980 "Build it: auto-send + remind on drift"): when a coordinator's reply is missing the marked sections (while Marked handovers asks coordinators for them) or asks the user a question in plain text instead of an item ask, a form or a page, Ghostex adds a one-line reminder to the next message it delivers to that coordinator, at most once per `DRIFT_REMINDER_TURNS` turns so it doesn't nag; after a compaction it tells the coordinator to re-run `ghostex coordinator guide`. Then, through the coordinator: "the drift is mostly (1) the handover missing the correct marked sections, (2) questions asked in plain text instead of as a form (```questions block / item ask) or a page (inline HTML), and (3) rarer: the coordinator starting the work itself instead of starting threads", with a reminder that names each slip in one line ("Reminder: ask that as a form or an item ask, not in plain text; hand real work to a thread with start-thread; end with the marked sections.").
//! Detection is cheap and conservative, because a false reminder is worse than a missed one: the reply is judged once, when the next message is delivered (no hook or turn-end work), and only while the coordinator is not mid-turn; an unmarked reply counts only when it is longer than a short acknowledgement and holds no marker emoji at all; a question counts only when the reply's last paragraph ends with "?", outside code, with no form (```questions) or page in the reply, no ask tag named in it, and no item ask made since the coordinator's turn started; working itself counts only when the turn (from the prompt that started it, inside the transcript tail read) edited a file of its own project outside `docs/`, or ran a build or test command (cargo build/test, bun run, npm, xcodebuild and the like; never a `ghostex` call or `cargo xtask rebuild`, which coordinators run), and ran no `start-thread`. A turn is a new reply judged here. The compaction note is for the agents whose hooks cannot hand a coordinator its role again (Claude and Codex get it as SessionStart context, role.rs `coordinator_role_again`), read from the "Context compacted" row their transcript decoders write; the first look at a coordinator only notes the compaction it already had.
//! SEE-ALSO: server/src/session_chat_queue_runtime/send.rs (adds the notes and records them once delivered), packages/gx-chat-core/src/session/appended_notes.rs (the note texts every chat hides), server/src/coordinators/playbook.rs (`playbook_update_note`, the other note on the same seam).

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

use super::records::{now_iso, SessionKey};
use crate::session_chat::{SessionChatBlock, SessionChatMessage, SessionChatRole};
use ghostex_gx_chat_core::session::appended_notes::{
    drift_reminder, DriftSlip, CONTEXT_COMPACTED_NOTE,
};

/// At most one drift reminder per this many of the coordinator's turns.
pub const DRIFT_REMINDER_TURNS: u64 = 5;

/// A reply shorter than this may go without its marked sections (an acknowledgement).
const MIN_UNMARKED_REPLY_CHARS: usize = 200;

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
    /// Digest of the last "Finished since you looked" pile reminder sent (Card 3).
    unseen_finished_digest: Option<String>,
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
            unseen_finished_digest: value["unseenFinishedDigest"].as_str().map(str::to_string),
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
            "unseenFinishedDigest": self.unseen_finished_digest,
        })
    }
}

/// The notes for the message on its way to a coordinator, and the record to keep once it is
/// delivered ([`record_coordinator_drift`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriftDelivery {
    pub notes: Vec<String>,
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

/// Keeps what a delivered message's notes were based on, so the same reply is not judged again
/// and the next reminder waits its turns.
pub fn record_coordinator_drift(db: &Connection, key: &SessionKey, delivery: &DriftDelivery) {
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

fn text_of(message: &SessionChatMessage) -> String {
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
fn transcript_tail(session: &Value) -> Option<Vec<SessionChatMessage>> {
    use crate::presentation::read_runtime_text;
    let agent = crate::session_chat::resolve_session_chat_transcript_agent(
        crate::session_chat_follower::session_chat_agent_for_session(session).as_deref(),
    )?;
    let path = crate::session_chat::resolve_session_chat_transcript_path(
        agent,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    )?;
    match crate::session_chat::read_session_chat_tail_page(agent, &path, DRIFT_SCAN_LIMIT, None)
        .ok()?
    {
        crate::session_chat::SessionChatTailPage::Page { messages, .. } => Some(messages),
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
fn without_code(markdown: &str) -> String {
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

/// Whether `reply` is a long text wall (over a few lines or carrying a multi-row Markdown table)
/// with no Live page or question form attached. Shared with `stop_guard.rs`.
fn is_long_reply_without_page(reply: &str) -> bool {
    super::stop_guard::is_long_reply_without_page(reply, super::stop_guard::StopRole::Coordinator)
}

/// The reply goes without the marked sections it owes.
fn misses_marked_sections(reply: &str) -> bool {
    reply.chars().count() >= MIN_UNMARKED_REPLY_CHARS
        && !reply.contains("```questions")
        && !ghostex_gx_chat_core::transcript::marked_sections::has_any_marker(reply)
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
/// A `ghostex` call and `cargo xtask` (coordinators run `cargo xtask rebuild`) never count.
fn builds_or_tests(command: &str) -> bool {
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
    command.split(['\n', ';', '|', '&']).any(|part| {
        let part = part.trim();
        !part.starts_with("ghostex")
            && !part.contains("cargo xtask")
            && BUILDS
                .iter()
                .any(|build| part.starts_with(build) || part.contains(&format!(" {build}")))
    })
}

/// The newest turn did the work itself: it edited its project's files or ran a build or test, and
/// started no thread.
fn worked_itself(messages: &[SessionChatMessage], session: &Value) -> bool {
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
            worked |= builds_or_tests(&command);
        }
        worked |= edited_files(name, input)
            .iter()
            .any(|path| is_project_file(path, cwd));
    }
    worked
}

/// Whether the newest turn started a thread (`start-thread`) without touching any work item in the
/// same turn (`item add`, `item now`, `item edit`), risking an untracked ask (Card 1).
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

/// Q tags cited under Needs you / Blocked in `reply` that do not exist in the user's real Needs
/// you (no open/recently-settled ask, to-do, form, or active published page holds them) (Q675).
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
    for tag in crate::session_needs_you::open_or_recent_todo_tags(session, written_at) {
        valid.insert(tag);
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
    cited
        .into_iter()
        .filter(|tag| !valid.contains(tag))
        .collect()
}

/// Human-readable `<ghostex-system>` correction note naming phantom Q tags claimed in a reply.
pub fn phantom_tags_note(missing: &[String]) -> Option<String> {
    if missing.is_empty() {
        return None;
    }
    let range = ghostex_gx_chat_core::transcript::open_questions::tag_range(missing);
    Some(format!(
        "Reminder: your last reply listed {range} under Needs you/Blocked, but no open ask, to-do, form, or Live page in the user's Needs you holds {verb} {noun}. Create real pings (`ghostex coordinator item ask`, `ghostex needs-you add`, or paste the `ghostex show` ```visual block), or correct your reply.",
        verb = if missing.len() == 1 { "that" } else { "those" },
        noun = if missing.len() == 1 { "tag" } else { "tags" },
    ))
}

fn unpinged_needs_you(
    reply: &str,
    written_at: Option<i64>,
    db: &Connection,
    key: &SessionKey,
    session: &Value,
) -> bool {
    let Some(written_at) = written_at else {
        return false;
    };
    (ghostex_gx_chat_core::transcript::marked_sections::waits_on_reader(reply)
        || plain_waits_on_reader(reply))
        && !reply.contains("```questions")
        && !reply.contains("```visual")
        && !had_ping_since(db, key, session, written_at)
}

/// Whether anything the coordinator `key` asked waited on the user at `since_ms`: an ask on one of
/// its work items (its threads' to-dos land there too) open now or settled since, a to-do of its
/// own (`ghostex needs-you add`, snoozed ones included) open now or settled since, a form or page
/// question open in its chat, or a question the user dismissed that the coordinator has not been
/// told of yet. An unreadable work list counts as a ping, so a read error never sends a false
/// reminder.
fn had_ping_since(db: &Connection, key: &SessionKey, session: &Value, since_ms: i64) -> bool {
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
    asks || crate::session_needs_you::had_open_todo_since(session, since_ms)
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

    // Claude and Codex get their role back from their SessionStart hook (which also carries
    // `compaction_summary`). Other agents receive both notes here; on every agent, a compaction
    // clears the problem-digest dedupe so unresolved work-item problems resurface on the next turn.
    let hook_hands_role_back = crate::agents::standing_role::hook_hands_role_back(session);
    let mut summary_digest: Option<String> = None;
    if let Some(compaction) = newest_compaction(&messages) {
        if record.compaction.as_deref() != Some(compaction.as_str()) {
            if !first_look {
                record.problems_digest = None;
                record.problems_reminded_at_turn = None;
                record.unseen_finished_digest = None;
                if !hook_hands_role_back {
                    notes.push(CONTEXT_COMPACTED_NOTE.to_string());
                    if let Some((summary, digest)) = super::work::compaction_summary(db, key) {
                        notes.push(summary);
                        summary_digest = digest;
                    }
                }
            }
            record.compaction = Some(compaction);
            changed = true;
        }
    }

    let mid_turn = crate::session_chat_follower::session_chat_hook_working(session);
    if let Some((identity, reply, written_at)) = newest_reply(&messages).filter(|_| !mid_turn) {
        if identity != record.judged {
            record.judged = identity;
            record.turns += 1;
            changed = true;
            let due = record
                .reminded_at_turn
                .is_none_or(|at| record.turns >= at + DRIFT_REMINDER_TURNS);
            let mut slips = Vec::new();
            if due {
                if asks_in_text(&reply) && !asked_this_turn(db, key) {
                    slips.push(DriftSlip::AskedInText);
                }
                if worked_itself(&messages, session) {
                    slips.push(DriftSlip::WorkedItself);
                }
                if crate::agents::coordinator_marks_replies(paths) && misses_marked_sections(&reply)
                {
                    slips.push(DriftSlip::Unmarked);
                }
            }
            // Only the paced slips wait their turns; the unpinged one goes every time it happens
            // (CDXC:Coordinators 2026-11-28 at `unpinged_needs_you`).
            let paced = !slips.is_empty();
            if unpinged_needs_you(&reply, written_at, db, key, session) {
                slips.push(DriftSlip::Unpinged);
            }
            if let Some(reminder) = drift_reminder(&slips) {
                notes.push(reminder);
                if paced {
                    record.reminded_at_turn = Some(record.turns);
                }
            }
            // Q675: also catch replies naming specific phantom Q tags even when another unrelated
            // ask is open (where `unpinged_needs_you` stays silent).
            if !slips.contains(&DriftSlip::Unpinged) {
                let missing =
                    phantom_question_tags(&reply, written_at, &paths.root_dir, db, key, session);
                if let Some(note) = phantom_tags_note(&missing) {
                    notes.push(note);
                }
            }
            if due && started_thread_without_item(&messages) {
                notes.push(
                    "Reminder: your last turn ran start-thread without attaching it to a work item (`ghostex coordinator item add \"<title>\" --thread <ref>` or `item edit W<n> --thread <ref>`).".to_string(),
                );
                record.reminded_at_turn = Some(record.turns);
            }
            if wrote_side_rules_file(&messages) {
                notes.push(
                    "Reminder: save rules the user states into your coordinator memory in the same turn (`ghostex coordinator remember --replaces <n> \"<rule>\"`), never in side files.".to_string(),
                );
            }
            if turn_ran_smoke_or_test(&messages) {
                let server_id = session
                    .get("serverId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let repo = crate::domain::DomainRepository::new(db, server_id);
                let since = super::turns::read_turn_starts(db)
                    .remove(&format!("{}:{}", key.0, key.1))
                    .map(|(_, current)| current);
                if let Some(leftover) = super::smoke_sessions::leftover_sessions_note(
                    &repo,
                    std::slice::from_ref(key),
                    since.as_deref(),
                ) {
                    notes.push(leftover);
                }
            }
            if due
                && crate::session_chat_catch_up::chat_setting_enabled(
                    paths,
                    "coordinatorAnswersAsLivePages",
                )
                && is_long_reply_without_page(&reply)
            {
                notes.push(
                    "Reminder: \"Answers as Live pages\" is on and your last reply was long with no Live page. Build a page from your items with `ghostex coordinator item page` or publish one with `ghostex show <file.html>`.".to_string(),
                );
                record.reminded_at_turn = Some(record.turns);
            }
        }
    }

    // Push open work-item problems automatically (work-items review Card 7), deduplicated by
    // digest so it fires when problems change, after compaction, or once every
    // `DRIFT_REMINDER_TURNS` turns while unresolved.
    if let Some(digest) = summary_digest {
        record.problems_digest = Some(digest);
        record.problems_reminded_at_turn = Some(record.turns);
        changed = true;
    } else if let Some((digest, note)) = super::work::work_problems_note(db, key, !mid_turn) {
        let digest_changed = record.problems_digest.as_deref() != Some(digest.as_str());
        let repeat_due = record
            .problems_reminded_at_turn
            .is_none_or(|at| record.turns >= at + DRIFT_REMINDER_TURNS);
        if digest_changed || repeat_due {
            notes.push(note);
            record.problems_digest = Some(digest);
            record.problems_reminded_at_turn = Some(record.turns);
            changed = true;
        }
    } else if record.problems_digest.is_some() || record.problems_reminded_at_turn.is_some() {
        record.problems_digest = None;
        record.problems_reminded_at_turn = None;
        changed = true;
    }

    // Surface "Finished since you looked" once all running threads settle (work-items review
    // Card 3) so quietly completed items become one Live page and one ping instead of being lost.
    if let Some((digest, note)) = super::work::unseen_finished_note(db, key) {
        if record.unseen_finished_digest.as_deref() != Some(digest.as_str()) {
            notes.push(note);
            record.unseen_finished_digest = Some(digest);
            changed = true;
        }
    } else if record.unseen_finished_digest.is_some() {
        record.unseen_finished_digest = None;
        changed = true;
    }
    Some(DriftDelivery {
        notes,
        record,
        changed,
    })
}
