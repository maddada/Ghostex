//! The one-time notice on a Linux computer whose Easy Connect moved to Ghostex's own checked helper
//! and got a new address because of it: phones and computers paired with the old address need to
//! pair again.
//!
//! At start, before Easy Connect starts, gxserver writes `<tailcat dir>/helper-notice.json` once: on
//! a computer that hosted Easy Connect with a helper that was not Ghostex's own (or with no record of
//! which, as before the record was kept), the address it served then and the devices paired through
//! it; on any other computer, a settled record that never shows anything. When Ghostex's helper first
//! serves an address, it is compared with the old one: the same address settles the record, a new
//! one makes the notice due.
//!
//! `/api/easyConnectHelperNotice`: `op: "read"` (the default) answers `show` and the devices with
//! their status now; `op: "done"` hides it for good.
//!
//! CDXC:RemotePairing 2026-12-03 DECISION:
//! User (Q353, then the notice page): show a message box "ONLY to people who had connection with a linux machine so they know it's to improve security", only when the address really changed (option B, so the text says phones "need to" pair again), computers that hosted before the record existed included through the same address check.
//! SEE-ALSO: server/src/tailcat/binary.rs (`other_helpers_allowed`, the record of the helper), supervisor.rs (`set_token`, where the address is compared).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::paths::GxserverPaths;
use crate::remote_access::repository::{
    PairedDeviceStatus, RemotePairedDeviceRecord, RemotePairingRepository,
};

pub(crate) const EASY_CONNECT_HELPER_NOTICE_ENDPOINT: &str = "/api/easyConnectHelperNotice";
const NOTICE_FILE: &str = "helper-notice.json";

/// A device paired through Easy Connect when the record was taken.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NoticeDevice {
    pub(crate) id: String,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) platform: String,
    /// When it last reached this computer, or when it was paired if it never did (RFC 3339).
    #[serde(default)]
    pub(crate) last_used_at: Option<String>,
    /// Its device key (pairing v2), which a new pairing of the same device carries again.
    #[serde(default)]
    pub(crate) device_public_key: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HelperNotice {
    /// The address Easy Connect served with the earlier helper; `None` settles the record.
    #[serde(default)]
    pub(crate) address_before: Option<String>,
    #[serde(default)]
    pub(crate) devices: Vec<NoticeDevice>,
    pub(crate) taken_at_ms: i64,
    /// Ghostex's helper served the same address, or there was nothing to compare: never shown.
    #[serde(default)]
    pub(crate) settled: bool,
    /// When Ghostex's helper first served a different address: the notice is due.
    #[serde(default)]
    pub(crate) changed_at_ms: Option<i64>,
    /// Closed by the owner.
    #[serde(default)]
    pub(crate) seen: bool,
}

fn notice_path(paths: &GxserverPaths) -> PathBuf {
    paths.tailcat_dir.join(NOTICE_FILE)
}

/// Takes the record once, before Easy Connect starts. Only a Linux package that hosts with
/// Ghostex's own helper alone needs one; anywhere else this does nothing. Never fails the start.
pub(crate) fn snapshot_before_helper_start(paths: &GxserverPaths) {
    if super::binary::other_helpers_allowed() {
        return;
    }
    let path = notice_path(paths);
    if path.exists() {
        return;
    }
    let notice = take_record(paths);
    if let Err(error) = write(&path, &notice) {
        eprintln!("[gxserver] could not save the Easy Connect helper record: {error:#}");
    }
}

fn take_record(paths: &GxserverPaths) -> HelperNotice {
    let taken_at_ms = chrono::Utc::now().timestamp_millis();
    let settled = HelperNotice {
        taken_at_ms,
        settled: true,
        ..HelperNotice::default()
    };
    if !super::keys::tailcat_key_file(paths).is_file() {
        return settled;
    }
    let recorded = std::fs::read_to_string(super::keys::tailcat_host_binary_file(paths))
        .ok()
        .map(|text| PathBuf::from(text.trim()));
    if recorded.as_deref() == Some(super::binary::managed_tailcat_binary().as_path()) {
        return settled;
    }
    let Some(address_before) = read_address(&super::keys::tailcat_address_file(paths)) else {
        return settled;
    };
    HelperNotice {
        address_before: Some(address_before),
        devices: easy_connect_devices(paths),
        taken_at_ms,
        ..HelperNotice::default()
    }
}

fn read_address(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    let address = text.trim();
    (!address.is_empty()).then(|| address.to_string())
}

/// The devices paired with their own Easy Connect key and still allowed in. A device that signs in
/// over Tailscale or SSH does not depend on the address, and a legacy pairing has to pair again
/// anyway, so neither is listed.
fn easy_connect_devices(paths: &GxserverPaths) -> Vec<NoticeDevice> {
    paired_devices(paths)
        .into_iter()
        .filter(|device| {
            device.status == PairedDeviceStatus::Paired && device.tailcat_client_key.is_some()
        })
        .map(|device| NoticeDevice {
            last_used_at: Some(device.last_seen_at.unwrap_or(device.paired_at)),
            device_public_key: device.device_key.map(|key| key.public_key),
            id: device.id,
            name: device.name,
            platform: device.platform,
        })
        .collect()
}

/// Easy Connect is turned on, so Ghostex's helper will start and serve its address.
fn easy_connect_on(paths: &GxserverPaths) -> bool {
    crate::storage::open_gxserver_database(paths)
        .ok()
        .and_then(|db| {
            super::repository::read_tailcat_state_or_default(
                &super::repository::TailcatRepository::new(&db),
            )
            .ok()
        })
        .is_some_and(|state| state.enabled)
}

