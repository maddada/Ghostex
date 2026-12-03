//! Cursor CLI, no longer offered for new chats (release 1 of 2 of its removal).
//!
//! CDXC:AgentLauncher 2026-12-03 DECISION:
//! The user, on the "Cursor CLI: drop it now that Grok Build took it over?" page: Cursor's terminal
//! agent is now part of Grok Build (grok.com/news/cursor-is-now-grok-build, 30 Nov 2026), so
//! Ghostex stops offering it. Q5981 B: hide it now and remove it in the next release. Q5982: open
//! Cursor sessions keep running until they are closed, then stay in the sidebar as history and
//! are not reopened (like Gemini CLI, storage migration 0078). Q5983: a default agent set to
//! Cursor CLI becomes Grok Build when Grok Build is installed here, otherwise Claude Code, also
//! when settings sync brings "cursor" from an older computer. Q5984 A + B: a one-time notice and a
//! note on Cursor CLI's row in Settings > Agents, both only for someone who used Cursor CLI or had
//! it turned on with its CLI installed. Q5986: Ghostex takes its own hooks and status line out of
//! `~/.cursor` (the person's own Cursor settings stay); old Cursor chats stay searchable and
//! exportable; the Cursor usage account and meter stay (a separate change reads that usage
//! from Grok Build).
//! SEE-ALSO: server/src/storage/migrations/0078_drop_gemini_cli_agent.sql (the Gemini precedent).

use std::collections::HashMap;

use serde_json::Value;

/// Cursor CLI's agent id.
pub(crate) const CURSOR_AGENT_ID: &str = "cursor";
/// Grok Build's agent id, where Cursor CLI's users go.
pub(crate) const GROK_AGENT_ID: &str = "grok";

/// Whether `agent_id` is no longer offered for new chats.
pub(crate) fn retired_for_new_chats(agent_id: &str) -> bool {
    agent_id.trim() == CURSOR_AGENT_ID
}

/// Whether Grok Build's CLI is on this computer (the cached check the agent lists use).
pub(crate) fn grok_build_installed() -> bool {
    !super::cli_missing::launch_cli_missing_cached(
        GROK_AGENT_ID,
        None,
        &super::cli_missing::agent_probe_home(),
    )
}

/// The default agent that replaces a default set to Cursor CLI: Grok Build when it is installed
/// here, otherwise Claude Code.
pub(crate) fn replacement_default_agent_id() -> &'static str {
    if grok_build_installed() {
        GROK_AGENT_ID
    } else {
        super::DEFAULT_PROMPT_AGENT_ID
    }
}

/// Whether Cursor CLI's CLI is on this computer.
fn cursor_cli_installed() -> bool {
    !super::cli_missing::launch_cli_missing_cached(
        CURSOR_AGENT_ID,
        None,
        &super::cli_missing::agent_probe_home(),
    )
}

/// Whether this person gets the one-time notice and the Settings > Agents note: they used Cursor
/// CLI here, or had it turned on with its CLI installed.
pub(crate) fn cursor_notice_applies(
    projects: &[Value],
    last_used: &HashMap<String, String>,
) -> bool {
    last_used.contains_key(CURSOR_AGENT_ID)
        || (crate::sidebar_hud::cursor_agent_turned_on(projects) && cursor_cli_installed())
}

/// The metadata row that records the one-time notice was shown on this computer.
const NOTICE_SHOWN_KEY: &str = "cursorRetiredNoticeShown";

/// Whether the desktop app should show the one-time "Cursor CLI is now Grok Build" notice: it
/// applies to this person and was not shown yet.
pub(crate) fn notice_due(
    repository: &crate::domain::DomainRepository<'_>,
    db: &rusqlite::Connection,
) -> Result<bool, crate::domain::DomainStateError> {
    if super::settings::read_metadata_value(db, NOTICE_SHOWN_KEY)?.is_some() {
        return Ok(false);
    }
    let projects = repository.list_projects_without_session_history()?;
    let last_used = repository.agent_launcher_last_used()?;
    Ok(cursor_notice_applies(&projects, &last_used))
}

/// Records that the notice was shown, so it never comes back.
pub(crate) fn mark_notice_shown(
    db: &rusqlite::Connection,
) -> Result<(), crate::domain::DomainStateError> {
    db.execute(
        r#"
        INSERT INTO metadata (key, value, updatedAt)
        VALUES (?1, 'true', ?2)
        ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt
        "#,
        rusqlite::params![NOTICE_SHOWN_KEY, super::helpers::now_iso()],
    )
    .map_err(super::helpers::sql_error)?;
    Ok(())
}

/// What a new Cursor CLI session, or the reopening of a closed one, is refused with.
pub(crate) const NEW_SESSION_REFUSED: &str = "Cursor CLI is no longer offered for new chats, because Cursor's terminal agent is now part of Grok Build. Start the chat with Grok Build instead.";

/// Refuses a new session of agent family `family` when it is Cursor CLI.
pub(crate) fn refuse_new_session(
    family: Option<&str>,
) -> Result<(), crate::domain::DomainStateError> {
    if family.is_some_and(retired_for_new_chats) {
        return Err(crate::domain::DomainStateError::bad_request(
            NEW_SESSION_REFUSED,
        ));
    }
    Ok(())
}
