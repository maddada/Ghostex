//! Which open sessions watch each PR or merge request, so a session that has the same link
//! without watching it can say who does (issue #1736: "Where the same PR/MR is linked to several
//! sessions, a hint showing which of them watch it"). Rebuilt by every session links pass from
//! the stored `watched` keys; memory only.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde_json::Value;

use super::stored_session_links;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Watcher {
    project_id: String,
    session_id: String,
    title: String,
}

fn watchers() -> &'static Mutex<HashMap<String, Vec<Watcher>>> {
    static WATCHERS: OnceLock<Mutex<HashMap<String, Vec<Watcher>>>> = OnceLock::new();
    WATCHERS.get_or_init(Default::default)
}

/// A session's name as the sidebar shows it, for "Watched in …".
pub(crate) fn session_link_session_title(session: &Value) -> String {
    ["title", "displayTitle", "name"]
        .iter()
        .find_map(|field| {
            session
                .get(*field)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "another session".to_string())
}

/// Records which of `sessions` (the open ones) watch which links.
pub(crate) fn remember_session_link_watchers(sessions: &[Value]) {
    let mut by_key: HashMap<String, Vec<Watcher>> = HashMap::new();
    for session in sessions {
        let (Some(project_id), Some(session_id)) = (
            session.get("projectId").and_then(Value::as_str),
            session.get("sessionId").and_then(Value::as_str),
        ) else {
            continue;
        };
        for key in stored_session_links(session).watched {
            by_key.entry(key).or_default().push(Watcher {
                project_id: project_id.to_string(),
                session_id: session_id.to_string(),
                title: session_link_session_title(session),
            });
        }
    }
    if let Ok(mut watchers) = watchers().lock() {
        if *watchers != by_key {
            *watchers = by_key;
            super::note_presentation_changed();
        }
    }
}

/// The names of the other open sessions that watch `key`.
pub(crate) fn other_session_link_watchers(
    key: &str,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    let Ok(watchers) = watchers().lock() else {
        return Vec::new();
    };
    watchers
        .get(key)
        .into_iter()
        .flatten()
        .filter(|watcher| watcher.project_id != project_id || watcher.session_id != session_id)
        .map(|watcher| watcher.title.clone())
        .collect()
}
