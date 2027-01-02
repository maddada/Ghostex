use std::path::Path;

use serde_json::{json, Map, Value};

use super::*;
use crate::domain::{DomainRepository, DomainStateError};
use crate::presentation::{project_session_title_projection, DEFAULT_TERMINAL_SESSION_TITLE};
use crate::session_status::compute_activity_update;

/// `current` is the caller's already-loaded row for `project_id`/`session_id`;
/// the scan that drives this reads it one statement earlier, so re-fetching it
/// here would only repeat that read.
pub(crate) fn apply_live_process_session_identity(
    repository: &DomainRepository<'_>,
    current: &Value,
    project_id: &str,
    session_id: &str,
    agent_id: Option<String>,
    mut agent_session_id: Option<String>,
    agent_session_path: Option<String>,
) -> Result<bool, DomainStateError> {
    let _identity_source = crate::session_identity_log::identity_write_source("liveProcessScan");
    // A manually launched Codex can publish its UUID title before the process
    // scan identifies the terminal as Codex. Consume that already-observed
    // identity now so either event ordering reaches the same agent session.
    if agent_session_id.is_none()
        && normalize_agent_id(agent_id.as_deref()).as_deref() == Some("codex")
    {
        let runtime_settings = object_field(current, "runtimeSettings");
        if read_text_from_map(&runtime_settings, "agentSessionId").is_none() {
            agent_session_id = runtime_settings
                .get("agentActivity")
                .and_then(Value::as_object)
                .and_then(|activity| read_text_from_map(activity, "lastTitle"))
                .and_then(|title| get_codex_session_id_from_title(&title));
        }
    }
    let lifecycle = LifecycleParams {
        project_id: project_id.to_string(),
        session_id: session_id.to_string(),
    };
    let mut params = Map::new();
    insert_optional_string(&mut params, "agentName", agent_id);
    insert_optional_string(&mut params, "agentSessionId", agent_session_id);
    insert_optional_string(&mut params, "agentSessionPath", agent_session_path);
    /*
    The Codex title consumption above only rewrites the local observation, so
    the params compared here are the exact params the update path would receive.
    See `live_process_identity_update_is_noop` for why skipping a call it
    accepts writes and returns the same thing this call would.
    */
    if live_process_identity_update_is_noop(current, &params) {
        return Ok(false);
    }
    let (result, _) = apply_session_state_update(
        repository,
        &lifecycle,
        &params,
        SessionIdentityUpdateSource::LiveProcess,
    )?;
    Ok(result.get("changed").and_then(Value::as_bool) == Some(true))
}

/// CDXC:SessionIdentity 2026-09-21 WHY:
/// A conversation id read from a process's argv (`claude --resume <id>`) is a launch fact that never changes while the process lives, but the conversation does: `/clear`, `/resume`, and a Claude session that forks itself into a background session all move on, and only a hook reports the new id. Re-applying the argv id on every poll fought those hooks, so the stored id flipped between the two conversations every few seconds and the chat kept reloading the other transcript (observed live 2026-09-21). An argv id is therefore applied once per process; a newly launched process has a new pid and can still resume an ancestor.
pub(crate) fn launch_argv_identity_already_applied(
    session: &Value,
    process_id: i64,
    agent_session_id: &str,
) -> bool {
    process_identity_already_applied(session, "launchArgvIdentity", process_id, agent_session_id)
}

pub(crate) fn record_applied_launch_argv_identity(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    process_id: i64,
    agent_session_id: &str,
) -> Result<(), DomainStateError> {
    record_applied_process_identity(
        repository,
        "launchArgvIdentity",
        project_id,
        session_id,
        process_id,
        agent_session_id,
    )
}

/// CDXC:SessionIdentity 2026-11-11 WHY:
/// Between `/new` (or a resume) inside Codex's TUI and the new conversation's first write, Codex holds only the rollout it left open, so the live scan kept reporting the old conversation while Codex's terminal title already named the new one, and without the hook the stored id flipped between the two every few seconds (seen live on 0.167). As with an argv id (2026-09-21 above), the open rollout a process holds is applied once per process and conversation: repeating it is not news, and a newer observation (the title, a hook) that moved the session on wins. Opening or first writing another rollout is a new observation and applies at once.
pub(crate) fn open_rollout_identity_already_applied(
    session: &Value,
    process_id: i64,
    agent_session_id: &str,
) -> bool {
    process_identity_already_applied(session, "openRolloutIdentity", process_id, agent_session_id)
}

