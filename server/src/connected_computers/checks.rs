//! Owner-visible observations, from one computer at a time. Never accept a network address
//! from the caller, open an SSH connection, change a setting or chain a probe through a peer.
use super::{probe, registry};
use crate::{
    remote_access::{self as remote, server_links},
    server::AppState,
};
use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

pub(crate) const ENDPOINT: &str = "/api/deviceChecks";
pub(super) fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}
pub(super) fn platform() -> &'static str {
    if crate::managed_tools::platform::is_wsl() {
        "WSL"
    } else if cfg!(windows) {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "Linux"
    }
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default().trim()
}
fn row(id: &str, name: &str, kind: &str, route: &str) -> Value {
    json!({"id":id,"name":name,"kind":kind,"route":route,"state":"unknown","lastSeen":null,
        "platform":null,"tailscale":null,"address":null,"easyConnect":null,"ssh":null,
        "agentAccess":null,"agents":"Unknown","sessionList":null,
        "probe":{"start":null,"message":null,"read":null},"fix":null,"detail":null})
}

fn local_services(state: &AppState) -> Value {
    let easy =
        crate::tailcat::read_tailcat_status_payload_for_paths(&state.paths, &state.tailcat_runtime);
    let port = remote::ssh_port_for_pairing(&easy.ports);
    let listening = remote::ssh_port_accepts_connections(port);
    let ts = remote::read_tailscale_status();
    let easy_state = if !easy.enabled {
        "Off"
    } else if easy.running {
        "Running"
    } else if easy.installing {
        "Installing"
    } else {
        "Stopped"
    };
    let ts_state = if ts.probe_error.is_some() {
        "Unknown"
    } else if !ts.installed {
        "Not found"
    } else if ts.running {
        "Up"
    } else {
        "Down"
    };
    json!({"tailscale":ts_state,"address":ts.ip,"easyConnect":easy_state,"ssh":if listening{"Listening"}else{"Not listening"},"sshPort":port})
}

