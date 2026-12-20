//! Where the Codex chats of a coordinator's workers are kept: apart from the user's own Codex
//! folder, so the Codex app never lists them (`server/src/codex_workers/`).

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

/// Set for a session that starts Codex: `new` when it is a worker, so a new chat goes to the
/// workers' history; `chat` when only the chat it opens is kept there.
pub const HISTORY_ENV: &str = "GHOSTEX_CODEX_HISTORY";
pub const HISTORY_NEW: &str = "new";
pub const HISTORY_CHAT: &str = "chat";

/// Names the real `codex`. A Ghostex program started with it runs that Codex on the right history
/// instead of its own command (`server/src/codex_workers/exec.rs`).
pub const EXEC_ENV: &str = "GHOSTEX_CODEX_WORKER_EXEC";

/// The folders one Ghostex profile keeps its Codex workers in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodexWorkerDirs {
    pub root: PathBuf,
}

impl CodexWorkerDirs {
    pub fn current() -> Self {
        Self {
            root: crate::GhostexPaths::resolve()
                .data_dir
                .join("codex-workers"),
        }
    }

    /// The workers' chats and Codex's databases about them, shared by every account.
    pub fn history(&self) -> PathBuf {
        self.root.join("history")
    }

    /// One `CODEX_HOME` for each normal Codex folder workers start from.
    pub fn homes(&self) -> PathBuf {
        self.root.join("homes")
    }

    /// Whether the chat `session_id` is kept in the workers' history.
    pub fn holds(&self, session_id: &str) -> bool {
        let id = session_id.trim().to_ascii_lowercase();
        if id.len() < 36 {
            return false;
        }
        let history = self.history();
        holds_below(&history.join("sessions"), 3, &id)
            || holds_below(&history.join("archived_sessions"), 0, &id)
    }
}

/// Looks `depth` folders down (`sessions/<year>/<month>/<day>`), newest first.
fn holds_below(folder: &Path, depth: usize, id: &str) -> bool {
    let Ok(entries) = fs::read_dir(folder) else {
        return false;
    };
    if depth == 0 {
        return entries
            .flatten()
            .any(|entry| names_chat(&entry.file_name(), id));
    }
    let mut folders: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    folders.sort();
    folders
        .iter()
        .rev()
        .any(|folder| holds_below(folder, depth - 1, id))
}

/// `rollout-<time>-<id>.jsonl`, or `.jsonl.zst` once Codex compressed it.
fn names_chat(name: &OsStr, id: &str) -> bool {
    let name = name.to_string_lossy().to_ascii_lowercase();
    name.strip_suffix(".zst")
        .unwrap_or(&name)
        .strip_suffix(".jsonl")
        .is_some_and(|stem| stem.ends_with(id))
}