pub(crate) fn record_applied_open_rollout_identity(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    process_id: i64,
    agent_session_id: &str,
) -> Result<(), DomainStateError> {
    record_applied_process_identity(
        repository,
        "openRolloutIdentity",
        project_id,
        session_id,
        process_id,
        agent_session_id,
    )
}

fn process_identity_already_applied(
    session: &Value,
    field: &str,
    process_id: i64,
    agent_session_id: &str,
) -> bool {
    session
        .get("runtimeSettings")
        .and_then(|settings| settings.get(field))
        .is_some_and(|applied| {
            applied.get("processId").and_then(Value::as_i64) == Some(process_id)
                && applied.get("agentSessionId").and_then(Value::as_str) == Some(agent_session_id)
        })
}

fn record_applied_process_identity(
    repository: &DomainRepository<'_>,
    field: &str,
    project_id: &str,
    session_id: &str,
    process_id: i64,
    agent_session_id: &str,
) -> Result<(), DomainStateError> {
    let lifecycle = LifecycleParams {
        project_id: project_id.to_string(),
        session_id: session_id.to_string(),
    };
    let session = require_session(repository, &lifecycle)?;
    let mut runtime_settings = object_field(&session, "runtimeSettings");
    runtime_settings.insert(
        field.to_string(),
        json!({ "agentSessionId": agent_session_id, "processId": process_id }),
    );
    let mut update = lifecycle_update(&lifecycle);
    update.insert(
        "runtimeSettings".to_string(),
        Value::Object(runtime_settings),
    );
    repository.update_session(&update)?;
    Ok(())
}

/*
CDXC:SessionIdentity 2026-08-02:
Transcript-proven identity repair. Claude Code writes a NEW transcript on
compaction/resume and only an agent hook tells the daemon about it — background
job continuations never fire hooks, so the stored `agentSessionId` can point at
a conversation that stopped receiving turns days ago. The Session Chat follower
proves the successor from the transcripts themselves (own-id + lineage to the
stale id) and lands it HERE, through the very same passive update path a hook
observation uses, so chat, title generation, prompts and the CLI all follow one
identity instead of each surface guessing.

`expected_agent_session_id` makes the write compare-and-set: the follower read
the stale id some milliseconds ago, and a real hook observation that landed in
between must always win.
*/
pub(crate) fn apply_transcript_successor_session_identity(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    expected_agent_session_id: Option<&str>,
    agent_session_id: &str,
    agent_session_path: &str,
) -> Result<bool, DomainStateError> {
    let _identity_source =
        crate::session_identity_log::identity_write_source("transcriptSuccessor");
    apply_successor_session_identity(
        repository,
        project_id,
        session_id,
        expected_agent_session_id,
        agent_session_id,
        agent_session_path,
        SessionIdentityUpdateSource::Passive,
        None,
    )
}

/// CDXC:SessionIdentity 2026-09-11 WHY:
/// A user-confirmed Codex rewind proves the branch in its own terminal, but the passive observer deliberately refuses replacing a Codex ID. Keep that protection and give verified rewinds an explicit, transactional adoption path.
pub(crate) fn apply_verified_rewind_session_identity(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    expected_agent_session_id: &str,
    agent_session_id: &str,
    agent_session_path: &str,
    process_id: i64,
) -> Result<bool, DomainStateError> {
    apply_successor_session_identity(
        repository,
        project_id,
        session_id,
        Some(expected_agent_session_id),
        agent_session_id,
        agent_session_path,
        SessionIdentityUpdateSource::VerifiedRewind,
        Some(process_id),
    )
}

