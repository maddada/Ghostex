//! Ghostex's own chat transcript for Native ACP agents that keep none Ghostex can read: Kiro, fx
//! and a saved local ACP command. `ghostex acp-host` writes it from the ACP stream it already
//! reads, and Chat View reads it as the `acp` transcript family (`session_chat_decode_acp.rs`).
//!
//! CDXC:AgentProviders 2026-11-29 WHY:
//! Kiro's and fx's own session stores are private formats that change between releases, and a
//! saved local ACP command can be any agent at all, so the one stream every ACP agent shares
//! (`session/update`) is what the chat is built from. The rows are the Freebuff mirror's shape
//! (`kind` message, tool and lifecycle rows sharing a `turnId`), so the decoder is shared too.
//! A tool row is written once, when the call ends, because the reader keeps the first row of an
//! id; the running call shows through the host's live activity until then.
//! SEE-ALSO: server/src/session_chat_decode_acp.rs, packages/gx-protocol/src/session_chat_agents.rs (the `acp` family and its labels).

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::PathBuf;

use serde_json::{json, Map, Value};

/// Whether `family`'s Native host writes this mirror (it has no transcript of its own).
pub(crate) fn uses_ghostex_mirror(family: &str) -> bool {
    matches!(family, "kiro" | "fx") || super::local_command::is_local_family(family)
}

fn is_safe_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
}

