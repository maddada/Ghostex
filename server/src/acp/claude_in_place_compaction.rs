//! Quick Compact without a restart: a small plugin Ghostex starts a Native Claude with
//! (`claude_quick_compact_plugin/`) answers Claude's own compaction with the summary prepared
//! beside the chat, between two steps of a job or on a bare `/compact`.
//!
//! CDXC:AgentProviders 2026-12-23 DECISION:
//! User ("i have quick compact enabled but it's taking a while to compact this session please
//! why", then "Do it"): Quick Compact also works in the middle of a long job. The summary is
//! prepared while Claude works, and Claude moves onto it between two steps, as Codex chats do.
//! Supersedes "only between replies, by restarting Claude" for a Claude Code that can load this
//! plugin; an older one keeps that (driver_claude_background_compaction.rs `apply_before_send`)
//! and compacts the slow way in the middle of a job.
//!
//! CDXC:AgentProviders 2026-12-23 WHY:
//! Restarting Claude between two steps would end its background shells and subagents and lose
//! queued messages and unanswered questions. Claude Code runs a plugin's `session.compact` hook
//! where it compacts by itself, never while a tool runs or a question is open, and takes messages
//! the hook hands back in place of writing a summary (tried on 2.1.357: 5 to 8 ms, the same
//! process, background shells still running). The hook only answers when it finds the row the
//! summary ends at in the conversation being compacted and can keep every message after it word
//! for word; otherwise, or when it fails, Claude compacts the usual way.
//! Claude writes what a hook hands back as a plain `user` row with `rowSource: "hook"`, not as a
//! compaction summary, and writes each kept message again with `copyOf` naming the first one;
//! [`is_summary_row`] and [`is_repeated_row`] keep both out of the chat.
//! SEE-ALSO: server/src/session_chat_decode_claude.rs (the readers), claude_chrome.rs (the version check).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

/// Names the chat's own hand-over folder to the plugin.
pub(crate) const FOLDER_ENV: &str = "GHOSTEX_QUICK_COMPACT_DIR";

/// How Claude Code opens every compaction summary.
pub(crate) const SUMMARY_LEAD: &str =
    "This session is being continued from a previous conversation";

/// Share of the compaction point the summary and the kept messages may fill. The rest is for the
/// system prompt and tools, which the plugin cannot measure, and for the job to go on.
const FILL_LIMIT: f64 = 0.75;

const PLUGIN_FILES: [(&str, &str); 3] = [
    (
        ".claude-plugin/plugin.json",
        include_str!("claude_quick_compact_plugin/plugin.json"),
    ),
    (
        "hooks/hooks.json",
        include_str!("claude_quick_compact_plugin/hooks.json"),
    ),
    (
        "hooks/register.js",
        include_str!("claude_quick_compact_plugin/register.js"),
    ),
];

/// The summary a chat's Claude takes over at its next compaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Offer {
    pub(crate) session: String,
    /// `uuid` of the newest row the summary covers.
    pub(crate) cut: String,
    pub(crate) summary: String,
    /// The chat's automatic compaction point, in tokens.
    pub(crate) threshold: u64,
}

/// One chat's hand-over folder, and the plugin folder its Claude loads.
#[derive(Clone, Debug)]
pub(crate) struct InPlace {
    plugin: PathBuf,
    folder: PathBuf,
}

impl InPlace {
    /// Writes the plugin and an empty hand-over folder for this host under `runtime_dir`.
    pub(crate) fn create(runtime_dir: &Path) -> io::Result<Self> {
        let root = runtime_dir.join("quick-compact");
        let plugin = root.join(format!("plugin-{}", env!("CARGO_PKG_VERSION")));
        for (name, text) in PLUGIN_FILES {
            let path = plugin.join(name);
            if fs::read_to_string(&path).is_ok_and(|now| now == text) {
                continue;
            }
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            write_whole(&path, text)?;
        }
        remove_left_behind(&root);
        let folder = root.join(format!("host-{}", std::process::id()));
        fs::create_dir_all(&folder)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&folder, fs::Permissions::from_mode(0o700))?;
        }
        let in_place = Self { plugin, folder };
        in_place.starting();
        in_place.withdraw();
        Ok(in_place)
    }

    pub(crate) fn plugin(&self) -> &Path {
        &self.plugin
    }

    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    /// A new Claude is about to start: what the last one said about the plugin no longer counts.
    pub(crate) fn starting(&self) {
        let _ = fs::remove_file(self.folder.join("loaded"));
    }

    /// Whether the running Claude loaded the plugin (an organization's policy, a settings switch
    /// or an older Claude Code can leave it out).
    pub(crate) fn loaded(&self) -> bool {
        self.folder.join("loaded").is_file()
    }

    pub(crate) fn offer(&self, offer: &Offer) -> io::Result<()> {
        let ready = json!({
            "session": offer.session,
            "cut": offer.cut,
            "summary": offer.summary,
            "summaryTokens": offer.summary.len().div_ceil(3),
            "limit": (offer.threshold as f64 * FILL_LIMIT) as u64,
        });
        write_whole(&self.folder.join("ready.json"), &ready.to_string())
    }

    pub(crate) fn withdraw(&self) {
        let _ = fs::remove_file(self.folder.join("ready.json"));
    }

    /// The host is ending: its hand-over folder goes with it.
    pub(crate) fn remove(&self) {
        self.starting();
        self.withdraw();
        let _ = fs::remove_dir(&self.folder);
    }
}

