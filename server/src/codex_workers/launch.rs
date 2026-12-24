//! Which history a session's Codex starts on, decided when its terminal starts.

use std::path::Path;

use ghostex_paths::codex_workers::{CodexWorkerDirs, HISTORY_CHAT, HISTORY_ENV, HISTORY_NEW};
use serde_json::Value;

use crate::agents::codex_lean::LEAD_WORKER_KEY;
use crate::coordinators::COORDINATOR_ROLE_ENV;

/// Whether a session's new Codex chats are a worker's. `environment` is what its terminal starts
/// with (coordinators/launch_env.rs), which names a coordinator's thread on this computer and one
/// a coordinator on another computer started.
///
/// CDXC:Coordinators 2026-12-18 DECISION:
/// GitHub #1795, Q1857 ("Yes, treat them as workers"): a session an ordinary chat started for itself with `ghostex agents create --lead` is a worker too. Its link marks it (`LEAD_WORKER_KEY` in `runtimeSettings`, agents/lead_links) before its first start; a session later linked with `agents link` was started by the user and stays in the user's history, and an unlinked one starts new chats there again.
fn is_worker(session: &Value, environment: &[(&'static str, String)]) -> bool {
    environment
        .iter()
        .any(|(key, value)| *key == COORDINATOR_ROLE_ENV && value == "thread")
        || session
            .pointer(&format!("/runtimeSettings/{LEAD_WORKER_KEY}"))
            .and_then(Value::as_bool)
            == Some(true)
}

/// Settings > Agents > Codex > Show my chats in the Codex app.
///
/// CDXC:AgentProviders 2026-12-24 DECISION:
/// GitHub #1795, Q2546 ("yes"): its reporter asked to choose where the Codex chats they start in Ghostex are kept, "Shared with Codex" or "Ghostex only", and only workers had been moved. So there is a setting, on by default ("i want to show regular threads/coordinators in the codex" still holds for everyone who leaves it): off, every new Codex chat Ghostex starts goes where a worker's does. A chat already saved stays where it is, whatever the setting says now, because `on_worker_history` (exec.rs) goes by the chat it opens.
const SHOW_IN_CODEX_SETTING: &str = "codexShowGhostexChats";

fn shown_in_codex() -> bool {
    crate::session_lifecycle::read_sidebar_settings(&crate::paths::get_gxserver_paths(None))
        .and_then(|settings| settings.get(SHOW_IN_CODEX_SETTING).and_then(Value::as_bool))
        .unwrap_or(true)
}

/// The variable that tells the session's Codex which history it belongs to, or `None` when that
/// is the user's own.
pub(crate) fn launch_environment(
    session: &Value,
    startup_text: &str,
    environment: &[(&'static str, String)],
) -> Option<(&'static str, String)> {
    if is_worker(session, environment) || (!cfg!(test) && !shown_in_codex()) {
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
