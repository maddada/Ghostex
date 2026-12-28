//! The Claude logins helper: getting a service onto each saved Claude login, from Settings >
//! Connectors (Map and Services). Two ways, both offered where a login is missing a service:
//! claude.ai's connector page in the login's own Browser profile, one login after another, each
//! checked before the next (`check.rs`, the desktop opens the pages); or, for a service with its own
//! MCP server, Ghostex adds that server to the login and a pop-up Claude chat on the login walks the
//! user through signing in (`add_server.rs`).
//!
//! CDXC:Connectors 2026-12-11 DECISION:
//! User (Connectors Hub, Q1100, "both A and B"): guided browser steps that open claude.ai's connector page (https://claude.ai/customize/connectors) in each Claude login's own browser profile, one after another, and check that each one landed; and a pop-up Claude chat that runs `/mcp` for servers Ghostex adds to a login, walking the user through signing in. "Landed" means the login's claude.ai connectors as the map reads them now include the service, so a check runs the login's Claude headless (`initialize` and `mcp_status`, no model call) and keeps the claude.ai connectors it lists (`seen.rs`), which the map and decision 7 read alongside Claude's own `claudeAiMcpEverConnected`.
//!
//! CDXC:Connectors 2026-12-11 WHY:
//! Claude's `/mcp` signs a server in only on Claude's own terminal screen: in the stream-json mode a Native chat runs, `/mcp` prints one summary line ("6 MCP servers: 4 connected … Use `/mcp` in the terminal for details", tested with Claude Code 2.1.339). So the pop-up chat's first message asks Claude to run `claude mcp login <name>` (Claude's own sign-in for one server, which opens the browser) and to check the result, and names `/mcp` in Claude's terminal as the way when that command is missing.
//! SEE-ALSO: server/src/accounts/claude_connectors.rs (where the map reads a login's claude.ai connectors), apps/desktop/src/app/window/settings_modal/tabs/connectors/claude_steps.rs (the steps), apps/desktop/src/app/connectors_sign_in_chat.rs (the pop-up chat), server/src/connectors/reload/ (chats reload when a login's connectors change).

mod add_server;
mod check;
mod probe;
mod seen;

pub(crate) use add_server::add_server_to_claude_login;
pub(crate) use check::check_claude_login_connectors;
pub(crate) use seen::{connected_added_servers, seen_claude_ai_apps};

pub(crate) const CHECK_ENDPOINT: &str = "/api/checkClaudeLoginConnectors";
pub(crate) const ADD_SERVER_ENDPOINT: &str = "/api/addServerToClaudeLogin";

use serde_json::{Map, Value};

use crate::accounts::model::{Provider, SavedAccount};
use crate::domain::DomainStateError;
use crate::server::AppState;

/// The saved Claude login `accountId` names.
pub(super) fn claude_account(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<SavedAccount, DomainStateError> {
    if !crate::agent_data_access::sign_ins_allowed() {
        return Err(DomainStateError::bad_request(
            "Ghostex may not read agents' sign-ins (Settings > Agent Permissions), so it can't check Claude logins.",
        ));
    }
    let id = params
        .get("accountId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| DomainStateError::bad_request("Name the Claude login (accountId)."))?;
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(|error| {
        DomainStateError::corrupt_state(format!("SQLite gxserver state error: {error}"))
    })?;
    crate::accounts::store::read(&db)?
        .accounts
        .into_iter()
        .find(|account| account.id == id && account.provider == Provider::Claude)
        .ok_or_else(|| DomainStateError::not_found("That Claude login is no longer saved."))
}
