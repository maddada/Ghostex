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

/// Whether the mark is about an agent that left. In doubt it stays: without it a Claude or Codex
/// chat would resume with the computer's own login and miss its conversation.
fn is_left_over(session: &Value) -> bool {
    let runtime = &session["runtimeSettings"];
    // A switch before anybody said anything leaves no record of it, only the time. A move to
    // another project leaves a record too, and keeps the agent.
    let changed = JoinedChat::of_session(session).is_some()
        || runtime[crate::agents::CLAUDE_CONVERSATIONS_SET_ASIDE_AT].is_string();
    if runtime[MARK] != true || !changed {
        return false;
    }
    let agent = crate::session_chat_composer::session_chat_composer_agent_id(session);
    let path = runtime["agentSessionPath"].as_str().map(Path::new);
    let home = runtime[HOME].as_str().map(Path::new);
    match agent.as_deref() {
        // Their conversations are in a database: the path is Ghostex's copy, outside the folder.
        None | Some("hermes" | "hermes-agent" | "opencode" | "zcode") => false,
        // The mark may be theirs. A new conversation has no path, or no file, for a moment, and a
        // folder on a drive that is away can't say what is linked in it.
        Some("claude" | "codex") => match (path, home) {
            (Some(path), Some(home)) => path.exists() && home.exists() && !is_in(path, home),
            _ => false,
        },
        // No other agent's conversations are found outside Ghostex.
        Some(_) => match (path, home) {
            (Some(path), Some(home)) => !is_in(path, home),
            _ => true,
        },
    }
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

    fn chat(agent: &str, path: Option<&str>, joined: bool) -> Value {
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
        json!({ "agentId": agent, "runtimeSettings": runtime })
    }

    /// GitHub #3522: only a chat whose agent changed loses the mark, and the Codex part gets it back.
    #[test]
    fn the_mark_goes_to_the_agent_it_is_about() {
        let antigravity = Some("/home/.gemini/brain/c/transcript_full.jsonl");
        let codex = Some("/accounts/work/sessions/b.jsonl");
        assert!(is_left_over(&chat("antigravity", antigravity, true)));
        assert!(is_left_over(&chat("antigravity", None, true)));
        assert!(!is_left_over(&chat("antigravity", antigravity, false)));
        // Back at its imported Codex, also while a new conversation has no path or no file yet.
        assert!(!is_left_over(&chat("codex", codex, true)));
        assert!(!is_left_over(&chat("codex", None, true)));
        assert!(!is_left_over(&chat("codex", Some("/gone/c.jsonl"), true)));
        let mut moved = chat("codex", None, true);
        moved["runtimeSettings"]["joinedChat"]["parts"] = json!([]);
        assert!(!is_left_over(&moved));
        // Another agent's folder is never where Claude's conversation is.
        let elsewhere = tempfile::NamedTempFile::new().unwrap();
        let mut switched = chat("claude", elsewhere.path().to_str(), true);
        assert!(!is_left_over(&switched));
        let home = tempfile::tempdir().unwrap();
        switched["runtimeSettings"][HOME] = json!(home.path());
        assert!(is_left_over(&switched));
        let mirror = Some("/home/.local/state/ghostex/mirror/d.jsonl");
        assert!(!is_left_over(&chat("opencode", mirror, true)));
        let mut unrecorded = chat("antigravity", antigravity, false);
        unrecorded["runtimeSettings"][crate::agents::CLAUDE_CONVERSATIONS_SET_ASIDE_AT] =
            json!("2026-12-30T21:36:36Z");
        assert!(is_left_over(&unrecorded));
        assert!(!repaired(&unrecorded).contains_key(MARK));

        let runtime = repaired(&chat("antigravity", antigravity, true));
        assert!(!runtime.contains_key(MARK) && !runtime.contains_key(HOME));
        let parts = &runtime["joinedChat"]["parts"];
        assert!(parts[0]["runtimeSettings"].get(MARK).is_none());
        assert_eq!(
            parts[1]["runtimeSettings"],
            json!({ "externalSession": true, "externalAgentHome": "/accounts/work" })
        );
    }
}
