//! New-session cleanup: when the user starts a new agent session in a project, that project's
//! other sessions that are still fully empty are closed. This file holds the marker, the "fully
//! empty" rule and the candidate list; `server/empty_session_cleanup_runtime.rs` reads each
//! candidate's input box and closes it.
//!
//! CDXC:Sessions 2026-10-09 DECISION:
//! User: "please disable the code that prevents having 2 empty sessions in the sidebar this code is buggy when the user has terminals as his preferred interface", then: "setting to enable this just for preferred chat view user (advanced). let's set disabled by default". The cleanup runs only when the advanced setting `closeEmptySessionsOnNew` is on (default off) and the new session's agent opens in Chat (its own Default view, else the Default Agent View, which means Chat when unset); with Terminal it never runs, even with the setting on. gxserver decides (`cleanup_applies`), so the desktop, the web build, the phone and the CLI all follow it, and clients may keep sending `replaceEmptySessions: true`. This supersedes the 2026-10-04 decision that closed a project's other fully empty sessions on every new-session action (the new-session hotkey, a project's agent button or menu, the New Thread picker, the phone's new session; the close is the ordinary quiet `/api/transitionSession` close with one log line). A client sends `replaceEmptySessions: true` on `/api/createAgentSession` only for those user actions.
//!
//! CDXC:Sessions 2026-10-06 WHY:
//! Only a session made by that same user action carries the marker, so a session an agent, the CLI, a coordinator, the board or an automation started (it may be waiting for its task) is never a candidate. The marker stays on the row for its whole life, so "never prompted" must be positively known, never inferred from a signal that is missing: issue #204 saw sessions the user had been working in (mostly Claude) closed by the next new session, because the 2026-10-04 rule counted a session as never prompted when it was still a draft OR had no `lastActiveAt`, and each of those survives a real prompt (a prompt typed into the terminal whose hook was rejected or never arrived keeps the draft marker; a prompt whose turn was never seen as working leaves `lastActiveAt` empty). A candidate now has to pass every never-used signal at once: still a draft, never active, never seen working, no first user message from a hook, and no agent transcript on disk (agents write none before the first prompt); a session that was not created as a draft is never a candidate, since gxserver cannot see what was typed into its terminal. It must also have no chat draft text (parked ones included), nothing queued or armed, no note or stash, not be pinned, parked, favorited, tagged, renamed, a coordinator or thread, or armed for Close After Done, be idle, in the same folder, not shown by any client (a pane, the focused session, a phone attached to it), and its agent input box must read as empty; a box that cannot be read counts as holding text. This supersedes the 2026-10-04 WHY and its "or an agent that has never been active" rule, and "a draft is never thrown away on its own" (CDXC:Drafts 2026-08-29 in agents/drafts.rs) for exactly these sessions.
//!
//! SEE-ALSO: server/src/server/empty_session_cleanup_runtime.rs, apps/desktop/src/app/gx_store/create/agent.rs, apps/desktop/src/app/helpers/agents_hub/workspace_agent_actions.rs, server/src/ghostex_cli/actions/create.rs (`--replace-empty-sessions`, the phone's new session).

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::agents::session_is_draft;
use crate::domain::{DomainRepository, DomainStateError};

/// The `/api/createAgentSession` parameter a client sends for the user's new-session action.
pub(crate) const REPLACE_EMPTY_SESSIONS_PARAM: &str = "replaceEmptySessions";
/// The advanced Settings toggle (default off) that lets the cleanup run at all.
const CLOSE_EMPTY_SESSIONS_SETTING: &str = "closeEmptySessionsOnNew";
/// Server-owned: written at creation only when the create carried the parameter above.
const NEW_SESSION_MARKER_KEY: &str = "userNewSession";

pub(crate) fn requests_empty_session_cleanup(params: &Map<String, Value>) -> bool {
    params
        .get(REPLACE_EMPTY_SESSIONS_PARAM)
        .and_then(Value::as_bool)
        == Some(true)
}

/// The cleanup may run for this new session: the advanced setting is on and the session's agent
/// opens in Chat. An unreadable settings file means the setting is off.
pub(crate) fn cleanup_applies(paths: &crate::paths::GxserverPaths, new_session: &Value) -> bool {
    let Some(settings) = crate::session_lifecycle::read_sidebar_settings(paths) else {
        return false;
    };
    if settings
        .get(CLOSE_EMPTY_SESSIONS_SETTING)
        .and_then(Value::as_bool)
        != Some(true)
    {
        return false;
    }
    use ghostex_settings_catalog::agents_in_terminal;
    fn view(value: Option<&str>) -> Option<&str> {
        value.filter(|value| matches!(*value, "chat" | "terminal"))
    }
    let overrides = settings
        .as_object()
        .and_then(agents_in_terminal::view_overrides);
    let agent_override = crate::session_chat_composer::session_chat_composer_agent_id(new_session)
        .and_then(|agent_id| {
            view(
                overrides
                    .and_then(|map| map.get(&agent_id))
                    .and_then(Value::as_str),
            )
            .map(str::to_string)
        });
    agent_override
        .as_deref()
        .or_else(|| {
            view(
                settings
                    .as_object()
                    .and_then(agents_in_terminal::default_view),
            )
        })
        .is_none_or(|view| view == "chat")
}

