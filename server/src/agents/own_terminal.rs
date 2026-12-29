//! An agent's own Quick terminal: which chats may open a terminal that runs a command at once
//! (`ghostex terminal -- <command>`), and which chat opened a terminal.
//!
//! CDXC:Security 2026-12-30 DECISION:
//! User (Q3675, "May an agent open a terminal that runs its own command?"): "Yes, agents on Skip permissions", and "for agents not on skip permissions they can run in background like they do now but pls we need to adjust instructions so tehyre right". An agent on Skip permissions runs any command already, so the terminal only puts its dev server where the user sees and stops it. Everyone else keeps being refused (route_http/agents.rs), and the launch note tells each chat the way that works for it (ghostex_note.rs).
//!
//! The level is the calling chat's own, as gxserver knows it at that moment, never the request's. The terminal has to be a new one that very chat opened, in its own project or a worktree of it. "Check delete commands with the supervisor" keeps the refusal: a command in a terminal never passes that check.
//! SEE-ALSO: server/src/server/route_http/sessions.rs (`/api/createSession` notes the opener), server/src/acp/approval/session_params.rs (`GXSERVER_RUNTIME_KEYS` keeps clients from writing it).

use serde_json::{json, Map, Value};

use super::*;
use crate::acp::approval::{stored_session_approval_level, AcpApprovalLevel};
use crate::security::Principal;
use crate::server::AppState;

/// `runtimeSettings`: the chat that opened this terminal, `{ projectId, sessionId }`. Only gxserver
/// writes it, from the token of the caller that created the terminal.
pub(crate) const OPENED_BY_CHAT_KEY: &str = "openedByChat";

/// The longest command the security log keeps.
const LOGGED_COMMAND_CHARS: usize = 300;

/// Notes the calling chat on a plain terminal it just created, and answers the session as saved.
/// Any opener the request named is gone by now (`guard_create_session_params`).
pub(crate) fn note_opener(
    repository: &DomainRepository<'_>,
    caller: &Principal,
    session: Value,
) -> Result<Value, DomainStateError> {
    let Principal::Session {
        project_id,
        session_id,
        ..
    } = caller
    else {
        return Ok(session);
    };
    let text = |key: &str| session.get(key).and_then(Value::as_str);
    let restored =
        text("restoredFromSessionId").is_some() || text("restoredFromHistoryId").is_some();
    if restored || text("kind") != Some("terminal") {
        return Ok(session);
    }
    let mut runtime = object_field(&session, "runtimeSettings");
    runtime.insert(
        OPENED_BY_CHAT_KEY.to_string(),
        json!({ "projectId": project_id, "sessionId": session_id }),
    );
    let mut update = Map::new();
    for key in ["projectId", "sessionId"] {
        update.insert(
            key.to_string(),
            session.get(key).cloned().unwrap_or_default(),
        );
    }
    update.insert("runtimeSettings".to_string(), Value::Object(runtime));
    repository.update_session(&update)
}

/// The chat that opened this terminal: its project and session id.
pub(crate) fn opener_of(session: &Value) -> Option<(&str, &str)> {
    let opener = session.pointer(&format!("/runtimeSettings/{OPENED_BY_CHAT_KEY}"))?;
    Some((
        opener.get("projectId")?.as_str()?,
        opener.get("sessionId")?.as_str()?,
    ))
}

/// Whether a chat never gets a terminal that runs a command, whatever its level: a read-only
/// thread, and a Bot API chat, whose sandbox would end at the terminal.
fn kept_out(runtime: Option<&Map<String, Value>>) -> bool {
    crate::coordinators::is_read_only_thread(runtime) || is_gbot_api_chat(runtime)
}

/// Whether a Terminal chat runs on Skip permissions: the command it was started with skips asking,
/// and a start of it now still would. A level the user lowered since counts at once.
fn terminal_chat_skips(project: &Value, session: &Value, settings: &Map<String, Value>) -> bool {
    let Some(command) = session
        .pointer("/launchSettings/agentLaunchPlan/command")
        .and_then(Value::as_str)
    else {
        return false;
    };
    let family = session_agent_family_id(project, session).unwrap_or_default();
    launch_skips_asking(&family, command)
        && native_starting_level(project, session, settings) == Some(AcpApprovalLevel::FullAccess)
}

/// Whether `command` starts its agent without asking for anything.
pub(crate) fn launch_skips_asking(family: &str, command: &str) -> bool {
    crate::coordinators::approval_level_from_terminal_command(family, command)
        == AcpApprovalLevel::FullAccess
}

/// Whether a chat runs on Skip permissions by what is saved about it, for the note its agent gets.
pub(crate) fn saved_level_skips(
    project: &Value,
    session: &Value,
    settings: &Map<String, Value>,
) -> bool {
    if kept_out(session.get("runtimeSettings").and_then(Value::as_object)) {
        return false;
    }
    if crate::acp::session_is_acp(session) {
        return stored_session_approval_level(session) == Some(AcpApprovalLevel::FullAccess);
    }
    terminal_chat_skips(project, session, settings)
}

/// What the saved rows say about a request to start `terminal` with a command.
enum Saved {
    Refused,
    Allowed,
    /// A Native chat's level is asked of its running host (`current_approval_level`).
    AskHost,
}

/// Whether a terminal in `terminal_project` is in the chat's own project: that project itself, or a
/// worktree of it. An agent may write which project a worktree says it belongs to, so git decides.
fn own_project(
    repository: &DomainRepository<'_>,
    chat_project: &Value,
    terminal_project: &str,
) -> Result<bool, DomainStateError> {
    let path = |project: &Value| {
        project
            .get("path")
            .and_then(Value::as_str)
            .map(std::path::PathBuf::from)
    };
    if chat_project.get("projectId").and_then(Value::as_str) == Some(terminal_project) {
        return Ok(true);
    }
    let worktree = repository.get_project(terminal_project)?;
    Ok(
        match (worktree.as_ref().and_then(path), path(chat_project)) {
            (Some(worktree), Some(main)) => lead_links::is_git_worktree_of(&worktree, &main),
            _ => false,
        },
    )
}

