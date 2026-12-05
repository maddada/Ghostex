use rusqlite::Connection;
use serde_json::{Map, Value};

use crate::domain::{DomainRepository, DomainStateError};

use super::*;

/*
CDXC:SessionFork 2026-08-28:
`/api/sessionForkBranches` is the read side of the same derivation Previous
Sessions hides superseded ancestors with. A chat header asks it "what else
shares this conversation's history", and gets every registry row in the family —
including the ancestors the list surface hides, flagged `ancestor: true`, so a
user can still walk back into a pre-fork branch that no longer has a card.

It reuses `SessionForkFamilies` rather than repeating the edge rules, because a
switcher that disagreed with the list about who is related would be worse than
having no switcher at all.
*/
pub fn list_session_fork_branches(
    db: &Connection,
    server_id: &str,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let project_id = params
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| DomainStateError {
            code: "invalidParams",
            message: "Invalid projectId.".to_string(),
        })?
        .to_string();
    let session_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| DomainStateError {
            code: "invalidParams",
            message: "Invalid sessionId.".to_string(),
        })?
        .to_string();

    let repository = DomainRepository::new(db, server_id);
    /*
    CDXC:SessionFork 2026-09-11 WHY:
    Families come from the narrow fork-row read and only the family's own rows
    are hydrated. Listing and hydrating the whole registry here made this one
    of the costliest requests a chat header could send on a large registry.
    */
    let fork_rows = repository.list_session_fork_rows()?;
    let families = SessionForkFamilies::build(&fork_rows);
    let project_of = |member_id: &str| {
        fork_rows
            .iter()
            .find(|row| string_field(row, "sessionId").as_deref() == Some(member_id))
            .and_then(|row| string_field(row, "projectId"))
    };

    let mut branches: Vec<(i64, String, Value)> = Vec::new();
    for member_id in families.family_session_ids(&session_id) {
        let Some(member_project_id) = project_of(member_id) else {
            continue;
        };
        let Some(session) = repository.get_session(&member_project_id, member_id)? else {
            continue;
        };
        let session = &session;
        let mut branch = Map::new();
        branch.insert("projectId".to_string(), value_field(session, "projectId"));
        branch.insert("sessionId".to_string(), Value::String(member_id.clone()));
        branch.insert(
            "title".to_string(),
            Value::String(fork_branch_title(session)),
        );
        branch.insert(
            "lifecycleState".to_string(),
            Value::String(shown_lifecycle_state(session)),
        );
        let last_active_ms = parse_iso_ms(&last_active_at(session)).unwrap_or(0);
        branch.insert(
            "lastActiveMs".to_string(),
            Value::Number(last_active_ms.into()),
        );
        /*
        The caller's own row. Matching on the session id alone is enough: the
        family is built from registry ids, which are unique across projects.
        */
        branch.insert(
            "current".to_string(),
            Value::Bool(member_id.as_str() == session_id.as_str()),
        );
        if families.is_superseded(member_id) {
            branch.insert("ancestor".to_string(), Value::Bool(true));
        }
        insert_optional_string(
            &mut branch,
            "forkedFromSessionId",
            families.parent_of(member_id).map(str::to_string),
        );
        insert_optional_string(
            &mut branch,
            "agentSessionId",
            read_runtime_text(session, "agentSessionId"),
        );
        branches.push((last_active_ms, member_id.clone(), Value::Object(branch)));
    }
    /*
    A session with no relatives still answers with itself, so a caller can render
    the same control unconditionally instead of branching on an empty list.
    */
    if branches.is_empty() {
        if let Some(session) = repository.get_session(&project_id, &session_id)? {
            let session = &session;
            let last_active_ms = parse_iso_ms(&last_active_at(session)).unwrap_or(0);
            let mut branch = Map::new();
            branch.insert("projectId".to_string(), value_field(session, "projectId"));
            branch.insert("sessionId".to_string(), Value::String(session_id.clone()));
            branch.insert(
                "title".to_string(),
                Value::String(fork_branch_title(session)),
            );
            branch.insert(
                "lifecycleState".to_string(),
                Value::String(shown_lifecycle_state(session)),
            );
            branch.insert(
                "lastActiveMs".to_string(),
                Value::Number(last_active_ms.into()),
            );
            branch.insert("current".to_string(), Value::Bool(true));
            insert_optional_string(
                &mut branch,
                "agentSessionId",
                read_runtime_text(session, "agentSessionId"),
            );
            branches.push((last_active_ms, session_id.clone(), Value::Object(branch)));
        }
    }

    branches.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
    let mut output = Map::new();
    output.insert(
        "branches".to_string(),
        Value::Array(branches.into_iter().map(|(_, _, value)| value).collect()),
    );
    if let Some(forked_from) = forked_from(&repository, &project_of, &project_id, &session_id)? {
        output.insert("forkedFrom".to_string(), forked_from);
    }
    // The "Worktree ready" line of a chat that started in a new worktree (CDXC:Worktrees
    // 2026-12-03, server/worktree_ops/draft_move_steps.rs `ready_record`). Additive like
    // `forkedFrom`: an older chat ignores it.
    if let Some(record) = repository
        .get_session(&project_id, &session_id)?
        .and_then(|session| {
            session
                .pointer(&format!(
                    "/runtimeSettings/{}",
                    crate::server::worktree_ops::draft_worktree::WORKTREE_SETUP_RUNTIME_SETTINGS_KEY
                ))
                .filter(|record| record.is_object())
                .cloned()
        })
    {
        output.insert("worktreeSetup".to_string(), record);
    }
    Ok(Value::Object(output))
}

