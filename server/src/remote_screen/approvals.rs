//! Ask-once per-device consent for Remote screen:
//! - Approved devices are stored in `<app_state_dir>/remote-screen-approved.json` (mode 0600 on Unix).
//! - Unapproved remote devices (`Principal::Device`) wait up to 60s for the host computer's owner
//!   to answer `once`, `always`, or `decline` via `/api/remoteScreenApprove`.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rand::TryRng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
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

fn save_approved(paths: &GxserverPaths, devices: &[ApprovedScreenDevice]) -> Result<(), String> {
    let path = approved_path(paths);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create state dir: {e}"))?;
    }
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_vec_pretty(devices).map_err(|e| format!("encode approved: {e}"))?;
    write_private_file(&tmp, &body)?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("commit approved devices: {e}"))?;
    Ok(())
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(path, bytes).map_err(|e| format!("write {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub(crate) fn is_approved(paths: &GxserverPaths, device_id: &str) -> bool {
    list_approved(paths)
        .iter()
        .any(|d| d.device_id == device_id)
}

pub(crate) fn remember_device(
    paths: &GxserverPaths,
    device_id: &str,
    device_name: &str,
) -> Result<(), String> {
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
    save_approved(paths, &devices)
}

pub(crate) fn revoke_device(paths: &GxserverPaths, device_id: &str) -> Result<bool, String> {
    let mut devices = list_approved(paths);
    let before = devices.len();
    devices.retain(|d| d.device_id != device_id);
    if devices.len() == before {
        return Ok(false);
    }
    save_approved(paths, &devices)?;
    Ok(true)
}

fn prune_expired(entries: &mut Vec<PendingApprovalEntry>, now: u64) {
    entries.retain(|entry| entry.info.expires_at_ms > now);
}

pub(crate) fn list_pending() -> Vec<PendingApprovalInfo> {
    let now = now_ms();
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    prune_expired(&mut guard, now);
    guard.iter().map(|entry| entry.info.clone()).collect()
}

/// Registers (or joins an already-open) pending approval request for `device_id`, returning its
/// public metadata and a waiter that resolves when the owner answers.
pub(crate) fn request_approval(
    device_id: &str,
    device_name: &str,
) -> (
    PendingApprovalInfo,
    oneshot::Receiver<ApprovalDecision>,
    bool,
) {
    let now = now_ms();
    let (tx, rx) = oneshot::channel();
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    prune_expired(&mut guard, now);
    if let Some(existing) = guard.iter_mut().find(|e| e.info.device_id == device_id) {
        existing.waiters.push(tx);
        return (existing.info.clone(), rx, false);
    }
    let info = PendingApprovalInfo {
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
    (info, rx, true)
}

pub(crate) fn remove_pending(approval_id: &str) {
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|entry| entry.info.approval_id != approval_id);
}

/// Turning sharing off invalidates every outstanding prompt. Dropping the senders wakes
/// waiting viewers immediately, including multiple requests from the same device.
pub(super) fn cancel_pending() -> bool {
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let had_requests = !guard.is_empty();
    guard.clear();
    had_requests
}

/// Resolves a pending approval request by ID, persisting the device when `decision == Always`.
pub(crate) fn resolve_approval(
    paths: &GxserverPaths,
    approval_id: &str,
    decision: ApprovalDecision,
) -> Result<Option<PendingApprovalInfo>, String> {
    let now = now_ms();
    let entry = {
        let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        prune_expired(&mut guard, now);
        guard
            .iter()
            .position(|e| e.info.approval_id == approval_id)
            .map(|idx| guard.remove(idx))
    };
    let Some(entry) = entry else {
        return Ok(None);
    };
    if decision == ApprovalDecision::Always {
        remember_device(paths, &entry.info.device_id, &entry.info.device_name)?;
    }
    for waiter in entry.waiters {
        let _ = waiter.send(decision);
    }
    Ok(Some(entry.info))
}

pub(crate) fn snapshot_json(paths: &GxserverPaths) -> Value {
    json!({
        "approved": list_approved(paths),
        "pending": list_pending(),
    })
}

fn random_id() -> String {
    let mut bytes = [0u8; 16];
    rand::rngs::SysRng
        .try_fill_bytes(&mut bytes)
        .expect("OS RNG failed");
    hex::encode(bytes)
}
