/*
CDXC:SessionChat 2026-09-10 DECISION:
User: a slash command sent from chat has to appear IN chat, the way PR #121's
`!` local commands do, and it has to still be there after a reload.

The agent CLIs cannot supply that. Claude records a `<command-name>` envelope
for only a handful of its commands (`/model`, `/effort`, `/compact`, `/mcp`,
`/plan`, `/usage`, `/login`); Codex records nothing for any of them; and
`/rename` — the command that prompted this — writes no transcript row at all.
So the durable record is ours, and it is the ONE exception to
session_chat_app_command.rs's "nothing here is ever persisted": that store is a
five-minute acknowledgement of what Ghostex typed, this file is the archive of
what the USER typed.

Each row replays as the envelope the CLI would have written, which is what buys
these rows their whole presentation for free: the chat core already draws
`<command-name>` as the user's own bubble and `<local-command-stdout>` as a
status note under it (`surface_skill_invocation_user_turns`), already folds `/model` and
`/effort` into their status pills, and already retires the live app-command
acknowledgement when a matching envelope reaches the messages. Nothing new
renders them.

SEE-ALSO: server/src/session_chat_app_command.rs (the live acknowledgement
these retire), server/src/session_chat_read.rs (the merge into a page),
packages/gx-chat-core/src/transcript/local_command.rs (the client's half of
the escaped-markup contract).
*/

use std::fs::{self, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde_json::{json, Map, Value};

use crate::session_chat::{
    SessionChatBlock, SessionChatMessage, SessionChatRole, SessionChatSource,
};

/// Rows replayed per session. Deep history is the transcript's job; this is the
/// command trail beside it, and a session that ran more than this many local
/// commands does not need its oldest ones back.
const LOCAL_COMMAND_LIMIT: usize = 200;
/// Output is appended as a second record under the same id, so the file holds
/// more lines than rows. Compaction rewrites it once it passes this.
const LOCAL_COMMAND_LINE_LIMIT: usize = 600;
/// Same ceiling `codex_command_output` applies to a screen diff.
const LOCAL_COMMAND_OUTPUT_CHARS: usize = 24_000;

/// The marker attribute PR #121 introduced for Codex's `!` commands: it tells
/// the client the payload is HTML-escaped, so a command or an output carrying
/// `<…>` survives the markup strip instead of being eaten by it.
pub(crate) const ESCAPED_MARKUP_ATTRIBUTE: &str = "data-ghostex-escaped=\"html\"";

#[derive(Clone, Debug)]
pub struct SessionChatLocalCommand {
    /// Unique per command and stable once written,
    /// so the output record can find its row and the client can dedupe.
    pub id: String,
    /// Command token including the slash, e.g. `/rename`.
    pub command: String,
    /// Everything after the token, verbatim. Empty for a bare command.
    pub args: String,
    /// What the CLI printed, once the screen diff settled. `None` until then.
    pub output: Option<String>,
    pub sent_at_ms: i64,
    /// Last transcript row before dispatch; an empty id means the transcript was empty.
    pub anchor_message_id: Option<String>,
    /// Set on a model change (session_chat_model_trail.rs) instead of a command the user sent.
    pub model_change: Option<Value>,
    /// The line of a chat that left the terminal (acp/leave_terminal.rs) instead of a command. Its
    /// `command` is empty, so an older gxserver, which would draw it as something the user typed,
    /// skips the row.
    pub moved_to_chat: bool,
    /// A quiet status note written into the chat (for example when Codex applied a Default pick to
    /// this chat only and kept its default). Like `moved_to_chat`, its `command` is empty so an
    /// older gxserver skips it safely on rollback.
    pub status_note: bool,
}

impl SessionChatLocalCommand {
    fn from_value(value: &Value) -> Option<Self> {
        let record = value.as_object()?;
        let id = record.get("id").and_then(Value::as_str)?.to_string();
        let command = record.get("command").and_then(Value::as_str)?.to_string();
        let moved_to_chat = record.get("movedToChat").and_then(Value::as_bool) == Some(true);
        let status_note = record.get("statusNote").and_then(Value::as_bool) == Some(true);
        if id.is_empty() || (command.is_empty() && !moved_to_chat && !status_note) {
            return None;
        }
        Some(Self {
            id,
            command,
            args: record
                .get("args")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            output: record
                .get("output")
                .and_then(Value::as_str)
                .map(str::to_string),
            sent_at_ms: record.get("sentAt").and_then(Value::as_i64).unwrap_or(0),
            anchor_message_id: record
                .get("anchorMessageId")
                .and_then(Value::as_str)
                .map(str::to_string),
            model_change: record.get("modelChange").cloned(),
            moved_to_chat,
            status_note,
        })
    }

    fn to_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("id".to_string(), json!(self.id));
        map.insert("command".to_string(), json!(self.command));
        map.insert("args".to_string(), json!(self.args));
        if let Some(output) = self.output.as_deref() {
            map.insert("output".to_string(), json!(output));
        }
        map.insert("sentAt".to_string(), json!(self.sent_at_ms));
        if let Some(anchor) = &self.anchor_message_id {
            map.insert("anchorMessageId".to_string(), json!(anchor));
        }
        if let Some(change) = &self.model_change {
            map.insert("modelChange".to_string(), change.clone());
        }
        if self.moved_to_chat {
            map.insert("movedToChat".to_string(), json!(true));
        }
        if self.status_note {
            map.insert("statusNote".to_string(), json!(true));
        }
        Value::Object(map)
    }

    /// `/rename pilot game work` — what the user typed, for the client's
    /// dedupe against the live app-command row.
    pub fn text(&self) -> String {
        if self.args.is_empty() {
            self.command.clone()
        } else {
            format!("{} {}", self.command, self.args)
        }
    }
}

/*
The line-leading slash law, matching `classifySessionChatSend` on the client:
untrimmed, so a leading space is prose, and the token has to look like a
command name rather than an absolute path — `/Users/sven/notes.md` pasted as a
whole message is a path, and archiving it as a command would put a permanent
lie in the trail. `/plugin:deploy` and `/ghostex-auto-rename-session` pass.
*/
pub fn parse_session_chat_local_command(text: &str) -> Option<(String, String)> {
    let (token, args) = match text.find(char::is_whitespace) {
        Some(at) => (&text[..at], text[at..].trim()),
        None => (text, ""),
    };
    let name = token.strip_prefix('/')?;
    if name.is_empty() || !name.starts_with(|ch: char| ch.is_ascii_alphanumeric()) {
        return None;
    }
    if !name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, ':' | '_' | '-' | '.'))
    {
        return None;
    }
    Some((token.to_string(), args.to_string()))
}

