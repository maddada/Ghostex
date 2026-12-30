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
//!
//! CDXC:AgentProviders 2026-12-30 DECISION:
//! User: "why is compacting taking so long? ... Compacting is taking ages, even though I believe I
//! have quick compact" and "Please, man, fix this fully". Of the 1,183 compactions from 27 to 30
//! December 11% were slow. Where a summary was already being written, Claude threw it away and wrote
//! a second one, so the chat waited its whole time and paid twice; now the hook waits for the one
//! under way ([`run_wait_child`]). A summary also outlives its host ([`InPlace::keep`]), so a chat
//! that was closed, restarted or updated has it at its next compaction. When Claude does write one
//! itself, the plugin says why ([`Said`]) and the chat shows it in place of "Compacting
//! conversation".
//! Tried on 2.1.358: a hook may wait for a program it started (`$.process.run`, up to ten minutes)
//! without that counting towards its own ten seconds; Claude reports `compacting` meanwhile, and
//! the wait is part of the compaction's `duration_ms`.
//! SEE-ALSO: server/src/session_chat_decode_claude.rs (the readers), claude_chrome.rs (the version check).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// Names the chat's own hand-over folder to the plugin.
pub(crate) const FOLDER_ENV: &str = "GHOSTEX_QUICK_COMPACT_DIR";

/// How Claude Code opens every compaction summary.
pub(crate) const SUMMARY_LEAD: &str =
    "This session is being continued from a previous conversation";

/// The child process the plugin starts to wait for a summary under way ([`run_wait_child`]).
pub const WAIT_COMMAND: &str = "__quick-compact-wait";
/// A summary takes a minute or two. One under way for longer than this is not worth waiting for.
const WAIT_LIMIT: Duration = Duration::from_secs(5 * 60);
/// How long a summary is kept for a chat that does not come back.
const KEPT_FOR: Duration = Duration::from_secs(14 * 24 * 60 * 60);

/// What a hand-over folder can hold.
const HANDED_FILES: [&str; 5] = ["loaded", "ready.json", "preparing", "wait.json", "said"];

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

/// What the plugin says about the compaction Claude is at (the word it writes to `said`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Said {
    /// It waits for the summary under way.
    Waits,
    /// Claude goes on with the prepared summary.
    Took,
    /// Claude writes one: none was ready or under way.
    NoneReady,
    /// Claude writes one, with what the user typed after `/compact`.
    Words,
    /// Claude writes one: the prepared one does not fit the conversation any more.
    Moved,
}

impl Said {
    fn of(word: &str) -> Option<Self> {
        Some(match word.trim() {
            "waits" => Self::Waits,
            "took" => Self::Took,
            "none" => Self::NoneReady,
            "words" => Self::Words,
            "moved" => Self::Moved,
            _ => return None,
        })
    }

    /// What the chat shows while it compacts, in place of "Compacting conversation".
    pub(crate) fn label(self) -> Option<&'static str> {
        match self {
            Self::Waits => Some("Compacting: finishing the summary already started"),
            Self::Took => None,
            Self::NoneReady => Some("Compacting: writing a summary, none was ready yet"),
            Self::Words => Some("Compacting: writing a new summary with your instructions"),
            Self::Moved => Some("Compacting: writing a new summary, the chat changed"),
        }
    }

    /// Why Claude wrote a summary itself, for the host's log.
    pub(crate) fn why_written(self) -> Option<&'static str> {
        match self {
            Self::Took => None,
            Self::Waits => Some("the prepared one was not finished in time"),
            Self::NoneReady => Some("none was ready"),
            Self::Words => Some("/compact came with instructions"),
            Self::Moved => Some("the prepared one did not fit the conversation"),
        }
    }
}

/// The summary a chat's Claude takes over at its next compaction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Offer {
    pub(crate) session: String,
    /// `uuid` of the newest row the summary covers.
    pub(crate) cut: String,
    pub(crate) summary: String,
    /// The chat's automatic compaction point, in tokens.
    pub(crate) threshold: u64,
}

/// A summary as it outlives its host, with what decides whether it still fits the chat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Kept {
    pub(crate) offer: Offer,
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) after_tokens: u64,
    pub(crate) tokens_at_cut: u64,
}