/// The chat this session was forked from and when, for the chat's "Forked from" line
/// (gx-chat-core `transcript/forked_from.rs`), or nothing for a session that is no fork, a side
/// chat (its panel already sits in the chat it came from) or a fork whose source is gone.
///
/// CDXC:SessionFork 2026-11-28 WHY:
/// The fork's registry row is made the moment it is forked, before its agent writes anything,
/// and every agent's fork keeps the copied rows' own times (Claude's `--fork-session` and the
/// cut copy of `fork_claude_at.rs`, Codex's stitched ancestors). So the row's `createdAt` is the
/// seam between what came with the fork and what was said after it, and the chat places the line
/// there by time. Additive: an older chat ignores the field and an older gxserver has none.
fn forked_from(
    repository: &DomainRepository<'_>,
    project_of: &dyn Fn(&str) -> Option<String>,
    project_id: &str,
    session_id: &str,
) -> Result<Option<Value>, DomainStateError> {
    let Some(session) = repository.get_session(project_id, session_id)? else {
        return Ok(None);
    };
    if read_runtime_text(&session, crate::side_chats::PARENT_KEY).is_some() {
        return Ok(None);
    }
    let Some(parent_id) = read_runtime_text(&session, "forkedFromSessionId").or_else(|| {
        session
            .get("launchSettings")
            .and_then(|settings| settings.get("forkedFromSessionId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    }) else {
        return Ok(None);
    };
    let Some(forked_at_ms) = string_field(&session, "createdAt").and_then(|at| parse_iso_ms(&at))
    else {
        return Ok(None);
    };
    let parent_project_id = project_of(&parent_id).unwrap_or_else(|| project_id.to_string());
    let Some(parent) = repository.get_session(&parent_project_id, &parent_id)? else {
        return Ok(None);
    };
    let mut entry = Map::new();
    entry.insert("projectId".to_string(), value_field(&parent, "projectId"));
    entry.insert("sessionId".to_string(), Value::String(parent_id));
    entry.insert(
        "title".to_string(),
        Value::String(fork_branch_title(&parent)),
    );
    entry.insert(
        "lifecycleState".to_string(),
        Value::String(shown_lifecycle_state(&parent)),
    );
    entry.insert("forkedAtMs".to_string(), Value::Number(forked_at_ms.into()));
    Ok(Some(Value::Object(entry)))
}

fn fork_branch_title(session: &Value) -> String {
    let title = project_session_title(session);
    ["displayTitle", "primaryTitle", "title"]
        .into_iter()
        .find_map(|key| {
            title
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        })
        .or_else(|| string_field(session, "title"))
        .unwrap_or_default()
}