/// Hand-over folders of hosts that ended without removing theirs (a crash, a power cut).
fn remove_left_behind(root: &Path) {
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let pid = name.to_str().and_then(|name| name.strip_prefix("host-"));
        let Some(pid) = pid.and_then(|pid| pid.parse::<u32>().ok()) else {
            continue;
        };
        if !crate::platform::process::process_is_alive(pid) {
            for file in ["loaded", "ready.json"] {
                let _ = fs::remove_file(entry.path().join(file));
            }
            let _ = fs::remove_dir(entry.path());
        }
    }
}

/// Replaces `path` in one step, so the plugin never reads half a file.
fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    let next = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&next, text)
        .and_then(|()| fs::rename(&next, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(&next);
        })
}

/// Appended to a prepared summary when background commands or subagents were still running at
/// hand-over time (the copy itself had them detached).
const BACKGROUND_RUNNING_NOTE: &str = "\n\nBackground commands and agents started before this summary were not stopped by it. If the summary says that one stopped or did not finish, check on it before starting it again.";

/// Adds [`BACKGROUND_RUNNING_NOTE`] when `background_running` is true.
pub(crate) fn with_background_running_note(summary: &str, background_running: bool) -> String {
    if !background_running {
        return summary.to_string();
    }
    let mut text = String::with_capacity(summary.len() + BACKGROUND_RUNNING_NOTE.len());
    text.push_str(summary);
    text.push_str(BACKGROUND_RUNNING_NOTE);
    text
}

/// Extracts the summary and kept post-compaction attachments from the rows strictly after `cut`.
pub(crate) fn summary_text_from_after_cut(
    after_cut: &[Value],
    copy_session_id: &str,
    source_session_id: &str,
    background_running: bool,
) -> Option<String> {
    let at = after_cut
        .iter()
        .rposition(|row| row.get("isCompactSummary") == Some(&Value::Bool(true)))?;
    let mut text = match after_cut[at].pointer("/message/content")? {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    if !text.starts_with(SUMMARY_LEAD) {
        return None;
    }
    for row in &after_cut[at + 1..] {
        let kept = matches!(
            row.pointer("/attachment/type").and_then(Value::as_str),
            Some("compact_file_reference" | "file" | "invoked_skills" | "plan_file_reference")
        );
        let rendered = row.get("rendered").and_then(Value::as_array);
        for part in rendered.filter(|_| kept).into_iter().flatten() {
            if let Some(content) = part.get("content").and_then(Value::as_str) {
                text.push_str("\n\n");
                text.push_str(content);
            }
        }
    }
    if background_running {
        text.push_str(BACKGROUND_RUNNING_NOTE);
    }
    // The copy is deleted; the full history is in the chat's own transcript.
    Some(text.replace(copy_session_id, source_session_id))
}

/// What Claude reads in place of the summarized messages: the summary of the compacted copy, the
/// reminders Claude's own compaction left after it (files it had read, skills in use, its plan),
/// and, with `background_running`, that the copy says nothing about work still running.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn summary_text_from_entries(
    rows: &[Value],
    cut: &str,
    copy_session_id: &str,
    source_session_id: &str,
    background_running: bool,
) -> Option<String> {
    let after = rows
        .iter()
        .position(|row| row.get("uuid").and_then(Value::as_str) == Some(cut))?;
    summary_text_from_after_cut(
        &rows[after + 1..],
        copy_session_id,
        source_session_id,
        background_running,
    )
}

/// What Claude reads in place of the summarized messages: the summary of the compacted copy, the
/// reminders Claude's own compaction left after it (files it had read, skills in use, its plan),
/// and, with `background_running`, that the copy says nothing about work still running.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn summary_text(
    copy: &str,
    cut: &str,
    copy_session_id: &str,
    source_session_id: &str,
    background_running: bool,
) -> Option<String> {
    let rows = super::claude_prepared_compaction::parse_transcript(copy, false)?;
    summary_text_from_entries(
        &rows,
        cut,
        copy_session_id,
        source_session_id,
        background_running,
    )
}

/// A summary this plugin handed to Claude, as Claude Code records it.
pub(crate) fn is_summary_row(record: &Map<String, Value>) -> bool {
    record.get("rowSource").and_then(Value::as_str) == Some("hook")
        && record.get("type").and_then(Value::as_str) == Some("user")
        && match record.get("message").and_then(|m| m.get("content")) {
            Some(Value::String(text)) => text.starts_with(SUMMARY_LEAD),
            Some(Value::Array(blocks)) => blocks
                .first()
                .and_then(|block| block.get("text"))
                .and_then(Value::as_str)
                .is_some_and(|text| text.starts_with(SUMMARY_LEAD)),
            _ => false,
        }
}

/// A message a compaction kept, written again after it; the first one is earlier in the file.
pub(crate) fn is_repeated_row(record: &Map<String, Value>) -> bool {
    record.get("copyOf").is_some_and(Value::is_string)
}

/// A `user` row that is not the user's: a compaction summary, whoever wrote it, or a message
/// written again after one.
pub(crate) fn is_compaction_row(row: &Value) -> bool {
    row.get("isCompactSummary") == Some(&Value::Bool(true))
        || row
            .as_object()
            .is_some_and(|record| is_summary_row(record) || is_repeated_row(record))
}

#[cfg(test)]
#[path = "claude_in_place_compaction_tests.rs"]
mod tests;