fn apply_successor_session_identity(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    expected_agent_session_id: Option<&str>,
    agent_session_id: &str,
    agent_session_path: &str,
    source: SessionIdentityUpdateSource,
    rewind_process_id: Option<i64>,
) -> Result<bool, DomainStateError> {
    let transaction = repository
        .db
        .is_autocommit()
        .then(|| {
            rusqlite::Transaction::new_unchecked(
                repository.db,
                rusqlite::TransactionBehavior::Immediate,
            )
        })
        .transpose()
        .map_err(crate::domain::sql_error)?;
    let lifecycle = LifecycleParams {
        project_id: project_id.to_string(),
        session_id: session_id.to_string(),
    };
    let current = require_session(repository, &lifecycle)?;
    let stored_agent_session_id =
        read_text_from_map(&object_field(&current, "runtimeSettings"), "agentSessionId");
    let already_adopted = stored_agent_session_id.as_deref() == Some(agent_session_id);
    if stored_agent_session_id.as_deref() != expected_agent_session_id
        && !(source == SessionIdentityUpdateSource::VerifiedRewind && already_adopted)
    {
        return Ok(false);
    }
    if already_adopted && source != SessionIdentityUpdateSource::VerifiedRewind {
        return Ok(false);
    }
    let mut params = Map::new();
    params.insert(
        "agentSessionId".to_string(),
        json!(agent_session_id.to_string()),
    );
    params.insert(
        "agentSessionPath".to_string(),
        json!(agent_session_path.to_string()),
    );
    if let Some(process_id) = rewind_process_id {
        params.insert("codexRewindProcessId".into(), json!(process_id));
    }
    let (result, _) = apply_session_state_update(repository, &lifecycle, &params, source)?;
    if result.get("reason").and_then(Value::as_str) == Some("passive-session-identity-conflict") {
        return Ok(false);
    }
    let applied_runtime = object_field(
        result.get("session").unwrap_or(&Value::Null),
        "runtimeSettings",
    );
    let applied = read_text_from_map(&applied_runtime, "agentSessionId").as_deref()
        == Some(agent_session_id)
        && (source != SessionIdentityUpdateSource::VerifiedRewind
            || read_text_from_map(&applied_runtime, "agentSessionPath").as_deref()
                == (!agent_session_path.is_empty()).then_some(agent_session_path));
    /*
    CDXC:SessionNotes 2026-08-24:
    The session-note re-key for the adopted successor id happens inside
    `apply_session_state_update` itself, together with every other identity
    source (agent hooks, live-process scan) — nothing extra to do here.
    */
    if applied {
        if let Some(previous) = expected_agent_session_id {
            record_previous_agent_session_id(repository, &lifecycle, previous, agent_session_id)?;
        }
    }
    if let Some(transaction) = transaction {
        transaction.commit().map_err(crate::domain::sql_error)?;
    }
    Ok(applied)
}

/*
CDXC:SessionFork 2026-08-28:
An adoption is the only durable trace an out-of-band `codex fork` / `codex
resume` leaves in the registry: the new rollout's `forked_from_id` lives in the
transcript, and the id it names is exactly the one this row was carrying a moment
ago. Appending it here turns that moment into queryable lineage, so the list pass
can later tell that a CLOSED row still holding the pre-fork id is an ancestor of
this one and collapse it, without opening a single rollout file.

Kept as an append-only, de-duplicated array rather than a single field because a
long-lived conversation can be compacted and forked many times, and the chain
between two rows may be several hops long. The cap keeps a decade-old session
from growing an unbounded runtime settings blob.
*/
fn record_previous_agent_session_id(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    previous_agent_session_id: &str,
    agent_session_id: &str,
) -> Result<(), DomainStateError> {
    const PREVIOUS_AGENT_SESSION_ID_LIMIT: usize = 32;
    let previous = previous_agent_session_id.trim();
    if previous.is_empty() || previous == agent_session_id.trim() {
        return Ok(());
    }
    let session = require_session(repository, lifecycle)?;
    let mut runtime_settings = object_field(&session, "runtimeSettings");
    let mut ids: Vec<String> = runtime_settings
        .get("previousAgentSessionIds")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if ids.iter().any(|existing| existing == previous) {
        return Ok(());
    }
    ids.push(previous.to_string());
    if ids.len() > PREVIOUS_AGENT_SESSION_ID_LIMIT {
        ids.drain(..ids.len() - PREVIOUS_AGENT_SESSION_ID_LIMIT);
    }
    runtime_settings.insert("previousAgentSessionIds".to_string(), json!(ids));
    let mut update = lifecycle_update(lifecycle);
    update.insert(
        "runtimeSettings".to_string(),
        Value::Object(runtime_settings),
    );
    repository.update_session(&update)?;
    Ok(())
}