/// Commands whose one result row the CLI's own transcript already carries:
/// Claude's `/model`, `/effort` and `/fast` status pills, and the compaction row
/// for `/compact` (Codex's `ContextCompaction` record). Archiving them would add
/// a second, screen-scraped result under the authoritative one.
pub fn transcript_records_command_result(command: &str) -> bool {
    matches!(
        command.to_ascii_lowercase().as_str(),
        "/model" | "/effort" | "/fast" | "/compact"
    )
}

fn session_file(project_id: &str, session_id: &str) -> Option<PathBuf> {
    let project = sanitize_id(project_id)?;
    let session = sanitize_id(session_id)?;
    Some(
        ghostex_paths::GhostexPaths::resolve()
            .gxserver_state_dir()
            .join("session-commands")
            .join(project)
            .join(format!("{session}.jsonl")),
    )
}

fn sanitize_id(id: &str) -> Option<String> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(
        trimmed
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
                    ch
                } else {
                    '_'
                }
            })
            .collect(),
    )
}

fn append(project_id: &str, session_id: &str, row: &SessionChatLocalCommand) -> Option<()> {
    let path = session_file(project_id, session_id)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).ok()?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .ok()?;
    writeln!(file, "{}", row.to_value()).ok()?;
    Some(())
}

/// Archive one command the user sent from chat. Returns the row id, which the
/// caller carries so the settled output can be attached to the same row.
pub fn record_session_chat_local_command(
    project_id: &str,
    session_id: &str,
    text: &str,
) -> Option<String> {
    let row = prepare_session_chat_local_command(text)?;
    persist_session_chat_local_command(project_id, session_id, &row)?;
    Some(row.id)
}

pub(crate) fn prepare_session_chat_local_command(text: &str) -> Option<SessionChatLocalCommand> {
    let (command, args) = parse_session_chat_local_command(text)?;
    Some(SessionChatLocalCommand {
        id: uuid::Uuid::new_v4().to_string(),
        command,
        args,
        output: None,
        sent_at_ms: chrono::Utc::now().timestamp_millis(),
        anchor_message_id: None,
        model_change: None,
        moved_to_chat: false,
        status_note: false,
    })
}

/// The row of a chat that is about to leave the terminal, after its last message so far. `None`
/// when nothing was said in it yet: there is no conversation for the line to stand in.
pub(crate) fn prepare_moved_to_chat(session: &Value) -> Option<SessionChatLocalCommand> {
    let mut row = SessionChatLocalCommand {
        id: uuid::Uuid::new_v4().simple().to_string(),
        command: String::new(),
        args: String::new(),
        output: None,
        sent_at_ms: chrono::Utc::now().timestamp_millis(),
        anchor_message_id: None,
        model_change: None,
        moved_to_chat: true,
        status_note: false,
    };
    anchor_session_chat_local_command(&mut row, session);
    row.anchor_message_id
        .as_deref()
        .is_some_and(|anchor| !anchor.is_empty())
        .then_some(row)
}

/// A quiet status note anchored after the session's last message (or at the start if empty).
pub(crate) fn prepare_status_note(session: &Value, text: &str) -> Option<SessionChatLocalCommand> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut row = SessionChatLocalCommand {
        id: uuid::Uuid::new_v4().simple().to_string(),
        command: String::new(),
        args: String::new(),
        output: Some(text.to_string()),
        sent_at_ms: chrono::Utc::now().timestamp_millis(),
        anchor_message_id: None,
        model_change: None,
        moved_to_chat: false,
        status_note: true,
    };
    anchor_session_chat_local_command(&mut row, session);
    Some(row)
}

// CDXC:SessionChat 2026-09-10 WHY:
// Time-only page bounds dropped a command sent in the gap between adjacent pages. Persist the actual preceding transcript row so exactly one page owns it.
pub(crate) fn anchor_session_chat_local_command(
    command: &mut SessionChatLocalCommand,
    session: &Value,
) {
    let agent = crate::session_chat_follower::session_chat_agent_for_session(session);
    let last = crate::session_chat::resolve_session_chat_transcript_agent(agent.as_deref())
        .and_then(|agent| {
            let path = crate::session_chat::resolve_session_chat_transcript_path(
                agent,
                crate::server::read_runtime_text(session, "agentSessionId").as_deref(),
                crate::server::read_runtime_text(session, "agentSessionPath").as_deref(),
            )?;
            match crate::session_chat_fork_stitch::read_session_chat_tail_page_stitched(
                agent, &path, 1, None,
            )
            .ok()?
            .page
            {
                crate::session_chat::SessionChatTailPage::Page { messages, .. } => {
                    messages.last().map(|message| message.id.clone())
                }
                _ => None,
            }
        });
    command.anchor_message_id = Some(last.unwrap_or_default());
}

// CDXC:SessionChat 2026-09-10 WHY:
// Appends, output updates and compaction share a lock so replacing a compacted file cannot discard a concurrent write.
// Fixed lock stripes bound memory without serializing every session's archive I/O.
fn archive_lock(project_id: &str, session_id: &str) -> MutexGuard<'static, ()> {
    static LOCKS: OnceLock<[Mutex<()>; 32]> = OnceLock::new();
    let locks = LOCKS.get_or_init(|| std::array::from_fn(|_| Mutex::new(())));
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (project_id, session_id).hash(&mut hash);
    locks[hash.finish() as usize % locks.len()]
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

pub(crate) fn persist_session_chat_local_command(
    project_id: &str,
    session_id: &str,
    row: &SessionChatLocalCommand,
) -> Option<()> {
    let _guard = archive_lock(project_id, session_id);
    append(project_id, session_id, row)?;
    compact_if_needed(project_id, session_id, LOCAL_COMMAND_LIMIT);
    Some(())
}

/// Attach (or replace) the output of an archived command. Called every time the
/// screen probe refines a result, so the last record for an id wins.
pub fn attach_session_chat_local_command_output(
    project_id: &str,
    session_id: &str,
    id: &str,
    output: &str,
) {
    let _guard = archive_lock(project_id, session_id);
    let rows = load_unlocked(project_id, session_id);
    let Some(row) = rows.iter().find(|row| row.id == id) else {
        return;
    };
    let output: String = output.chars().take(LOCAL_COMMAND_OUTPUT_CHARS).collect();
    if row.output.as_deref() == Some(output.as_str()) {
        return;
    }
    let updated = SessionChatLocalCommand {
        output: Some(output),
        ..row.clone()
    };
    append(project_id, session_id, &updated);
    compact_if_needed(project_id, session_id, rows.len());
}

