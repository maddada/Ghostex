//! Ask-once per-device consent for Remote screen:
//! - Approved devices are stored in `<app_state_dir>/remote-screen-approved.json` (mode 0600 on Unix).
//! - Unapproved remote devices (`Principal::Device`) wait up to 60s for the host computer's owner
//!   to answer `once`, `always`, or `decline` via `/api/remoteScreenApprove`.

use std::{
    io::Write,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rand::TryRng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tempfile::NamedTempFile;
use tokio::sync::oneshot;

use crate::paths::GxserverPaths;

const APPROVED_FILE_NAME: &str = "remote-screen-approved.json";
pub(crate) const APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApprovedScreenDevice {
    pub(crate) device_id: String,
    pub(crate) device_name: String,
    pub(crate) approved_at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ApprovalDecision {
    Once,
    Always,
    Decline,
}

impl ApprovalDecision {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "once" => Some(Self::Once),
            "always" => Some(Self::Always),
            "decline" | "deny" => Some(Self::Decline),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PendingApprovalInfo {
    #[serde(skip)]
    pub(super) generation: u64,
    pub(crate) approval_id: String,
    pub(crate) device_id: String,
    pub(crate) device_name: String,
    pub(crate) requested_at_ms: u64,
    pub(crate) expires_at_ms: u64,
}

struct PendingApprovalEntry {
    info: PendingApprovalInfo,
    waiters: Vec<oneshot::Sender<ApprovalDecision>>,
}

static PENDING: Mutex<Vec<PendingApprovalEntry>> = Mutex::new(Vec::new());

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn approved_path(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join(APPROVED_FILE_NAME)
}

pub(crate) fn list_approved(paths: &GxserverPaths) -> Vec<ApprovedScreenDevice> {
    let Ok(bytes) = std::fs::read(approved_path(paths)) else {
        return Vec::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn stage_approved(
    paths: &GxserverPaths,
    devices: &[ApprovedScreenDevice],
) -> Result<NamedTempFile, String> {
    std::fs::create_dir_all(&paths.app_state_dir).map_err(|e| format!("create state dir: {e}"))?;
    let mut tmp = NamedTempFile::new_in(&paths.app_state_dir)
        .map_err(|e| format!("create approved devices file: {e}"))?;
    let body = serde_json::to_vec_pretty(devices).map_err(|e| format!("encode approved: {e}"))?;
    tmp.write_all(&body)
        .map_err(|e| format!("write approved devices: {e}"))?;
    Ok(tmp)
}

fn commit_approved(paths: &GxserverPaths, tmp: NamedTempFile) -> Result<(), String> {
    tmp.persist(approved_path(paths))
        .map_err(|e| format!("commit approved devices: {e}"))?;
    Ok(())
}

pub(crate) fn is_approved(paths: &GxserverPaths, device_id: &str) -> bool {
    list_approved(paths)
        .iter()
        .any(|d| d.device_id == device_id)
}

fn stage_device_approval(
    paths: &GxserverPaths,
    device_id: &str,
    device_name: &str,
) -> Result<NamedTempFile, String> {
    let mut devices = list_approved(paths);
    let now = now_ms();
    if let Some(existing) = devices.iter_mut().find(|d| d.device_id == device_id) {
        existing.device_name = device_name.to_string();
        existing.approved_at_ms = now;
    } else {
        devices.push(ApprovedScreenDevice {
            device_id: device_id.to_string(),
            device_name: device_name.to_string(),
            approved_at_ms: now,
        });
    }
    stage_approved(paths, &devices)
}

pub(crate) fn revoke_device(paths: &GxserverPaths, device_id: &str) -> Result<bool, String> {
    // Serialize both writers of the approved list so a staged grant cannot undo a revocation.
    let _guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let mut devices = list_approved(paths);
    let before = devices.len();
    devices.retain(|d| d.device_id != device_id);
    if devices.len() == before {
        return Ok(false);
    }
    commit_approved(paths, stage_approved(paths, &devices)?)?;
    Ok(true)
}

fn prune_expired(entries: &mut Vec<PendingApprovalEntry>, now: u64) {
    entries.retain(|entry| entry.info.expires_at_ms > now);
}

/// Consistent snapshot of sharing switch, monotonic epoch (`switch_offs` generation), and
/// non-expired pending approvals belonging to that exact generation, taken under `PENDING` lock
/// before reading settings (matching the existing `PENDING -> settings_file` lock order).
pub(super) struct StatusSnapshot {
    pub(super) enabled: bool,
    pub(super) sharing_epoch: u64,
    pub(super) pending: Vec<PendingApprovalInfo>,
}

pub(super) fn status_snapshot(paths: &GxserverPaths) -> StatusSnapshot {
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let now = now_ms();
    prune_expired(&mut guard, now);
    match sharing_guard(paths) {
        Ok(Some((_settings, sharing_epoch))) => {
            guard.retain(|entry| entry.info.generation == sharing_epoch);
            let pending = guard.iter().map(|entry| entry.info.clone()).collect();
            StatusSnapshot {
                enabled: true,
                sharing_epoch,
                pending,
            }
        }
        Ok(None) => {
            guard.clear();
            StatusSnapshot {
                enabled: false,
                sharing_epoch: generation(paths),
                pending: Vec::new(),
            }
        }
        Err(_) => {
            // Non-destructive on transient settings errors: preserve live oneshot waiters in
            // `PENDING` and withhold uncertain pending info from the status response.
            StatusSnapshot {
                enabled: super::gate::remote_screen_enabled(paths),
                sharing_epoch: generation(paths),
                pending: Vec::new(),
            }
        }
    }
}

// CDXC:RemoteScreen 2026-12-21 WHY: an off/on cycle between two watcher ticks must
// invalidate the old prompt. The file lock also orders an Always grant against a
// simultaneous desktop settings save, including the rename that publishes the grant.
fn sharing_guard(paths: &GxserverPaths) -> Result<Option<(std::fs::File, u64)>, String> {
    let path = crate::shared_settings_file::shared_settings_path(paths);
    ghostex_paths::settings_file::lock_enabled_switch(&path, super::gate::REMOTE_SCREEN_SETTING)
        .map_err(|e| format!("check screen sharing: {e}"))
}

pub(super) fn generation(paths: &GxserverPaths) -> u64 {
    let path = crate::shared_settings_file::shared_settings_path(paths);
    ghostex_paths::settings_file::switch_offs(&path, super::gate::REMOTE_SCREEN_SETTING)
}

/// Registers (or joins an already-open) pending approval request for `device_id`, returning its
/// public metadata and a waiter that resolves when the owner answers.
pub(crate) fn request_approval(
    paths: &GxserverPaths,
    device_id: &str,
    device_name: &str,
) -> Option<(
    PendingApprovalInfo,
    oneshot::Receiver<ApprovalDecision>,
    bool,
)> {
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let (_settings, generation) = sharing_guard(paths).ok()??;
    guard.retain(|entry| entry.info.generation == generation);
    let now = now_ms();
    let (tx, rx) = oneshot::channel();
    prune_expired(&mut guard, now);
    if let Some(existing) = guard.iter_mut().find(|e| e.info.device_id == device_id) {
        existing.waiters.push(tx);
        return Some((existing.info.clone(), rx, false));
    }
    let info = PendingApprovalInfo {
        generation,
        approval_id: random_id(),
        device_id: device_id.to_string(),
        device_name: device_name.to_string(),
        requested_at_ms: now,
        expires_at_ms: now + APPROVAL_TIMEOUT.as_millis() as u64,
    };
    guard.push(PendingApprovalEntry {
        info: info.clone(),
        waiters: vec![tx],
    });
    Some((info, rx, true))
}

pub(crate) fn remove_pending(approval_id: &str) {
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|entry| entry.info.approval_id != approval_id);
}

/// Sample the switch and cancel under the same lock as registration. An older settings
/// callback must never cancel requests registered after sharing was turned back on.
pub(super) fn sync_sharing(paths: &GxserverPaths) -> (bool, bool) {
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let enabled = super::gate::remote_screen_enabled(paths);
    let before = guard.len();
    if before > 0 {
        let current = generation(paths);
        guard.retain(|entry| enabled && entry.info.generation == current);
    }
    (enabled, before != guard.len())
}

pub(super) enum ApprovalResolution {
    Answered(PendingApprovalInfo),
    NotFound,
    SharingOff,
}

/// Resolves a pending approval request by ID, persisting the device when `decision == Always`.
pub(super) fn resolve_approval(
    paths: &GxserverPaths,
    approval_id: &str,
    decision: ApprovalDecision,
    expected_epoch: Option<u64>,
) -> Result<ApprovalResolution, String> {
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let Some((_settings, generation)) = sharing_guard(paths)? else {
        guard.clear();
        return Ok(ApprovalResolution::SharingOff);
    };
    guard.retain(|entry| entry.info.generation == generation);
    if !super::state_machine::epoch_matches(generation, expected_epoch) {
        return Ok(ApprovalResolution::NotFound);
    }
    prune_expired(&mut guard, now_ms());
    let Some(idx) = guard.iter().position(|e| e.info.approval_id == approval_id) else {
        return Ok(ApprovalResolution::NotFound);
    };
    if decision == ApprovalDecision::Always {
        let info = &guard[idx].info;
        let staged = stage_device_approval(paths, &info.device_id, &info.device_name)?;
        if info.expires_at_ms <= now_ms() {
            guard.remove(idx);
            return Ok(ApprovalResolution::NotFound);
        }
        commit_approved(paths, staged)?;
    }
    let entry = guard.remove(idx);
    drop(guard);
    for waiter in entry.waiters {
        let _ = waiter.send(decision);
    }
    Ok(ApprovalResolution::Answered(entry.info))
}

pub(crate) fn snapshot_json(paths: &GxserverPaths) -> Value {
    let snap = status_snapshot(paths);
    json!({
        "approved": list_approved(paths),
        "pending": snap.pending,
    })
}

fn random_id() -> String {
    let mut bytes = [0u8; 16];
    rand::rngs::SysRng
        .try_fill_bytes(&mut bytes)
        .expect("OS RNG failed");
    hex::encode(bytes)
}