pub(crate) fn apply_created_session_identity(
    repository: &DomainRepository<'_>,
    session: &Value,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let lifecycle = LifecycleParams {
        project_id: read_text_value(session, "projectId")
            .ok_or_else(|| DomainStateError::corrupt_state("Session missing projectId."))?,
        session_id: read_text_value(session, "sessionId")
            .ok_or_else(|| DomainStateError::corrupt_state("Session missing sessionId."))?,
    };
    let runtime_settings = params
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let launch_settings = params
        .get("launchSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut identity_params = Map::new();
    insert_optional_string(
        &mut identity_params,
        "agentName",
        read_text_value(session, "agentId").or_else(|| read_text(params, "agentId")),
    );
    insert_optional_string(
        &mut identity_params,
        "agentSessionId",
        read_text_from_map(&runtime_settings, "agentSessionId"),
    );
    insert_optional_string(
        &mut identity_params,
        "agentSessionPath",
        read_text_from_map(&runtime_settings, "agentSessionPath"),
    );
    insert_optional_string(
        &mut identity_params,
        "startupText",
        read_text_from_map(&runtime_settings, "startupText")
            .or_else(|| read_text_from_map(&launch_settings, "startupText")),
    );
    insert_optional_string(
        &mut identity_params,
        "titleSource",
        read_text_from_map(&runtime_settings, "titleSource"),
    );
    insert_optional_string(
        &mut identity_params,
        "title",
        read_text(params, "title").or_else(|| read_text_value(session, "title")),
    );
    let (_, updated) = apply_session_state_update(
        repository,
        &lifecycle,
        &identity_params,
        SessionIdentityUpdateSource::Lifecycle,
    )?;
    Ok(updated)
}

pub(crate) struct TerminalTitleIngestOutput {
    pub(crate) result: Value,
    pub(crate) schedule_presentation_delta: bool,
}

pub(crate) fn repair_session_working_directory_title(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    mut session: Value,
) -> Result<(Value, bool), DomainStateError> {
    let mut changed = false;
    if read_text_value(&session, "cwd").is_none() {
        let project_path = repository
            .get_project_without_session_history(&lifecycle.project_id)?
            .as_ref()
            .and_then(|project| read_text_value(project, "path"));
        if let Some(project_path) = project_path {
            let mut update = lifecycle_update(lifecycle);
            update.insert("cwd".to_string(), json!(project_path));
            session = repository.update_session(&update)?;
            changed = true;
        }
    }

    let mut runtime_settings = object_field(&session, "runtimeSettings");
    let title_source = read_text_from_map(&runtime_settings, "titleSource");
    let has_agent_metadata_title =
        read_text_from_map(&runtime_settings, "titleMetadataSource").is_some();
    let title_came_only_from_terminal =
        title_source.as_deref() == Some("terminal-auto") && !has_agent_metadata_title;
    // A console-default title (`C:\WINDOWS\system32\wsl.exe`, see CDXC:SessionTitles 2026-10-14) stored before the visible-title filter knew it stays in `title`, which names the pane on attach, so it is put back to the default name here too.
    let title_is_console_default = read_text_value(&session, "title")
        .is_some_and(|title| is_windows_console_default_title(&title));
    // A shell startup warning stored before this filter (either from a terminal title or a generated title) is put back to the default name unless the user explicitly set it.
    let title_is_auto_shell_warning = !has_agent_metadata_title
        && matches!(title_source.as_deref(), Some("terminal-auto" | "generated"))
        && read_text_value(&session, "title").is_some_and(|title| is_shell_warning_title(&title));
    if (title_came_only_from_terminal
        && (is_terminal_auto_working_directory_title(&session) || title_is_console_default))
        || title_is_auto_shell_warning
    {
        let default_title = if session.get("kind").and_then(Value::as_str) == Some("agent") {
            let project = repository.get_project_without_session_history(&lifecycle.project_id)?;
            project_agent_session_default_title(project.as_ref().unwrap_or(&Value::Null), &session)
        } else {
            DEFAULT_TERMINAL_SESSION_TITLE.to_string()
        };
        runtime_settings.insert("titleSource".to_string(), json!("placeholder"));
        let mut update = lifecycle_update(lifecycle);
        update.insert(
            "runtimeSettings".to_string(),
            Value::Object(runtime_settings),
        );
        update.insert("title".to_string(), json!(default_title));
        session = repository.update_session(&update)?;
        changed = true;
    }

    Ok((session, changed))
}

#[cfg(test)]
pub(crate) fn ingest_terminal_title_event(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    params: &Map<String, Value>,
) -> Result<TerminalTitleIngestOutput, DomainStateError> {
    ingest_terminal_title_event_with_home(repository, lifecycle, params, Path::new(""))
}

pub(crate) fn ingest_terminal_title_event_with_home(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    params: &Map<String, Value>,
    home_dir: &Path,
) -> Result<TerminalTitleIngestOutput, DomainStateError> {
    ingest_terminal_title_event_with_home_and_presence(
        repository, lifecycle, params, home_dir, None,
    )
}

pub(crate) fn ingest_terminal_title_event_with_home_and_presence(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
    params: &Map<String, Value>,
    home_dir: &Path,
    client_presence: Option<&crate::client_presence::ClientPresence>,
) -> Result<TerminalTitleIngestOutput, DomainStateError> {
    let current = require_session(repository, lifecycle)?;
    /*
    CDXC:AgentBox 2026-10-01 WHY:
    A box session's terminal title comes through the box's tmux and agentbox's attach wrapper: the box name, or Codex's raw `<spinner> <conversation id> <spinner>` (observed live 2026-10-01 as the session title). It names no conversation on this computer, carries no status a box session can use, and a local Codex session only shows its thread name because the local session index replaces that title. The box poller (agentbox/activity.rs) owns a box session's activity and title instead, so a title event changes nothing here.
    */
    if crate::agentbox::is_agentbox_session(&current) {
        let activity = crate::session_status::normalize_agent_activity_value(
            object_field(&current, "runtimeSettings").get("agentActivity"),
            "idle",
        );
        let previous_activity = activity
            .get("activity")
            .and_then(Value::as_str)
            .unwrap_or("idle")
            .to_string();
        return Ok(TerminalTitleIngestOutput {
            result: json!({
                "agentSessionId": Value::Null,
                "activity": activity,
                "changed": false,
                "enteredAttention": false,
                "previousActivity": previous_activity,
                "projection": project_session_title_projection(&current),
                "reason": "agentbox-session-title-from-box",
                "session": current,
                "visibleTitle": Value::Null,
            }),
            schedule_presentation_delta: false,
        });
    }
    let (current, repaired_working_directory_title) =
        repair_session_working_directory_title(repository, lifecycle, current)?;
    let raw_title = read_text(params, "rawTitle");
    let visible_title = raw_title.as_deref().and_then(get_visible_terminal_title);
    let title_detected_agent = raw_title
        .as_deref()
        .and_then(get_terminal_title_detected_agent_name);
    let mut runtime_settings = object_field(&current, "runtimeSettings");
    let decision_agent_name = read_text(params, "agentName")
        .or_else(|| read_text_from_map(&runtime_settings, "agentName"))
        .or_else(|| read_text_value(&current, "agentId"));
    let visible_title = if normalize_agent_id(decision_agent_name.as_deref()).as_deref()
        == Some("codex")
    {
        visible_title.and_then(|title| {
            strip_codex_project_title_suffix(&title, read_text_value(&current, "cwd").as_deref())
        })
    } else {
        visible_title
    };
    let promotion_agent_name = read_text(params, "agentName").or(title_detected_agent.clone());
    let captured_agent_session_id = raw_title
        .as_deref()
        .and_then(get_codex_session_id_from_title)
        .filter(|_| normalize_agent_id(decision_agent_name.as_deref()).as_deref() == Some("codex"))
        .filter(|session_id| {
            read_text_from_map(&runtime_settings, "agentSessionId").as_deref()
                != Some(session_id.as_str())
        });
    /*
    CDXC:SessionIdentity 2026-06-21-18:25:
    Terminal-title agent/session-id observations must flow through the shared identity reducer, matching TypeScript gxserver. This keeps launch-agent mismatch protection and Codex thread conflict rules identical while still allowing zmx title streams to promote recognized CLI rows for every client.

    CDXC:SessionIdentity 2026-06-22-07:42:
    TypeScript returns the terminal-title reducer's decision reason for `/api/ingestTerminalTitleEvent`; the follow-up identity reducer only mutates the session and changed flag unless metadata reconciliation later wins. Preserve reasons such as `captured-agent-session-id` even when identity promotion reports `current-title-already-trusted`.

    CDXC:SessionTitles 2026-06-22-07:59:
    Match TypeScript terminal-title ingestion gates exactly: session kind, visible-title normalization, ellipsized rejection, protected trusted titles, zmx/agent-title trust, and previous title-source reasons all belong in server before status or identity promotion runs.
    */
    if let Some(agent_session_id) = captured_agent_session_id.clone() {
        runtime_settings.insert("agentSessionId".to_string(), json!(agent_session_id));
        // CDXC:SessionIdentity 2026-11-11 WHY: the title names the conversation Codex moved to (`/new`, a resume) before that rollout exists, so the stored rollout of the one it left must go with the old id; kept, the chat and the observers read a conversation that no longer gets turns beside the new id (seen live on 0.167 without the hook). The live scan fills the new path once Codex writes it.
        let stored_path_names_another = read_text_from_map(&runtime_settings, "agentSessionPath")
            .is_some_and(|path| {
                crate::zmx::codex_session_id_from_transcript_path(Path::new(&path)).as_deref()
                    != Some(agent_session_id.as_str())
            });
        if stored_path_names_another {
            runtime_settings.remove("agentSessionPath");
        }
    }
    let mut decision_changed =
        captured_agent_session_id.is_some() || repaired_working_directory_title;
    let mut reason = terminal_title_skip_reason(
        &current,
        visible_title.as_deref(),
        captured_agent_session_id.as_deref(),
    );
    // CDXC:Coordinators 2026-10-05 SEE-ALSO: keeps_its_given_title in server/src/coordinators/title.rs (the user's no-auto-rename decisions for coordinators and their threads).
    if reason.is_none()
        && crate::coordinators::keeps_its_given_title(repository.connection(), &current)
    {
        reason = Some("keeps-its-given-title".to_string());
    }
    let mut update = lifecycle_update(lifecycle);
    let is_terminal_session = current.get("kind").and_then(Value::as_str) == Some("terminal");
    let title_came_only_from_terminal = is_terminal_session
        && read_text_from_map(&runtime_settings, "titleSource").as_deref() == Some("terminal-auto")
        && read_text_from_map(&runtime_settings, "titleMetadataSource").is_none();
    if title_came_only_from_terminal
        && reason.as_deref().is_some_and(|r| {
            matches!(
                r,
                "terminal-title-not-visible" | "terminal-title-is-working-directory"
            )
        })
        && is_terminal_prompt_or_directory_title(&current, raw_title.as_deref())
    {
        let default_title = DEFAULT_TERMINAL_SESSION_TITLE.to_string();
        if read_text_value(&current, "title").as_deref() != Some(&default_title) {
            runtime_settings.insert("titleSource".to_string(), json!("placeholder"));
            update.insert("title".to_string(), json!(default_title));
            decision_changed = true;
            reason = Some("terminal-title-returned-to-prompt".to_string());
        }
    }
    if reason.is_none() {
        if let Some(title) = visible_title.clone() {
            let previous_title_source = session_title_source(&current, &runtime_settings);
            let sync_reason = terminal_title_sync_reason(
                &current,
                title.as_str(),
                decision_agent_name.as_deref(),
                read_text(params, "previousTerminalTitle").as_deref(),
                read_text(params, "sessionPersistenceProvider").as_deref(),
            );
            if let Some(sync_reason) = sync_reason {
                reason = Some(format!("{sync_reason}-from-{previous_title_source}"));
                runtime_settings.insert("titleSource".to_string(), json!("terminal-auto"));
                decision_changed = true;
            } else {
                reason = Some("terminal-title-not-trusted".to_string());
            }
        }
    }
    if reason.as_deref().is_some_and(|value| {
        value.starts_with("valid-agent-terminal-title-from-")
            || value.starts_with("zmx-terminal-title-from-")
    }) {
        if let Some(title) = visible_title.clone() {
            update.insert("title".to_string(), json!(title));
        }
    }
    let should_update_title_decision = decision_changed;
    let mut session = if should_update_title_decision {
        update.insert(
            "runtimeSettings".to_string(),
            Value::Object(runtime_settings),
        );
        repository.update_session(&update)?
    } else {
        current
    };
    let mut changed = decision_changed;
    let decision_changed_for_metadata = changed;
    if captured_agent_session_id.is_some() || title_detected_agent.is_some() {
        let mut identity_params = Map::new();
        insert_optional_string(&mut identity_params, "agentName", promotion_agent_name);
        insert_optional_string(
            &mut identity_params,
            "agentSessionId",
            captured_agent_session_id.clone(),
        );
        let (identity_result, identity_session) = apply_session_state_update(
            repository,
            lifecycle,
            &identity_params,
            SessionIdentityUpdateSource::TerminalTitle,
        )?;
        if identity_result
            .get("changed")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            changed = true;
        }
        session = identity_session;
    }
    let mut activity_params = params.clone();
    if let Some(raw_title) = raw_title.clone() {
        activity_params.insert("title".to_string(), json!(raw_title));
    }
    insert_optional_string(
        &mut activity_params,
        "agentName",
        read_text(params, "agentName").or(title_detected_agent.clone()),
    );
    insert_optional_string(
        &mut activity_params,
        "settledTitle",
        read_agent_metadata_settled_title(&session),
    );
    let mut activity_update = compute_activity_update(&session, &activity_params, Some("title"));
    // Title observation must not erase a pending Session Chat card (a session
    // sitting on an AskUserQuestion produces no output, so title ticks keep
    // firing while the question waits).
    carry_session_chat_prompt(&session, &mut activity_update.activity);
    // A coordinator's turn that ends while its workers run is stored as seen
    // (CDXC:Notifications 2026-11-14 in coordinators/quiet_turn_end.rs).
    // The end of the turn Ghostex's own idle compaction started changes nothing the user sees
    // (CDXC:Notifications 2026-11-30 in agents/idle_compaction.rs).
    let compaction_turn_end =
        super::idle_compaction::quiet_compaction_turn_end(&session, &mut activity_update);
    let recovered = !compaction_turn_end
        && crate::accounts::api_errors::turn_recovers_failure(&session, &activity_update);
    let quiet_turn_end = !compaction_turn_end
        && crate::coordinators::quiet_turn_end(repository, &session, &mut activity_update);
    let quiet_answer = quiet_turn_end
        .then(|| crate::coordinators::answers_user(repository, &session))
        .flatten();
    if !compaction_turn_end && !quiet_turn_end {
        quiet_viewed_turn_end(&session, &mut activity_update, client_presence);
    }
    crate::coordinators::keep_answer_unread(&session, &mut activity_update, client_presence);
    let should_update_activity = should_persist_activity_update(&session, &activity_update);
    if should_update_activity {
        let mut runtime_settings = object_field(&session, "runtimeSettings");
        if recovered {
            crate::accounts::api_errors::clear_recovered_failure(&mut runtime_settings);
        }
        crate::coordinators::follow_unread_answer(&mut runtime_settings, &activity_update);
        runtime_settings.insert(
            "agentActivity".to_string(),
            activity_update.activity.clone(),
        );
        if compaction_turn_end {
            super::idle_compaction::forget_compaction_turn(&mut runtime_settings);
        }
        promote_draft_on_first_activity(
            &session,
            &mut runtime_settings,
            activity_update.last_active_at.as_deref(),
        );
        let mut activity_db_update = lifecycle_update(lifecycle);
        if let Some(last_active_at) = activity_update.last_active_at.clone() {
            activity_db_update.insert("lastActiveAt".to_string(), json!(last_active_at));
        }
        activity_db_update.insert(
            "runtimeSettings".to_string(),
            Value::Object(runtime_settings),
        );
        session = repository.update_session(&activity_db_update)?;
    }
    /*
    CDXC:SessionTitles 2026-08-04:
    zmx terminal-title observation is the cross-platform notification source
    for Agent CLI `/rename`. WSL Codex may replace the renamed title almost
    immediately with a generic repository/spinner title, which is correctly
    rejected as display text above. That rejection must not suppress the
    canonical Codex metadata reconciliation: every settled zmx title event is
    still evidence that the CLI title state may have changed.
    */
    let should_check_metadata = decision_changed_for_metadata
        || changed
        || read_text(params, "sessionPersistenceProvider").as_deref() == Some("zmx");
    let reconciled = if should_check_metadata {
        Some(reconcile_agent_metadata_title(
            repository, lifecycle, home_dir, "pending",
        )?)
    } else {
        None
    };
    let reconciled_changed = reconciled.as_ref().is_some_and(|result| result.changed);
    let reconciled_reason = reconciled.as_ref().map(|result| result.reason.clone());
    if let Some(reconciled_session) = reconciled.and_then(|result| result.session) {
        session = reconciled_session;
    }
    let response_reason = if reconciled_changed {
        reconciled_reason.unwrap_or_else(|| "metadata-title-applied".to_string())
    } else {
        reason.unwrap_or_else(|| "terminal-title-not-visible".to_string())
    };
    let response_changed = changed || reconciled_changed;
    let mut result = json!({
        "agentSessionId": captured_agent_session_id,
        "activity": activity_update.activity,
        "changed": response_changed,
        "enteredAttention": activity_update.entered_attention,
        "previousActivity": activity_update.previous_activity,
        "projection": project_session_title_projection(&session),
        "reason": response_reason,
        "session": session,
        "visibleTitle": visible_title,
    });
    if quiet_turn_end {
        result["quietTurnEnd"] = json!(true);
        result["quietAnswer"] = json!(quiet_answer);
    }
    let result_activity = result
        .get("activity")
        .and_then(Value::as_object)
        .and_then(|activity| activity.get("activity"))
        .and_then(Value::as_str)
        .unwrap_or("idle");
    let schedule_presentation_delta =
        response_changed || activity_update.previous_activity != result_activity;
    Ok(TerminalTitleIngestOutput {
        result,
        schedule_presentation_delta,
    })
}