/// One chat's hand-over folder, and the plugin folder its Claude loads.
#[derive(Clone, Debug)]
pub(crate) struct InPlace {
    plugin: PathBuf,
    folder: PathBuf,
    kept: PathBuf,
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
        let kept = root.join("kept");
        for private in [&folder, &kept] {
            fs::create_dir_all(private)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                fs::set_permissions(private, fs::Permissions::from_mode(0o700))?;
            }
        }
        remove_outdated(&kept);
        for name in HANDED_FILES {
            let _ = fs::remove_file(folder.join(name));
        }
        // Without it the plugin does not wait: a compaction then takes the summary only if ready.
        if let Ok(program) = crate::ghostex_cli::launchers::running_program() {
            let wait = json!([
                program.to_string_lossy(),
                WAIT_COMMAND,
                folder.to_string_lossy()
            ]);
            let _ = write_whole(&folder.join("wait.json"), &wait.to_string());
        }
        Ok(Self {
            plugin,
            folder,
            kept,
        })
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

    /// Whether a summary is being written now, which a compaction that starts meanwhile waits for.
    /// Turned off once it is offered or given up.
    pub(crate) fn preparing(&self, on: bool) {
        let marker = self.folder.join("preparing");
        let _ = if on {
            write_whole(&marker, "1")
        } else {
            fs::remove_file(marker)
        };
    }

    /// What the plugin last said about a compaction ([`InPlace::forget_said`] ends it).
    pub(crate) fn said(&self) -> Option<Said> {
        Said::of(&fs::read_to_string(self.folder.join("said")).ok()?)
    }

    pub(crate) fn forget_said(&self) {
        let _ = fs::remove_file(self.folder.join("said"));
    }

    /// Keeps an offered summary for this chat's next host, until [`InPlace::forget`].
    pub(crate) fn keep(&self, kept: &Kept) -> io::Result<()> {
        let path = self
            .kept_file(&kept.offer.session)
            .ok_or(io::ErrorKind::InvalidInput)?;
        write_whole(&path, &serde_json::to_string(kept)?)
    }

    /// The summary an earlier host left for `session`.
    pub(crate) fn kept(&self, session: &str) -> Option<Kept> {
        let text = fs::read_to_string(self.kept_file(session)?).ok()?;
        serde_json::from_str::<Kept>(&text)
            .ok()
            .filter(|kept| kept.offer.session == session)
    }

    pub(crate) fn forget(&self, session: &str) {
        if let Some(path) = self.kept_file(session) {
            let _ = fs::remove_file(path);
        }
    }

    fn kept_file(&self, session: &str) -> Option<PathBuf> {
        let is_id = !session.is_empty()
            && session
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
        is_id.then(|| self.kept.join(format!("{session}.json")))
    }

    /// The host is ending: its hand-over folder goes with it. A kept summary stays.
    pub(crate) fn remove(&self) {
        for name in HANDED_FILES {
            let _ = fs::remove_file(self.folder.join(name));
        }
        let _ = fs::remove_dir(&self.folder);
    }
}

/// Kept summaries of chats that did not come back.
fn remove_outdated(kept: &Path) {
    for entry in fs::read_dir(kept).into_iter().flatten().flatten() {
        let age = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|written| written.elapsed().ok());
        if age.is_some_and(|age| age > KEPT_FOR) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// The host a hand-over folder belongs to, by the folder's name.
fn host_of(folder: &Path) -> Option<u32> {
    let name = folder.file_name()?.to_str()?;
    name.strip_prefix("host-")?.parse().ok()
}

/// `<program> __quick-compact-wait <hand-over folder>`: ends when the summary under way is ready or
/// given up, when its host is gone, or after [`WAIT_LIMIT`]. The plugin has no wait of its own that
/// does not run into the ten seconds Claude gives a hook.
pub fn run_wait_child() -> i32 {
    let Some(folder) = std::env::args_os().nth(2).map(PathBuf::from) else {
        return 2;
    };
    let Some(host) = host_of(&folder) else {
        return 2;
    };
    let started = Instant::now();
    while folder.join("preparing").exists() {
        if started.elapsed() > WAIT_LIMIT || !crate::platform::process::process_is_alive(host) {
            return 1;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    0
}

/// Hand-over folders of hosts that ended without removing theirs (a crash, a power cut).
fn remove_left_behind(root: &Path) {
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let Some(pid) = host_of(&entry.path()) else {
            continue;
        };
        if !crate::platform::process::process_is_alive(pid) {
            for file in HANDED_FILES {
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
