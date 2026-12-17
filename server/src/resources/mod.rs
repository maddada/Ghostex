//! Canonical Resources engine in gxserver: background-cached PSS/footprint/private-bytes snapshots,
//! Linux RAM `/tmp` inspection, session RAM lookups, and safe one-click actions.

mod actions;
pub(crate) mod model;
#[cfg(target_os = "linux")]
#[path = "platform_linux.rs"]
pub(crate) mod platform;
#[cfg(target_os = "macos")]
#[path = "platform_macos.rs"]
pub(crate) mod platform;
#[cfg(target_os = "windows")]
#[path = "platform_windows.rs"]
pub(crate) mod platform;
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub(crate) mod platform {
    use super::model::{CleanTmpResult, SampledProcess, SystemMemory, TmpfsInfo};
    pub(crate) fn memory_metric_name() -> &'static str {
        "rss"
    }
    pub(crate) fn read_tmpfs_stats() -> (bool, u64, u64) {
        (false, 0, 0)
    }
    pub(crate) fn read_system_memory() -> SystemMemory {
        SystemMemory::default()
    }
    pub(crate) fn sample_processes() -> Vec<SampledProcess> {
        Vec::new()
    }
    pub(crate) fn inspect_tmpfs(_processes: &[SampledProcess]) -> Option<TmpfsInfo> {
        None
    }
    pub(crate) fn clean_safe_tmpfs(
        _processes: &[SampledProcess],
    ) -> Result<CleanTmpResult, String> {
        Err("Not supported on this platform.".to_string())
    }
}
mod snapshot;

use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::domain::DomainStateError;
use crate::server::AppState;

pub(crate) use model::{
    bytes_to_mb, ComputerLoadMemorySummary, ResourceRowKind, ResourcesSnapshot,
};

/// Reuse a sampled snapshot for 8 seconds so repeated panel opens, remote polls, and CLI checks
/// answer immediately without re-walking `/proc/<pid>/smaps_rollup` back to back.
const SNAPSHOT_TTL: Duration = Duration::from_secs(8);
/// Reuse the `/tmp` directory walk slightly longer (15s) unless explicitly invalidated after Clean.
const TMPFS_TTL: Duration = Duration::from_secs(15);

struct CachedSnapshot {
    snapshot: ResourcesSnapshot,
    sampled_at: Instant,
}

struct CachedTmpfs {
    info: Option<model::TmpfsInfo>,
    sampled_at: Instant,
}

static SNAPSHOT_CACHE: LazyLock<Mutex<Option<CachedSnapshot>>> = LazyLock::new(|| Mutex::new(None));
static TMPFS_CACHE: LazyLock<Mutex<Option<CachedTmpfs>>> = LazyLock::new(|| Mutex::new(None));

pub(crate) fn invalidate_cache() {
    if let Ok(mut guard) = SNAPSHOT_CACHE.lock() {
        *guard = None;
    }
    if let Ok(mut guard) = TMPFS_CACHE.lock() {
        *guard = None;
    }
}

/// Reads the canonical Resources snapshot off the async runtime (never blocks Tokio workers).
pub(crate) async fn read_snapshot(state: &AppState, force_fresh: bool) -> ResourcesSnapshot {
    if !force_fresh {
        if let Ok(guard) = SNAPSHOT_CACHE.lock() {
            if let Some(cached) = guard.as_ref() {
                if cached.sampled_at.elapsed() < SNAPSHOT_TTL {
                    return cached.snapshot.clone();
                }
            }
        }
    }
    let state_clone = state.clone();
    let built =
        tokio::task::spawn_blocking(move || build_fresh_snapshot(&state_clone, force_fresh))
            .await
            .unwrap_or_default();
    if let Ok(mut guard) = SNAPSHOT_CACHE.lock() {
        *guard = Some(CachedSnapshot {
            snapshot: built.clone(),
            sampled_at: Instant::now(),
        });
    }
    built
}

fn build_fresh_snapshot(state: &AppState, force_fresh_tmp: bool) -> ResourcesSnapshot {
    let system = platform::read_system_memory();
    let processes = platform::sample_processes();
    let tmpfs = if system.tmpfs_is_ram {
        read_cached_tmpfs(&processes, force_fresh_tmp)
    } else {
        None
    };
    let pressure = crate::memory_guard::read_pressure_level();
    snapshot::build_snapshot(
        state,
        &processes,
        &system,
        tmpfs.as_ref(),
        pressure,
        platform::memory_metric_name(),
    )
}

fn read_cached_tmpfs(
    processes: &[model::SampledProcess],
    force_fresh: bool,
) -> Option<model::TmpfsInfo> {
    if !force_fresh {
        if let Ok(guard) = TMPFS_CACHE.lock() {
            if let Some(cached) = guard.as_ref() {
                if cached.sampled_at.elapsed() < TMPFS_TTL {
                    return cached.info.clone();
                }
            }
        }
    }
    let info = platform::inspect_tmpfs(processes);
    if let Ok(mut guard) = TMPFS_CACHE.lock() {
        *guard = Some(CachedTmpfs {
            info: info.clone(),
            sampled_at: Instant::now(),
        });
    }
    info
}

/// `/api/readResources` endpoint handler.
pub(crate) async fn read_endpoint_value(state: &AppState, params: &Map<String, Value>) -> Value {
    let fresh = params
        .get("fresh")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let snap = read_snapshot(state, fresh).await;
    serde_json::to_value(snap).unwrap_or(Value::Null)
}

/// `/api/resourcesAction` endpoint handler.
pub(crate) async fn action_endpoint_value(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    actions::handle_action(state, params).await
}

/// Lightweight memory summary for `/api/readComputerLoad`: reads fast system RAM/swap/tmpfs stats
/// (< 0.2 ms) plus the top row from the cached Resources snapshot if one is warm (never blocks
/// `/api/readComputerLoad` on a full `/proc/*/smaps_rollup` scan).
pub(crate) fn computer_load_memory_summary() -> Option<ComputerLoadMemorySummary> {
    let sys = platform::read_system_memory();
    if sys.total_bytes == 0 {
        return None;
    }
    let (top_item_label, top_item_mb) = SNAPSHOT_CACHE
        .lock()
        .ok()
        .and_then(|guard| {
            let cached = guard.as_ref()?;
            if cached.sampled_at.elapsed() > Duration::from_secs(120) {
                return None;
            }
            let top = cached
                .snapshot
                .rows
                .iter()
                .find(|row| row.kind != ResourceRowKind::App || row.id == "ghostex-app")
                .or_else(|| cached.snapshot.rows.first())?;
            Some((Some(top.title.clone()), Some(top.memory_mb)))
        })
        .unwrap_or((None, None));
    Some(ComputerLoadMemorySummary {
        used_mb: bytes_to_mb(sys.used_bytes),
        total_mb: bytes_to_mb(sys.total_bytes),
        swap_used_mb: bytes_to_mb(sys.swap_used_bytes),
        tmpfs_mb: if sys.tmpfs_is_ram {
            bytes_to_mb(sys.tmpfs_used_bytes)
        } else {
            0.0
        },
        top_item_label,
        top_item_mb,
    })
}

/// Fast Linux `/tmp` tmpfs stats for pressure evaluation (`memory_guard/pressure.rs`).
pub(crate) fn read_tmpfs_stats() -> (bool, u64, u64) {
    platform::read_tmpfs_stats()
}