fn read_saved(
    repository: &DomainRepository<'_>,
    settings: &Map<String, Value>,
    chat: (&str, &str),
    terminal: (&str, &str),
) -> Result<Saved, DomainStateError> {
    // The user's own check of delete commands never sees a terminal's command.
    if ghostex_settings_catalog::permission_level::delete_check_on(settings) {
        return Ok(Saved::Refused);
    }
    let (Some(project), Some(session), Some(row)) = (
        repository.get_project(chat.0)?,
        repository.get_session(chat.0, chat.1)?,
        repository.get_session(terminal.0, terminal.1)?,
    ) else {
        return Ok(Saved::Refused);
    };
    let text = |key: &str| row.get(key).and_then(Value::as_str);
    // Never started yet: a row is `unknown` until its first start.
    let new_terminal = text("kind") == Some("terminal")
        && text("agentId").is_none()
        && text("lifecycleState") == Some("unknown")
        && opener_of(&row) == Some(chat);
    let runtime = session.get("runtimeSettings").and_then(Value::as_object);
    if !new_terminal || kept_out(runtime) || !own_project(repository, &project, terminal.0)? {
        return Ok(Saved::Refused);
    }
    if crate::acp::session_is_acp(&session) {
        // A level the user just lowered is saved before a busy host takes it over, so the saved
        // one refuses at once whatever the host still answers. Only gxserver writes it.
        return Ok(match stored_session_approval_level(&session) {
            Some(level) if level != AcpApprovalLevel::FullAccess => Saved::Refused,
            _ => Saved::AskHost,
        });
    }
    Ok(if terminal_chat_skips(&project, &session, settings) {
        Saved::Allowed
    } else {
        Saved::Refused
    })
}

/// Whether this request starts the calling chat's own new terminal with a command, and the chat may
/// do that; an allowed one is written to the security log. Everything else, also a row that can't
/// be read, is `false` and goes the way it always went.
pub(crate) async fn lets_through(
    state: &AppState,
    caller: &Principal,
    endpoint_path: &str,
    body: &Value,
) -> bool {
    let Principal::Session {
        project_id,
        session_id,
        ..
    } = caller
    else {
        return false;
    };
    let text = |key: &str| {
        body["params"][key]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    if endpoint_path != "/api/startSessionProvider" || text("startupText").is_empty() {
        return false;
    }
    let chat = (project_id.clone(), session_id.clone());
    let terminal = (text("projectId"), text("sessionId"));
    let read_state = state.clone();
    let read_chat = chat.clone();
    let saved = crate::server::blocking_section(move || {
        let db = crate::storage::open_gxserver_database(&read_state.paths).ok()?;
        let settings = read_agent_settings(&db).ok()?;
        let repository = DomainRepository::new(&db, read_state.metadata.server_id.as_str());
        read_saved(
            &repository,
            &settings,
            (&read_chat.0, &read_chat.1),
            (&terminal.0, &terminal.1),
        )
        .ok()
    })
    .await;
    let allowed = match saved {
        Some(Saved::Allowed) => true,
        Some(Saved::AskHost) => {
            crate::acp::channel::current_approval_level(state, &chat.0, &chat.1).await
                == AcpApprovalLevel::FullAccess
        }
        Some(Saved::Refused) | None => false,
    };
    if allowed {
        let command = logged_command(&text("startupText"));
        crate::audit::record(
            crate::audit::Action::new(
                crate::audit::AGENT_TERMINAL,
                format!("Asked to start a terminal that runs: {command}"),
            )
            .target(format!("{}:{}", chat.0, chat.1)),
            crate::audit::Actor::current(),
            crate::audit::Outcome::Done,
            None,
        );
    }
    allowed
}

/// `command` as the security log keeps it: on one line, without anything that looks like a key, and
/// cut short. Any agent can read the log, so a key a command carries stays out of it; keys go
/// before the cut, which could leave half of one. A plain password is not recognised.
fn logged_command(command: &str) -> String {
    use ghostex_gx_chat_core::composer::secret_like::mask_key_fragments;
    mask_key_fragments(command)
        .unwrap_or_else(|| command.to_string())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(LOGGED_COMMAND_CHARS)
        .collect()
}

/// Whether the saved rows let `chat` start `terminal` with a command, its running level aside.
#[cfg(test)]
pub(crate) fn allowed_by_rows(
    repository: &DomainRepository<'_>,
    settings: &Map<String, Value>,
    chat: (&str, &str),
    terminal: (&str, &str),
) -> bool {
    matches!(
        read_saved(repository, settings, chat, terminal),
        Ok(Saved::Allowed | Saved::AskHost)
    )
}

#[cfg(test)]
mod tests {
    use super::logged_command;

    #[test]
    fn the_log_keeps_one_line_and_no_key_not_even_half_of_one() {
        let key = format!("sk-ant-api03-{}", "aB3dE5gH7jK9mN1pQ2rS".repeat(4));
        let command = format!("{} API_KEY={key} bun run dev\nsecond line", "x".repeat(270));
        let logged = logged_command(&command);
        assert!(!logged.contains("sk-ant-api03-aB3"), "{logged}");
        assert!(logged.chars().count() <= 300);
        assert_eq!(
            logged_command("bun run dev\n  --port 3000"),
            "bun run dev --port 3000"
        );
    }
}