/// CDXC:SessionFork 2026-09-25 WHY:
/// A resumed fork's CLI puts the parent's name in its terminal title seconds after launch, often before its composer is ready. Taking it replaced the provisional `Fork:` name, which cancels the initial rename, and a Claude fork writes its own transcript only when that rename (or the first prompt) lands, so every chat client showed the fork empty while its terminal showed the history. Only the inherited name is refused; any other title is the fork's own and still applies.
pub(crate) fn terminal_title_skip_reason(
    session: &Value,
    visible_title: Option<&str>,
    captured_agent_session_id: Option<&str>,
) -> Option<String> {
    if !matches!(
        session.get("kind").and_then(Value::as_str),
        Some("terminal" | "agent")
    ) {
        return Some("invalid-session-kind".to_string());
    }
    let Some(visible_title) = visible_title else {
        return Some(
            if captured_agent_session_id.is_some() {
                "captured-agent-session-id"
            } else {
                "terminal-title-not-visible"
            }
            .to_string(),
        );
    };
    if is_session_working_directory_title(session, visible_title) {
        return Some("terminal-title-is-working-directory".to_string());
    }
    if is_ellipsized_terminal_window_title(visible_title) {
        return Some("terminal-title-already-ellipsized".to_string());
    }
    if session
        .get("title")
        .and_then(Value::as_str)
        .is_some_and(|title| title.trim() == visible_title)
    {
        return Some(
            if captured_agent_session_id.is_some() {
                "captured-agent-session-id"
            } else {
                "already-synced"
            }
            .to_string(),
        );
    }
    if provisional_fork_title(session)
        .as_deref()
        .and_then(|title| title.strip_prefix("Fork: "))
        .is_some_and(|inherited| titles_match(inherited, visible_title))
    {
        return Some("fork-provisional-title-preserved".to_string());
    }
    None
}