/// Arms the marker beside the draft marker; a client cannot set it through `runtimeSettings`.
pub(crate) fn apply_new_session_marker(
    params: &Map<String, Value>,
    runtime_settings: &mut Map<String, Value>,
) {
    if requests_empty_session_cleanup(params) {
        runtime_settings.insert(NEW_SESSION_MARKER_KEY.to_string(), json!(true));
    } else {
        runtime_settings.remove(NEW_SESSION_MARKER_KEY);
    }
}

/// The user opened this session themselves, with a new-session action. Without the marker nothing
/// says who did: other ways to open one, and older versions, leave none.
pub(crate) fn opened_by_the_user(session: &Value) -> bool {
    session
        .pointer("/runtimeSettings")
        .and_then(|settings| settings.get(NEW_SESSION_MARKER_KEY))
        .and_then(Value::as_bool)
        == Some(true)
}

/// A session the rule may close once its agent's input box reads as empty.
#[derive(Clone, Debug)]
pub(crate) struct EmptySessionCandidate {
    pub session_id: String,
    pub zmx_name: String,
    pub agent_id: String,
    pub is_acp: bool,
}

impl EmptySessionCandidate {
    /// `None` when nothing says which agent it is, or where its terminal is.
    pub(crate) fn of(session: &Value) -> Option<Self> {
        Some(Self {
            session_id: session.get("sessionId")?.as_str()?.to_string(),
            zmx_name: crate::zmx::provider_zmx_session_name(session).ok()?,
            agent_id: crate::session_chat_composer::session_chat_composer_agent_id(session)?,
            is_acp: crate::acp::session_is_acp(session),
        })
    }
}

/// The new session's project siblings that are empty as far as gxserver's own state can tell.
pub(crate) fn empty_session_candidates(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    new_session_id: &str,
) -> Result<Vec<EmptySessionCandidate>, DomainStateError> {
    let Some(new_session) = repository.get_session(project_id, new_session_id)? else {
        return Ok(Vec::new());
    };
    let folder = new_session.get("cwd").cloned();
    let mut candidates = Vec::new();
    for session in repository.list_sessions_excluding_stopped(Some(project_id))? {
        let Some(session_id) = session.get("sessionId").and_then(Value::as_str) else {
            continue;
        };
        if session_id == new_session_id
            || session.get("cwd").cloned() != folder
            || !row_is_empty(&session)
            // Shown in a pane, focused, or attached from the phone: clients hold what they show.
            || crate::session_keep_awake::is_held_awake(project_id, session_id)
        {
            continue;
        }
        let presentation = crate::presentation::build_presentation_session_delta(
            db, repository, project_id, session_id,
        )?;
        if !presentation.get("session").is_some_and(|row| {
            presentation_is_empty(row) && row_misses_nothing(db, project_id, session_id, row)
        }) || holds_chat_text(db, project_id, session_id)
            || crate::session_chat_queue::session_has_pending_session_chat_queue(
                db, project_id, session_id,
            )
        {
            continue;
        }
        candidates.extend(EmptySessionCandidate::of(&session));
    }
    Ok(candidates)
}

/// The durable row: made by the new-session action, positively never used, untagged and never
/// renamed.
fn row_is_empty(session: &Value) -> bool {
    let runtime_settings = session.get("runtimeSettings").and_then(Value::as_object);
    let setting = |key: &str| runtime_settings.and_then(|settings| settings.get(key));
    setting(NEW_SESSION_MARKER_KEY).and_then(Value::as_bool) == Some(true)
        && session_is_draft(session)
        && !crate::zmx::session_has_ever_been_active(session)
        && !setting("agentActivity").is_some_and(activity_shows_use)
        && setting("firstUserMessage")
            .and_then(Value::as_str)
            .is_none_or(|message| message.trim().is_empty())
        && !setting("agentSessionPath")
            .and_then(Value::as_str)
            .is_some_and(transcript_may_exist)
        && session.get("kind").and_then(Value::as_str) == Some("agent")
        && !crate::presentation::session_tag_is_truthy(session)
        && setting("pendingAgentTitleRequestStatus").is_none()
        && !matches!(
            setting("titleSource").and_then(Value::as_str),
            Some("user" | "generated")
        )
}

/// The stored activity has seen the agent work or recorded meaningful activity.
fn activity_shows_use(activity: &Value) -> bool {
    activity.get("hasSeenWorking").and_then(Value::as_bool) == Some(true)
        || activity
            .get("lastMeaningfulActivityAt")
            .and_then(Value::as_str)
            .is_some_and(|at| !at.trim().is_empty())
}