/// Archived rows, oldest first, one per id with the last record's output.
pub fn load_session_chat_local_commands(
    project_id: &str,
    session_id: &str,
) -> Vec<SessionChatLocalCommand> {
    let _guard = archive_lock(project_id, session_id);
    load_unlocked(project_id, session_id)
}

fn load_unlocked(project_id: &str, session_id: &str) -> Vec<SessionChatLocalCommand> {
    let Some(path) = session_file(project_id, session_id) else {
        return Vec::new();
    };
    let Ok(file) = fs::File::open(&path) else {
        return Vec::new();
    };
    let mut rows: Vec<SessionChatLocalCommand> = Vec::new();
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let Some(row) = serde_json::from_str::<Value>(&line)
            .ok()
            .as_ref()
            .and_then(SessionChatLocalCommand::from_value)
        else {
            continue;
        };
        match rows.iter_mut().find(|existing| existing.id == row.id) {
            Some(existing) => *existing = row,
            None => rows.push(row),
        }
    }
    rows.sort_by(|left, right| {
        left.sent_at_ms
            .cmp(&right.sent_at_ms)
            .then_with(|| left.id.cmp(&right.id))
    });
    if rows.len() > LOCAL_COMMAND_LIMIT {
        rows.drain(..rows.len() - LOCAL_COMMAND_LIMIT);
    }
    rows
}

