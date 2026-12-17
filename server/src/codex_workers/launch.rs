//! Which history a session's Codex starts on, decided when its terminal starts.

use std::path::Path;

use ghostex_paths::codex_workers::{CodexWorkerDirs, HISTORY_CHAT, HISTORY_ENV, HISTORY_NEW};
use serde_json::Value;

use crate::coordinators::COORDINATOR_ROLE_ENV;

/// Whether a session's new Codex chats are a worker's. `environment` is what its terminal starts
/// with (coordinators/launch_env.rs), which names a coordinator's thread on this computer and one
/// a coordinator on another computer started.
///
/// CDXC:Coordinators 2026-12-18 WHY:
/// A session an ordinary chat started for itself (`ghostex agents create --lead`) is not counted: whether it is a worker here is the user's to say (asked as Q1857, GitHub #1795). Counting it is one more check here, of `LEAD_WORKER_KEY` in the session's `runtimeSettings`.
fn is_worker(environment: &[(&'static str, String)]) -> bool {
    environment
        .iter()
        .any(|(key, value)| *key == COORDINATOR_ROLE_ENV && value == "thread")
}

/// The variable that tells the session's Codex which history it belongs to, or `None` when that
/// is the user's own.
pub(crate) fn launch_environment(
    session: &Value,
    startup_text: &str,
    environment: &[(&'static str, String)],
) -> Option<(&'static str, String)> {
    if is_worker(environment) {
        return Some((HISTORY_ENV, HISTORY_NEW.to_string()));
    }
    // A worker that was promoted or unlinked, its fork, or a worker's chat opened from Search by
    // Prompt: the chat is found only where it was saved.
    let dirs = CodexWorkerDirs::current();
    if !Path::is_dir(&dirs.history()) {
        return None;
    }
    let own = session
        .pointer("/runtimeSettings/agentSessionId")
        .and_then(Value::as_str);
    let opened = own
        .into_iter()
        .map(str::to_string)
        .chain(opened_chats(startup_text))
        .any(|chat| dirs.holds(&chat));
    // A resume by title looks its chat up in every history as it starts (resume_lookup.rs).
    (opened || startup_text.contains("resume-lookup"))
        .then(|| (HISTORY_ENV, HISTORY_CHAT.to_string()))
}

/// The chat ids that follow a `resume`, `fork` or `--resume` word of a command.
fn opened_chats(startup_text: &str) -> Vec<String> {
    let words: Vec<&str> = startup_text.split_whitespace().collect();
    words
        .windows(2)
        .filter(|pair| {
            let word = pair[0].trim_matches(['\'', '"']);
            word.contains("resume") || word.contains("fork")
        })
        .filter_map(|pair| super::chat_id(pair[1]))
        .collect()
}
