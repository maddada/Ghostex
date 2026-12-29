//! Shared wire and internal models for `/api/readResources` and `/api/resourcesAction`.
//!
//! CDXC:Resources 2026-12-17 DECISION:
//! User (W582, Q1778–Q1781, Q1787–Q1789): gxserver is the single source of truth for per-session,
//! build, app and `/tmp` memory across desktop, web, CLI, remote computers and the phone. Linux
//! measures resident PSS (shared memory counted once, SwapPss tracked separately), macOS keeps
//! `phys_footprint`, and Windows reads private working set (`PrivateUsage`). Heavy commands and
//! detached `ZMX_SESSION` builds are separated from their agent row so no process is counted twice
//! and every child list is sorted heaviest-first.
//! SEE-ALSO: apps/desktop/src/app/window/titlebar_panels/resources.rs, server/src/computer_load.rs,
//! apps/mobile/app/src/components/sessions/ComputerResourcesSheet.tsx.

use serde::{Deserialize, Serialize};

/// A process identity safe against PID reuse: `(pid, start)` must both still match before any
/// signal is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProcessMember {
    pub(crate) pid: u32,
    pub(crate) start: u64,
}

/// One sampled user process from the OS.
#[derive(Clone, Debug)]
pub(crate) struct SampledProcess {
    pub(crate) pid: u32,
    pub(crate) ppid: u32,
    pub(crate) start: u64,
    pub(crate) cpu: f64,
    /// Resident unique + proportional shared memory (PSS on Linux, phys_footprint on macOS,
    /// private working set on Windows).
    pub(crate) memory_bytes: u64,
    /// Swapped memory (SwapPss on Linux, 0 where not separately tracked).
    pub(crate) swap_bytes: u64,
    pub(crate) command: String,
    pub(crate) exe_name: String,
    /// `ZMX_SESSION` from `/proc/<pid>/environ` or `KERN_PROCARGS2` for `ppid == 1` detached trees
    /// and for the commands of a shared Codex.
    pub(crate) session_tag: Option<String>,
}

/// Whole-computer memory and swap totals.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SystemMemory {
    pub(crate) total_bytes: u64,
    pub(crate) available_bytes: u64,
    pub(crate) used_bytes: u64,
    pub(crate) swap_total_bytes: u64,
    pub(crate) swap_used_bytes: u64,
    /// Whether `/tmp` is mounted on RAM (`tmpfs`, Linux).
    pub(crate) tmpfs_is_ram: bool,
    pub(crate) tmpfs_used_bytes: u64,
    pub(crate) tmpfs_total_bytes: u64,
}

/// One categorized bucket inside a Linux RAM `/tmp` filesystem.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TmpfsBucket {
    pub(crate) label: String,
    pub(crate) bytes: u64,
    /// True only for stale/rebuildable Ghostex and package caches that Clean safe files may remove.
    pub(crate) safe: bool,
}

/// Snapshot of a Linux RAM `/tmp` mount.
#[derive(Clone, Debug, Default)]
pub(crate) struct TmpfsInfo {
    pub(crate) used_bytes: u64,
    #[allow(dead_code)]
    pub(crate) total_bytes: u64,
    pub(crate) safe_bytes: u64,
    pub(crate) buckets: Vec<TmpfsBucket>,
}

/// Result of cleaning safe `/tmp` files.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CleanTmpResult {
    pub(crate) freed_bytes: u64,
    pub(crate) removed_count: usize,
    pub(crate) removed_labels: Vec<String>,
}

/// Top-level machine summary carried in every `/api/readResources` snapshot.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MachineResourcesSummary {
    pub(crate) computer_name: String,
    pub(crate) total_ram_mb: f64,
    pub(crate) used_ram_mb: f64,
    pub(crate) available_ram_mb: f64,
    pub(crate) apps_and_agents_mb: f64,
    pub(crate) swap_used_mb: f64,
    pub(crate) swap_total_mb: f64,
    pub(crate) tmpfs_is_ram: bool,
    pub(crate) tmpfs_mb: f64,
    pub(crate) tmpfs_safe_mb: f64,
    pub(crate) pressure: String,
    pub(crate) memory_tight: bool,
    pub(crate) total_cpu: f64,
    pub(crate) idle_sleep_count: usize,
    pub(crate) idle_sleep_mb: f64,
    pub(crate) memory_metric: String,
    pub(crate) sampled_at: String,
}