pub(crate) fn terminal_title_sync_reason(
    session: &Value,
    visible_title: &str,
    agent_name: Option<&str>,
    previous_terminal_title: Option<&str>,
    session_persistence_provider: Option<&str>,
) -> Option<&'static str> {
    if is_valid_agent_terminal_title(visible_title, agent_name) {
        return Some("valid-agent-terminal-title");
    }
    let provider = session_persistence_provider.unwrap_or("zmx");
    if provider != "off" && !is_rejected_resume_title(visible_title) {
        return Some("zmx-terminal-title");
    }
    let previous_visible = previous_terminal_title.and_then(get_visible_terminal_title);
    if previous_visible.as_deref().is_some_and(|previous| {
        session
            .get("title")
            .and_then(Value::as_str)
            .is_some_and(|title| title.trim() == previous)
    }) {
        return None;
    }
    None
}

pub(crate) fn session_title_source(
    session: &Value,
    runtime_settings: &Map<String, Value>,
) -> String {
    normalize_title_source(
        read_text_from_map(runtime_settings, "titleSource")
            .or_else(|| read_text_from_map(runtime_settings, "restoreTitleSource"))
            .as_deref(),
        session
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    )
}

pub(crate) fn read_agent_metadata_settled_title(session: &Value) -> Option<String> {
    let runtime_settings = object_field(session, "runtimeSettings");
    if read_text_from_map(&runtime_settings, "titleMetadataSource").as_deref()
        != Some("agent-metadata")
    {
        return None;
    }
    let title = read_text_value(session, "title")?;
    get_visible_terminal_title(&title).map(|value| value.trim().to_string())
}

