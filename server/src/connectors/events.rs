//! `connectorsChanged`: tells clients a workspace's connectors changed (signed in or out, apps
//! connected, tools listed, the Executor CLI installed or signed in or out, a server connection
//! added, signed in or removed), so Settings refetches `/api/readConnectors`.

use std::sync::{Arc, Weak};

use serde_json::json;

use crate::constants::GXSERVER_PROTOCOL_VERSION;
use crate::server::AppState;

pub(crate) const CONNECTORS_CHANGED_EVENT_TYPE: &str = "connectorsChanged";

pub(crate) fn broadcast_connectors_changed(state: &AppState, workspace: &str) {
    super::bump_tools_revision();
    state.event_hub.broadcast(json!({
        "type": CONNECTORS_CHANGED_EVENT_TYPE,
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": state.metadata.server_id.clone(),
        "workspaceId": workspace,
    }));
}

/// Wires the Composio, CLI, server and Executor change listeners to the event and stops the Executor CLI's
/// MCP relay when gxserver shuts down, for this gxserver's lifetime.
pub(crate) fn start_connectors(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    let weak: Weak<AppState> = Arc::downgrade(&state);
    let listener: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |workspace: &str| {
        if let Some(state) = weak.upgrade() {
            broadcast_connectors_changed(&state, workspace);
        }
    });
    let weak: Weak<AppState> = Arc::downgrade(&state);
    let tell = listener.clone();
    // A sign-in ends on a thread of its own, outside the runtime.
    let runtime = tokio::runtime::Handle::current();
    let servers_listener: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |workspace: &str| {
        tell(workspace);
        if let Some(state) = weak.upgrade() {
            let _inside = runtime.enter();
            super::agent::finish_signed_in_rows(state, workspace.to_string());
        }
    });
    super::composio::set_changed_listener(listener.clone());
    super::cli::set_changed_listener(listener.clone());
    super::servers::set_changed_listener(servers_listener);
    super::executor::set_changed_listener(listener);
    super::remember_connectors_state(&state);
    super::start_main_computer_watch(state.clone());
    // Chats reload their connectors when their login's change, and reloads that were waiting
    // when gxserver stopped wait again (connectors/reload/).
    super::start_reload_watch(state.clone());
    super::resume_waiting_reloads(&state);
    tokio::spawn(async move {
        let _ = shutdown.recv().await;
        super::executor::stop_retries();
        super::list_retry::RETRIES.stop();
        let _ = tokio::task::spawn_blocking(super::executor::stop_relay).await;
    });
}
