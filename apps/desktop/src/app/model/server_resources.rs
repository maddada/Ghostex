//! Client-side wire types and RPC helpers for `/api/readResources` and `/api/resourcesAction`
//! (`server/src/resources/`). Works identically for this computer and any connected remote
//! computer.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::app::helpers::{gpui_gxserver_rpc_result, gpui_remote_gxserver_rpc_result};
use crate::app::model::GpuiRemoteGxserverRequestTarget;

const RESOURCES_READ_TIMEOUT: Duration = Duration::from_secs(6);
const RESOURCES_ACTION_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServerProcessMember {
    pub(crate) pid: u32,
    pub(crate) start: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ServerResourceRowKind {
    Tmp,
    Build,
    App,
    Agent,
    Orphan,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServerMachineResourcesSummary {
    #[serde(default)]
    pub(crate) computer_name: String,
    #[serde(default)]
    pub(crate) total_ram_mb: f64,
    #[serde(default)]
    pub(crate) used_ram_mb: f64,
    #[serde(default)]
    pub(crate) available_ram_mb: f64,
    #[serde(default)]
    pub(crate) apps_and_agents_mb: f64,
    #[serde(default)]
    pub(crate) swap_used_mb: f64,
    #[serde(default)]
    pub(crate) swap_total_mb: f64,
    #[serde(default)]
    pub(crate) tmpfs_is_ram: bool,
    #[serde(default)]
    pub(crate) tmpfs_mb: f64,
    #[allow(dead_code)]
    #[serde(default)]
    pub(crate) tmpfs_safe_mb: f64,
    #[serde(default)]
    pub(crate) pressure: String,
    #[serde(default)]
    pub(crate) memory_tight: bool,
    #[serde(default)]
    pub(crate) total_cpu: f64,
    #[serde(default)]
    pub(crate) idle_sleep_count: usize,
    #[serde(default)]
    pub(crate) idle_sleep_mb: f64,
    #[serde(default)]
    pub(crate) memory_metric: String,
    #[serde(default)]
    pub(crate) sampled_at: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServerResourceChild {
    #[serde(default)]
    pub(crate) label: String,
    #[serde(default)]
    pub(crate) subtitle: Option<String>,
    #[serde(default)]
    pub(crate) pid: Option<u32>,
    #[serde(default)]
    pub(crate) cpu: Option<f64>,
    #[serde(default)]
    pub(crate) memory_mb: f64,
    #[allow(dead_code)]
    #[serde(default)]
    pub(crate) swap_mb: Option<f64>,
    #[allow(dead_code)]
    #[serde(default)]
    pub(crate) safe_to_clean: Option<bool>,
    /// An agent row's connector, counted in the snapshot's `connectors` as well.
    #[serde(default)]
    pub(crate) connector: bool,
    /// The chat a connector's copies belong to.
    #[serde(default)]
    pub(crate) owner_project_id: Option<String>,
    #[serde(default)]
    pub(crate) owner_session_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServerResourceRow {
    #[serde(default)]
    pub(crate) id: String,
    pub(crate) kind: ServerResourceRowKind,
    #[serde(default)]
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) subtitle: String,
    #[serde(default)]
    pub(crate) icon: String,
    #[serde(default)]
    pub(crate) agent_id: Option<String>,
    #[serde(default)]
    pub(crate) project_id: Option<String>,
    #[serde(default)]
    pub(crate) project_title: Option<String>,
    #[serde(default)]
    pub(crate) session_id: Option<String>,
    #[serde(default)]
    pub(crate) owner_project_id: Option<String>,
    #[serde(default)]
    pub(crate) owner_session_id: Option<String>,
    #[serde(default)]
    pub(crate) owner_title: Option<String>,
    #[serde(default)]
    pub(crate) cpu: Option<f64>,
    #[serde(default)]
    pub(crate) memory_mb: f64,
    #[allow(dead_code)]
    #[serde(default)]
    pub(crate) swap_mb: f64,
    #[allow(dead_code)]
    #[serde(default)]
    pub(crate) pids: Vec<u32>,
    #[serde(default)]
    pub(crate) members: Vec<ServerProcessMember>,
    #[serde(default)]
    pub(crate) children: Vec<ServerResourceChild>,
    #[serde(default)]
    pub(crate) idle: bool,
    #[serde(default)]
    pub(crate) native_chat: bool,
    #[serde(default)]
    pub(crate) has_active_build: bool,
    #[serde(default)]
    pub(crate) bloated: bool,
    #[serde(default)]
    pub(crate) can_focus: bool,
    #[serde(default)]
    pub(crate) can_stop_build: bool,
    #[serde(default)]
    pub(crate) can_restart_agent: bool,
    #[serde(default)]
    pub(crate) can_sleep: bool,
    #[serde(default)]
    pub(crate) can_close: bool,
    #[serde(default)]
    pub(crate) can_clean_tmp: bool,
    #[serde(default)]
    pub(crate) can_open_tmp: bool,
    #[serde(default)]
    pub(crate) stop_tooltip: Option<String>,
    #[serde(default)]
    pub(crate) restart_tooltip: Option<String>,
    #[serde(default)]
    pub(crate) clean_tooltip: Option<String>,
    /// An agent row's connectors, part of `memory_mb`; they have rows of their own.
    #[serde(default)]
    pub(crate) connectors_mb: f64,
}

impl ServerResourceRow {
    /// The row's memory without its connectors, so no process is counted twice.
    pub(crate) fn shown_memory_mb(&self) -> f64 {
        (self.memory_mb - self.connectors_mb).max(0.0)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServerResourcesSnapshot {
    #[serde(default)]
    pub(crate) machine: ServerMachineResourcesSummary,
    #[serde(default)]
    pub(crate) rows: Vec<ServerResourceRow>,
    /// One row per connector, its children the chats that use it. Empty from an older Ghostex.
    #[serde(default)]
    pub(crate) connectors: Vec<ServerResourceRow>,
}

static LAST_SNAPSHOTS: LazyLock<Mutex<HashMap<String, ServerResourcesSnapshot>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn cached_server_resources_snapshot(
    machine_id: &str,
) -> Option<ServerResourcesSnapshot> {
    LAST_SNAPSHOTS
        .lock()
        .ok()
        .and_then(|cache| cache.get(machine_id).cloned())
}

pub(crate) fn store_server_resources_snapshot(
    machine_id: &str,
    snapshot: &ServerResourcesSnapshot,
) {
    if let Ok(mut cache) = LAST_SNAPSHOTS.lock() {
        cache.insert(machine_id.to_string(), snapshot.clone());
    }
}

/// Blocking call to `/api/readResources` on `target` (`None` = local gxserver); run on background executor.
pub(crate) fn fetch_server_resources_snapshot(
    target: &Option<GpuiRemoteGxserverRequestTarget>,
    fresh: bool,
) -> Result<ServerResourcesSnapshot, String> {
    let params = json!({ "fresh": fresh });
    let raw = match target {
        None => gpui_gxserver_rpc_result("/api/readResources", &params, RESOURCES_READ_TIMEOUT),
        Some(remote) => gpui_remote_gxserver_rpc_result(
            remote,
            "/api/readResources",
            &params,
            RESOURCES_READ_TIMEOUT,
        ),
    }?;
    serde_json::from_value::<ServerResourcesSnapshot>(raw)
        .map_err(|err| format!("Couldn't parse resources snapshot: {err}"))
}

/// Blocking call to `/api/resourcesAction` on `target` (`None` = local gxserver).
pub(crate) fn run_server_resources_action(
    target: &Option<GpuiRemoteGxserverRequestTarget>,
    payload: &Value,
) -> Result<Value, String> {
    match target {
        None => gpui_gxserver_rpc_result("/api/resourcesAction", payload, RESOURCES_ACTION_TIMEOUT),
        Some(remote) => gpui_remote_gxserver_rpc_result(
            remote,
            "/api/resourcesAction",
            payload,
            RESOURCES_ACTION_TIMEOUT,
        ),
    }
}

/// Blocking call to `/api/dismissComputerLoad` with optional `snoozeMinutes`.
pub(crate) fn snooze_computer_load_memory(
    target: &Option<GpuiRemoteGxserverRequestTarget>,
    minutes: u64,
) -> Result<Value, String> {
    let params = json!({ "snoozeMinutes": minutes });
    match target {
        None => {
            gpui_gxserver_rpc_result("/api/dismissComputerLoad", &params, RESOURCES_READ_TIMEOUT)
        }
        Some(remote) => gpui_remote_gxserver_rpc_result(
            remote,
            "/api/dismissComputerLoad",
            &params,
            RESOURCES_READ_TIMEOUT,
        ),
    }
}