pub(crate) fn is_ellipsized_terminal_window_title(title: &str) -> bool {
    let trimmed = title.trim();
    trimmed.ends_with('\u{2026}') || trimmed.ends_with("...")
}

pub(crate) fn is_valid_agent_terminal_title(title: &str, agent_name: Option<&str>) -> bool {
    supports_terminal_title_session_sync(agent_name)
        && title.trim().chars().count() > 1
        && title.chars().any(|ch| ch.is_alphanumeric())
        && get_visible_terminal_title(title).is_some()
        && !is_rejected_resume_title(title)
}

pub(crate) fn supports_terminal_title_session_sync(agent_name: Option<&str>) -> bool {
    let Some(normalized) = agent_name.map(|value| value.trim().to_ascii_lowercase()) else {
        return false;
    };
    matches!(
        normalized.as_str(),
        "antigravity"
            | "claude"
            | "codex"
            | "copilot"
            | "cursor"
            | "hermes-agent"
            | "opencode"
            | "pi"
            | "qoder"
            | "rovodev"
            | "claude code"
            | "codex cli"
            | "agy"
            | "antigravity cli"
            | "cursor agent"
            | "cursor cli"
            | "cursor-agent"
            | "github copilot"
            | "hermes"
            | "hermes agent"
            | "open code"
            | "qodercli"
            | "rovo"
            | "rovo dev"
            | "\u{03c0}"
    )
}