/// Where the mirror of `native_session_id` lives, whether or not it exists yet.
pub(crate) fn mirror_path(native_session_id: &str) -> Option<PathBuf> {
    let id = native_session_id.trim();
    if !is_safe_session_id(id) {
        return None;
    }
    let file_name = id.replace(':', "_");
    Some(
        ghostex_paths::GhostexPaths::resolve()
            .gxserver_state_dir()
            .join("acp-mirror")
            .join(format!("{file_name}.jsonl")),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SegmentKind {
    Assistant,
    Reasoning,
}

struct Segment {
    kind: SegmentKind,
    text: String,
    started_at: i64,
}

#[derive(Default)]
struct PendingTool {
    title: Option<String>,
    kind: Option<String>,
    raw_input: Option<Value>,
    raw_output: Option<Value>,
    content: Vec<Value>,
    locations: Vec<Value>,
    started_at: i64,
}

/// The open mirror of one Native session.
pub(crate) struct AcpMirror {
    file: Option<File>,
    turn_id: Option<String>,
    seq: u64,
    segment: Option<Segment>,
    tools: HashMap<String, PendingTool>,
    tool_order: Vec<String>,
    /// While the agent replays a loaded conversation: rows are written only when the mirror was
    /// empty (a conversation Ghostex had not mirrored yet), so a resume never duplicates history.
    replaying: bool,
    record_replay: bool,
}

fn now_ms() -> i64 {
    super::host::now_ms()
}

impl AcpMirror {
    /// Opens (creating it owner-only) the mirror for `native_session_id`.
    pub(crate) fn open(native_session_id: &str) -> Option<Self> {
        let path = mirror_path(native_session_id)?;
        let dir = path.parent()?;
        fs::create_dir_all(dir).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(&path).ok()?;
        crate::platform::owner_only::restrict_file(&path);
        let empty = file.metadata().map(|m| m.len() == 0).unwrap_or(true);
        Some(Self {
            file: Some(file),
            turn_id: None,
            seq: 0,
            segment: None,
            tools: HashMap::new(),
            tool_order: Vec::new(),
            replaying: false,
            record_replay: empty,
        })
    }

    /// Marks the start and end of `session/load`'s history replay.
    pub(crate) fn set_replaying(&mut self, replaying: bool) {
        if !replaying && self.replaying {
            if self.record_replay && self.turn_id.is_some() {
                self.close_turn("completed");
            }
            self.segment = None;
            self.tools.clear();
            self.tool_order.clear();
            self.turn_id = None;
            self.record_replay = false;
        }
        self.replaying = replaying;
    }

    fn writing(&self) -> bool {
        !self.replaying || self.record_replay
    }

    fn write(&mut self, row: Value) {
        if let Some(file) = self.file.as_mut() {
            if let Ok(mut line) = serde_json::to_string(&row) {
                line.push('\n');
                if file.write_all(line.as_bytes()).is_err() {
                    self.file = None;
                }
            }
        }
    }

    fn next_id(&mut self, suffix: &str) -> String {
        self.seq += 1;
        let turn = self.turn_id.as_deref().unwrap_or("acp-orphan");
        format!("{turn}:{suffix}:{}", self.seq)
    }

    fn start_turn(&mut self, at: i64) -> String {
        let turn = format!("acp-{at}-{}", self.seq + 1);
        self.turn_id = Some(turn.clone());
        self.write(json!({
            "kind": "lifecycle",
            "state": "working",
            "turnId": turn,
            "timestamp": at,
        }));
        turn
    }

    /// The user's message. A message sent while a turn runs joins that turn.
    pub(crate) fn user_prompt(&mut self, text: &str, image_count: usize) {
        if !self.writing() {
            return;
        }
        let at = now_ms();
        self.flush_segment();
        if self.turn_id.is_none() {
            self.start_turn(at);
        }
        let mut body = text.trim().to_string();
        if image_count > 0 {
            let note = if image_count == 1 {
                "[1 image]".to_string()
            } else {
                format!("[{image_count} images]")
            };
            body = if body.is_empty() {
                note
            } else {
                format!("{body}\n{note}")
            };
        }
        if body.is_empty() {
            return;
        }
        let id = self.next_id("user");
        let turn = self.turn_id.clone();
        self.write(json!({
            "kind": "message",
            "role": "user",
            "id": id,
            "text": body,
            "turnId": turn,
            "timestamp": at,
        }));
    }

    fn flush_segment(&mut self) {
        let Some(segment) = self.segment.take() else {
            return;
        };
        if segment.text.trim().is_empty() {
            return;
        }
        let role = match segment.kind {
            SegmentKind::Assistant => "assistant",
            SegmentKind::Reasoning => "reasoning",
        };
        let id = self.next_id(role);
        let turn = self.turn_id.clone();
        self.write(json!({
            "kind": "message",
            "role": role,
            "id": id,
            "text": segment.text,
            "turnId": turn,
            "timestamp": segment.started_at,
        }));
    }

    fn append_text(&mut self, kind: SegmentKind, text: &str) {
        if self.segment.as_ref().is_some_and(|s| s.kind != kind) {
            self.flush_segment();
        }
        let segment = self.segment.get_or_insert_with(|| Segment {
            kind,
            text: String::new(),
            started_at: now_ms(),
        });
        segment.text.push_str(text);
    }

    /// One `session/update` notification's `update` object.
    pub(crate) fn on_update(&mut self, update: &Value) {
        if !self.writing() {
            return;
        }
        let kind = update
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let chunk_text = || {
            update
                .pointer("/content/text")
                .or_else(|| update.get("text"))
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
        };
        match kind {
            "user_message_chunk" if self.replaying => {
                // A replayed conversation Ghostex had not mirrored: each user message is a turn.
                if let Some(text) = chunk_text() {
                    if self.turn_id.is_some() {
                        self.close_turn("completed");
                    }
                    let text = text.to_string();
                    self.user_prompt(&text, 0);
                }
            }
            "agent_message_chunk" => {
                if let Some(text) = chunk_text() {
                    let text = text.to_string();
                    self.append_text(SegmentKind::Assistant, &text);
                }
            }
            "agent_thought_chunk" => {
                if let Some(text) = chunk_text() {
                    let text = text.to_string();
                    self.append_text(SegmentKind::Reasoning, &text);
                }
            }
            "tool_call" | "tool_call_update" => self.on_tool(update),
            _ => {}
        }
    }

    fn on_tool(&mut self, update: &Value) {
        let Some(call_id) = update
            .get("toolCallId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            return;
        };
        self.flush_segment();
        if !self.tools.contains_key(&call_id) {
            self.tool_order.push(call_id.clone());
            self.tools.insert(
                call_id.clone(),
                PendingTool {
                    started_at: now_ms(),
                    ..PendingTool::default()
                },
            );
        }
        if let Some(tool) = self.tools.get_mut(&call_id) {
            if let Some(title) = update
                .get("title")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                tool.title = Some(title.trim().to_string());
            }
            if let Some(kind) = update
                .get("kind")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                tool.kind = Some(kind.trim().to_string());
            }
            if let Some(input) = update.get("rawInput").filter(|v| !v.is_null()) {
                tool.raw_input = Some(input.clone());
            }
            if let Some(output) = update.get("rawOutput").filter(|v| !v.is_null()) {
                tool.raw_output = Some(output.clone());
            }
            if let Some(content) = update.get("content").and_then(Value::as_array) {
                if !content.is_empty() {
                    tool.content = content.clone();
                }
            }
            if let Some(locations) = update.get("locations").and_then(Value::as_array) {
                if !locations.is_empty() {
                    tool.locations = locations.clone();
                }
            }
        }
        let status = update
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if matches!(status, "completed" | "failed" | "cancelled") {
            self.finish_tool(&call_id, status);
        }
    }

    fn finish_tool(&mut self, call_id: &str, status: &str) {
        let Some(tool) = self.tools.remove(call_id) else {
            return;
        };
        self.tool_order.retain(|id| id != call_id);
        let (name, input) = tool_name_and_input(&tool);
        let output = tool_output_text(&tool);
        let turn = self.turn_id.clone();
        self.write(json!({
            "kind": "tool",
            "id": format!("acp-tool:{call_id}"),
            "name": name,
            "input": input,
            "output": output,
            "isError": status == "failed",
            "turnId": turn,
            "timestamp": tool.started_at,
        }));
    }

    fn close_turn(&mut self, state: &str) {
        self.flush_segment();
        let pending: Vec<String> = self.tool_order.clone();
        for call_id in pending {
            self.finish_tool(&call_id, "cancelled");
        }
        if let Some(turn) = self.turn_id.take() {
            self.write(json!({
                "kind": "lifecycle",
                "state": state,
                "turnId": turn,
                "timestamp": now_ms(),
            }));
        }
    }

    /// The prompt finished: `interrupted` when it was cancelled or failed.
    pub(crate) fn end_turn(&mut self, interrupted: bool, error: Option<&str>) {
        if !self.writing() {
            return;
        }
        if let Some(error) = error.map(str::trim).filter(|e| !e.is_empty()) {
            self.flush_segment();
            let id = self.next_id("error");
            let turn = self.turn_id.clone();
            self.write(json!({
                "kind": "message",
                "role": "system",
                "id": id,
                "text": error,
                "turnId": turn,
                "timestamp": now_ms(),
            }));
        }
        self.close_turn(if interrupted {
            "interrupted"
        } else {
            "completed"
        });
    }
}