/// One expanded child entry inside a Resource row (a process, grouped process bucket, or `/tmp` folder).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResourceChild {
    pub(crate) label: String,
    /// Optional muted suffix when not a single PID (e.g. `"6 processes"`, `"safe"`, `"in use"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) subtitle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cpu: Option<f64>,
    pub(crate) memory_mb: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) swap_mb: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) safe_to_clean: Option<bool>,
    /// Shown by the CONNECTORS rows too, so a client that has those leaves it out here.
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub(crate) connector: bool,
    /// The chat a connector row's child stands for.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub(crate) owner_project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub(crate) owner_session_id: Option<String>,
}

/// Kind of a Resources panel row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ResourceRowKind {
    Tmp,
    Build,
    App,
    Agent,
    Orphan,
}

/// One row in the canonical Resources snapshot.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResourceRow {
    pub(crate) id: String,
    pub(crate) kind: ResourceRowKind,
    pub(crate) title: String,
    pub(crate) subtitle: String,
    /// Icon key: `"folder"`, `"cpu"`, `"desktop"`, `"ghostex"`, or `"terminal"`.
    pub(crate) icon: String,
    /// Agent family id for colored logo tiles (`"claude"`, `"codex"`, `"antigravity"`, etc.).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) agent_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) project_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) owner_project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) owner_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) owner_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cpu: Option<f64>,
    pub(crate) memory_mb: f64,
    pub(crate) swap_mb: f64,
    /// The part of `memory_mb` the CONNECTORS rows show (connectors.rs).
    #[serde(default)]
    pub(crate) connectors_mb: f64,
    pub(crate) pids: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub(crate) members: Vec<ProcessMember>,
    pub(crate) children: Vec<ResourceChild>,
    pub(crate) idle: bool,
    pub(crate) native_chat: bool,
    pub(crate) has_active_build: bool,
    pub(crate) bloated: bool,
    pub(crate) can_focus: bool,
    pub(crate) can_stop_build: bool,
    pub(crate) can_restart_agent: bool,
    pub(crate) can_sleep: bool,
    pub(crate) can_close: bool,
    pub(crate) can_clean_tmp: bool,
    pub(crate) can_open_tmp: bool,
    /// Hover tooltip copy for actions, written once by gxserver so desktop & phone match.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stop_tooltip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) restart_tooltip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) clean_tooltip: Option<String>,
}

/// Audit-friendly process row kept for `ghostex resources --json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AuditProcess {
    pub(crate) pid: u32,
    pub(crate) ppid: u32,
    pub(crate) cpu: f64,
    pub(crate) memory_mb: f64,
    pub(crate) swap_mb: f64,
    pub(crate) name: String,
}

/// Complete canonical response of `/api/readResources`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResourcesSnapshot {
    pub(crate) machine: MachineResourcesSummary,
    pub(crate) rows: Vec<ResourceRow>,
    /// One row per connector; their processes are in the agent rows as well (connectors.rs).
    #[serde(default)]
    pub(crate) connectors: Vec<ResourceRow>,
    pub(crate) processes: Vec<AuditProcess>,
}

/// Compact summary attached optionally to `/api/readComputerLoad` for tooltips and phone cards.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ComputerLoadMemorySummary {
    pub(crate) used_mb: f64,
    pub(crate) total_mb: f64,
    pub(crate) swap_used_mb: f64,
    pub(crate) tmpfs_mb: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) top_item_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) top_item_mb: Option<f64>,
}

pub(crate) fn bytes_to_mb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

pub(crate) fn format_mb_compact(mb: f64) -> String {
    let mb = mb.max(0.0);
    if mb >= 1024.0 {
        let gb = (mb / 1024.0 * 10.0).round() / 10.0;
        if gb.fract() == 0.0 {
            format!("{gb:.0} GB")
        } else {
            format!("{gb:.1} GB")
        }
    } else {
        format!("{mb:.0} MB")
    }
}
