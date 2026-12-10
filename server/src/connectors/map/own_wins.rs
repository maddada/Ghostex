//! Which services a session's own Claude login already has as claude.ai connectors, so the hub
//! leaves them out of that session's `ghostex-connectors` tools.
//!
//! CDXC:Connectors 2026-12-11 DECISION:
//! User (Connectors Hub, Q1102 A, "the account's own wins"): when a Claude login already has a claude.ai connector for a service the hub also has, the hub leaves that service out for that login; other agents still get the hub's. So a Claude session's Composio calls and Executor calls for that app are refused with a pointer to the login's own `claude.ai <App>` tools, its tool descriptions say which apps are left out, and Settings > Connectors > Map shows the cell as the login's own. Nothing is turned off in Claude, and Codex and other logins keep the hub's copy.
//! SEE-ALSO: server/src/connectors/agent/calls.rs (the refusals), server/src/connectors/agent/api.rs (the descriptions), server/src/connectors/map/build.rs (the map's cells), server/src/accounts/claude_connectors.rs (where the login's connectors are read).

use std::path::Path;

use rusqlite::Connection;
use serde_json::Value;

use crate::accounts::model::Provider;

use super::services::service_key;

/// The claude.ai connectors of the login a Claude session runs on, as service keys; empty for
/// every other agent, and while Ghostex may not read agents' sign-ins.
pub(crate) fn session_own_services(db: &Connection, home: &Path, session: &Value) -> Vec<String> {
    if !crate::agent_data_access::sign_ins_allowed() {
        return Vec::new();
    }
    if crate::accounts::reset_used::session_provider(session) != Some(Provider::Claude) {
        return Vec::new();
    }
    let registry = crate::accounts::store::read(db).unwrap_or_default();
    let account = crate::accounts::session_identity::display_account_id(
        &registry,
        Provider::Claude,
        session,
        home,
    )
    .and_then(|id| registry.accounts.iter().find(|account| account.id == id));
    let apps = match account {
        Some(account) => {
            crate::accounts::claude_connectors::read_account_claude_ai_connectors(
                home,
                &account.selector,
                &account.identity,
            )
            .apps
        }
        None => {
            let file =
                match crate::accounts::session_identity::session_home(session, Provider::Claude) {
                    Some(folder) => folder.join(".claude.json"),
                    None => ghostex_paths::agent_homes::claude_json_path(home),
                };
            crate::accounts::claude_connectors::read_file_claude_ai_connectors(&file)
        }
    };
    let mut services: Vec<String> = apps.iter().map(|app| service_key(app)).collect();
    services.sort();
    services.dedup();
    services
}

/// The app a call reaches is one this login has on claude.ai: what the agent is told instead.
pub(crate) fn left_out_message(service: &str) -> String {
    let name = super::services::service_name(service, "");
    format!(
        "This Claude login has its own claude.ai {name} connector, so Ghostex leaves {name} out of its tools here. Use the login's own claude.ai {name} tools (mcp__claude_ai_{}__…) instead.",
        name.replace(' ', "_")
    )
}

/// The note added to the hub's tool descriptions for a login that has some apps on claude.ai.
pub(crate) fn description_note(services: &[String]) -> Option<String> {
    if services.is_empty() {
        return None;
    }
    let names: Vec<String> = services
        .iter()
        .map(|service| super::services::service_name(service, ""))
        .collect();
    Some(format!(
        "This Claude login has its own claude.ai connectors for {}; Ghostex leaves those apps out here, so use the claude.ai tools for them.",
        names.join(", ")
    ))
}