/// Rewrite the file as one line per surviving row once appended updates have
/// made it longer than its rows justify.
fn compact_if_needed(project_id: &str, session_id: &str, row_count: usize) {
    let Some(path) = session_file(project_id, session_id) else {
        return;
    };
    let Ok(file) = fs::File::open(&path) else {
        return;
    };
    let lines = BufReader::new(file).lines().map_while(Result::ok).count();
    if lines <= LOCAL_COMMAND_LINE_LIMIT && row_count <= LOCAL_COMMAND_LIMIT {
        return;
    }
    let rows = load_unlocked(project_id, session_id);
    let body = rows
        .iter()
        .map(|row| row.to_value().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let temporary = path.with_extension("jsonl.tmp");
    if fs::write(&temporary, format!("{body}\n")).is_ok() {
        let _ = fs::rename(&temporary, &path);
    }
}

/// One archived command as the transcript rows the CLI would have written.
fn local_command_messages(row: &SessionChatLocalCommand) -> Vec<SessionChatMessage> {
    if row.moved_to_chat {
        return vec![crate::joined_chat::dividers::moved_to_chat(
            &row.id,
            row.sent_at_ms,
        )];
    }
    if row.status_note {
        let Some(output) = row.output.as_deref().filter(|output| !output.is_empty()) else {
            return Vec::new();
        };
        return vec![message(
            format!("local-command:{}", row.id),
            escaped_marker("local-command-stdout", output),
            row.sent_at_ms,
        )];
    }
    if let Some(change) = &row.model_change {
        // A chat from before the change's own line reads the text, in the words Claude uses.
        let model = change["toName"]
            .as_str()
            .or_else(|| change["to"].as_str())
            .unwrap_or_default();
        let fallback = if change["defaultKept"] == true {
            format!("Set model to `{model}` for this chat. Codex kept its default.")
        } else {
            format!("Set model to `{model}`")
        };
        let mut line = message(
            format!("local-command:{}", row.id),
            escaped_marker("local-command-stdout", &fallback),
            row.sent_at_ms,
        );
        line.custom_message = Some(crate::session_chat_model_trail::custom_message(
            change.clone(),
        ));
        return vec![line];
    }
    let mut command = escaped_marker("command-name", &row.command);
    if !row.args.is_empty() {
        // The space is load-bearing: the client reads these rows by stripping
        // their markup, and without it the name and its arguments would be
        // concatenated into one word.
        command.push(' ');
        command.push_str(&escaped_marker("command-args", &row.args));
    }
    let mut messages = vec![message(
        format!("local-command:{}", row.id),
        command,
        row.sent_at_ms,
    )];
    if let Some(output) = row.output.as_deref().filter(|output| !output.is_empty()) {
        messages.push(message(
            format!("local-command:{}:output", row.id),
            escaped_marker("local-command-stdout", output),
            // One millisecond later so the result can never sort above the
            // command that produced it.
            row.sent_at_ms.saturating_add(1),
        ));
    }
    messages
}

fn message(id: String, text: String, timestamp: i64) -> SessionChatMessage {
    SessionChatMessage {
        id,
        role: SessionChatRole::User,
        blocks: vec![SessionChatBlock::Text { text }],
        timestamp: Some(timestamp),
        source: SessionChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        async_questions: None,
        queued: false,
        api_error: None,
        custom_message: None,
        compaction: None,
    }
}

/*
CDXC:SessionChat 2026-09-10 WHY:
The lines a local command added to the screen, found by anchoring on the tail of
the pre-send capture rather than by requiring the whole historical prefix to
stay byte-identical: Codex repaints old `/status` cells with refreshed
rate-limit timestamps, and Claude repaints its own footer, so a strict prefix
comparison reported the entire screen as new. Shared by both extractors below
so one proven anchor search serves every agent.
*/
pub(crate) fn newly_printed_lines(before: &[String], after: &[String]) -> Option<Vec<String>> {
    let boundary = (before.len().saturating_sub(16)..before.len()).find_map(|start| {
        let anchor = &before[start..];
        if !anchor
            .iter()
            .any(|line| line.chars().any(char::is_alphanumeric))
            || after.len() < anchor.len()
        {
            return None;
        }
        after
            .windows(anchor.len())
            .enumerate()
            .filter(|(_, window)| *window == anchor)
            .min_by_key(|(index, _)| index.abs_diff(start))
            .map(|(index, _)| index + anchor.len())
    })?;
    Some(after[boundary..].to_vec())
}

/// What one local command printed, for the agent whose screen this is. Codex
/// keeps its own extractor: its dialogs own the screen and get their own card.
pub fn session_chat_local_command_output(
    agent: Option<&str>,
    command: &str,
    before: &str,
    after: &str,
) -> Option<String> {
    if agent == Some("codex") {
        return crate::session_chat_codex_dialog::codex_command_output(command, before, after);
    }
    if agent == Some("empryo") {
        return crate::session_chat_empryo_command::empryo_command_output(before, after);
    }
    let before = normalize_local_command_screen(agent, before);
    let after = normalize_local_command_screen(agent, after);
    let before_history = screen_history(&before);
    let after_history = screen_history(&after);
    let mut cut_off = false;
    /*
    Claude echoes the command it intercepted onto its own composer line and
    hangs the result under it as an indented `⎿` branch, so the diff reads
    [blank, echo, result…] — the opposite of Codex, where a composer line means
    a prompt was submitted and everything after it belongs to the transcript.
    Take what the echo owns: the branch under it, ending at the first line that
    starts a new column, which is where an agent turn the transcript already
    records would begin. With no echo in the diff there is nothing to attribute
    it to, so the whole diff is the result.
    CDXC:SessionChat 2026-10-30 WHY: the command's own echo wins over any later
    composer line. A prompt typed into the terminal while the capture is open
    (no chat send ends it then) is a composer line too, and taking the newest one
    archived the turn under that prompt, Claude's live tool group included, as
    the command's output.
    */
    let result: Vec<String> = match newly_printed_lines(&before_history, &after_history) {
        Some(printed) => match printed
            .iter()
            .rposition(|line| is_echo_of(line, command))
            .or_else(|| printed.iter().rposition(|line| is_composer_line(line)))
        {
            Some(echo) => result_branch(&printed[echo + 1..]),
            None => printed,
        },
        /*
        CDXC:SessionChat 2026-09-10 DECISION:
        User: output taller than the chat-view grid shows the part still on
        screen rather than nothing, inside the same expandable row.
        Claude draws on the alternate screen, which keeps no scrollback, and
        chat view shrinks that grid to ~24 rows, so a 35-line `/context` pushes
        the pre-send lines the anchor needs off the top. Its own echo still
        attributes the result while it is visible; once even the echo is gone
        and none of the pre-send tail survives anywhere, everything left on the
        grid was printed after the send, so it is this command's output with
        its top cut off, and it says so. Any other anchor miss — a repaint that
        kept the old lines — attributes nothing.
        */
        None => {
            if let Some(echo) = after_history
                .iter()
                .rposition(|line| is_echo_of(line, command))
            {
                result_branch(&after_history[echo + 1..])
            } else if scrolled_past(&before_history, &after_history) {
                cut_off = true;
                after_history
            } else {
                return None;
            }
        }
    };
    let mut lines: Vec<String> = result
        .iter()
        .map(|line| strip_result_gutter(line))
        .filter(|line| !is_rule_line(line))
        .collect();
    // A panel still open when captured (`/status`) ends in its own key hint.
    if lines.last().is_some_and(|line| is_key_hint(line)) {
        lines.pop();
    }
    let output = lines.join("\n");
    let output = output.trim();
    if output.is_empty() {
        return None;
    }
    let output = if cut_off {
        format!("…\n{output}")
    } else {
        output.to_string()
    };
    Some(output.chars().take(LOCAL_COMMAND_OUTPUT_CHARS).collect())
}

fn normalize_local_command_screen(agent: Option<&str>, screen: &str) -> String {
    if agent == Some("hermes-agent") {
        return strip_hermes_chrome(screen);
    }
    if agent == Some("claude")
        && crate::session_chat_diff_panel::claude_diff_panel_on_screen(screen)
        && crate::session_chat_claude_dialog::detect_claude_dialog(screen).is_none()
    {
        crate::session_chat_screen_pane::strip_side_pane(screen)
    } else {
        screen.to_string()
    }
}

/*
CDXC:SessionChat 2026-09-28 WHY:
Hermes paints its own layout under the output: a status bar with running clocks,
the `<profile> ❯` composer between rules (a spinner replaces the profile while a
command runs), and a "command in progress" hint; stale copies of the bar land in
scrollback when Hermes prints above them. Left in, the pre-send anchor never
matched, so no Hermes slash command sent from chat got its output (observed
2026-09-28). Its `⚙️ /command` echo goes too: the chat already shows the command.
*/
fn strip_hermes_chrome(screen: &str) -> String {
    let lines: Vec<&str> = screen.lines().collect();
    let composer = crate::session_chat_composer::hermes_composer_row(screen).unwrap_or(lines.len());
    lines[..composer]
        .iter()
        .filter(|line| {
            let trimmed = line.trim();
            !crate::session_chat_options::is_hermes_statusline(trimmed)
                && !crate::session_chat_options::is_hermes_busy_hint(trimmed)
                && !(trimmed.starts_with('⚙')
                    && trimmed
                        .trim_start_matches(['⚙', '\u{fe0f}', ' '])
                        .starts_with('/'))
        })
        .copied()
        .collect::<Vec<_>>()
        .join("\n")
}

/*
CDXC:SessionChat 2026-10-30 WHY:
The echo's result is its `⎿` gutter and the rows indented under it. Claude
paints the turn that follows at the same two-space indent as that gutter
(`  Reading 1 file, running 1 shell command…` over its own `⎿` row), so
"any indented line" took the live tool group as `/login`'s output, and the
chat showed it under "Login successful" for the rest of the session. Once the
gutter opens, a row no deeper than the gutter that is not a gutter row of its
own starts something else.
*/
fn result_branch(lines: &[String]) -> Vec<String> {
    let mut gutter_indent: Option<usize> = None;
    let mut branch = Vec::new();
    for line in lines {
        if !is_result_branch(line) {
            break;
        }
        let trimmed = line.trim_start();
        if !trimmed.is_empty() {
            let indent = line.len() - trimmed.len();
            let gutter = trimmed.starts_with(['⎿', '└', '├']);
            match gutter_indent {
                Some(owner) if !gutter && indent <= owner => break,
                None if gutter => gutter_indent = Some(indent),
                _ => {}
            }
        }
        branch.push(line.clone());
    }
    branch
}

/// This command's own echo on a composer line, e.g. `❯ /context`.
fn is_echo_of(line: &str, command: &str) -> bool {
    if !is_composer_line(line) {
        return false;
    }
    let cleaned = line
        .trim()
        .trim_matches(['│', '┃', '▌'])
        .trim()
        .trim_start_matches(['❯', '›', '>'])
        .trim();
    !command.trim().is_empty() && cleaned == command.trim()
}

/// None of the last pre-send lines survive anywhere on the new grid, so every
/// line on it was printed after the send.
fn scrolled_past(before: &[String], after: &[String]) -> bool {
    let tail: Vec<&String> = before
        .iter()
        .rev()
        .filter(|line| line.chars().any(char::is_alphanumeric))
        .take(16)
        .collect();
    !after.is_empty() && !tail.is_empty() && !tail.iter().any(|line| after.contains(line))
}

/// The screen as comparable lines, with the composer and everything the CLI
/// paints below it (rules, statusline, hints) removed — that chrome repaints on
/// its own schedule and is not output.
fn screen_history(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text
        .lines()
        .map(|line| {
            crate::session_chat_options::normalize_spaces(
                &crate::session_chat_options::strip_ansi_sgr(line),
            )
            .trim_end()
            .to_string()
        })
        .collect();
    // Only the framed input is the current composer. A dialog can leave earlier command echoes visible above it.
    if let Some(composer) = lines.iter().enumerate().rposition(|(index, line)| {
        is_composer_line(line) && index > 0 && is_frame_line(&lines[index - 1])
    }) {
        lines.truncate(composer);
    }
    while lines.last().is_some_and(|line| {
        line.trim().is_empty() || is_frame_line(line) || is_right_aligned_notice(line)
    }) {
        lines.pop();
    }
    lines
}

/*
CDXC:SessionChat 2026-09-10 WHY:
Claude paints a right-aligned notice directly above its composer ("● high ·
/effort", "You've used 82% of your weekly limit") and swaps it between any two
captures. Left in the history it became the last line of every anchor, so a
`/rename` whose result was plainly on screen diffed to nothing, and a later
probe archived the notice itself as `/status`'s output. It is chrome: a result
line is indented by a gutter, never pushed to the right edge.
*/
fn is_right_aligned_notice(line: &str) -> bool {
    let indent = line.len() - line.trim_start().len();
    indent >= 40 && !line.trim().is_empty()
}

/// A composer input line: `❯` for Claude and most CLIs, `›` for Codex, and the
/// `>` of a box-drawn composer — matched only inside its box, because a bare
/// `>` at the start of a line is a markdown quote in the agent's own answer.
fn is_composer_line(line: &str) -> bool {
    let trimmed = line.trim();
    let cleaned = trimmed.trim_matches(['│', '┃', '▌']).trim();
    ((line.len() - line.trim_start().len() <= 1)
        && (cleaned.starts_with('❯') || cleaned.starts_with('›')))
        || (trimmed.contains('│') && cleaned.starts_with('>'))
}

/// A rule or box edge the CLI draws around its composer. Claude's top rule
/// carries the session title, so this cannot require the line to be pure
/// box-drawing.
fn is_frame_line(line: &str) -> bool {
    line.trim().starts_with(['─', '━', '╭', '╮', '╰', '╯'])
}

/// A panel's drawn edge (`▔▔▔`, `───`): drawing, not output.
fn is_rule_line(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty()
        && trimmed
            .chars()
            .all(|ch| matches!(ch, '▔' | '▁' | '─' | '━' | '═'))
}

fn is_key_hint(line: &str) -> bool {
    line.trim().to_ascii_lowercase().starts_with("esc to ")
}

/// A line hanging off the echoed command: blank, gutter-drawn, or indented.
fn is_result_branch(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty() || trimmed.starts_with(['⎿', '└', '├']) || line.starts_with([' ', '\t'])
}

/// Claude prints a command's result under a gutter glyph (`⎿`). The glyph is
/// the terminal's tree drawing, not part of the sentence.
fn strip_result_gutter(line: &str) -> String {
    let trimmed = line.trim_start();
    for glyph in ['⎿', '└', '├', '⏺'] {
        if let Some(rest) = trimmed.strip_prefix(glyph) {
            return rest.trim_start().to_string();
        }
    }
    line.to_string()
}

pub(crate) fn escaped_marker(tag: &str, body: &str) -> String {
    let mut escaped = String::with_capacity(body.len());
    for character in body.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ => escaped.push(character),
        }
    }
    format!("<{tag} {ESCAPED_MARKUP_ATTRIBUTE}>{escaped}</{tag}>")
}

