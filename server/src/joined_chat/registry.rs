//! Which transcript file belongs to which joined chat.
//!
//! CDXC:SessionChat 2026-12-23 WHY:
//! Everything that reads a chat (the live stream, pages, search, message numbers, Copy, exports)
//! is handed an agent and a transcript file, not a session. So the file is what names the joined
//! chat here: filled from every session row as it is written, from all rows at start, and from the
//! file a read resolved for a session (an agent that names its file late, a Codex rewind's new
//! file). Only joined chats are in it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use serde_json::Value;

use super::record::JoinedChat;

/// What a reader needs of a joined chat.
#[derive(Debug, PartialEq)]
pub(crate) struct Joined {
    pub(crate) history: PathBuf,
    pub(crate) history_bytes: u64,
    pub(crate) divider: String,
    pub(crate) since: i64,
    start: Option<(PathBuf, u64)>,
    /// When the Codex that had the chat before started (`past_questions`).
    pub(crate) codex_started: Option<i64>,
    /// Codex's questions the user skipped.
    pub(crate) skipped: Vec<String>,
}

impl Joined {
    fn same_part(&self, other: &Self) -> bool {
        self.history == other.history
            && self.history_bytes == other.history_bytes
            && self.divider == other.divider
            && self.since == other.since
            && self.start == other.start
    }

    /// Where this chat's part of `path` starts: 0 except for the file the agent resumed.
    pub(crate) fn start_in(&self, path: &Path) -> u64 {
        self.start
            .as_ref()
            .filter(|(start, _)| start == path)
            .map_or(0, |(_, offset)| *offset)
    }

    /// Whether `path` is a copy the agent made of the file it resumed (a fork of Claude Code's), so
    /// its rows from before this chat's part are told apart by their time.
    pub(crate) fn copies_older_rows(&self, path: &Path) -> bool {
        self.start.as_ref().is_some_and(|(start, _)| start != path)
    }
}

type Session = (String, String);

#[derive(Default)]
struct Registry {
    sessions: HashMap<Session, Arc<Joined>>,
    files: HashMap<PathBuf, Session>,
    /// The transcript each session's row names.
    named: HashMap<Session, PathBuf>,
}

fn registry() -> &'static RwLock<Registry> {
    static REGISTRY: OnceLock<RwLock<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(RwLock::default)
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// Takes in a session row that was read whole or just written.
pub(crate) fn note_session(session: &Value) {
    let (Some(project_id), Some(session_id)) =
        (text(session, "projectId"), text(session, "sessionId"))
    else {
        return;
    };
    let key = (project_id.to_string(), session_id.to_string());
    let Some(joined) = JoinedChat::of_session(session) else {
        let known = registry()
            .read()
            .is_ok_and(|registry| registry.sessions.contains_key(&key));
        if known {
            forget(&key);
        }
        return;
    };
    let history = PathBuf::from(&joined.history);
    let codex_started = joined
        .parts
        .iter()
        .filter_map(|part| {
            let started = part.runtime_settings.get("sessionChatCodexStartedAt")?;
            chrono::DateTime::parse_from_rfc3339(started.as_str()?).ok()
        })
        .map(|started| started.timestamp_millis())
        .max();
    let entry = Arc::new(Joined {
        history: history.clone(),
        history_bytes: joined.history_bytes,
        divider: joined.divider,
        since: joined.since,
        start: joined
            .start
            .map(|start| (PathBuf::from(start.path), start.offset)),
        codex_started,
        skipped: crate::session_chat_async_questions::retired_question_ids(session),
    });
    let Ok(mut registry) = registry().write() else {
        return;
    };
    let known = registry.sessions.get(&key).cloned();
    if known.as_ref() != Some(&entry) {
        // Another agent has the chat now: its old transcript is that agent's own file again.
        if !known.is_some_and(|known| known.same_part(&entry)) {
            registry.files.retain(|_, session| *session != key);
        }
        registry.sessions.insert(key.clone(), entry);
    }
    registry.files.insert(history, key.clone());
    if let Some(path) = session
        .get("runtimeSettings")
        .and_then(|settings| text(settings, "agentSessionPath"))
    {
        let path = crate::resume_lookup::expand_home(path);
        // CDXC:SessionFork 2026-12-25 WHY: a new Codex opens other chats' files while it starts, so the process scan can name the source's file for a fork for some seconds (seen live). Kept, that entry put the fork's copied messages above the source chat too, until gxserver restarted.
        let before = registry.named.insert(key.clone(), path.clone());
        if let Some(before) = before.filter(|before| *before != path) {
            if registry.files.get(&before) == Some(&key) {
                registry.files.remove(&before);
            }
        }
        registry.files.insert(path, key);
    }
}

/// Drops a session whose row went to another key (Move to project).
pub(crate) fn forget_session(project_id: &str, session_id: &str) {
    forget(&(project_id.to_string(), session_id.to_string()));
}

fn forget(key: &Session) {
    if let Ok(mut registry) = registry().write() {
        registry.sessions.remove(key);
        registry.named.remove(key);
        registry.files.retain(|_, session| session != key);
    }
}

/// Notes the transcript a read resolved for a session, when that session is a joined chat.
pub(crate) fn note_file(project_id: &str, session_id: &str, path: &Path) {
    let key = (project_id.to_string(), session_id.to_string());
    let missing = registry().read().is_ok_and(|registry| {
        registry.sessions.contains_key(&key) && registry.files.get(path) != Some(&key)
    });
    if missing {
        if let Ok(mut registry) = registry().write() {
            registry.files.insert(path.to_path_buf(), key);
        }
    }
}

/// The joined chat a transcript file is the current part of.
pub(crate) fn for_file(path: &Path) -> Option<Arc<Joined>> {
    let registry = registry().read().ok()?;
    if registry.files.is_empty() {
        return None;
    }
    registry.sessions.get(registry.files.get(path)?).cloned()
}

/// A joined chat's saved history.
pub(crate) fn history(project_id: &str, session_id: &str) -> Option<PathBuf> {
    let registry = registry().read().ok()?;
    if registry.sessions.is_empty() {
        return None;
    }
    registry
        .sessions
        .get(&(project_id.to_string(), session_id.to_string()))
        .map(|joined| joined.history.clone())
}

/// The saved history of the joined chat with this session id, when exactly one has it. For exports,
/// which know a chat by its session id and its agent's own ids, and a new agent has none yet.
pub(crate) fn history_of(session_id: &str) -> Option<PathBuf> {
    let registry = registry().read().ok()?;
    let mut found = registry
        .sessions
        .iter()
        .filter(|((_, id), _)| id == session_id)
        .map(|(_, joined)| joined.history.clone());
    let history = found.next()?;
    found.next().is_none().then_some(history)
}