/// The agent's transcript file exists, or this machine cannot tell that it does not.
fn transcript_may_exist(path: &str) -> bool {
    let path = path.trim();
    !path.is_empty()
        && std::fs::metadata(path).map_or_else(
            |error| error.kind() != std::io::ErrorKind::NotFound,
            |_| true,
        )
}

fn presentation_is_empty(session: &Value) -> bool {
    session.get("lifecycleState").and_then(Value::as_str) == Some("running")
        && session.get("activity").and_then(Value::as_str) == Some("idle")
        && presentation_holds_nothing(session)
}

/// Whether nothing of the user's is in this draft as far as gxserver knows, asked right before a
/// client closes a new chat it holds for unused. What can't be read counts as used. `shown_by` are
/// the keep-awake ids of that client, `came_back` that it had the chat open before its last start.
///
/// CDXC:Drafts 2026-12-29 WHY:
/// The client judges by its own copy of the row and its own message box, so what it can't see is asked here: whether anyone else ever opened the chat (new_chat_openers.rs), and what the row holds by now.
/// The draft mark can outlive a prompt typed in the terminal when the agent's hook never came (issue #204). `has_ever_been_active` is no proof of one here: a slow start sets it on an empty chat.
pub(crate) fn draft_is_unused(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    shown_by: &[&str],
    came_back: bool,
) -> bool {
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return false;
    };
    // One made just now may be left before the client's own report of it is here.
    let only_here =
        crate::new_chat_openers::only_opened_by(db, project_id, session_id, shown_by, came_back);
    if !only_here || crate::agents::agent_recorded_a_prompt(&session) {
        return false;
    }
    let row = crate::presentation::build_presentation_session_delta(
        db, repository, project_id, session_id,
    );
    !holds_chat_text(db, project_id, session_id)
        && row.is_ok_and(|row| {
            row.get("session").is_some_and(|session| {
                presentation_holds_nothing(session)
                    && row_misses_nothing(db, project_id, session_id, session)
                    && session.get("sessionTag").is_none_or(Value::is_null)
                    && !matches!(
                        session.get("titleSource").and_then(Value::as_str),
                        Some("user" | "generated")
                    )
            })
        })
}

/// Whether the chat surely has no queue, stash, note, coordinator or Close After Done. The row
/// leaves out one it can't read as if there was none.
fn row_misses_nothing(db: &Connection, project_id: &str, session_id: &str, row: &Value) -> bool {
    let agent_session_id = row.get("agentSessionId").and_then(Value::as_str);
    let note = crate::domain::repository::session_notes::read_session_agent_note_text(
        db,
        agent_session_id.unwrap_or_default(),
    );
    let closes_after_done = crate::close_after_done::read_armed(db)
        .map(|armed| armed.contains(&(project_id.to_string(), session_id.to_string())));
    crate::session_chat_queue_stored::is_surely_empty(db, project_id, session_id)
        && matches!(crate::presentation::no_prompt_is_stashed(db, row), Ok(true))
        && matches!(note, Ok(None))
        && matches!(closes_after_done, Ok(false))
        && matches!(
            crate::coordinators::read_coordinator(db, project_id, session_id),
            Ok(None)
        )
        && matches!(
            crate::coordinators::read_thread(db, project_id, session_id),
            Ok(None)
        )
}

/// The sidebar row, with every overlay a client would show (draft dot, queue, delayed send, note,
/// stash, coordinator, Close After Done).
fn presentation_holds_nothing(session: &Value) -> bool {
    let flag = |key: &str| session.get(key).and_then(Value::as_bool) == Some(true);
    let count = |key: &str| session.get(key).and_then(Value::as_u64).unwrap_or(0);
    ![
        "isPinned",
        "isParked",
        "isFavorite",
        "hasComposerDraft",
        "closeAfterDone",
    ]
    .into_iter()
    .any(flag)
        && [
            "queuedPromptCount",
            "queuedPromptFailedCount",
            "stashedPromptCount",
            "pendingQuestionCount",
        ]
        .into_iter()
        .all(|key| count(key) == 0)
        && [
            "coordinatorRole",
            "delayedSendDeadlineAt",
            "sendWhenAllProjectSessionsStopActive",
            "sendWhenAgentStopsActive",
            "sendWhenSpecificAgentFinishes",
            "sessionNote",
        ]
        .into_iter()
        .all(|key| session.get(key).is_none_or(Value::is_null))
}

/// Any synced chat draft with text, parked recovery text included; a failed read counts as text.
pub(crate) fn holds_chat_text(db: &Connection, project_id: &str, session_id: &str) -> bool {
    db.query_row(
        "SELECT 1 FROM session_chat_drafts WHERE projectId = ?1 AND sessionId = ?2 AND TRIM(content) <> '' LIMIT 1",
        params![project_id, session_id],
        |_| Ok(()),
    )
    .optional()
    .map_or(true, |row| row.is_some())
}
