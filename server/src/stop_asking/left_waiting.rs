//! Requests that already waited when a chat went to Skip permissions from a card stay the user's.
//!
//! CDXC:Permissions 2026-12-30 WHY: the press allows one request. "Never stop for approvals", which Skip permissions turns on for the computer, answers a card each time it is stored, so a request from before the press was let through later, when its host connected again or its chat was opened. A host names only the first request it waits on, so an older one behind it can't be told from a new one: the whole chat is marked before the raise, and its cards wait for the user until the host waits on nothing. On Skip permissions an agent hardly asks, so few new cards are held with them. The marks are a file because gxserver restarts while a host goes on waiting.
//! SEE-ALSO: server/src/server/never_stop.rs (reads the mark), `keepWaiting` in server/src/acp/channel.rs (the host's own half).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use serde_json::Value;

use crate::paths::GxserverPaths;
use crate::server::AppState;

/// `{ "<projectId>:<sessionId>": "<when> <a name of its own>" }`.
type Marks = BTreeMap<String, String>;

static FILE: Mutex<()> = Mutex::new(());

fn file(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join("approvals-left-waiting.json")
}

fn locked() -> MutexGuard<'static, ()> {
    FILE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn key(project_id: &str, session_id: &str) -> String {
    format!("{project_id}:{session_id}")
}

/// `None` when the file is there but can't be read: nobody knows then what is marked.
fn read(paths: &GxserverPaths) -> Option<Marks> {
    match std::fs::read_to_string(file(paths)) {
        Ok(text) => serde_json::from_str(&text).ok(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Marks::new()),
        Err(_) => None,
    }
}

fn write(paths: &GxserverPaths, marks: &Marks) -> std::io::Result<()> {
    if marks.is_empty() {
        return match std::fs::remove_file(file(paths)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(&paths.app_state_dir)?;
    crate::agent_folder_trust::files::write_atomically(
        &file(paths),
        &serde_json::to_string(marks).unwrap_or_default(),
    )
}

/// Marks these chats. An error means nothing was marked, and nothing may be raised. BLOCKING.
pub(super) fn mark(paths: &GxserverPaths, chats: &[(String, String)]) -> std::io::Result<()> {
    let _guard = locked();
    let mut marks = read(paths).unwrap_or_default();
    let now = format!(
        "{} {}",
        chrono::Utc::now().to_rfc3339(),
        uuid::Uuid::new_v4()
    );
    for (project_id, session_id) in chats {
        marks.insert(key(project_id, session_id), now.clone());
    }
    write(paths, &marks)
}

/// [`mark`] for one chat, off the async runtime.
pub(crate) async fn mark_before_raise(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> std::io::Result<()> {
    let paths = state.paths.clone();
    let chat = [(project_id.to_string(), session_id.to_string())];
    tokio::task::spawn_blocking(move || mark(&paths, &chat))
        .await
        .map_err(std::io::Error::other)?
}

/// After the raise: a chat that left nothing waiting needs no mark. In its own time.
pub(crate) fn settle_after_raise(state: &AppState, project_id: &str, session_id: &str) {
    activity_changed(state, project_id, session_id);
}

/// Whether this chat's cards are left to the user. BLOCKING.
pub(crate) fn is_marked(paths: &GxserverPaths, project_id: &str, session_id: &str) -> bool {
    let _guard = locked();
    read(paths).is_none_or(|marks| marks.contains_key(&key(project_id, session_id)))
}

/// Takes this very mark off, not one a newer press put there meanwhile. BLOCKING.
pub(super) fn unmark(paths: &GxserverPaths, project_id: &str, session_id: &str, mark: &str) {
    let _guard = locked();
    let Some(mut marks) = read(paths) else {
        return;
    };
    let key = key(project_id, session_id);
    if marks.get(&key).map(String::as_str) == Some(mark) {
        marks.remove(&key);
        let _ = write(paths, &marks);
    }
}

fn mark_of(paths: &GxserverPaths, project_id: &str, session_id: &str) -> Option<String> {
    let _guard = locked();
    read(paths)?.remove(&key(project_id, session_id))
}

/// Whether the host's own answer says it waits on nothing. No answer is not one.
pub(super) fn waits_on_nothing(host: Option<&Value>) -> bool {
    host.is_some_and(|host| host.get("pendingPermission").is_none_or(Value::is_null))
}

/// Takes the mark off a chat whose host waits on nothing anymore. BLOCKING.
pub(super) fn settle(paths: &GxserverPaths, project_id: &str, session_id: &str) {
    let Some(mark) = mark_of(paths, project_id, session_id) else {
        return;
    };
    let host = crate::acp::channel::channel_state_fresh(project_id, session_id);
    if waits_on_nothing(host.as_ref()) {
        unmark(paths, project_id, session_id, &mark);
    }
}

/// The chat's activity changed: its older requests may all be answered now.
pub(crate) fn activity_changed(state: &AppState, project_id: &str, session_id: &str) {
    if !file(&state.paths).exists() {
        return;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let (paths, project_id, session_id) = (
        state.paths.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    runtime.spawn_blocking(move || settle(&paths, &project_id, &session_id));
}