fn paired_devices(paths: &GxserverPaths) -> Vec<RemotePairedDeviceRecord> {
    crate::storage::open_gxserver_database(paths)
        .ok()
        .and_then(|db| RemotePairingRepository::new(&db).list_devices().ok())
        .unwrap_or_default()
}

/// Ghostex's own helper serves `address` on the main lane: the first time, it settles the record
/// or makes the notice due. A helper that isn't Ghostex's own decides nothing.
pub(crate) fn note_served_address(paths: &GxserverPaths, binary_path: &Path, address: &str) {
    if binary_path != super::binary::managed_tailcat_binary() {
        return;
    }
    let path = notice_path(paths);
    let Some(mut notice) = read_file(&path) else {
        return;
    };
    if notice.settled || notice.changed_at_ms.is_some() {
        return;
    }
    match notice.address_before.as_deref() {
        Some(before) if before != address.trim() => {
            notice.changed_at_ms = Some(chrono::Utc::now().timestamp_millis());
        }
        _ => notice.settled = true,
    }
    if let Err(error) = write(&path, &notice) {
        eprintln!("[gxserver] could not save the Easy Connect helper record: {error:#}");
    }
}

fn read_file(path: &Path) -> Option<HelperNotice> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn write(path: &Path, notice: &HelperNotice) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).context("create the Easy Connect folder")?;
    }
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, serde_json::to_vec_pretty(notice)?)
        .context("write the Easy Connect helper record")?;
    std::fs::rename(&temporary, path).context("save the Easy Connect helper record")
}

/// Where a listed device stands now: `waiting` until it pairs again (a pairing made since the
/// address changed with its device key, or with its name and platform when it had none), then
/// `paired`; one removed from Paired devices with no new pairing leaves the list.
fn device_statuses(
    notice: &HelperNotice,
    current: &[RemotePairedDeviceRecord],
) -> Vec<(NoticeDevice, &'static str)> {
    let changed_at = notice
        .changed_at_ms
        .and_then(chrono::DateTime::from_timestamp_millis);
    let mut newer: Vec<&RemotePairedDeviceRecord> = current
        .iter()
        .filter(|device| device.status == PairedDeviceStatus::Paired)
        .filter(|device| !notice.devices.iter().any(|old| old.id == device.id))
        .filter(|device| {
            match (
                chrono::DateTime::parse_from_rfc3339(&device.paired_at),
                changed_at,
            ) {
                (Ok(paired), Some(changed)) => paired.with_timezone(&chrono::Utc) >= changed,
                _ => false,
            }
        })
        .collect();
    notice
        .devices
        .iter()
        .filter_map(|old| {
            let same = |new: &&RemotePairedDeviceRecord| match (
                old.device_public_key.as_deref(),
                new.device_key.as_ref(),
            ) {
                (Some(old_key), Some(new_key)) => old_key == new_key.public_key,
                _ => old.name == new.name && old.platform == new.platform,
            };
            if let Some(at) = newer.iter().position(same) {
                newer.remove(at);
                return Some((old.clone(), "paired"));
            }
            current
                .iter()
                .any(|now| now.id == old.id)
                .then(|| (old.clone(), "waiting"))
        })
        .collect()
}

/// The notice as a client draws it.
pub(crate) fn view(
    notice: &HelperNotice,
    current: &[RemotePairedDeviceRecord],
    easy_connect_on: bool,
) -> Value {
    let devices: Vec<Value> = device_statuses(notice, current)
        .into_iter()
        .map(|(device, status)| {
            json!({
                "id": device.id,
                "name": device.name,
                "platform": device.platform,
                "lastUsedAt": device.last_used_at,
                "status": status,
            })
        })
        .collect();
    let waiting = devices
        .iter()
        .filter(|device| device["status"] == "waiting")
        .count();
    // Pending: the helper has not served its address yet this start (it may still be downloading),
    // so a client keeps asking instead of taking `show: false` as the answer for this run. With
    // Easy Connect off no helper starts, so nothing is pending until it is turned on.
    let pending = easy_connect_on
        && !notice.settled
        && notice.changed_at_ms.is_none()
        && !notice.seen
        && !devices.is_empty();
    json!({
        "show": notice.changed_at_ms.is_some() && !notice.seen && waiting > 0,
        "pending": pending,
        "waiting": waiting,
        "devices": devices,
        "changedAtMs": notice.changed_at_ms,
    })
}

/// The `/api/easyConnectHelperNotice` route.
#[inline(never)]
pub(crate) fn handle_http(
    paths: &GxserverPaths,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> crate::server::RoutedResponse {
    use axum::http::StatusCode;
    let params = crate::domain::read_domain_rpc_params(body).unwrap_or_default();
    match handle_endpoint(paths, &params) {
        Ok(result) => crate::server::routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            crate::protocol::rpc_success(request_id, result),
        ),
        Err(error) => crate::server::routed_json(
            Some(endpoint_path),
            StatusCode::INTERNAL_SERVER_ERROR,
            crate::protocol::rpc_error("internalError", format!("{error:#}"), Some(request_id)),
        ),
    }
}

/// `op`: `read` (default) or `done`. Answers the view; a computer with no record answers nothing to show.
pub(crate) fn handle_endpoint(
    paths: &GxserverPaths,
    params: &serde_json::Map<String, Value>,
) -> Result<Value> {
    let path = notice_path(paths);
    let Some(mut notice) = read_file(&path) else {
        return Ok(view(&HelperNotice::default(), &[], false));
    };
    if params.get("op").and_then(Value::as_str) == Some("done") && !notice.seen {
        notice.seen = true;
        write(&path, &notice)?;
    }
    Ok(view(
        &notice,
        &paired_devices(paths),
        easy_connect_on(paths),
    ))
}
