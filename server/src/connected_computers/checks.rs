//! Owner-visible observations, from one computer at a time. Never accept a network address
//! from the caller, open an SSH connection, change a setting or chain a probe through a peer.
use super::{probe, registry};
use crate::{
    remote_access::{self as remote, server_links},
    server::AppState,
};
use chrono::{SecondsFormat, Utc};
use ghostex_pair_route::computer_key::{self, ComputerKey};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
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

pub(super) fn open_read_only(path: &std::path::Path) -> rusqlite::Result<rusqlite::Connection> {
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_millis(350))?;
    Ok(db)
}

fn local_services(state: &AppState) -> Value {
    use crate::tailcat;
    // Read just the stored switch and the running helper. The Settings status
    // payload also runs a version command and substitutes defaults on read errors.
    let easy = open_read_only(&state.paths.state_db_file)
        .ok()
        .and_then(|db| {
            tailcat::read_tailcat_state_or_default(&tailcat::TailcatRepository::new(&db)).ok()
        });
    let ports = easy
        .as_ref()
        .map(|e| e.ports.as_slice())
        .unwrap_or_default();
    let port = remote::ssh_port_for_pairing(ports);
    let listening = remote::ssh_port_accepts_connections(port);
    let ts = remote::read_tailscale_status();
    let easy_state = match easy {
        None => None,
        Some(e) if !e.enabled => Some("Off"),
        Some(_) if state.tailcat_runtime.snapshot().running => Some("Running"),
        Some(_) if tailcat::install::installation_status().running => Some("Installing"),
        Some(ref e) if state.tailcat_runtime.is_in_standby(&state.paths, e) => Some("Standby"),
        Some(_) => Some("Stopped"),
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

fn inventory(state: &AppState) -> (Instant, Vec<Value>, Vec<String>) {
    let id = &state.metadata.server_id;
    let mut local = row(id, &super::this_computer_name(), "local", "This server");
    local["platform"] = json!(platform());
    local["state"] = json!("local");
    local["lastSeen"] = json!(now());
    local["agents"] = json!("Self");
    local["detail"]=json!("Local services only. A listening SSH port does not prove login. Easy Connect running does not prove reachability from another device.");
    let mut warnings = Vec::new();
    let links = server_links::read_checked(&state.paths).unwrap_or_else(|_| {
        warnings.push("Could not read saved server links. Some computers may be missing.".into());
        Default::default()
    });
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
    let saved_servers = peers.keys().cloned().collect::<Vec<_>>();
    let (snapshot_at, registered) = registry::snapshot();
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
    // The normal settings reader repairs a corrupt file. A diagnostic must
    // leave the file alone and tell the owner if the list is incomplete.
    let settings = match std::fs::read(crate::shared_settings_file::shared_settings_path(
        &state.paths,
    )) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        result => {
            let parsed = result
                .ok()
                .and_then(|bytes| {
                    serde_json::from_slice::<Value>(
                        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
                    )
                    .ok()
                })
                .filter(|s| {
                    s.is_object()
                        && (s["remoteMachines"].is_null() || s["remoteMachines"].is_array())
                });
            if parsed.is_none() {
                warnings
                    .push("Could not read saved computers. Some computers may be missing.".into());
            }
            parsed
        }
    };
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
        let backup = if key.starts_with("saved-") {
            registry::diagnostic_tunnel(mid)
        } else {
            None
        };
        let r = peers
            .entry(key.clone())
            .or_insert_with(|| row(&key, text(m, "name"), "computer", "Saved"));
        r["machineId"] = json!(mid);
        r["route"] = json!(if text(m, "transport") == "easyConnect" {
            "Easy Connect"
        } else if !text(m, "wslDistribution").is_empty() {
            "WSL"
        } else if text(m, "sshHost")
            .trim_end_matches('.')
            .to_ascii_lowercase()
            .ends_with(".ts.net")
        {
            "SSH · Tailscale hostname"
        } else {
            "SSH"
        });
        if !text(m, "wslDistribution").is_empty() {
            r["platform"] = json!(format!("WSL · {}", text(m, "wslDistribution")));
        }
        if let Some((sid, _)) = backup {
            if !links.access_off.contains(&sid) {
                r["serverId"] = json!(sid);
                r["routeOnly"] = json!(true);
                r["detail"]=json!("Backup tunnel. A health reply proves Ghostex answered, not the server identity or agent access.");
            }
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
    // Keep an approved saved server link separate when the desktop has also
    // registered an SSH machine to this same server.
    for sid in saved_servers {
        let Some(current) = peers.get(&sid) else {
            continue;
        };
        if current["machineId"].is_null() {
            continue;
        }
        let mut other = row(
            &format!("link-{sid}"),
            text(current, "name"),
            "computer",
            "Server link",
        );
        other["serverId"] = json!(sid);
        other["routeOnly"] = json!(true);
        other["detail"] = json!(
            "Saved server link. Only an existing approved Easy Connect tunnel can be checked."
        );
        if current["agentAccess"] != true || links.access_off.contains(&sid) {
            other["state"] = json!("off");
            other["agents"] = json!("Off");
        }
        peers.insert(format!("link-{sid}"), other);
    }
    let mut devices = vec![local];
    for mut r in peers.into_values() {
        if r["state"] == "unknown" && r["serverId"].is_null() {
            r["detail"] =
                json!("Saved here, with no active registration. Check the connection in Devices.");
        }
        devices.push(r);
    }
    match open_read_only(&state.paths.state_db_file)
        .map_err(anyhow::Error::from)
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
                    r["fix"] = json!("Pair this device again in Devices.");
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
    (snapshot_at, devices, warnings)
}

// Only a verified reply counts. Remember the saved machine id alongside the
// server, so expiry of a short-lived registration doesn't lose the observation.
// A different server registering for the same machine must not inherit it.
struct Contact {
    machine: Option<String>,
    machine_snapshot: Instant,
    at: chrono::DateTime<Utc>,
    recorded: Instant,
}

fn remember_contact(origin: &str, snapshot_at: Instant, devices: &mut [Value]) {
    static CONTACT: OnceLock<Mutex<BTreeMap<(String, String), Contact>>> = OnceLock::new();
    let mut seen = CONTACT
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    // An older report can finish after another one verified a new computer.
    // Only prune records this inventory could have observed. The timestamp
    // shown to users is wall time rounded to seconds, so use monotonic time.
    let recorded = Instant::now();
    seen.retain(|(source, id), observation| {
        source != origin
            || observation.recorded >= snapshot_at
            || devices.iter().any(|d| {
                d["id"] == *id
                    || (d["serverId"].is_null()
                        && observation
                            .machine
                            .as_deref()
                            .is_some_and(|mid| d["machineId"] == mid))
            })
    });
    for row in devices.iter_mut().filter(|r| r["kind"] == "computer") {
        let machine = row["machineId"].as_str();
        let key = (origin.to_owned(), text(row, "id").to_owned());
        let reported = text(row, "lastSeen").parse::<chrono::DateTime<Utc>>().ok();
        if let (true, Some(at)) = (row["sessionList"] == true, reported) {
            let contact = seen.entry(key.clone()).or_insert(Contact {
                machine: None,
                machine_snapshot: snapshot_at,
                at,
                recorded,
            });
            // Registration order decides which machine owns the contact.
            // Completion time only protects it from stale pruning.
            if snapshot_at >= contact.machine_snapshot {
                contact.machine = machine.map(str::to_owned);
                contact.machine_snapshot = snapshot_at;
            }
            contact.at = at.max(contact.at);
            contact.recorded = recorded;
        }
        let known = seen.get(&key).or_else(|| {
            if row["serverId"].is_string() {
                return None;
            }
            let mid = machine?;
            // Overlapping reports can verify different servers for one saved
            // machine. After expiry prefer its newest verified association.
            seen.iter()
                .filter(|((source, _), c)| source == origin && c.machine.as_deref() == Some(mid))
                .map(|(_, c)| c)
                .max_by_key(|c| (c.machine_snapshot, c.at))
        });
        if let Some(contact) = known {
            if reported.is_none_or(|at| at < contact.at) {
                row["lastSeen"] = json!(contact.at.to_rfc3339_opts(SecondsFormat::Secs, true));
            }
        }
    }
}

pub(crate) async fn report(state: Arc<AppState>, run: bool) -> Result<Value, String> {
    static CAP: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let permit = Arc::new(
        CAP.try_acquire()
            .map_err(|_| "Checks already running. Try again shortly.")?,
    );
    let source = state.clone();
    let (snapshot_at, mut devices, mut warnings) =
        tokio::task::spawn_blocking(move || inventory(&source))
            .await
            .map_err(|_| "Could not list devices.")?;
    if run {
        let mut jobs = tokio::task::JoinSet::new();
        let source = state.clone();
        // Dropping a JoinSet cannot cancel a running blocking task. Keep its
        // slot until the bounded process helper has killed and reaped the child.
        let slot = permit.clone();
        jobs.spawn_blocking(move || {
            let _slot = slot;
            (0, local_services(&source))
        });
        let mut todo = devices
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                (r["agentAccess"] == true || r["routeOnly"] == true) && r["state"] == "unknown"
            })
            .map(|(i, r)| (i, r.clone()))
            .collect::<Vec<_>>();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(13);
        loop {
            while jobs.len() < 7 {
                let Some((i, mut r)) = todo.pop() else { break };
                let slot = permit.clone();
                jobs.spawn_blocking(move || {
                    let _slot = slot;
                    if let Some(c) = registry::find(text(&r, "serverId"))
                        .filter(|c| c.agent_access && c.waiting.is_none())
                    {
                        if r["routeOnly"] == true {
                            let url = match r["machineId"].as_str() {
                                Some(mid) => registry::diagnostic_tunnel(mid)
                                    .filter(|(id, _)| id == &c.server_id)
                                    .map(|(_, url)| url),
                                None => {
                                    remote::server_link_dialer::diagnostic_address(&c.server_id)
                                }
                            };
                            if let Some(url) = url {
                                match probe::health(&url) {
                                    Some(true) => {
                                        r["routeResult"] = json!("Ghostex answered");
                                        r["lastSeen"] = json!(now());
                                    }
                                    Some(false) => {
                                        r["routeResult"] = json!("No response");
                                        r["state"] = json!("failed");
                                        r["agents"] = json!("Route failed");
                                        r["fix"]=json!("Reconnect this saved route in Devices and check it again.");
                                    }
                                    None => {}
                                }
                            }
                            return (i, r);
                        }
                        if c.machine_id.as_deref() != r["machineId"].as_str()
                            && r["machineId"].is_string()
                        {
                            return (i, r);
                        }
                        probe::run(&c, &mut r);
                        if r["sessionList"] == true {
                            if remote::server_link_dialer::uses_live_tunnel(
                                &c.server_id,
                                &c.base_url,
                            ) {
                                r["easyConnect"] = json!("Reached");
                            }
                            if text(&r,"route").starts_with("SSH")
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
                    if local["easyConnect"].is_null() {
                        warnings.push("Could not read the Easy Connect settings.".into());
                    }
                    if local["easyConnect"] == "Stopped" {
                        local["state"] = json!("failed");
                        local["fix"]=json!("Easy Connect is enabled but stopped. Check the helper in Settings › Devices.");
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
    for r in devices.iter_mut().skip(1) {
        if r["routeResult"].is_null() {
            r["routeResult"] = json!(match r["state"].as_str() {
                Some("off" | "waiting") => "Skipped",
                _ if r["kind"] == "phone" || r["kind"] == "paired" => "Last contact only",
                _ => "Untested",
            });
        }
        if r["routeOnly"] == true && r["routeResult"] == "Ghostex answered" {
            r["agents"] = json!("Agent untested");
        }
        if r["routeResult"] == "Reached" && r["sessionList"] != true {
            r["lastSeen"] = json!(now());
        }
    }
    remember_contact(&state.metadata.server_id, snapshot_at, &mut devices);
    let source = state.clone();
    let key = tokio::task::spawn_blocking(move || own_key(&source))
        .await
        .ok()
        .flatten();
    Ok(
        json!({"pairVersion":1,"meshVersion":1,"schemaVersion":1,"origin":state.metadata.server_id,"computerKey":key,"checkedAt":now(),"checked":run,"devices":devices,"warnings":warnings}),
    )
}

/// The key this computer pairs with, signed as its own, so an app that is connected here can tell
/// which pairing on its computer is this one's (packages/pair-route/src/computer_key.rs).
fn own_key(state: &AppState) -> Option<ComputerKey> {
    let key = remote::computer_pairing::load_or_create_device_key(&state.paths).ok()?;
    let payload = computer_key::payload(&state.metadata.server_id);
    Some(ComputerKey {
        public_key: remote::computer_pairing::device_public_key(&key).ok()?,
        signature: remote::computer_pairing::device_sign(&key, &payload).ok()?,
    })
}
