//! Reloads running Claude chats whose login's connectors changed: its claude.ai connectors (as the
//! map reads them, with the Claude logins helper's checks) or the servers Ghostex added to it that
//! are signed in. Looks every 20 seconds; reading a login's connectors is a file stat when nothing
//! changed (accounts/claude_connectors.rs memoizes by modification time).
//!
//! CDXC:Connectors 2026-12-11 WHY:
//! Claude writes a login's `claudeAiMcpEverConnected` when one of its chats connects a new claude.ai connector, so the chat that just started and wrote it already has the connector. A chat seen for less than two minutes therefore takes the new list without a reload; only chats that started before the change are reloaded.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::accounts::model::Provider;
use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

const EVERY: Duration = Duration::from_secs(20);
/// A chat seen for less than this loaded the connectors that are there now.
const JUST_STARTED: Duration = Duration::from_secs(120);

/// What a running chat's login holds, as one comparable line.
fn signature(
    db: &rusqlite::Connection,
    home: &std::path::Path,
    registry: &crate::accounts::model::Registry,
    session: &Value,
) -> Option<String> {
    if crate::accounts::reset_used::session_provider(session) != Some(Provider::Claude) {
        return None;
    }
    let mut parts = login_claude_ai_services(db, home, session);
    let identity = crate::accounts::session_identity::display_account_id(
        registry,
        Provider::Claude,
        session,
        home,
    )
    .and_then(|id| registry.accounts.iter().find(|account| account.id == id))
    .map(|account| account.identity.clone())
    .unwrap_or_default();
    let mut servers = super::super::connected_added_servers(&identity);
    servers.sort();
    parts.extend(servers.into_iter().map(|name| format!("server:{name}")));
    Some(parts.join(","))
}

/// The claude.ai connectors of the login a Claude session runs on, as service keys; empty for
/// every other agent, and while Ghostex may not read agents' sign-ins.
fn login_claude_ai_services(
    db: &rusqlite::Connection,
    home: &std::path::Path,
    session: &Value,
) -> Vec<String> {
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
    let mut services: Vec<String> = apps
        .iter()
        .map(|app| super::super::map::service_key(app))
        .collect();
    services.sort();
    services.dedup();
    services
}

/// The running Claude chats and their signatures. Blocking.
fn read_running(state: &AppState) -> Vec<((String, String), String)> {
    if !crate::agent_data_access::sign_ins_allowed()
        || !crate::connectors::connectors_enabled(&state.paths)
    {
        return Vec::new();
    }
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(sessions) = repository.list_sessions_with_lifecycle_state("running") else {
        return Vec::new();
    };
    let registry = crate::accounts::store::read(&db).unwrap_or_default();
    let home = state.paths.home_dir.clone();
    sessions
        .iter()
        .filter_map(|session| {
            let project_id = session["projectId"].as_str()?.to_string();
            let session_id = session["sessionId"].as_str()?.to_string();
            let signature = signature(&db, &home, &registry, session)?;
            Some(((project_id, session_id), signature))
        })
        .collect()
}

/// Watches for this gxserver's lifetime.
pub(crate) fn start_reload_watch(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut known: HashMap<(String, String), (String, Instant)> = HashMap::new();
        loop {
            tokio::select! {
                _ = tokio::time::sleep(EVERY) => {}
                _ = shutdown.recv() => return,
            }
            let reader = state.clone();
            let Ok(running) = tokio::task::spawn_blocking(move || read_running(&reader)).await
            else {
                continue;
            };
            let now = Instant::now();
            let mut next = HashMap::with_capacity(running.len());
            for (key, signature) in running {
                let entry = match known.remove(&key) {
                    Some((before, since)) if before != signature => {
                        if now.duration_since(since) >= JUST_STARTED {
                            super::wait::request(&state, &key.0, &key.1);
                        }
                        (signature, since)
                    }
                    Some(entry) => entry,
                    None => (signature, now),
                };
                next.insert(key, entry);
            }
            known = next;
        }
    });
}
