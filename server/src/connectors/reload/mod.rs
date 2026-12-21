//! Chats picking up connector changes. What a reload needs depends on where a connector comes
//! from: the Connectors Hub's own tools (`ghostex-connectors`) are a small fixed list that runs
//! each call against the workspace's current connections, and its helper tells the agent
//! `notifications/tools/list_changed` when its tools change (ghostex_cli/connectors_mcp.rs), so a
//! hub change needs nothing more than a bump of the tools revision. A Claude login's claude.ai
//! connectors and the MCP servers in an agent's own settings load only when the agent starts, so
//! those need the chat restarted on its own conversation, the way the Mode menu's
//! restart-when-idle does (session_chat_mode_restart.rs).
//!
//! CDXC:Connectors 2026-12-11 DECISION:
//! User (Connectors Hub, Q1104 A+B+C), with the note "show B (the card) only when not idle so user knows it's coming soon this change": idle chats reload their connectors quietly when their login's connectors change (watch.rs: a Claude chat whose login's claude.ai connectors, or the servers Ghostex added to it, changed); a busy chat shows a card saying the change arrives after its current reply and reloads right after it (wait.rs keeps `RELOAD_KEY` while it waits, gx-chat-core `extras/composer_cards.rs` draws the card only while the chat works); and Session details > Connectors has a Reload connectors button (api.rs), which reloads any agent's chat the same way.
//! SEE-ALSO: server/src/connectors/claude_logins/ (what changes a login's connectors), server/src/session_chat_queue.rs (`connectorsReload` on chat frames), packages/gx-chat-core/src/extras/session_details/document.rs (the button).

mod api;
mod wait;
mod watch;

pub(crate) use api::handle_reload_session_connectors_http;
pub(crate) use wait::resume_waiting_reloads;
pub(crate) use watch::start_reload_watch;

use serde_json::Value;

/// Runtime-settings key holding a waiting reload, a JSON string (`{"pending":true}`).
pub(crate) const RELOAD_KEY: &str = "sessionChatConnectorsReload";

fn pending_in(raw: Option<&str>) -> ghostex_gx_protocol::ConnectorsReload {
    let pending = raw
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .and_then(|value| value.get("pending").and_then(Value::as_bool))
        .unwrap_or(false);
    ghostex_gx_protocol::ConnectorsReload { pending }
}

/// A session's waiting reload, from its record.
pub(crate) fn connectors_reload_state(session: &Value) -> ghostex_gx_protocol::ConnectorsReload {
    pending_in(
        session
            .pointer(&format!("/runtimeSettings/{RELOAD_KEY}"))
            .and_then(Value::as_str),
    )
}

/// The `connectorsReload` a chat frame carries, read from the database.
pub(crate) fn read_connectors_reload(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> ghostex_gx_protocol::ConnectorsReload {
    let raw: Option<String> = db
        .query_row(
            "SELECT json_extract(runtimeSettingsJson, ?3) FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
            rusqlite::params![project_id, session_id, format!("$.{RELOAD_KEY}")],
            |row| row.get(0),
        )
        .ok()
        .flatten();
    pending_in(raw.as_deref())
}