/// The tool name and input the chat's tool cards know, from ACP's tool `kind`.
fn tool_name_and_input(tool: &PendingTool) -> (String, Value) {
    let mut input: Map<String, Value> = match tool.raw_input.as_ref() {
        Some(Value::Object(map)) => map.clone(),
        Some(other) => {
            let mut map = Map::new();
            map.insert("input".to_string(), other.clone());
            map
        }
        None => Map::new(),
    };
    let first_path = tool
        .locations
        .first()
        .and_then(|l| l.get("path"))
        .and_then(Value::as_str)
        .map(str::to_string);
    if let Some(title) = tool.title.as_deref() {
        input
            .entry("description".to_string())
            .or_insert_with(|| json!(title));
    }
    let kind = tool.kind.as_deref().unwrap_or("other");
    let name = match kind {
        "execute" => {
            if !input.contains_key("command") {
                let command = input
                    .get("cmd")
                    .cloned()
                    .or_else(|| tool.title.clone().map(Value::String));
                if let Some(command) = command {
                    input.insert("command".to_string(), command);
                }
            }
            "Bash".to_string()
        }
        "read" | "edit" | "delete" | "move" => {
            if let Some(path) = first_path {
                input
                    .entry("file_path".to_string())
                    .or_insert_with(|| json!(path));
            }
            match kind {
                "read" => "Read",
                "edit" => "Edit",
                _ => "Bash",
            }
            .to_string()
        }
        "search" => "Grep".to_string(),
        "fetch" => "WebFetch".to_string(),
        _ => tool
            .title
            .clone()
            .unwrap_or_else(|| "Tool".to_string())
            .chars()
            .take(80)
            .collect(),
    };
    (name, Value::Object(input))
}

fn tool_output_text(tool: &PendingTool) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for item in &tool.content {
        match item.get("type").and_then(Value::as_str) {
            Some("content") => {
                if let Some(text) = item.pointer("/content/text").and_then(Value::as_str) {
                    parts.push(text.to_string());
                }
            }
            Some("diff") => {
                let path = item.get("path").and_then(Value::as_str).unwrap_or("file");
                parts.push(format!("Edited {path}"));
            }
            _ => {}
        }
    }
    if parts.is_empty() {
        return match tool.raw_output.as_ref() {
            Some(Value::String(text)) => Some(text.clone()),
            Some(other) => other
                .get("output")
                .or_else(|| other.get("stdout"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| Some(other.to_string())),
            None => None,
        };
    }
    Some(parts.join("\n"))
}
