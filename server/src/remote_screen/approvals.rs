//! Ask-once per-device consent for Remote screen:
//! - Approved devices are stored in `<app_state_dir>/remote-screen-approved.json` (mode 0600 on Unix),
//!   each carrying its authorized `accessLevel` (`view` or `control`; legacy records default to `control`).
//! - Unapproved remote devices (`Principal::Device`) — or a `view`-approved device explicitly asking
//!   to upgrade to `control` — wait up to 60s for the host computer's owner to answer `once`,
//!   `always`, or `decline` via `/api/remoteScreenApprove`, optionally narrowing or choosing
//!   `accessLevel` (`view` | `control`).

use std::{
    io::Write,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use ghostex_gx_protocol::remote_screen::RemoteScreenAccessLevel;
use rand::TryRng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tempfile::NamedTempFile;
use tokio::sync::oneshot;

use crate::paths::GxserverPaths;

const APPROVED_FILE_NAME: &str = "remote-screen-approved.json";
pub(crate) const APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApprovedScreenDevice {
    pub(crate) device_id: String,
    pub(crate) device_name: String,
    pub(crate) approved_at_ms: u64,
    /// Additive: pre-existing records without `accessLevel` default to `Control`.
    #[serde(default)]
    pub(crate) access_level: RemoteScreenAccessLevel,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ApprovalOutcome {
    pub(crate) decision: ApprovalDecision,
    pub(crate) access_level: RemoteScreenAccessLevel,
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
    pub(crate) requested_access_level: RemoteScreenAccessLevel,
}

struct PendingApprovalEntry {
    info: PendingApprovalInfo,
    waiters: Vec<oneshot::Sender<ApprovalOutcome>>,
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

pub(crate) fn approved_device(
    paths: &GxserverPaths,
    device_id: &str,
) -> Option<ApprovedScreenDevice> {
    list_approved(paths)
        .into_iter()
        .find(|d| d.device_id == device_id)
}

pub(crate) fn is_approved(paths: &GxserverPaths, device_id: &str) -> bool {
    approved_device(paths, device_id).is_some()
}

fn stage_device_approval(
    paths: &GxserverPaths,
    device_id: &str,
    device_name: &str,
    access_level: RemoteScreenAccessLevel,
) -> Result<NamedTempFile, String> {
    let mut devices = list_approved(paths);
    let now = now_ms();
    if let Some(existing) = devices.iter_mut().find(|d| d.device_id == device_id) {
        existing.device_name = device_name.to_string();
        existing.approved_at_ms = now;
        existing.access_level = access_level;
    } else {
        devices.push(ApprovedScreenDevice {
            device_id: device_id.to_string(),
            device_name: device_name.to_string(),
            approved_at_ms: now,
            access_level,
        });
    }
    stage_approved(paths, &devices)
}

pub(crate) enum AccessChangeResolution {
    Updated(ApprovedScreenDevice),
    NotFound,
    SharingOff,
}

/// Updates the stored `accessLevel` of an already-approved device under the canonical
/// `PENDING -> settings_file` lock order, fencing against sharing-off and stale `sharingEpoch`.
pub(crate) fn set_device_access(
    paths: &GxserverPaths,
    device_id: &str,
    access_level: RemoteScreenAccessLevel,
    expected_epoch: Option<u64>,
) -> Result<AccessChangeResolution, String> {
    // Serialize all writers of the approved list and honor the `PENDING -> settings_file` lock order.
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let Some((_settings, generation)) = sharing_guard(paths)? else {
        guard.clear();
        return Ok(AccessChangeResolution::SharingOff);
    };
    guard.retain(|entry| entry.info.generation == generation);
    if !super::state_machine::epoch_matches(generation, expected_epoch) {
        return Ok(AccessChangeResolution::NotFound);
    }
    let mut devices = list_approved(paths);
    let Some(existing) = devices.iter_mut().find(|d| d.device_id == device_id) else {
        return Ok(AccessChangeResolution::NotFound);
    };
    existing.access_level = access_level;
    existing.approved_at_ms = now_ms();
    let updated = existing.clone();
    commit_approved(paths, stage_approved(paths, &devices)?)?;
    Ok(AccessChangeResolution::Updated(updated))
}

/// How long consecutive unreadable reads of the settings file or its `.offs` counter are forgiven
/// for a live session or epoch-checked poll before failing closed so the host's off switch always
/// wins.
pub(super) const UNREADABLE_SHARING_GRACE: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LiveSharingVerdict {
    /// Sharing is on and matches `expected_epoch`, or a brief read hiccup was forgiven within
    /// [`UNREADABLE_SHARING_GRACE`] without contradicting `expected_epoch`.
    Allowed(u64),
    /// Sharing is off, or consecutive unreadable reads exceeded [`UNREADABLE_SHARING_GRACE`].
    Disabled,
    /// Sharing's `.offs` generation moved past `expected_epoch` (off/on cycle).
    EpochChanged,
}

#[derive(Clone, Debug, Default)]
struct SharingReadHealth {
    /// Most recent enabled epoch seen on a healthy read of both files.
    last_enabled_epoch: Option<u64>,
    /// True when the settings file was explicitly read as disabled (`Ok(false)`).
    last_disabled: bool,
    /// When the current uninterrupted streak of unreadable reads began. Cleared ONLY on a real
    /// readable read (never by a caller with a non-matching epoch).
    unreadable_since: Option<Instant>,
}

static SHARING_READ_HEALTH: Mutex<Vec<(PathBuf, SharingReadHealth)>> = Mutex::new(Vec::new());

fn health_entry(
    table: &mut Vec<(PathBuf, SharingReadHealth)>,
    key: PathBuf,
) -> &mut SharingReadHealth {
    if let Some(pos) = table.iter().position(|(p, _)| p == &key) {
        return &mut table[pos].1;
    }
    table.push((key, SharingReadHealth::default()));
    &mut table.last_mut().unwrap().1
}

fn note_readable_sharing(paths: &GxserverPaths, enabled: bool, epoch: u64) {
    let key = crate::shared_settings_file::shared_settings_path(paths);
    let mut table = SHARING_READ_HEALTH
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let entry = health_entry(&mut table, key);
    entry.unreadable_since = None;
    if enabled {
        entry.last_enabled_epoch = Some(epoch);
        entry.last_disabled = false;
    } else {
        entry.last_enabled_epoch = None;
        entry.last_disabled = true;
    }
}

/// Strict check used by every operation that starts a new session or hands out new data (new
/// viewer start, snapshot, window list, agent call, file transfer, control, lock, mic, display
/// switch). Requires BOTH settings and `.offs` to be readable; never forgives a read error.
fn evaluate_sharing_strict(
    paths: &GxserverPaths,
    expected_epoch: Option<u64>,
) -> LiveSharingVerdict {
    match (
        super::gate::remote_screen_enabled_checked(paths),
        generation_checked(paths),
    ) {
        (Ok(false), _) => {
            note_readable_sharing(paths, false, 0);
            LiveSharingVerdict::Disabled
        }
        (Ok(true), Ok(current)) => {
            note_readable_sharing(paths, true, current);
            if super::state_machine::epoch_matches(current, expected_epoch) {
                LiveSharingVerdict::Allowed(current)
            } else {
                LiveSharingVerdict::EpochChanged
            }
        }
        _ => LiveSharingVerdict::Disabled,
    }
}

/// Open-session sharing check used ONLY by already-open sessions (`prune_stale_epoch_locked`,
/// `helper/recovery.rs`, and `/api/remoteScreenHeartbeat`).
///
/// - A readable "off" or a readable `.offs` generation mismatch fails closed immediately.
/// - Transient unreadable reads are forgiven for at most [`UNREADABLE_SHARING_GRACE`] (~10 s)
///   ONLY when `expected_epoch` is `Some(...)` (an open session's known epoch).
/// - A caller passing `None` or a non-matching epoch is rejected without touching the grace clock.
pub(super) fn evaluate_live_sharing(
    paths: &GxserverPaths,
    expected_epoch: Option<u64>,
) -> LiveSharingVerdict {
    evaluate_live_sharing_at(paths, expected_epoch, Instant::now())
}

pub(super) fn evaluate_live_sharing_at(
    paths: &GxserverPaths,
    expected_epoch: Option<u64>,
    now: Instant,
) -> LiveSharingVerdict {
    let enabled_res = super::gate::remote_screen_enabled_checked(paths);
    let epoch_res = generation_checked(paths);

    // 1. Settings file explicitly says OFF (even if `.offs` is unreadable): fail closed at once.
    if matches!(enabled_res, Ok(false)) {
        note_readable_sharing(paths, false, 0);
        return LiveSharingVerdict::Disabled;
    }

    // 2. Both settings (ON) and `.offs` are readable: reset any unreadable streak and check epoch.
    if let (Ok(true), Ok(current)) = (&enabled_res, &epoch_res) {
        let current = *current;
        note_readable_sharing(paths, true, current);
        return if super::state_machine::epoch_matches(current, expected_epoch) {
            LiveSharingVerdict::Allowed(current)
        } else {
            LiveSharingVerdict::EpochChanged
        };
    }

    // 3. At least one of settings or `.offs` could not be read.
    //    Grace belongs ONLY to an already-open session carrying its known epoch (`Some(expected)`).
    let Some(expected) = expected_epoch else {
        return LiveSharingVerdict::Disabled;
    };

    // If `.offs` IS readable and moved past `expected`, fail closed at once without touching the
    // grace clock.
    if let Ok(current) = epoch_res {
        if current != expected {
            return LiveSharingVerdict::EpochChanged;
        }
    }

    let key = crate::shared_settings_file::shared_settings_path(paths);
    let mut table = SHARING_READ_HEALTH
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let entry = health_entry(&mut table, key);

    // Never forgive an unreadable read once settings was observed explicitly off.
    if entry.last_disabled {
        return LiveSharingVerdict::Disabled;
    }

    // A request with a non-matching epoch is rejected immediately and NEVER touches `unreadable_since`.
    if entry
        .last_enabled_epoch
        .is_some_and(|known| known != expected)
    {
        return LiveSharingVerdict::EpochChanged;
    }

    let since = *entry.unreadable_since.get_or_insert(now);
    if now.saturating_duration_since(since) < UNREADABLE_SHARING_GRACE {
        LiveSharingVerdict::Allowed(expected)
    } else {
        LiveSharingVerdict::Disabled
    }
}

#[cfg(test)]
pub(super) fn backdate_unreadable_streak_for_test(paths: &GxserverPaths, age: Duration) {
    let key = crate::shared_settings_file::shared_settings_path(paths);
    let mut table = SHARING_READ_HEALTH
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let since = Instant::now().checked_sub(age).unwrap_or_else(Instant::now);
    health_entry(&mut table, key).unreadable_since = Some(since);
}

fn verdict_to_http_result(
    verdict: LiveSharingVerdict,
) -> Result<u64, (axum::http::StatusCode, &'static str, String)> {
    match verdict {
        LiveSharingVerdict::Allowed(epoch) => Ok(epoch),
        LiveSharingVerdict::Disabled => Err((
            axum::http::StatusCode::FORBIDDEN,
            "remoteScreenOff",
            "Remote screen is off on this computer.".to_string(),
        )),
        LiveSharingVerdict::EpochChanged => Err((
            axum::http::StatusCode::FORBIDDEN,
            "remoteScreenOff",
            "Remote screen was turned off and on again. Reopen the screen to continue.".to_string(),
        )),
    }
}

/// Strict sharing check requiring BOTH settings and `.offs` to be readable (no unreadable grace).
/// Used by every path that starts a session or hands out new data.
pub(super) fn check_sharing_strict(
    paths: &GxserverPaths,
    expected_epoch: Option<u64>,
) -> Result<u64, (axum::http::StatusCode, &'static str, String)> {
    verdict_to_http_result(evaluate_sharing_strict(paths, expected_epoch))
}

/// Open-session sharing check: forgives a brief read error up to [`UNREADABLE_SHARING_GRACE`]
/// ONLY when `expected_epoch` is `Some(...)` (an already-open session). Passing `None` requires
/// both files to be readable.
pub(super) fn check_sharing_epoch(
    paths: &GxserverPaths,
    expected_epoch: Option<u64>,
) -> Result<u64, (axum::http::StatusCode, &'static str, String)> {
    verdict_to_http_result(evaluate_live_sharing(paths, expected_epoch))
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
            note_readable_sharing(paths, true, sharing_epoch);
            guard.retain(|entry| entry.info.generation == sharing_epoch);
            let pending = guard.iter().map(|entry| entry.info.clone()).collect();
            StatusSnapshot {
                enabled: true,
                sharing_epoch,
                pending,
            }
        }
        Ok(None) => {
            let epoch = generation(paths);
            note_readable_sharing(paths, false, epoch);
            guard.clear();
            StatusSnapshot {
                enabled: false,
                sharing_epoch: epoch,
                pending: Vec::new(),
            }
        }
        Err(_) => {
            // Non-destructive on transient settings errors: preserve live oneshot waiters in
            // `PENDING`, and report disabled since settings could not be verified.
            StatusSnapshot {
                enabled: false,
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

/// Checked variant of [`generation`] that surfaces I/O or parse errors on `.offs` instead of
/// falling back to `0`.
pub(super) fn generation_checked(paths: &GxserverPaths) -> std::io::Result<u64> {
    let path = crate::shared_settings_file::shared_settings_path(paths);
    ghostex_paths::settings_file::switch_offs_checked(&path, super::gate::REMOTE_SCREEN_SETTING)
}

/// Registers (or joins an already-open) pending approval request for `device_id`, returning its
/// public metadata, a waiter that resolves when the owner answers, and whether the pending entry
/// was newly created or upgraded in requested access level.
pub(crate) fn request_approval(
    paths: &GxserverPaths,
    device_id: &str,
    device_name: &str,
    requested_access_level: RemoteScreenAccessLevel,
) -> Option<(
    PendingApprovalInfo,
    oneshot::Receiver<ApprovalOutcome>,
    bool,
)> {
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let (_settings, generation) = sharing_guard(paths).ok()??;
    guard.retain(|entry| entry.info.generation == generation);
    let now = now_ms();
    let (tx, rx) = oneshot::channel();
    prune_expired(&mut guard, now);
    if let Some(idx) = guard.iter().position(|e| e.info.device_id == device_id) {
        if guard[idx].info.requested_access_level.is_view_only()
            && requested_access_level.allows_control()
        {
            // Rotating `approval_id` on View -> Control escalation guarantees a click on an
            // already-displayed "asks only to see" card returns 404 instead of granting Control.
            guard.remove(idx);
        } else {
            guard[idx].waiters.push(tx);
            return Some((guard[idx].info.clone(), rx, false));
        }
    }
    let info = PendingApprovalInfo {
        generation,
        approval_id: random_id(),
        device_id: device_id.to_string(),
        device_name: device_name.to_string(),
        requested_at_ms: now,
        expires_at_ms: now + APPROVAL_TIMEOUT.as_millis() as u64,
        requested_access_level,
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

/// Sample the switch and epoch under the same lock as registration without dropping live waiters
/// on a transient refused read. Returns `Ok((enabled, sharing_epoch, cancelled_any))`.
pub(super) fn sync_sharing_checked(paths: &GxserverPaths) -> std::io::Result<(bool, u64, bool)> {
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let enabled = super::gate::remote_screen_enabled_checked(paths)?;
    let current = generation_checked(paths)?;
    let before = guard.len();
    if before > 0 {
        guard.retain(|entry| enabled && entry.info.generation == current);
    }
    Ok((enabled, current, before != guard.len()))
}

pub(super) enum ApprovalResolution {
    Answered(PendingApprovalInfo, RemoteScreenAccessLevel),
    NotFound,
    SharingOff,
}

/// Resolves a pending approval request by ID, persisting the device and its chosen `access_level`
/// when `decision == Always`. When `granted_access` is omitted (e.g. a legacy desktop), the
/// request's `requested_access_level` is used so an approval never silently widens beyond what was
/// asked.
pub(super) fn resolve_approval(
    paths: &GxserverPaths,
    approval_id: &str,
    decision: ApprovalDecision,
    granted_access: Option<RemoteScreenAccessLevel>,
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
    let requested = guard[idx].info.requested_access_level;
    // Never grant wider access than what the pending request asked for.
    let effective_access = granted_access.map_or(requested, |g| g.min_level(requested));
    if decision == ApprovalDecision::Always {
        let info = &guard[idx].info;
        let staged =
            stage_device_approval(paths, &info.device_id, &info.device_name, effective_access)?;
        if info.expires_at_ms <= now_ms() {
            guard.remove(idx);
            return Ok(ApprovalResolution::NotFound);
        }
        commit_approved(paths, staged)?;
    }
    let entry = guard.remove(idx);
    drop(guard);
    let outcome = ApprovalOutcome {
        decision,
        access_level: effective_access,
    };
    for waiter in entry.waiters {
        let _ = waiter.send(outcome);
    }
    Ok(ApprovalResolution::Answered(entry.info, effective_access))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn test_paths_with_screen_on() -> (tempfile::TempDir, GxserverPaths) {
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
        std::fs::create_dir_all(&paths.app_config_dir).unwrap();
        std::fs::create_dir_all(&paths.app_state_dir).unwrap();
        std::fs::write(
            crate::shared_settings_file::shared_settings_path(&paths),
            r#"{"remoteScreenEnabled":true}"#,
        )
        .unwrap();
        (temp, paths)
    }

    #[test]
    fn legacy_approved_json_defaults_to_control() {
        let (_temp, paths) = test_paths_with_screen_on();
        std::fs::write(
            approved_path(&paths),
            r#"[{"deviceId":"legacy-phone","deviceName":"Old iPhone","approvedAtMs":12345}]"#,
        )
        .unwrap();
        let device = approved_device(&paths, "legacy-phone").unwrap();
        assert_eq!(device.access_level, RemoteScreenAccessLevel::Control);
    }

    #[test]
    fn approve_view_only_persists_and_set_device_access_updates() {
        let (_temp, paths) = test_paths_with_screen_on();
        let (pending, mut rx, created) = request_approval(
            &paths,
            "phone-view-1",
            "Phone",
            RemoteScreenAccessLevel::Control,
        )
        .unwrap();
        assert!(created);
        assert_eq!(
            pending.requested_access_level,
            RemoteScreenAccessLevel::Control
        );

        // Owner narrows the grant to View-only on Always allow.
        let res = resolve_approval(
            &paths,
            &pending.approval_id,
            ApprovalDecision::Always,
            Some(RemoteScreenAccessLevel::View),
            None,
        )
        .unwrap();
        assert!(matches!(
            res,
            ApprovalResolution::Answered(_, RemoteScreenAccessLevel::View)
        ));
        let outcome = rx.try_recv().unwrap();
        assert_eq!(outcome.decision, ApprovalDecision::Always);
        assert_eq!(outcome.access_level, RemoteScreenAccessLevel::View);

        let stored = approved_device(&paths, "phone-view-1").unwrap();
        assert_eq!(stored.access_level, RemoteScreenAccessLevel::View);

        // Owner upgrades the stored device to Control.
        let updated = match set_device_access(
            &paths,
            "phone-view-1",
            RemoteScreenAccessLevel::Control,
            None,
        )
        .unwrap()
        {
            AccessChangeResolution::Updated(dev) => dev,
            _ => panic!("expected updated device"),
        };
        assert_eq!(updated.access_level, RemoteScreenAccessLevel::Control);
        assert_eq!(
            approved_device(&paths, "phone-view-1")
                .unwrap()
                .access_level,
            RemoteScreenAccessLevel::Control
        );

        // Unknown device returns NotFound rather than minting a new approval.
        assert!(matches!(
            set_device_access(
                &paths,
                "unknown-dev",
                RemoteScreenAccessLevel::Control,
                None,
            )
            .unwrap(),
            AccessChangeResolution::NotFound
        ));
    }

    #[test]
    fn pending_view_request_rotates_id_on_control_upgrade_and_caps_granted_access() {
        let (_temp, paths) = test_paths_with_screen_on();
        let (first, _rx1, created) =
            request_approval(&paths, "phone-up-1", "Phone", RemoteScreenAccessLevel::View).unwrap();
        assert!(created);
        assert_eq!(first.requested_access_level, RemoteScreenAccessLevel::View);

        // Escalating a pending View request to Control MUST rotate approval_id so clicking an
        // already-shown "asks only to see" card cannot grant Control.
        let (second, _rx2, upgraded) = request_approval(
            &paths,
            "phone-up-1",
            "Phone",
            RemoteScreenAccessLevel::Control,
        )
        .unwrap();
        assert!(upgraded);
        assert_ne!(second.approval_id, first.approval_id);
        assert_eq!(
            second.requested_access_level,
            RemoteScreenAccessLevel::Control
        );
        assert!(matches!(
            resolve_approval(
                &paths,
                &first.approval_id,
                ApprovalDecision::Always,
                None,
                None,
            )
            .unwrap(),
            ApprovalResolution::NotFound
        ));
        remove_pending(&second.approval_id);

        // resolve_approval must never grant wider access than requested_access_level.
        let (view_req, mut rx_view, _) = request_approval(
            &paths,
            "phone-cap-1",
            "Phone",
            RemoteScreenAccessLevel::View,
        )
        .unwrap();
        let res = resolve_approval(
            &paths,
            &view_req.approval_id,
            ApprovalDecision::Always,
            Some(RemoteScreenAccessLevel::Control),
            None,
        )
        .unwrap();
        assert!(matches!(
            res,
            ApprovalResolution::Answered(_, RemoteScreenAccessLevel::View)
        ));
        assert_eq!(
            rx_view.try_recv().unwrap().access_level,
            RemoteScreenAccessLevel::View
        );
        assert_eq!(
            approved_device(&paths, "phone-cap-1").unwrap().access_level,
            RemoteScreenAccessLevel::View
        );
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_sharing_grace_forgives_brief_hiccup_and_fails_closed_after_ten_seconds() {
        use std::os::unix::fs::PermissionsExt as _;

        let (_temp, paths) = test_paths_with_screen_on();
        let settings_path = crate::shared_settings_file::shared_settings_path(&paths);
        let offs_path = paths
            .app_config_dir
            .join("native-sidebar-settings.json.offs");

        // Advance to epoch 1 so a fallback `0` is distinguishable.
        ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":false}"#)
            .unwrap();
        ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":true}"#)
            .unwrap();
        let t0 = Instant::now();
        assert_eq!(
            evaluate_live_sharing_at(&paths, Some(1), t0),
            LiveSharingVerdict::Allowed(1)
        );

        // 1. Brief single-file read hiccup while sharing is STILL ON: forgiven for an open
        //    session's known epoch (`Some(1)`), but NEVER for a new start or `None` / strict check.
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(check_sharing_epoch(&paths, Some(1)), Ok(1));
        assert!(
            check_sharing_epoch(&paths, None).is_err(),
            "un-epoched call must not use unreadable grace"
        );
        assert!(
            check_sharing_strict(&paths, Some(1)).is_err(),
            "strict start/data check must refuse when settings is unreadable"
        );
        assert!(check_sharing_strict(&paths, None).is_err());
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o600)).unwrap();

        std::fs::set_permissions(&offs_path, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(check_sharing_epoch(&paths, Some(1)), Ok(1));
        assert!(
            check_sharing_strict(&paths, Some(1)).is_err(),
            "strict start/data check must refuse when .offs is unreadable"
        );
        std::fs::set_permissions(&offs_path, std::fs::Permissions::from_mode(0o600)).unwrap();

        // Warm readable state again to reset streak.
        assert_eq!(
            evaluate_live_sharing_at(&paths, Some(1), t0 + Duration::from_secs(1)),
            LiveSharingVerdict::Allowed(1)
        );

        // 2. User switches sharing OFF and BOTH files become unreadable:
        //    - New start (`check_sharing_strict`, or `check_sharing_epoch(None)`) is ALWAYS refused.
        //    - Open session (`Some(1)`) is forgiven only < 10 s, and a mismatched epoch poll
        //      (`Some(0)`) MUST NOT reset or extend the 10 s grace clock.
        ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":false}"#)
            .unwrap();
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o000)).unwrap();
        std::fs::set_permissions(&offs_path, std::fs::Permissions::from_mode(0o000)).unwrap();

        assert!(check_sharing_strict(&paths, None).is_err());
        assert!(check_sharing_strict(&paths, Some(1)).is_err());
        assert!(check_sharing_epoch(&paths, None).is_err());

        let t_start = t0 + Duration::from_secs(2);
        assert_eq!(
            evaluate_live_sharing_at(&paths, Some(1), t_start),
            LiveSharingVerdict::Allowed(1)
        );
        // Polling with a stale epoch at +6 s must reject without resetting `unreadable_since`.
        assert_eq!(
            evaluate_live_sharing_at(&paths, Some(0), t_start + Duration::from_secs(6)),
            LiveSharingVerdict::EpochChanged
        );
        assert_eq!(
            evaluate_live_sharing_at(&paths, Some(1), t_start + Duration::from_secs(9)),
            LiveSharingVerdict::Allowed(1)
        );
        assert_eq!(
            evaluate_live_sharing_at(&paths, Some(1), t_start + UNREADABLE_SHARING_GRACE),
            LiveSharingVerdict::Disabled
        );
        assert_eq!(
            evaluate_live_sharing_at(&paths, Some(1), t_start + Duration::from_secs(12)),
            LiveSharingVerdict::Disabled
        );

        // Verify `check_sharing_epoch` enforces the exact same 10 s bound.
        backdate_unreadable_streak_for_test(&paths, UNREADABLE_SHARING_GRACE);
        assert!(check_sharing_epoch(&paths, Some(1)).is_err());

        // 3. Single-file refusal after switching OFF fails closed immediately (0 s):
        //    - `.offs` readable (epoch 2 != 1) while settings is unreadable -> EpochChanged.
        std::fs::set_permissions(&offs_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            evaluate_live_sharing_at(&paths, Some(1), t_start),
            LiveSharingVerdict::EpochChanged
        );
        //    - settings readable (false) while `.offs` is unreadable -> Disabled.
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(&offs_path, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(
            evaluate_live_sharing_at(&paths, Some(1), t_start),
            LiveSharingVerdict::Disabled
        );
        //    - Once known Disabled, making both unreadable never forgives again.
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(
            evaluate_live_sharing_at(&paths, Some(1), t_start),
            LiveSharingVerdict::Disabled
        );

        // Restore permissions and turn back on (epoch 2) -> streak clears cleanly.
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(&offs_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":true}"#)
            .unwrap();
        assert_eq!(
            evaluate_live_sharing_at(&paths, Some(2), t_start + Duration::from_secs(20)),
            LiveSharingVerdict::Allowed(2)
        );
    }
}