fn inventory(state: &AppState) -> (Vec<Value>, Vec<String>) {
    let id = &state.metadata.server_id;
    let mut local = row(id, &super::this_computer_name(), "local", "This server");
    local["platform"] = json!(platform());
    local["state"] = json!("local");
    local["lastSeen"] = json!(now());
    local["agents"] = json!("Self");
    local["detail"]=json!("Local services only. A listening SSH port does not prove login. Easy Connect running does not prove reachability from another device.");
    let mut warnings = Vec::new();
    let links = server_links::read(&state.paths);
    let mut peers = BTreeMap::new();
    for pin in links.door.values() {
        peers.insert(
            pin.server_id.clone(),
            row(&pin.server_id, &pin.name, "computer", "Server link"),
        );
    }
    for (index, link) in links.outgoing.iter().enumerate() {
        if link.state == server_links::LinkState::Ended {
            continue;
        }
        let sid = link
            .server_id
            .clone()
            .unwrap_or_else(|| format!("pending-{index}"));
        let mut device = row(&sid, &link.name, "computer", "Server link");
        if link.state == server_links::LinkState::Pairing {
            device["state"] = json!("waiting");
            device["agents"] = json!("Approval needed");
        }
        peers.insert(sid, device);
    }
    let registered = registry::list();
    for c in &registered {
        let entry = peers
            .entry(c.server_id.clone())
            .or_insert_with(|| row(&c.server_id, &c.name, "computer", "Computer link"));
        entry["serverId"] = json!(c.server_id);
        entry["platform"] = json!(c.platform.as_deref().map(|p| match p {
            "windows" => "Windows",
            "macos" => "macOS",
            "linux" => "Linux",
            other => other,
        }));
        entry["agentAccess"] = json!(c.agent_access);
        if let Some(message) = c.waiting_message() {
            entry["detail"] = json!(message);
            entry["state"] = json!("waiting");
            entry["agents"] = json!("Approval needed");
        } else if !c.agent_access {
            entry["state"] = json!("off");
            entry["agents"] = json!("Off");
            entry["detail"] = json!("Agent access is off. No request was sent over this link.");
        } else {
            entry["agents"] = json!("On · unchecked");
        }
    }
    for sid in &links.access_off {
        if let Some(r) = peers.get_mut(sid) {
            r["agentAccess"] = json!(false);
            r["agents"] = json!("Off");
            r["state"] = json!("off");
        }
    }
    for (sid, _, ms) in super::read_known_computers(&state.paths.app_state_dir) {
        if let Some(v) = peers.get_mut(&sid) {
            v["lastRegistration"] = json!(chrono::DateTime::from_timestamp_millis(ms)
                .map(|t| t.to_rfc3339_opts(SecondsFormat::Secs, true)));
        }
    }
    let settings = crate::shared_settings_file::read_shared_settings_checked(&state.paths)
        .unwrap_or_else(|_| {
            warnings.push("Could not read saved computers.".into());
            None
        });
    for m in settings
        .as_ref()
        .and_then(|s| s["remoteMachines"].as_array())
        .into_iter()
        .flatten()
    {
        let mid = text(m, "id");
        if mid.is_empty() {
            continue;
        }
        let key = registered
            .iter()
            .find(|c| c.machine_id.as_deref() == Some(mid))
            .map(|c| c.server_id.clone())
            .unwrap_or_else(|| format!("saved-{mid}"));
        let r = peers
            .entry(key.clone())
            .or_insert_with(|| row(&key, text(m, "name"), "computer", "Saved"));
        r["machineId"] = json!(mid);
        r["route"] = json!(if text(m, "transport") == "easyConnect" {
            "Easy Connect"
        } else if !text(m, "wslDistribution").is_empty() {
            "WSL"
        } else {
            "SSH"
        });
        if !text(m, "wslDistribution").is_empty() {
            r["platform"] = json!(format!("WSL · {}", text(m, "wslDistribution")));
        }
        if m["disabled"] == true || m["agentAccess"] == false {
            r["state"] = json!("off");
            r["agents"] = json!(if m["disabled"] == true {
                "Disabled"
            } else {
                "Off"
            });
            r["agentAccess"] = json!(false);
        }
    }
    let mut devices = vec![local];
    for mut r in peers.into_values() {
        if r["state"] == "unknown" && r["serverId"].is_null() {
            r["detail"] =
                json!("Saved here, with no active registration. Check the connection in Remote.");
        }
        devices.push(r);
    }
    match crate::storage::open_gxserver_database(&state.paths)
        .and_then(|db| remote::RemotePairingRepository::new(&db).list_devices())
    {
        Ok(paired) => {
            for d in paired {
                if let Some(pin) = links.door.get(&d.id) {
                    if let Some(r) = devices.iter_mut().find(|r| r["id"] == pin.server_id) {
                        r["lastSeen"] = json!(d.last_seen_at);
                    }
                    continue;
                }
                let phone = matches!(
                    d.platform.to_ascii_lowercase().as_str(),
                    "ios" | "iphone" | "android" | "ipad" | "phone" | "mobile"
                );
                let mut r = row(
                    &format!("paired-{}", d.id),
                    &d.name,
                    if phone { "phone" } else { "paired" },
                    "Paired here",
                );
                r["platform"] = json!(d.platform);
                r["lastSeen"] = json!(d.last_seen_at);
                r["agents"] = json!(if phone { "N/A" } else { "Unknown" });
                if d.status == remote::PairedDeviceStatus::Legacy {
                    r["state"] = json!("legacy");
                    r["fix"] = json!("Pair this device again in Remote.");
                } else if let Some(t) = d
                    .last_seen_at
                    .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok())
                {
                    let age = Utc::now().signed_duration_since(t).num_seconds();
                    r["state"] = json!(if (0..300).contains(&age) {
                        "recent"
                    } else {
                        "stale"
                    });
                }
                r["detail"] = json!(if phone {
                    "Last authenticated contact here. Open Ghostex on the phone to check its own connections."
                } else {
                    "This pairing has no verified server identity. Last contact alone cannot prove agent access."
                });
                devices.push(r);
            }
        }
        Err(_) => warnings.push("Could not read paired devices.".into()),
    }
    (devices, warnings)
}