/*
Which archived rows belong to the page being answered. A row is anchored to the
transcript message it FOLLOWS, never to raw time: pages are contiguous, so
"the last message at or before this row" identifies one page exactly, and a row
after the page's final message belongs to the live tail (there is nothing after
it anywhere) or to the next page up. The oldest page owns anything older than
the transcript itself, which is where a command sent before the CLI first
flushed lands.
*/
pub fn select_session_chat_local_commands(
    rows: Vec<SessionChatLocalCommand>,
    messages: &[SessionChatMessage],
    is_tail_page: bool,
    has_more: bool,
) -> Vec<SessionChatLocalCommand> {
    if rows.is_empty() {
        return Vec::new();
    }
    let stamps: Vec<i64> = messages
        .iter()
        .filter_map(|message| message.timestamp)
        .collect();
    let recorded = recorded_command_texts(messages);
    rows.into_iter()
        .filter(|row| {
            row.model_change.is_some()
                || !transcript_records_command_result(&row.command)
                || !recorded.contains(&row.text())
        })
        .filter(|row| {
            if row.model_change.is_some()
                && crate::session_chat_model_trail::has_own_row(messages, row)
            {
                return true;
            }
            if let Some(anchor) = row.anchor_message_id.as_deref() {
                return if anchor.is_empty() {
                    !has_more
                } else {
                    messages.iter().any(|message| message.id == anchor)
                };
            }
            let Some(&first) = stamps.first() else {
                // No timestamped transcript row to anchor against: the tail
                // page carries the trail, a pagination page never invents it.
                return is_tail_page;
            };
            if row.sent_at_ms < first {
                return !has_more;
            }
            let last = stamps.last().copied().unwrap_or(first);
            row.sent_at_ms < last || is_tail_page
        })
        .collect()
}

/*
The agent's own record wins. Claude writes a `<command-name>` envelope for the
commands it does record, and that row renders from the transcript; replaying
ours beside it would show the same command twice.
*/
fn recorded_command_texts(messages: &[SessionChatMessage]) -> Vec<String> {
    messages
        .iter()
        .filter(|message| message.role == SessionChatRole::User)
        .filter_map(|message| {
            let text = crate::session_chat_decode_claude::message_text(message);
            let name = between(&text, "<command-name>", "</command-name>")?;
            let args = between(&text, "<command-args>", "</command-args>").unwrap_or_default();
            Some(if args.is_empty() {
                name
            } else {
                format!("{name} {args}")
            })
        })
        .collect()
}

/// Claude records a plugin skill as `/plugin:name` however the user typed it, so the command
/// name is compared without its plugin.
/// SEE-ALSO: `command_key` in `packages/gx-chat-core/src/session/app_commands.rs` pairs the live
/// acknowledgement the same way.
fn same_command(recorded: &str, typed: &str) -> bool {
    fn short(text: &str) -> (&str, &str) {
        let (name, args) = text.split_once(' ').unwrap_or((text, ""));
        let name = name.trim_start_matches('/');
        (name.rsplit(':').next().unwrap_or(name), args.trim())
    }
    short(recorded) == short(typed)
}

