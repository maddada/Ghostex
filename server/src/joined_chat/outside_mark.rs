//! The mark of a conversation found outside Ghostex (`externalSession`, `externalAgentHome`) on a
//! chat that has another agent by now.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::record::JoinedChat;
use crate::domain::{DomainRepository, DomainStateError};

const MARK: &str = "externalSession";
const HOME: &str = "externalAgentHome";

/// Takes the mark off the chats that got it from an agent that left, at start.
///
/// CDXC:SessionChat 2026-12-31 WHY:
/// GitHub #3522: a chat imported from another Codex folder kept this mark when it changed to Antigravity, because the switch took it for the chat's own setting. The mark says "Terminal-based only", so the next Full Reload started agy's own screen while the chat waited for a Native agent: it said Starting for good, and Switch to Native was gone from its menu. The switch hands the mark to the agent that leaves now (agents/drafts.rs `agent_owns_runtime_key`); this repairs the chats switched before that.
pub(crate) fn repair(db: &rusqlite::Connection, server_id: &str, sessions: &[Value]) {
    for session in sessions.iter().filter(|session| is_left_over(session)) {
        let id = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
        if let Err(error) = repair_one(db, server_id, id("projectId"), id("sessionId")) {
            eprintln!(
                "Ghostex could not take an old agent's mark off a chat: {}",
                error.message
            );
        }
    }
}

fn repair_one(
    db: &rusqlite::Connection,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) -> Result<(), DomainStateError> {
    crate::coordinators::in_write_transaction(db, |db| {
        let repository = DomainRepository::new(db, server_id);
        let Some(session) = repository
            .get_session(project_id, session_id)?
            .filter(is_left_over)
        else {
            return Ok(());
        };
        let mut update = Map::new();
        update.insert("projectId".into(), json!(project_id));
        update.insert("sessionId".into(), json!(session_id));
        update.insert("runtimeSettings".into(), Value::Object(repaired(&session)));
        repository.update_session(&update).map(|_| ())
    })
}

/// Whether the chat changed its agent and its current conversation is not in the folder the mark
/// names. An imported conversation always is, so the mark belongs to an agent that left.
fn is_left_over(session: &Value) -> bool {
    let runtime = &session["runtimeSettings"];
    if runtime[MARK] != true || JoinedChat::of_session(session).is_none() {
        return false;
    }
    let Some(home) = runtime[HOME].as_str() else {
        return false;
    };
    runtime["agentSessionPath"]
        .as_str()
        .is_none_or(|path| !is_in(Path::new(path), Path::new(home)))
}

/// Whether `path` is in the agent folder `home`, also through a linked folder in it (an account
/// folder links its `projects/` to the shared one).
fn is_in(path: &Path, home: &Path) -> bool {
    if path.starts_with(home) {
        return true;
    }
    let real = |path: &Path| -> Option<PathBuf> { std::fs::canonicalize(path).ok() };
    let Some(path) = real(path) else {
        return false;
    };
    [
        home.to_path_buf(),
        home.join("projects"),
        home.join("sessions"),
    ]
    .iter()
    .filter_map(|folder| real(folder))
    .any(|folder| path.starts_with(folder))
}

/// The chat's settings without the mark, which goes to the agent whose conversation it is about, so
/// switching back still resumes from its own folder.
fn repaired(session: &Value) -> Map<String, Value> {
    let mut runtime = crate::agents::object_field(session, "runtimeSettings");
    runtime.remove(MARK);
    let home = runtime.remove(HOME);
    if let (Some(home), Some(mut joined)) = (home, JoinedChat::of_session(session)) {
        let folder = PathBuf::from(home.as_str().unwrap_or_default());
        if let Some(part) = joined
            .parts
            .iter_mut()
            .find(|part| is_in(Path::new(&part.agent_session_path), &folder))
        {
            part.runtime_settings.insert(MARK.into(), json!(true));
            part.runtime_settings.insert(HOME.into(), home);
            joined.write_to(&mut runtime);
        }
    }
    runtime
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(path: Option<&str>, joined: bool) -> Value {
        let mut runtime = json!({
            "externalSession": true,
            "externalAgentHome": "/accounts/work",
            "agentSessionPath": path,
        });
        if joined {
            runtime["joinedChat"] = json!({
                "history": "/history.jsonl",
                "parts": [
                    { "agentId": "claude", "agentSessionPath": "/home/.claude/projects/a.jsonl" },
                    { "agentId": "codex", "agentSessionPath": "/accounts/work/sessions/b.jsonl" },
                ],
            });
        }
        json!({ "runtimeSettings": runtime })
    }

    /// GitHub #3522: only a chat whose agent changed loses the mark, and the Codex part gets it back.
    #[test]
    fn the_mark_goes_to_the_agent_it_is_about() {
        let antigravity = Some("/home/.gemini/brain/c/transcript_full.jsonl");
        assert!(is_left_over(&chat(antigravity, true)));
        assert!(is_left_over(&chat(None, true)));
        assert!(!is_left_over(&chat(antigravity, false)));
        assert!(!is_left_over(&chat(
            Some("/accounts/work/sessions/b.jsonl"),
            true
        )));

        let runtime = repaired(&chat(antigravity, true));
        assert!(!runtime.contains_key(MARK) && !runtime.contains_key(HOME));
        let parts = &runtime["joinedChat"]["parts"];
        assert_eq!(parts[0]["runtimeSettings"], json!({}));
        assert_eq!(
            parts[1]["runtimeSettings"],
            json!({ "externalSession": true, "externalAgentHome": "/accounts/work" })
        );
    }
}