// Registration renewals are not proof of contact. Remember only actual replies for
// still-configured computers, for this process lifetime. Never cache credentials or addresses.
fn remember_contact(origin: &str, devices: &mut [Value]) {
    static CONTACT: OnceLock<Mutex<BTreeMap<(String, String), String>>> = OnceLock::new();
    let mut seen = CONTACT
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    seen.retain(|(source, id), _| source != origin || devices.iter().any(|d| d["id"] == *id));
    for row in devices.iter_mut().filter(|r| r["kind"] == "computer") {
        let key = (origin.to_owned(), text(row, "id").to_owned());
        if row["sessionList"] == true {
            seen.insert(key, text(row, "lastSeen").to_owned());
        } else if let Some(last) = seen.get(&key) {
            if text(row, "lastSeen") < last.as_str() {
                row["lastSeen"] = json!(last);
            }
        }
    }
}

pub(crate) async fn report(state: Arc<AppState>, run: bool) -> Result<Value, String> {
    static CAP: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let _permit = CAP
        .try_acquire()
        .map_err(|_| "Checks already running. Try again shortly.")?;
    let source = state.clone();
    let (mut devices, mut warnings) = tokio::task::spawn_blocking(move || inventory(&source))
        .await
        .map_err(|_| "Could not list devices.")?;
    if run {
        let mut jobs = tokio::task::JoinSet::new();
        let source = state.clone();
        jobs.spawn_blocking(move || (0, local_services(&source)));
        let mut todo = devices
            .iter()
            .enumerate()
            .filter(|(_, r)| r["agentAccess"] == true && r["state"] == "unknown")
            .map(|(i, r)| (i, r.clone()))
            .collect::<Vec<_>>();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(13);
        loop {
            while jobs.len() < 7 {
                let Some((i, mut r)) = todo.pop() else { break };
                jobs.spawn_blocking(move || {
                    if let Some(c) = registry::find(text(&r, "serverId"))
                        .filter(|c| c.agent_access && c.waiting.is_none())
                    {
                        probe::run(&c, &mut r);
                        if r["sessionList"] == true {
                            if remote::server_link_dialer::uses_live_tunnel(
                                &c.server_id,
                                &c.base_url,
                            ) {
                                r["easyConnect"] = json!("Reached");
                            }
                            if r["route"] == "SSH"
                                && c.machine_id.is_some()
                                && c.direction == super::Direction::Outbound
                            {
                                r["ssh"] = json!("Tunnel in use");
                            }
                        }
                    }
                    (i, r)
                });
            }
            match tokio::time::timeout_at(deadline, jobs.join_next()).await {
                Ok(Some(Ok((0, services)))) => {
                    let local = &mut devices[0];
                    for (key, v) in services.as_object().unwrap() {
                        local[key] = v.clone()
                    }
                    if local["easyConnect"] == "Stopped" {
                        local["state"] = json!("failed");
                        local["fix"]=json!("Easy Connect is enabled but stopped. Check the helper in Settings › Remote.");
                    }
                }
                Ok(Some(Ok((i, r)))) => devices[i] = r,
                Ok(Some(Err(_))) => warnings.push("A device check did not finish.".into()),
                Ok(None) => break,
                Err(_) => {
                    warnings.push("Time limit reached. Unfinished checks are unknown.".into());
                    break;
                }
            }
        }
    }
    remember_contact(&state.metadata.server_id, &mut devices);
    Ok(
        json!({"schemaVersion":1,"origin":state.metadata.server_id,"checkedAt":now(),"checked":run,"devices":devices,"warnings":warnings}),
    )
}