fn between(text: &str, open: &str, close: &str) -> Option<String> {
    let start = text.find(open)? + open.len();
    let end = text[start..].find(close)? + start;
    Some(text[start..end].trim().to_string())
}

/// Merge the selected rows into a page, keeping it ordered oldest first.
pub fn merge_session_chat_local_commands(
    messages: Vec<SessionChatMessage>,
    rows: &[SessionChatLocalCommand],
) -> Vec<SessionChatMessage> {
    if rows.is_empty() {
        return messages;
    }
    let mut merged = messages;
    let mut replaced_ids = std::collections::HashMap::new();
    let mut last_model_change = i64::MIN;
    for row in rows {
        if row.model_change.is_some() {
            let after = std::mem::replace(&mut last_model_change, row.sent_at_ms);
            if crate::session_chat_model_trail::mark_own_row(&mut merged, row, after) {
                continue;
            }
        }
        // Pair one native envelope with one send; earlier identical commands must keep their own results.
        let native = merged.iter().position(|message| {
            row.model_change.is_none()
                && !row.moved_to_chat
                && !row.status_note
                && message.role == SessionChatRole::User
                && !message.id.starts_with("local-command:")
                && message
                    .timestamp
                    .is_some_and(|at| at >= row.sent_at_ms && at - row.sent_at_ms < 30_000)
                && recorded_command_texts(std::slice::from_ref(message))
                    .first()
                    .is_some_and(|recorded| same_command(recorded, &row.text()))
        });
        if let Some(at) = native {
            let replay = local_command_messages(row);
            let native_output = merged.get(at + 1).is_some_and(|message| {
                crate::session_chat_decode_claude::message_text(message)
                    .trim_start()
                    .starts_with("<local-command-stdout>")
            });
            // Keep native offsets and timestamps for pagination, but give both halves the stable archive identity.
            replaced_ids.insert(merged[at].id.clone(), replay[0].id.clone());
            merged[at].id = replay[0].id.clone();
            merged[at].blocks = replay[0].blocks.clone();
            if native_output {
                merged[at + 1].id = format!("local-command:{}:output", row.id);
            } else if let Some(output) = replay.get(1) {
                merged.insert(at + 1, output.clone());
            }
            continue;
        }
        if let Some(anchor) = row.anchor_message_id.as_deref() {
            let at = if anchor.is_empty() {
                Some(0)
            } else {
                merged
                    .iter()
                    .position(|message| {
                        message.id == anchor || replaced_ids.get(anchor) == Some(&message.id)
                    })
                    .map(|at| at + 1)
            };
            if let Some(mut at) = at {
                while merged.get(at).is_some_and(|message| {
                    message.id.starts_with("local-command:")
                        || crate::joined_chat::dividers::is_moved_to_chat(&message.id)
                }) {
                    at += 1;
                }
                merged.splice(at..at, local_command_messages(row));
                continue;
            }
        }
        for synthesized in local_command_messages(row) {
            let at = merged
                .iter()
                .rposition(|message| {
                    message.timestamp.unwrap_or(i64::MIN)
                        <= synthesized.timestamp.unwrap_or(i64::MIN)
                })
                .map(|index| index + 1)
                .unwrap_or(0);
            merged.insert(at, synthesized);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shape a Claude screen capture has: scroll-back, then the composer
    /// rule, the input line, another rule, and the status footer.
    fn claude_screen(history: &[&str]) -> String {
        let mut lines: Vec<String> = history.iter().map(|line| line.to_string()).collect();
        lines.push("──────────────────────────────── pilot game work ─".to_string());
        lines.push("❯ ".to_string());
        lines.push("──────────────────────────────────────────────────".to_string());
        lines.push("   📁 Ghostex · 🤖 Opus 5 (1M context)/high · 🧠 21%".to_string());
        lines.push("  ⏵⏵ bypass permissions on (shift+tab to cycle)".to_string());
        lines.join("\n")
    }

    fn row(
        id: &str,
        command: &str,
        args: &str,
        output: Option<&str>,
        sent_at_ms: i64,
    ) -> SessionChatLocalCommand {
        SessionChatLocalCommand {
            id: id.to_string(),
            command: command.to_string(),
            args: args.to_string(),
            output: output.map(str::to_string),
            sent_at_ms,
            anchor_message_id: None,
            model_change: None,
            moved_to_chat: false,
            status_note: false,
        }
    }

    fn transcript_row(id: &str, text: &str, timestamp: i64) -> SessionChatMessage {
        SessionChatMessage {
            id: id.to_string(),
            role: SessionChatRole::User,
            blocks: vec![SessionChatBlock::Text {
                text: text.to_string(),
            }],
            timestamp: Some(timestamp),
            source: SessionChatSource::Transcript,
            turn_id: None,
            byte_offset: None,
            async_questions: None,
            queued: false,
            api_error: None,
            custom_message: None,
            compaction: None,
        }
    }

    #[test]
    fn parses_only_line_leading_command_tokens() {
        assert_eq!(
            parse_session_chat_local_command("/rename pilot game work"),
            Some(("/rename".to_string(), "pilot game work".to_string()))
        );
        assert_eq!(
            parse_session_chat_local_command("/context"),
            Some(("/context".to_string(), String::new()))
        );
        assert_eq!(
            parse_session_chat_local_command("/plugin:deploy prod"),
            Some(("/plugin:deploy".to_string(), "prod".to_string()))
        );
        // A pasted path is not a command, and archiving it would put a
        // permanent lie in the trail.
        assert_eq!(
            parse_session_chat_local_command("/Users/sven/code/notes.md"),
            None
        );
        // Untrimmed, exactly like the client's send classification.
        assert_eq!(parse_session_chat_local_command(" /rename x"), None);
        assert_eq!(
            parse_session_chat_local_command("what does /rename do"),
            None
        );
        assert_eq!(parse_session_chat_local_command("! printf hi"), None);
    }

    #[test]
    fn reads_a_claude_command_result_off_the_screen() {
        let before = claude_screen(&["⏺ Earlier answer.", ""]);
        let after = claude_screen(&[
            "⏺ Earlier answer.",
            "",
            "❯ /rename pilot game work",
            "  ⎿ Session renamed to: pilot game work",
            "",
        ]);
        assert_eq!(
            session_chat_local_command_output(Some("claude"), "/rename", &before, &after)
                .as_deref(),
            Some("Session renamed to: pilot game work")
        );
    }

    /// Verbatim from the Main Coordinator on 2026-10-30: Claude started its turn under the `/login`
    /// result, and its live tool group was archived as part of that output.
    #[test]
    fn the_turn_after_the_result_is_not_part_of_it() {
        let before = claude_screen(&["⏺ Earlier answer.", ""]);
        let after = claude_screen(&[
            "⏺ Earlier answer.",
            "",
            "❯ /login",
            "  ⎿  Login successful",
            "",
            "  Reading 1 file, running 1 shell command…",
            "  ⎿  ~/Library/Application Support/ClipBook Rust/attachments/17baed5f418cefcc09072e278eb26968e63af46f6622f16b243ee8773f517127/2026-10-30_Ghostex_14-29-47@2x.png",
            "",
        ]);
        assert_eq!(
            session_chat_local_command_output(Some("claude"), "/login", &before, &after).as_deref(),
            Some("Login successful")
        );
        // The same turn a moment later, collapsed and moving on.
        let later = claude_screen(&[
            "⏺ Earlier answer.",
            "",
            "❯ /login",
            "  ⎿  Login successful",
            "",
            "  Read 1 file, ran 1 shell command",
            "",
            "⏺ Looking into why that message sat for seven hours.",
            "",
            "  Reading server/src/session_chat_queue_runtime/wait_reason.rs",
            "  ⎿  server/src/session_chat_queue_runtime/wait_reason.rs",
        ]);
        assert_eq!(
            session_chat_local_command_output(Some("claude"), "/login", &before, &later).as_deref(),
            Some("Login successful")
        );
        // A blank row inside the result keeps the rows indented under the gutter.
        let paragraphs = claude_screen(&[
            "⏺ Earlier answer.",
            "",
            "❯ /context",
            "  ⎿  Context Usage",
            "",
            "     Suggestions",
            "",
            "  Reading 1 file…",
        ]);
        assert_eq!(
            session_chat_local_command_output(Some("claude"), "/context", &before, &paragraphs)
                .as_deref(),
            Some("Context Usage\n\n     Suggestions")
        );
        // A prompt typed into the terminal under the result is not the command's echo.
        let typed = claude_screen(&[
            "⏺ Earlier answer.",
            "",
            "❯ /rename probe",
            "  ⎿  Session renamed to: probe",
            "",
            "❯ Read README.md",
            "",
            "  Reading 1 file…",
            "  ⎿  README.md",
        ]);
        assert_eq!(
            session_chat_local_command_output(Some("claude"), "/rename probe", &before, &typed)
                .as_deref(),
            Some("Session renamed to: probe")
        );
    }

    #[test]
    fn a_command_that_printed_nothing_has_no_output() {
        let before = claude_screen(&["⏺ Earlier answer."]);
        // Only the echo, and a repainted footer.
        let after = claude_screen(&["⏺ Earlier answer.", "❯ /diff"]);
        assert_eq!(
            session_chat_local_command_output(Some("claude"), "/rename", &before, &after),
            None
        );
    }

    #[test]
    fn replays_a_row_as_the_envelope_the_cli_would_have_written() {
        let messages = merge_session_chat_local_commands(
            Vec::new(),
            &[row(
                "1-0",
                "/rename",
                "pilot <game> work",
                Some("Session renamed to: pilot <game> work"),
                1_000,
            )],
        );
        let text = |index: usize| match &messages[index].blocks[0] {
            SessionChatBlock::Text { text } => text.clone(),
            _ => panic!("expected text"),
        };
        assert_eq!(messages.len(), 2);
        assert_eq!(
            text(0),
            "<command-name data-ghostex-escaped=\"html\">/rename</command-name> \
             <command-args data-ghostex-escaped=\"html\">pilot &lt;game&gt; work</command-args>"
        );
        assert_eq!(
            text(1),
            "<local-command-stdout data-ghostex-escaped=\"html\">Session renamed to: pilot &lt;game&gt; work</local-command-stdout>"
        );
        // The result can never sort above the command that produced it.
        assert!(messages[0].timestamp < messages[1].timestamp);
    }

    #[test]
    fn merges_a_row_after_the_message_it_followed() {
        let messages = vec![
            transcript_row("t1", "first prompt", 100),
            transcript_row("t2", "second prompt", 300),
        ];
        let merged =
            merge_session_chat_local_commands(messages, &[row("1-0", "/context", "", None, 200)]);
        let ids: Vec<&str> = merged.iter().map(|message| message.id.as_str()).collect();
        assert_eq!(ids, vec!["t1", "local-command:1-0", "t2"]);
    }

    #[test]
    fn a_page_only_claims_the_rows_anchored_inside_it() {
        let messages = vec![
            transcript_row("t1", "first prompt", 100),
            transcript_row("t2", "second prompt", 300),
        ];
        let inside = row("1-0", "/context", "", None, 200);
        let after_end = row("2-0", "/diff", "", None, 400);
        let before_start = row("0-0", "/rename", "early", None, 50);

        // Live tail: owns everything from its first message onwards.
        let tail = select_session_chat_local_commands(
            vec![inside.clone(), after_end.clone(), before_start.clone()],
            &messages,
            true,
            true,
        );
        assert_eq!(
            tail.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            vec!["1-0", "2-0"]
        );

        // A pagination page keeps the row anchored inside it and leaves the one
        // past its end to the page above, so neither is shown twice.
        let older = select_session_chat_local_commands(
            vec![inside.clone(), after_end.clone(), before_start.clone()],
            &messages,
            false,
            true,
        );
        assert_eq!(
            older.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            vec!["1-0"]
        );

        // The oldest page owns what predates the transcript itself.
        let oldest =
            select_session_chat_local_commands(vec![before_start.clone()], &messages, false, false);
        assert_eq!(
            oldest.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            vec!["0-0"]
        );
    }

    #[test]
    fn the_agents_own_record_wins() {
        let messages = vec![transcript_row(
            "t1",
            "<command-name>/model</command-name>\n<command-message>model</command-message>\n<command-args>opus</command-args>",
            100,
        )];
        let selected = select_session_chat_local_commands(
            vec![
                row("1-0", "/model", "opus", None, 150),
                row("1-1", "/context", "", None, 160),
            ],
            &messages,
            true,
            false,
        );
        assert_eq!(
            selected
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            vec!["1-1"]
        );
    }

    #[test]
    fn archives_and_replays_across_a_reload() {
        let project = format!("test-{}", std::process::id());
        let session = "archive-roundtrip";
        let path = session_file(&project, session).expect("path");
        let _ = fs::remove_file(&path);

        let id = record_session_chat_local_command(&project, session, "/rename pilot game work")
            .expect("recorded");
        attach_session_chat_local_command_output(
            &project,
            session,
            &id,
            "Session renamed to: pilot game work",
        );
        // A refinement replaces the output rather than adding a second row.
        attach_session_chat_local_command_output(
            &project,
            session,
            &id,
            "Session renamed to: final",
        );

        let rows = load_session_chat_local_commands(&project, session);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text(), "/rename pilot game work");
        assert_eq!(rows[0].output.as_deref(), Some("Session renamed to: final"));

        let _ = fs::remove_file(&path);
        // The per-project directory is this test's debris too.
        if let Some(parent) = path.parent() {
            let _ = fs::remove_dir(parent);
        }
    }

    fn notice(text: &str) -> String {
        format!("{}{text}", " ".repeat(120))
    }

    fn claude_screen_with_notice(history: &[&str], notice_text: &str) -> String {
        let mut lines: Vec<String> = history.iter().map(|line| line.to_string()).collect();
        lines.push(String::new());
        lines.push(notice(notice_text));
        lines.push("──────────────────────────────── probe one ─".to_string());
        lines.push("❯ ".to_string());
        lines.push("──────────────────────────────────────────────────".to_string());
        lines.push("  ⏵⏵ bypass permissions on (shift+tab to cycle)".to_string());
        lines.join("\n")
    }

    /// The shape captured live on 2026-09-10: the notice above the composer
    /// changed between the two captures, which used to break the anchor.
    #[test]
    fn ignores_the_notice_claude_repaints_above_its_composer() {
        let before = claude_screen_with_notice(&["⏺ Earlier answer."], "● high · /effort");
        let after = claude_screen_with_notice(
            &[
                "⏺ Earlier answer.",
                "❯ /rename probe one",
                "  ⎿  Session renamed to: probe one",
            ],
            "You've used 82% of your weekly limit · resets 8pm (Europe/Malta)",
        );
        assert_eq!(
            session_chat_local_command_output(Some("claude"), "/rename", &before, &after)
                .as_deref(),
            Some("Session renamed to: probe one")
        );
    }

    #[test]
    fn a_repainted_notice_alone_is_not_output() {
        let before = claude_screen_with_notice(&["⏺ Earlier answer."], "● high · /effort");
        let after = claude_screen_with_notice(
            &["⏺ Earlier answer."],
            "You've used 82% of your weekly limit",
        );
        assert_eq!(
            session_chat_local_command_output(Some("claude"), "/rename", &before, &after),
            None
        );
    }

    #[test]
    fn an_open_panel_drops_its_drawing_and_key_hint() {
        let before = claude_screen_with_notice(&["⏺ Earlier answer."], "● high · /effort");
        // An open panel replaces the composer, so there is no echo to hang off.
        let after = [
            "⏺ Earlier answer.",
            "▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔",
            "   Settings  Status   Config",
            "",
            "   Version:                 2.1.267",
            "",
            "   Esc to cancel",
        ]
        .join("\n");
        let output = session_chat_local_command_output(Some("claude"), "/rename", &before, &after)
            .expect("panel");
        assert!(
            output.contains("Version:                 2.1.267"),
            "{output}"
        );
        assert!(!output.contains('▔'), "{output}");
        assert!(!output.contains("Esc to cancel"), "{output}");
    }

    #[test]
    fn commands_the_transcript_records_are_not_archived() {
        for command in ["/model", "/Effort", "/fast", "/compact"] {
            assert!(transcript_records_command_result(command), "{command}");
        }
        for command in ["/rename", "/context", "/status"] {
            assert!(!transcript_records_command_result(command), "{command}");
        }
    }

    /// Chat view's 24-row grid: the pre-send lines scrolled off, the echo did not.
    #[test]
    fn a_tall_result_is_attributed_by_its_own_echo() {
        let before = claude_screen_with_notice(&["⏺ Old answer line."], "● high · /effort");
        let after = claude_screen_with_notice(
            &[
                "❯ /context",
                "  ⎿  Context Usage",
                "     ⛁ ⛁ ⛶ ⛶   61.6k/1m tokens (6%)",
                "     Auto-compact window: 1m tokens",
            ],
            "● high · /effort",
        );
        assert_eq!(
            session_chat_local_command_output(Some("claude"), "/context", &before, &after).as_deref(),
            Some("Context Usage\n     ⛁ ⛁ ⛶ ⛶   61.6k/1m tokens (6%)\n     Auto-compact window: 1m tokens")
        );
    }

    /// Even the echo scrolled off: what is left is this command's output, cut off.
    #[test]
    fn a_result_taller_than_the_grid_says_it_was_cut_off() {
        let before = claude_screen_with_notice(&["⏺ Old answer line."], "● high · /effort");
        let after = claude_screen_with_notice(
            &[
                "     Auto-compact window: 1m tokens",
                "     Suggestions",
                "       Read results using 309.7k tokens (31%)",
            ],
            "● high · /effort",
        );
        let output = session_chat_local_command_output(Some("claude"), "/context", &before, &after)
            .expect("cut-off output");
        assert!(output.starts_with("…\n"), "{output}");
        assert!(
            output.contains("Read results using 309.7k tokens"),
            "{output}"
        );
    }

    /// The old lines are still on screen, just repainted: nothing to attribute.
    #[test]
    fn a_repaint_that_kept_the_old_lines_attributes_nothing() {
        let before =
            claude_screen_with_notice(&["⏺ Old answer line.", "  second line"], "● high · /effort");
        let after = claude_screen_with_notice(
            &["⏺ Old answer line.", "  second line changed"],
            "● high · /effort",
        );
        assert_eq!(
            session_chat_local_command_output(Some("claude"), "/context", &before, &after),
            None
        );
    }

    #[test]
    fn status_note_round_trips_and_merges_as_single_stdout_row() {
        let mut note = row(
            "note-1",
            "",
            "",
            Some("Effort changed to Medium for this chat. Codex kept its default."),
            2_000,
        );
        note.status_note = true;
        note.anchor_message_id = Some("m1".to_string());

        let value = note.to_value();
        assert_eq!(value["statusNote"], json!(true));
        let parsed = SessionChatLocalCommand::from_value(&value).expect("status note parses");
        assert!(parsed.status_note);
        assert!(parsed.command.is_empty());

        let merged = merge_session_chat_local_commands(
            vec![transcript_row("m1", "First answer", 1_000)],
            &[parsed],
        );
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[1].id, "local-command:note-1");
        let text = crate::session_chat_decode_claude::message_text(&merged[1]);
        assert!(text.starts_with("<local-command-stdout"), "{text}");
        assert!(
            text.contains("Effort changed to Medium for this chat. Codex kept its default."),
            "{text}"
        );
    }
}
