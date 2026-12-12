//! Compatibility for saved Cursor settings, older clients and history.
//!
//! CDXC:AgentLauncher 2026-12-03 DECISION:
//! The user, on the "Cursor CLI: drop it now that Grok Build took it over?" page: Cursor's terminal
//! agent is now part of Grok Build (grok.com/news/cursor-is-now-grok-build, 30 Nov 2026), so
//! Ghostex stops offering it. Q5981 B: hide it now and remove it in the next release. Q5982: open
//! Cursor sessions keep running until they are closed, then stay in the sidebar as history and
//! are not reopened (like Gemini CLI, storage migration 0078). Q5983: a default agent set to
//! Cursor CLI becomes Grok Build when Grok Build is installed here, otherwise Claude Code, also
//! when settings sync brings "cursor" from an older computer. Q5986: Ghostex takes its own hooks and status line out of
//! `~/.cursor` (the person's own Cursor settings stay); old Cursor chats stay searchable and
//! exportable; the Cursor usage account and meter stay (a separate change reads that usage
//! from Grok Build).
//!
//! CDXC:AgentLauncher 2026-12-09 DECISION:
//! The user, asked on Q1009 whether to reword Cursor CLI's row in Settings > Agents ("Now part of Grok Build", Use Grok Build), picked "Remove the row": gxserver no longer lists Cursor CLI in the roster, for anyone, and the desktop drops a `retiredFor` row an older gxserver still sends. Supersedes Q5984 B (a note on that row) and the 2026-12-08 rule that showed it only to people who had started a Cursor chat; the one-time notice was already dropped (Q5984 A, "no need for it anymore"). Stored Cursor data stays as it is.
//! SEE-ALSO: server/src/storage/migrations/0078_drop_gemini_cli_agent.sql (the Gemini precedent).

/// Cursor CLI's agent id.
pub(crate) const CURSOR_AGENT_ID: &str = "cursor";
/// Grok Build's agent id, where Cursor CLI's users go.
pub(crate) const GROK_AGENT_ID: &str = "grok";

/// Whether `agent_id` is no longer offered for new chats.
pub(crate) fn retired_for_new_chats(agent_id: &str) -> bool {
    agent_id.trim().eq_ignore_ascii_case(CURSOR_AGENT_ID)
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
