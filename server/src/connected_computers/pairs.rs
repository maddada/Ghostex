//! CDXC:RemotePairing 2026-12-20 DECISION:
//! Q2061, direct with the main computer as backup. Each computer's owner
//! authorizes the same pair. The main computer copies encrypted bytes only.
//! A pair never turns into an SSH login, an owner token or a chain of relays.
//!
//! CDXC:RemotePairing 2026-12-26 DECISION:
//! User, of their phone (W928, "Yes, one approval for all"): "i want my phone to access all the
//! machines without needing to pair with each machine. just pairing with one of those in the mesh
//! should be enough." So a phone the owner's app let in gets on every computer of the mesh what a
//! paired phone has, a sign-in over SSH included (packages/pair-route/src/phones.rs). The rule
//! above stays as it is for the computers: they still get no sign-in and no owner token on each
//! other.
pub(super) use super::saved_computers::{Known, Peer};
use super::{
    registry, relay,
    saved_computers::{is_telling, Marks, SshConfig},
};
use crate::{
    paths::GxserverPaths,
    remote_access::server_links::LinksFile,
    security::{Principal, SecurityState},
};
use anyhow::{bail, ensure, Context, Result};
use ghostex_pair_route::{
    easy, Connections, End, Handler, Identity, NoAnswer, Pair, Permit, Recorded, RevokeKind, Ways,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    net::{IpAddr, TcpListener},
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

pub(crate) const ENDPOINT: &str = "/api/approvedComputerPair";
pub(crate) const OWNER_SESSION_HEADER: &str = "x-ghostex-owner-session";
const UPDATE: &str =
    "Update Ghostex on all three computers to use direct connections with a backup.";
type Id = [u8; 32];
pub(super) type Reply = (u16, Option<String>, Vec<u8>);

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    pair: Pair,
    hub_id: String,
    hub_name: String,
    // CDXC:RemotePairing 2026-12-20 DECISION: New pairs are opt-in. Keep the
    // pair and its veto even if a saved switch is missing or malformed.
    #[serde(default, deserialize_with = "explicit_access")]
    enabled: bool,
    #[serde(default)]
    local: Option<Identity>,
    #[serde(default)]
    backup_removed: bool,
    #[serde(default)]
    saved_hub: Option<String>,
    #[serde(default)]
    saved_other: Option<String>,
    #[serde(default)]
    settings_recovery: Option<String>,
    #[serde(default)]
    saved_ends: [Option<String>; 2],
    #[serde(default)]
    hub_owner_device_id: Option<String>,
    #[serde(default)]
    hub_paired_device_id: Option<String>,
}
fn explicit_access<'de, D: serde::Deserializer<'de>>(input: D) -> Result<bool, D::Error> {
    Ok(Value::deserialize(input)?.as_bool() == Some(true))
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalNode {
    server_id: String,
    name: String,
    address: std::net::SocketAddr,
}
impl<'de> Deserialize<'de> for LocalNode {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Direct {
                #[serde(rename = "serverId")]
                server_id: String,
                name: String,
                address: std::net::SocketAddr,
            },
            Legacy {
                public: LegacyPublic,
            },
        }
        #[derive(Deserialize)]
        struct LegacyPublic {
            #[serde(rename = "serverId")]
            server_id: String,
            name: String,
            address: std::net::SocketAddr,
        }
        match Wire::deserialize(deserializer)? {
            Wire::Direct {
                server_id,
                name,
                address,
            } => Ok(Self {
                server_id,
                name,
                address,
            }),
            Wire::Legacy { public } => Ok(Self {
                server_id: public.server_id,
                name: public.name,
                address: public.address,
            }),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct PendingRemoval {
    id: Id,
    servers: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Store {
    me: LocalNode,
    entries: Vec<Entry>,
    #[serde(skip)]
    pending: Option<(Identity, Id, Instant)>,
    #[serde(default)]
    retired: std::collections::BTreeSet<Id>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pending_removals: Vec<PendingRemoval>,
    #[serde(default)]
    known_machines: BTreeMap<String, String>,
}
struct State {
    path: PathBuf,
    paths: GxserverPaths,
    data: Store,
    connections: Arc<Connections>,
}
static NODE: Mutex<Option<State>> = Mutex::new(None);
static INIT: Mutex<()> = Mutex::new(());
static RESTORE_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn node() -> std::sync::MutexGuard<'static, Option<State>> {
    NODE.lock().unwrap_or_else(|e| e.into_inner())
}
#[cfg(test)]
pub(crate) fn reset_for_tests() {
    let old = node().take();
    if let Some(state) = old {
        state.connections.close_all();
    }
    RESTORE_FAILED.store(false, std::sync::atomic::Ordering::SeqCst);
    tickets().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

// Other settings readers may already have replaced damaged bytes with an
// older backup or defaults. Require a fresh switch-on after that repair.
pub(super) fn settings_recovery(paths: &GxserverPaths) -> Option<String> {
    let path = crate::shared_settings_file::shared_settings_path(paths);
    ghostex_paths::settings_file::newest_corrupt_copy(&path)
        .and_then(|p| p.file_name()?.to_str().map(str::to_owned))
}

/// Persistent Agent-access veto check that survives desktop close, 180s lease expiry and restarts.
/// Fails closed if `server-links.json`, `native-sidebar-settings.json`, or server-id mapping files
/// exist but cannot be read or parsed.
fn access_permitted(
    paths: &GxserverPaths,
    peer: &Peer,
    saved_other: Option<&str>,
    recovery: Option<&str>,
    known_machines: &BTreeMap<String, String>,
) -> bool {
    access_check(paths, peer, saved_other, recovery, known_machines).is_ok()
}

// Keep error details in the owner's switch-on response. Peer calls get
// only the boolean decision, never a list of saved computer names.
fn access_check(
    paths: &GxserverPaths,
    peer: &Peer,
    saved_other: Option<&str>,
    recovery: Option<&str>,
    known_machines: &BTreeMap<String, String>,
) -> Result<(), Option<String>> {
    let links = crate::remote_access::server_links::read_checked(paths).map_err(|_| None)?;
    saved_access_check(paths, peer, &links, saved_other, recovery, known_machines)?;
    let server_id = peer.server_id.as_str();
    if !registry::switch_permits(server_id) || links.access_off.contains(server_id) {
        return Err(None);
    }
    Ok(())
}

/// What this computer's Saved computers say about `peer`. The error names the entry that says no.
///
/// CDXC:RemotePairing 2026-12-29 DECISION:
/// User, of agents blocked on all their computers by one saved VM that was switched off: "man it's switched off, why is this bug there? pls fix it ok?" An entry that is switched off speaks for its own computer only. With no server id recorded for it, that is the one that shares its address, name or key (saved_computers.rs), and one that matches nobody blocks nobody, also when its Agent access is off as well. As soon as it is known to be a connected computer, it blocks that one. An entry that is on with Agent access off and no known id still blocks everyone, and so do damaged entries, ids and files.
fn saved_access_check(
    paths: &GxserverPaths,
    peer: &Peer,
    links: &LinksFile,
    saved_other: Option<&str>,
    recovery: Option<&str>,
    known_machines: &BTreeMap<String, String>,
) -> Result<(), Option<String>> {
    let server_id = peer.server_id.as_str();
    let path = crate::shared_settings_file::shared_settings_path(paths);
    let bytes = match std::fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err(None),
    };
    if settings_recovery(paths).as_deref() != recovery {
        return Err(None);
    }
    let Some(bytes) = bytes else {
        return (saved_other.is_none() && !known_machines.contains_key(server_id))
            .then_some(())
            .ok_or(None);
    };
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let Ok(Value::Object(settings)) = serde_json::from_slice(bytes) else {
        return Err(None);
    };
    let Some(machines) = settings.get("remoteMachines") else {
        return (saved_other.is_none() && !known_machines.contains_key(server_id))
            .then_some(())
            .ok_or(None);
    };
    let Some(rows) = machines.as_array() else {
        return Err(None);
    };
    let mut identities = registry::registered_machine_ids();
    if let Some(mid) = saved_other {
        identities.push((mid.to_owned(), server_id.to_owned()));
    }
    identities.extend(
        known_machines
            .iter()
            .map(|(sid, mid)| (mid.clone(), sid.clone())),
    );
    let first_ids_path = paths.app_state_dir.join("computer-first-server-ids.json");
    match std::fs::read(first_ids_path) {
        Ok(bytes) => {
            let Ok(map) = serde_json::from_slice::<BTreeMap<String, Value>>(&bytes) else {
                return Err(None);
            };
            for (mid, val) in map {
                let Some(sid) = val["serverId"].as_str() else {
                    return Err(None);
                };
                identities.push((mid, sid.to_owned()));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(None),
    }
    match std::fs::read(paths.app_state_dir.join("owner-session-pins.json")) {
        Ok(bytes) => {
            let Ok(pins) = serde_json::from_slice::<BTreeMap<String, String>>(&bytes) else {
                return Err(None);
            };
            identities.extend(pins);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(None),
    }
    // The ids recorded for an entry, by whoever has connected there.
    let recorded =
        |row: &Value| -> Vec<String> {
            let mid = row["id"].as_str().filter(|mid| !mid.is_empty());
            let own = row["serverId"].as_str().into_iter();
            own.chain(identities.iter().filter_map(|(machine, sid)| {
                (Some(machine.as_str()) == mid).then_some(sid.as_str())
            }))
            .map(str::to_owned)
            .collect()
        };
    let mut config = None;
    let mut marks = None;
    for row in rows {
        let mid = row["id"].as_str().filter(|mid| !mid.is_empty());
        let candidates = recorded(row);
        let unmapped = candidates.is_empty();
        let mut includes_peer = false;
        let mut other = false;
        let mut invalid = false;
        for sid in &candidates {
            includes_peer |= sid == server_id;
            other |= sid != server_id;
            invalid |= !registry::is_server_id(sid);
        }
        let restricted = row.get("agentAccess").is_some_and(|v| v != true)
            || row.get("disabled").is_some_and(|v| v != false);
        includes_peer |= restricted && row["computerServerId"] == server_id;
        // Disagreement between two unrelated ids is irrelevant.
        if !includes_peer && !invalid && !unmapped {
            continue;
        }
        let switched_off = row["disabled"] == true
            && row.get("serverId").is_none()
            && row.get("agentAccess").is_none_or(Value::is_boolean)
            && mid.is_some()
            && is_telling(row);
        if switched_off && unmapped && !includes_peer {
            if config.is_none() {
                config = Some(SshConfig::read().map_err(|_| None)?);
            }
            let config = config.get_or_insert_default();
            let peer_marks = marks.get_or_insert_with(|| {
                let entries = rows.iter().filter(|row| {
                    row["computerServerId"] == server_id
                        || recorded(row).iter().any(|id| id == server_id)
                });
                Marks::of_peer(peer, links, entries, config)
            });
            // Also with another id in `computerServerId`: a computer set up again gets a new one.
            if !peer_marks.share(&Marks::of_entry(row, config)) {
                continue;
            }
        }
        let never_connected = unmapped
            && mid.is_some()
            && row.get("serverId").is_none()
            && row.get("agentAccess").is_none();
        if restricted || invalid || (includes_peer && other) || (unmapped && !never_connected) {
            let name = row["name"]
                .as_str()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .or(mid)
                .map(|n| n.chars().filter(|c| !c.is_control()).take(100).collect());
            return Err(name);
        }
    }
    Ok(())
}

/// This computer's own vetoes for a mesh link to `peer`: its saved computers, server links and
/// the app's switches. The same ones an approved pair answers to. The error names the entry in
/// Saved computers that says no, when one does.
pub(super) fn saved_access_permits(
    paths: &GxserverPaths,
    mut peer: Peer,
    recovery: Option<&str>,
) -> Result<(), Option<String>> {
    let (known, off) = {
        let guard = node();
        match guard.as_ref() {
            Some(state) => {
                let mut off = false;
                for entry in &state.data.entries {
                    let other = entry.other(&state.data.me);
                    if let Some(other) = other.filter(|o| o.server_id == peer.server_id) {
                        off |= !entry.enabled;
                        peer.also(other);
                    }
                }
                (state.data.known_machines.clone(), off)
            }
            // A pair file that didn't load may hold a switch that is off.
            None if RESTORE_FAILED.load(std::sync::atomic::Ordering::SeqCst) => return Err(None),
            None => Default::default(),
        }
    };
    if off {
        return Err(None);
    }
    access_check(paths, &peer, None, recovery, &known)
}

/// This computer as the pair listener names it, with the listener up. One without Tailscale gets a
/// stand-in for its address ([`easy::stand_in_address`]): the others come through its Easy Connect
/// door. It gets its Tailscale address here once it has one.
pub(super) fn local_node(
    paths: &GxserverPaths,
    server: &str,
) -> Result<(String, std::net::SocketAddr)> {
    start_anywhere(paths, server, true)?;
    let without = |state: &State| easy::no_tailscale(state.data.me.address.ip());
    if node().as_ref().is_some_and(without) {
        if let Some(ip) = this_tailnet_ip().filter(|ip| tailnet(*ip)) {
            let mut guard = node();
            let state = guard.as_mut().context("Pair state unavailable.")?;
            if without(state) {
                state.data.me.address.set_ip(ip);
                save(&state.path, &state.data)?;
            }
        }
    }
    let guard = node();
    let me = &guard.as_ref().context("Pair state unavailable.")?.data.me;
    Ok((me.name.clone(), me.address))
}

/// Where this computer's pair listener is on Tailscale now, if it has Tailscale.
pub(super) fn tailscale_address() -> Option<std::net::SocketAddr> {
    let mut address = node().as_ref()?.data.me.address;
    if easy::no_tailscale(address.ip()) {
        address.set_ip(this_tailnet_ip().filter(|ip| tailnet(*ip))?);
    }
    Some(address)
}

/// Where this computer's pair listener can be reached over Tailscale right now, asked anew.
/// `Err` when Tailscale didn't say, or while it is there and the listener isn't: that one starts
/// when this computer is connected for the first time.
pub(super) fn tailscale_now() -> std::result::Result<Option<std::net::SocketAddr>, ()> {
    let port = node().as_ref().map(|state| state.data.me.address.port());
    match (tailnet_ip_now()?.filter(|ip| tailnet(*ip)), port) {
        (Some(ip), Some(port)) => Ok(Some(std::net::SocketAddr::new(ip, port))),
        (Some(_), None) => Err(()),
        (None, _) => Ok(None),
    }
}

/// What the pair listener does, for the listener behind this computer's Easy Connect door.
pub(super) fn incoming() -> (impl Handler, Option<Arc<Connections>>) {
    let connections = node().as_ref().map(|state| state.connections.clone());
    (Incoming, connections)
}

pub(super) fn close_link(id: &Id) {
    let connections = node().as_ref().map(|state| state.connections.clone());
    if let Some(connections) = connections {
        connections.close_pair(id);
    }
}

/// Ends the calls under way over approved pairs with `server`; the pairs themselves stay.
pub(super) fn close_links_to(server: &str) {
    let ids: Vec<Id> = node().as_ref().map_or_else(Vec::new, |state| {
        let mut entries = state.data.entries.iter();
        let me = &state.data.me;
        entries
            .by_ref()
            .filter(|e| e.other(me).is_some_and(|p| p.server_id == server))
            .map(|e| e.pair.id)
            .collect()
    });
    for id in &ids {
        close_link(id);
    }
}

pub(crate) fn machine_exists_in_settings(paths: &GxserverPaths, machine_id: &str) -> bool {
    crate::shared_settings_file::read_shared_settings_checked(paths)
        .ok()
        .flatten()
        .and_then(|s| {
            s["remoteMachines"]
                .as_array()
                .map(|rows| rows.iter().any(|r| r["id"].as_str() == Some(machine_id)))
        })
        .unwrap_or(false)
}
/// The server ids of the computers saved and turned on in this computer's settings. `None` when one of them has none
/// yet (the desktop app records it once it has connected there): any computer asked about could be that one, and a
/// phone must not say a direction is missing when it is made.
pub(super) fn saved_server_ids(paths: &GxserverPaths) -> Option<Vec<String>> {
    crate::shared_settings_file::read_shared_settings(paths)
        .as_ref()
        .and_then(|settings| settings["remoteMachines"].as_array())
        .into_iter()
        .flatten()
        .filter(|machine| machine["disabled"].as_bool() != Some(true))
        .map(|machine| {
            machine["computerServerId"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_string)
        })
        .collect()
}

/// The server id this computer's settings keep for one saved computer, once the desktop app has connected there.
pub(super) fn saved_server_id(paths: &GxserverPaths, machine_id: &str) -> Option<String> {
    let settings = crate::shared_settings_file::read_shared_settings_arc(paths)?;
    settings["remoteMachines"]
        .as_array()?
        .iter()
        .find(|machine| machine["id"].as_str() == Some(machine_id))?["computerServerId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

fn file(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join("pairing").join("approved-pairs.json")
}

pub(super) fn tailnet(ip: IpAddr) -> bool {
    matches!(ip,IpAddr::V4(v) if v.octets()[0]==100 && (64..128).contains(&v.octets()[1]))
        || (cfg!(test) && ip.is_loopback())
}

/// The address this computer listens on for its pairs.
#[cfg(not(test))]
fn this_tailnet_ip() -> Option<IpAddr> {
    tailnet_ip_now().ok().flatten()
}
#[cfg(not(test))]
fn tailnet_ip_now() -> std::result::Result<Option<IpAddr>, ()> {
    let status = crate::remote_access::read_tailscale_status();
    let ip = status.ip.and_then(|s| s.parse::<IpAddr>().ok());
    match ip {
        None if status.running || status.probe_error.is_some() => Err(()),
        ip => Ok(ip),
    }
}
#[cfg(test)]
fn tailnet_ip_now() -> std::result::Result<Option<IpAddr>, ()> {
    Ok(this_tailnet_ip())
}
/// The tests open real connections between pairs, and a computer without Tailscale (a contributor's,
/// GitHub's) has no tailnet address to open them on. tests/private_mesh.py runs on one that has.
#[cfg(test)]
fn this_tailnet_ip() -> Option<IpAddr> {
    match std::env::var("GX_MESH_TEST_ADDRESS") {
        Ok(address) => address.parse().ok(),
        Err(_) => Some(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)),
    }
}

fn validate_distinct_hosts(pair: &Pair, allow_same_ip: bool) -> Result<()> {
    if !allow_same_ip {
        let [a, b] = &pair.ends;
        ensure!(
            a.address.ip() != b.address.ip()
                && a.address.ip() != pair.hub.ip()
                && b.address.ip() != pair.hub.ip(),
            "Choose three different computers on Tailscale."
        );
    }
    Ok(())
}

/// Checks that `server_id` is already saved on the main computer with the identity it knows:
/// either an active outbound `remoteMachines` entry whose live registration and saved server-id
/// records (`computer-first-server-ids.json`, `owner-session-pins.json`) agree on `server_id`,
/// or a linked server link in `server-links.json`. Returns the `remoteMachines[].id` when saved
/// there.
fn saved_computer_on_main(paths: &GxserverPaths, server_id: &str) -> Result<Option<String>> {
    if let Some(computer) =
        registry::find(server_id).filter(|c| c.direction == registry::Direction::Outbound)
    {
        if let Some(mid) = computer.machine_id.as_deref().filter(|m| !m.is_empty()) {
            let settings = crate::shared_settings_file::read_shared_settings_checked(paths)
                .ok()
                .flatten();
            let machines = settings
                .as_ref()
                .and_then(|s| s["remoteMachines"].as_array());
            let saved = machines.is_some_and(|rows| {
                rows.iter()
                    .any(|r| r["id"].as_str() == Some(mid) && r["disabled"] != true)
            });
            if saved {
                let first_ids_path = paths.app_state_dir.join("computer-first-server-ids.json");
                match std::fs::read(&first_ids_path) {
                    Ok(bytes) => {
                        let map: BTreeMap<String, Value> = serde_json::from_slice(&bytes)
                            .context("Could not verify saved computer identities.")?;
                        if let Some(recorded) = map.get(mid).and_then(|v| v["serverId"].as_str()) {
                            ensure!(
                                recorded == server_id,
                                "A saved computer's identity does not match. Check Devices again."
                            );
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => bail!("Could not verify saved computer identities."),
                }
                let pins_path = paths.app_state_dir.join("owner-session-pins.json");
                match std::fs::read(&pins_path) {
                    Ok(bytes) => {
                        let pins: BTreeMap<String, String> = serde_json::from_slice(&bytes)
                            .context("Could not verify saved computer identities.")?;
                        if let Some(pinned) = pins.get(mid) {
                            ensure!(
                                pinned == server_id,
                                "A saved computer's identity does not match. Check Devices again."
                            );
                        }
                        if let Some(rows) = machines {
                            let conflict = rows.iter().any(|r| {
                                r["id"].as_str().is_some_and(|other| {
                                    other != mid
                                        && r["disabled"] != true
                                        && pins.get(other).is_some_and(|s| s == server_id)
                                })
                            });
                            ensure!(
                                !conflict,
                                "A saved computer's identity does not match. Check Devices again."
                            );
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => bail!("Could not verify saved computer identities."),
                }
                return Ok(Some(mid.to_owned()));
            }
        }
    }
    if let Ok(links) = crate::remote_access::server_links::read_checked(paths) {
        if links
            .outgoing_for_server(server_id)
            .is_some_and(|l| l.state == crate::remote_access::server_links::LinkState::Linked)
        {
            return Ok(None);
        }
    }
    bail!("Save and connect both computers on the main computer first.");
}

fn save(path: &std::path::Path, data: &Store) -> Result<()> {
    let bytes = serde_json::to_vec(data).map_err(|_| anyhow::anyhow!("Couldn't save the pair."))?;
    crate::remote_access::server_links::write_private(path, &bytes);
    let written = std::fs::read(path).map_err(|_| anyhow::anyhow!("Couldn't save the pair."))?;
    ensure!(written == bytes, "Couldn't save the pair.");
    Ok(())
}

pub(crate) fn restore(paths: &GxserverPaths, server: &str) {
    if file(paths).is_file() && start(paths, server).is_err() {
        RESTORE_FAILED.store(true, std::sync::atomic::Ordering::SeqCst);
        eprintln!(
            "[gxserver] approved-pairs.json could not be loaded; blocking computer agent access until it is fixed or removed"
        );
    }
}
const NO_TAILSCALE: &str = "Connect your computers to Tailscale first.";

/// Approved pairs reach each other over Tailscale only.
fn start(paths: &GxserverPaths, server: &str) -> Result<()> {
    start_anywhere(paths, server, false)?;
    let guard = node();
    let me = guard.as_ref().map(|state| state.data.me.address.ip());
    ensure!(!me.is_some_and(easy::no_tailscale), NO_TAILSCALE);
    Ok(())
}

fn start_anywhere(paths: &GxserverPaths, server: &str, without_tailscale: bool) -> Result<()> {
    let _guard = INIT.lock().unwrap_or_else(|e| e.into_inner());
    let path = file(paths);
    if let Some(state) = node().as_ref() {
        ensure!(state.path == path, "Different computer profile.");
        return Ok(());
    }
    let (data, listener) = match std::fs::read(&path) {
        Ok(bytes) => {
            let data: Store = serde_json::from_slice(&bytes)
                .map_err(|_| anyhow::anyhow!("Could not read saved computer pairs."))?;
            ensure!(
                data.me.server_id == server && tailnet(data.me.address.ip()),
                "This link belongs to a different computer."
            );
            for row in &data.entries {
                row.pair
                    .validate()
                    .map_err(|_| anyhow::anyhow!("Invalid computer pair."))?;
                validate_distinct_hosts(&row.pair, cfg!(test))?;
                ensure!(
                    !data.retired.contains(&row.pair.id)
                        && row.pair.ends.iter().all(|e| tailnet(e.address.ip()))
                        && tailnet(row.pair.hub.ip()),
                    "Invalid pair"
                );
                ensure!(
                    row.other(&data.me).is_some()
                        || (row.local.is_none()
                            && row.hub_id == server
                            && row.pair.hub == data.me.address),
                    "Wrong endpoint"
                );
            }
            // Always load the deny rules, including during startup before
            // Tailscale has brought up its interface.
            let listener = TcpListener::bind(data.me.address).ok();
            (data, listener)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let (listener, address) = match this_tailnet_ip().filter(|ip| tailnet(*ip)) {
                Some(ip) => {
                    let listener = TcpListener::bind((ip, 0)).map_err(|_| {
                        anyhow::anyhow!("Could not start the computer pair listener.")
                    })?;
                    let address = listener.local_addr().map_err(|_| {
                        anyhow::anyhow!("Could not start the computer pair listener.")
                    })?;
                    (Some(listener), address)
                }
                None if without_tailscale => (None, easy::stand_in_address()?),
                None => bail!(NO_TAILSCALE),
            };
            let me = LocalNode {
                server_id: server.to_owned(),
                name: super::this_computer_name(),
                address,
            };
            let data = Store {
                me,
                entries: vec![],
                pending: None,
                retired: Default::default(),
                pending_removals: vec![],
                known_machines: Default::default(),
            };
            save(&path, &data)?;
            (data, listener)
        }
        Err(_) => bail!("Could not read saved computer pairs."),
    };
    let connections = Arc::new(Connections::default());
    *node() = Some(State {
        path,
        data,
        paths: paths.clone(),
        connections: connections.clone(),
    });
    RESTORE_FAILED.store(false, std::sync::atomic::Ordering::SeqCst);
    std::thread::Builder::new()
        .name("gx-pair-listen".into())
        .spawn(move || {
            let mut first = listener;
            loop {
                let bind = || TcpListener::bind(tailscale_address()?).ok();
                if let Some(socket) = first.take().or_else(bind) {
                    let _ = ghostex_pair_route::listen_with_connections(
                        socket,
                        Arc::new(Incoming),
                        connections.clone(),
                    );
                }
                std::thread::sleep(Duration::from_secs(20));
            }
        })
        .map_err(|_| anyhow::anyhow!("Could not start the computer pair listener."))?;
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HubEndsState {
    Active,
    Disabled,
    Removed,
}

impl Entry {
    // A saved connection and the main computer's pairing can be removed
    // independently. A missing or disabled saved hub or a removed paired
    // computer cannot forward traffic.
    fn backup_allowed(&self, paths: &GxserverPaths) -> bool {
        if self.backup_removed {
            return false;
        }
        if let Some(machine) = &self.saved_hub {
            let ok = crate::shared_settings_file::read_shared_settings_checked(paths)
                .ok()
                .flatten()
                .and_then(|s| {
                    s["remoteMachines"].as_array().map(|rows| {
                        rows.iter()
                            .any(|r| r["id"] == *machine && r["disabled"] != true)
                    })
                })
                .unwrap_or(false);
            if !ok {
                return false;
            }
        }
        if let Some(device_id) = &self.hub_paired_device_id {
            let paired = super::checks::open_read_only(&paths.state_db_file)
                .ok()
                .and_then(|db| {
                    crate::remote_access::RemotePairingRepository::new(&db)
                        .find_device(device_id)
                        .ok()
                        .flatten()
                })
                .is_some_and(|d| {
                    d.status == crate::remote_access::PairedDeviceStatus::Paired
                        && d.api_token_hash.is_none()
                });
            if !paired {
                return false;
            }
        }
        true
    }

    fn hub_ends_state(&self, paths: &GxserverPaths) -> HubEndsState {
        if !self.saved_ends.iter().any(Option::is_some) {
            return HubEndsState::Active;
        }
        let Ok(Some(settings)) = crate::shared_settings_file::read_shared_settings_checked(paths)
        else {
            return HubEndsState::Disabled;
        };
        let Some(rows) = settings["remoteMachines"].as_array() else {
            return HubEndsState::Removed;
        };
        let mut paused = false;
        for mid in self.saved_ends.iter().flatten() {
            match rows.iter().find(|r| r["id"].as_str() == Some(mid.as_str())) {
                None => return HubEndsState::Removed,
                Some(r) if r["disabled"] == true => paused = true,
                Some(_) => {}
            }
        }
        if paused {
            HubEndsState::Disabled
        } else {
            HubEndsState::Active
        }
    }

    fn other(&self, me: &LocalNode) -> Option<&End> {
        let local = self.local.as_ref()?;
        if local.public.server_id != me.server_id || local.public.address != me.address {
            return None;
        }
        Some(&self.pair.ends[1 - self.pair.side(local).ok()?])
    }
}
impl Store {
    // The relay has no endpoint credentials. Keep only the old approval id and
    // unfinished destinations for delivery over owner-authenticated connections.
    fn remove_pair(&mut self, id: Id) {
        self.retired.insert(id);
        if let Some(index) = self.entries.iter().position(|e| e.pair.id == id) {
            let entry = self.entries.remove(index);
            if entry.local.is_none() {
                self.pending_removals.push(PendingRemoval {
                    id,
                    servers: entry
                        .pair
                        .ends
                        .into_iter()
                        .map(|end| end.server_id)
                        .collect(),
                });
            }
        }
    }

    fn edit(&mut self, params: &Value) -> Result<Value> {
        let action = params["action"].as_str().unwrap_or_default();
        if action == "prepare" {
            // One fresh identity per approval. Removal destroys the credential the other
            // endpoint pinned, including when that endpoint is offline during removal.
            let fresh = Identity::new(
                self.me.server_id.clone(),
                self.me.name.clone(),
                self.me.address,
            )
            .map_err(|_| anyhow::anyhow!("Could not prepare computer pair credentials."))?;
            let nonce = rand::random::<Id>();
            let result = json!({"version":1,"end":fresh.public,"nonce":nonce});
            self.pending = Some((fresh, nonce, Instant::now() + Duration::from_secs(120)));
            return Ok(result);
        }
        let id: Id = serde_json::from_value(params["id"].clone())
            .map_err(|_| anyhow::anyhow!("Check the pair and try again."))?;
        let index = self.entries.iter().position(|e| e.pair.id == id);
        match action {
            "allow" => {
                let mut entry: Entry = serde_json::from_value(params["entry"].clone())
                    .map_err(|_| anyhow::anyhow!("Check the pair details and try again."))?;
                let (identity, nonce, until) =
                    self.pending.take().context("Review this pair again.")?;
                ensure!(
                    until > Instant::now() && !self.retired.contains(&id),
                    "This approval expired or was removed."
                );
                entry.local = None;
                let p = &entry.pair;
                p.validate()
                    .map_err(|_| anyhow::anyhow!("Invalid computer pair."))?;
                validate_distinct_hosts(p, cfg!(test))?;
                ensure!(
                    p.id == id && index.is_none() && self.entries.len() < 64,
                    "Check the existing pair before adding it again."
                );
                ensure!(
                    registry::is_server_id(&entry.hub_id)
                        && tailnet(p.hub.ip())
                        && p.hub.port() > 1024,
                    "Invalid main computer."
                );
                for end in &p.ends {
                    ensure!(
                        registry::is_server_id(&end.server_id)
                            && end.server_id != entry.hub_id
                            && tailnet(end.address.ip())
                            && end.address.port() > 1024,
                        "Invalid computer."
                    );
                }
                if self.me.server_id == entry.hub_id {
                    ensure!(
                        p.hub == self.me.address && id == nonce,
                        "The main computer changed. Review this pair again."
                    );
                    let pair_ends = (&p.ends[0].server_id, &p.ends[1].server_id);
                    ensure!(
                        !self.entries.iter().any(|e| {
                            e.local.is_none()
                                && ((&e.pair.ends[0].server_id == pair_ends.0
                                    && &e.pair.ends[1].server_id == pair_ends.1)
                                    || (&e.pair.ends[0].server_id == pair_ends.1
                                        && &e.pair.ends[1].server_id == pair_ends.0))
                        }),
                        "This pair already exists. Manage it in Devices."
                    );
                } else {
                    entry.local = Some(identity);
                    let other = entry
                        .other(&self.me)
                        .context("This approval is for a different computer.")?;
                    ensure!(
                        !self.entries.iter().any(|e| e
                            .other(&self.me)
                            .is_some_and(|old| old.server_id == other.server_id)),
                        "This pair already exists. Manage it in Devices."
                    );
                }
                entry.enabled = false;
                self.entries.push(entry);
                return Ok(json!({"version":1,"enabled":false}));
            }
            "removeBackup" => {
                let i = index.context("Pair removed.")?;
                if self.entries[i].other(&self.me).is_some() {
                    self.entries[i].backup_removed = true;
                } else {
                    // On the hub, stopping backup removes and retires its relay entry
                    // without requiring endpoints to be online.
                    self.entries.remove(i);
                    self.retired.insert(id);
                }
            }
            "access" => {
                let row = &mut self.entries[index.context("Pair removed.")?];
                ensure!(
                    row.other(&self.me).is_some(),
                    "Change Agent access on the two endpoints."
                );
                row.enabled = params["enabled"].as_bool().context("Choose on or off.")?;
            }
            "remove" => {
                // Retrying an old removal must not cancel a fresh approval.
                if !self.retired.contains(&id) && params.get("removingHub").is_none() {
                    self.pending = None;
                }
                self.remove_pair(id);
            }
            "confirmRemoval" => {
                let server = params["server"].as_str().context("Choose a computer.")?;
                self.pending_removals.retain_mut(|item| {
                    if item.id == id {
                        item.servers.retain(|sid| sid != server);
                    }
                    !item.servers.is_empty()
                });
            }
            _ => bail!(UPDATE),
        }
        Ok(json!({"version":1}))
    }
}

fn lookup_paired_hub_device(
    paths: &GxserverPaths,
    security: Option<&SecurityState>,
    owner_device_id: &str,
    hub_name: &str,
) -> Option<String> {
    if let Some(dev_id) =
        security.and_then(|sec| sec.trusted_manager_device_for_owner(owner_device_id))
    {
        return Some(dev_id);
    }
    let db = super::checks::open_read_only(&paths.state_db_file).ok()?;
    let devices = crate::remote_access::RemotePairingRepository::new(&db)
        .list_devices()
        .ok()?;
    let mut matches = devices.into_iter().filter(|d| {
        d.status == crate::remote_access::PairedDeviceStatus::Paired
            && d.api_token_hash.is_none()
            && !hub_name.is_empty()
            && d.name == hub_name
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first.id)
}

fn notify_remote_revocation(
    pair: &Pair,
    local: &Identity,
    kind: RevokeKind,
    backup_allowed: bool,
) -> (bool, bool) {
    // Notify the peer first (direct or via backup while hub still forwards), then tell the hub.
    let peer_ok = ghostex_pair_route::revoke(pair, local, kind, backup_allowed).is_ok();
    let hub_ok = ghostex_pair_route::revoke_hub(pair, local, kind).is_ok();
    (peer_ok, hub_ok)
}

fn prune_removed_hub_entries(state: &mut State) {
    let removed_ids: Vec<_> = state
        .data
        .entries
        .iter()
        .filter(|entry| {
            entry.local.is_none() && entry.hub_ends_state(&state.paths) == HubEndsState::Removed
        })
        .map(|entry| entry.pair.id)
        .collect();
    if removed_ids.is_empty() {
        return;
    }
    for id in removed_ids {
        state.data.remove_pair(id);
        state.connections.close_pair(&id);
    }
    if save(&state.path, &state.data).is_err() {
        eprintln!("[gxserver] could not save pending computer pair removals");
    }
}

pub(crate) fn manage(
    paths: &GxserverPaths,
    server: &str,
    caller: &Principal,
    params: &Value,
) -> Result<Value> {
    manage_with_security(paths, None, server, caller, params)
}

pub(crate) fn manage_with_security(
    paths: &GxserverPaths,
    security: Option<&SecurityState>,
    server: &str,
    caller: &Principal,
    params: &Value,
) -> Result<Value> {
    let Principal::Owner {
        device_id: owner_device_id,
    } = caller
    else {
        bail!("Only a signed-in owner can approve or change a computer pair.");
    };
    ensure!(params["version"] == 1, UPDATE);
    if params["action"] == "list" {
        if file(paths).is_file() {
            start(paths, server)?;
        }
        let pairs = summary();
        let guard = node();
        let pending = guard
            .as_ref()
            .map(|state| state.data.pending_removals.as_slice())
            .unwrap_or_default();
        // One confirmed retirement breaks both directions. Do not show an
        // unfinished removal for a deleted computer that may never reconnect.
        let (pending, cleanup): (Vec<_>, Vec<_>) =
            pending.iter().partition(|item| item.servers.len() == 2);
        return Ok(json!({"version":1,"serverId":server,"pairs":pairs,
            "pendingRemovals":pending,"cleanupRemovals":cleanup}));
    }
    start(paths, server)?;
    ensure!(
        params["expected"] == server,
        "The computer changed. Check Devices again."
    );
    if let Some(hub) = params.get("removingHub") {
        ensure!(
            params["action"] == "remove" && hub.is_string(),
            "Check the main computer."
        );
        let id: Id = serde_json::from_value(params["id"].clone())
            .map_err(|_| anyhow::anyhow!("Check the pair and try again."))?;
        let guard = node();
        let state = guard.as_ref().context("Pair state unavailable.")?;
        if let Some(row) = state.data.entries.iter().find(|e| e.pair.id == id) {
            ensure!(
                row.local.is_some() && hub == &row.hub_id,
                "Check the main computer."
            );
        }
    }
    // Before mutating local state on remove/removeBackup, capture endpoint identity to send
    // signed revocations to the peer and hub off-lock.
    let remote_revoke_target =
        if matches!(params["action"].as_str(), Some("remove" | "removeBackup")) {
            let kind = if params["action"] == "removeBackup" {
                RevokeKind::Backup
            } else {
                RevokeKind::Pair
            };
            serde_json::from_value::<Id>(params["id"].clone())
                .ok()
                .and_then(|id| {
                    let guard = node();
                    let state = guard.as_ref()?;
                    let row = state.data.entries.iter().find(|e| e.pair.id == id)?;
                    let local = row.local.clone()?;
                    Some((
                        row.pair.clone(),
                        local,
                        kind,
                        row.backup_allowed(&state.paths),
                        row.backup_removed,
                    ))
                })
        } else {
            None
        };
    let remote_notified =
        remote_revoke_target
            .as_ref()
            .map(|(pair, local, kind, backup, removed)| {
                if *removed || params.get("removingHub").is_some() {
                    // The hub already stopped forwarding. The other endpoint may
                    // still be reachable directly even if its owner tunnel is gone.
                    (
                        ghostex_pair_route::revoke(pair, local, *kind, false).is_ok(),
                        true,
                    )
                } else {
                    notify_remote_revocation(pair, local, *kind, *backup)
                }
            });

    let mut saved_ends = [None, None];
    let mut saved_other = None;
    let mut hub_owner_device_id = None;
    let mut hub_paired_device_id = None;
    let saved_hub = if params["action"] == "allow" {
        let hub_id = params["entry"]["hub_id"].as_str().unwrap_or_default();
        if hub_id == server {
            let end0 = params["entry"]["pair"]["ends"][0]["serverId"]
                .as_str()
                .context("Invalid computer.")?;
            let end1 = params["entry"]["pair"]["ends"][1]["serverId"]
                .as_str()
                .context("Invalid computer.")?;
            let m0 = saved_computer_on_main(paths, end0)?;
            let m1 = saved_computer_on_main(paths, end1)?;
            if m0.is_some() && m0 == m1 {
                bail!("Choose two different saved computers.");
            }
            saved_ends = [m0, m1];
            None
        } else {
            let end0 = params["entry"]["pair"]["ends"][0]["serverId"]
                .as_str()
                .unwrap_or_default();
            let end1 = params["entry"]["pair"]["ends"][1]["serverId"]
                .as_str()
                .unwrap_or_default();
            let other_id = if end0 == server { end1 } else { end0 };
            saved_other = registry::find(other_id).and_then(|c| c.machine_id);
            hub_owner_device_id = Some(owner_device_id.clone());
            let hub_name = params["entry"]["hub_name"].as_str().unwrap_or_default();
            hub_paired_device_id =
                lookup_paired_hub_device(paths, security, owner_device_id, hub_name);
            registry::find(hub_id).and_then(|c| c.machine_id)
        }
    } else {
        None
    };
    // Asked before the pairs' lock (the order is in mesh/mod.rs).
    let known = super::mesh::known();
    let mut guard = node();
    let state = guard.as_mut().context("Pair state unavailable.")?;
    ensure!(
        params["expected"] == state.data.me.server_id,
        "The computer changed. Check Devices again."
    );
    let mut next = state.data.clone();
    let mut result = next.edit(params)?;
    if params["action"] == "access" && params["enabled"] == true {
        let id: Id = serde_json::from_value(params["id"].clone())?;
        let row = next
            .entries
            .iter_mut()
            .find(|e| e.pair.id == id)
            .context("Pair removed.")?;
        row.settings_recovery = settings_recovery(paths);
        let other = row.other(&next.me).context("Pair removed.")?;
        if let Err(blocker) = access_check(
            paths,
            &Peer::of(other, &known),
            row.saved_other.as_deref(),
            row.settings_recovery.as_deref(),
            &next.known_machines,
        ) {
            let name = blocker.as_deref().unwrap_or(&other.name);
            bail!("Check {name} in Settings > Devices: that it is the right computer and that Agents can use it is on.");
        }
    }
    if params["action"] == "allow" {
        let added = next.entries.last_mut().context("Pair missing")?;
        added.saved_hub = saved_hub;
        added.saved_other = saved_other;
        added.saved_ends = saved_ends;
        added.hub_owner_device_id = hub_owner_device_id;
        added.hub_paired_device_id = hub_paired_device_id;
    }
    if let Some((peer_ok, hub_ok)) = remote_notified {
        result["peerNotified"] = json!(peer_ok);
        result["hubNotified"] = json!(hub_ok);
    }
    let close_id = match params["action"].as_str() {
        Some("removeBackup") if remote_revoke_target.is_some() => None,
        Some("remove" | "removeBackup") => serde_json::from_value::<Id>(params["id"].clone()).ok(),
        Some("access") if params["enabled"] == false => {
            serde_json::from_value::<Id>(params["id"].clone()).ok()
        }
        _ => None,
    };
    let audit_event = if params["action"] != "prepare" && params["action"] != "confirmRemoval" {
        let action_str = params["action"].as_str().unwrap_or_default();
        let entry_ref = if action_str == "allow" {
            next.entries.last()
        } else if let Ok(id) = serde_json::from_value::<Id>(params["id"].clone()) {
            state.data.entries.iter().find(|e| e.pair.id == id)
        } else {
            None
        };
        let (target_label, names_label) = match entry_ref {
            Some(row) => {
                if let Some(other) = row.other(&state.data.me) {
                    (
                        format!("{} ({})", other.name, other.server_id),
                        other.name.clone(),
                    )
                } else {
                    let n0 = &row.pair.ends[0].name;
                    let n1 = &row.pair.ends[1].name;
                    let s0 = &row.pair.ends[0].server_id;
                    let s1 = &row.pair.ends[1].server_id;
                    (format!("{s0}↔{s1}"), format!("{n0} and {n1}"))
                }
            }
            None => (action_str.to_string(), "computer pair".to_string()),
        };
        let (kind, summary_text) = match action_str {
            "allow" => (
                "computers.pairCreate",
                format!("Approved direct computer pair for {names_label}"),
            ),
            "access" if params["enabled"] == true => (
                "computers.pairOpen",
                format!("Turned on Agent access for computer pair with {names_label}"),
            ),
            "access" => (
                "computers.pairClose",
                format!("Turned off Agent access for computer pair with {names_label}"),
            ),
            "removeBackup" => (
                "computers.pairRemove",
                format!("Removed backup path for computer pair with {names_label}"),
            ),
            _ => (
                "computers.pairRemove",
                format!("Removed approved computer pair for {names_label}"),
            ),
        };
        Some((kind, summary_text, target_label))
    } else {
        None
    };
    let connections = state.connections.clone();
    if params["action"] == "prepare" {
        state.data.pending = next.pending;
    } else {
        save(&state.path, &next)?;
        state.data = next;
    }
    drop(guard);
    if let Some(id) = close_id {
        connections.close_pair(&id);
    }
    if let Some((kind, summary_text, target_label)) = audit_event {
        crate::audit::record(
            crate::audit::Action::new(kind, summary_text).target(target_label),
            crate::audit::Actor::from(caller),
            crate::audit::Outcome::Done,
            None,
        );
    }
    Ok(result)
}

pub(crate) fn summary() -> Vec<Value> {
    // Asked before the pairs' lock (the order is in mesh/mod.rs).
    let known = super::mesh::known();
    let mut guard = node();
    let Some(state) = guard.as_mut() else {
        return vec![];
    };
    prune_removed_hub_entries(state);
    let me = &state.data.me;
    let mut rows: Vec<_> = state
        .data
        .entries
        .iter()
        .map(|e| {
            let backup_removed = if e.local.is_none() {
                e.hub_ends_state(&state.paths) != HubEndsState::Active
            } else {
                !e.backup_allowed(&state.paths)
            };
            let enabled = e.other(me).is_some_and(|o| {
                e.enabled
                    && access_permitted(
                        &state.paths,
                        &Peer::of(o, &known),
                        e.saved_other.as_deref(),
                        e.settings_recovery.as_deref(),
                        &state.data.known_machines,
                    )
            });
            json!({
                "id":e.pair.id,"names":e.pair.ends.each_ref().map(|p|&p.name),
                "servers":e.pair.ends.each_ref().map(|p|&p.server_id),
                "backupRemoved":backup_removed,"hub":e.hub_name,"hubId":e.hub_id,"enabled":enabled,
                "other":e.other(me).map(|o|&o.server_id)
            })
        })
        .collect();
    drop(guard);
    for row in &mut rows {
        if row["other"].as_str().is_some_and(super::mesh::off) {
            row["enabled"] = json!(false);
        }
    }
    rows
}

pub(super) fn off(server: &str) -> bool {
    if RESTORE_FAILED.load(std::sync::atomic::Ordering::SeqCst) && node().is_none() {
        return true;
    }
    // Asked before the pairs' lock (the order is in mesh/mod.rs).
    let known = super::mesh::known();
    let guard = node();
    let Some(state) = guard.as_ref() else {
        return false;
    };
    let me = &state.data.me;
    let Some((entry, other)) = (state.data.entries.iter())
        .filter_map(|e| Some((e, e.other(me)?)))
        .find(|(_, other)| other.server_id == server)
    else {
        return false;
    };
    !entry.enabled
        || !access_permitted(
            &state.paths,
            &Peer::of(other, &known),
            entry.saved_other.as_deref(),
            entry.settings_recovery.as_deref(),
            &state.data.known_machines,
        )
}

// An explicit switch-off must outlive the desktop registration's three-minute lease.
pub(crate) fn disable(server: &str) {
    let mut guard = node();
    let Some(state) = guard.as_mut() else { return };
    let data = &mut state.data;
    let mut closed = Vec::new();
    for row in &mut data.entries {
        if row.enabled && row.other(&data.me).is_some_and(|p| p.server_id == server) {
            row.enabled = false;
            closed.push(row.pair.id);
        }
    }
    if !closed.is_empty() {
        if save(&state.path, &state.data).is_err() {
            eprintln!("[gxserver] could not save Agent access off for computer pair");
        }
        let connections = state.connections.clone();
        drop(guard);
        for id in closed {
            connections.close_pair(&id);
        }
    }
}
// A server link may disappear while the other computers are offline. Never
// restore the backup just because the main computer was added again later.
pub(super) fn remember_saved_hub(server: &str, machine: &str) {
    let mut guard = node();
    let Some(state) = guard.as_mut() else { return };
    let mut changed = false;
    if state.data.known_machines.get(server).map(String::as_str) != Some(machine) {
        state
            .data
            .known_machines
            .insert(server.to_owned(), machine.to_owned());
        changed = true;
    }
    for entry in &mut state.data.entries {
        if entry.hub_id == server && entry.local.is_some() && entry.saved_hub.is_none() {
            entry.saved_hub = Some(machine.to_owned());
            changed = true;
        }
        if entry
            .other(&state.data.me)
            .is_some_and(|p| p.server_id == server)
            && entry.saved_other.is_none()
        {
            entry.saved_other = Some(machine.to_owned());
            changed = true;
        }
    }
    if changed && save(&state.path, &state.data).is_err() {
        eprintln!("[gxserver] could not save computer pair backup reference");
    }
}

/// Called when a computer (`server`) is removed in Settings > Devices, with its server link or its pairing:
/// - On the hub: removes and retires every relay entry naming `server` and closes open sockets.
/// - On an endpoint where `server` is the paired peer: revokes on peer + hub, removes/retires locally, drops key, closes sockets.
/// - On an endpoint where `server` is the backup hub: revokes backup on peer + hub, disables backup locally, closes sockets.
pub(crate) fn forget_computer(paths: &GxserverPaths, server: &str) {
    super::mesh::block_here(server);
    forget_pairs(paths, server);
}

/// [`forget_computer`] for the approved pairs alone. This computer lets go first; the others may
/// be away, and telling them takes a while. Whether nothing is left of them in the saved file.
pub(super) fn forget_pairs(paths: &GxserverPaths, server: &str) -> bool {
    if server.is_empty() {
        return true;
    }
    let mut guard = node();
    let Some(state) = guard.as_mut() else {
        // Not loaded: either there are none, or the file couldn't be read.
        return !file(paths).exists();
    };
    if state.path != file(paths) {
        return false;
    }
    let to_notify: Vec<(Pair, Identity, RevokeKind, bool)> = {
        let me = &state.data.me;
        state
            .data
            .entries
            .iter()
            .filter_map(|entry| {
                let local = entry.local.clone()?;
                if entry.other(me).is_some_and(|p| p.server_id == server) {
                    Some((
                        entry.pair.clone(),
                        local,
                        RevokeKind::Pair,
                        entry.backup_allowed(&state.paths),
                    ))
                } else if entry.hub_id == server && !entry.backup_removed {
                    Some((
                        entry.pair.clone(),
                        local,
                        RevokeKind::Backup,
                        entry.backup_allowed(&state.paths),
                    ))
                } else {
                    None
                }
            })
            .collect()
    };
    let me = state.data.me.clone();
    let mut changed = false;
    let mut close_ids = Vec::new();
    for entry in &mut state.data.entries {
        if (entry.local.is_none() && entry.pair.ends.iter().any(|e| e.server_id == server))
            || entry.other(&me).is_some_and(|p| p.server_id == server)
        {
            close_ids.push(entry.pair.id);
            changed = true;
        } else if entry.hub_id == server && entry.local.is_some() && !entry.backup_removed {
            entry.backup_removed = true;
            changed = true;
        }
    }
    for id in &close_ids {
        state.data.remove_pair(*id);
    }
    let connections = state.connections.clone();
    // Also without a change: an earlier removal may have gone from memory and not from the file.
    let saved = (!changed && !state.path.exists()) || save(&state.path, &state.data).is_ok();
    if !saved {
        eprintln!("[gxserver] could not save computer pair removal");
    }
    drop(guard);
    for id in close_ids {
        connections.close_pair(&id);
    }
    for (pair, local, kind, backup) in to_notify {
        let _ = notify_remote_revocation(&pair, &local, kind, backup);
    }
    saved
}

/// Called when a paired computer (Connect a Computer) is removed in Settings > Devices
/// (`/api/removePairedDevice`), even when no server link pin existed.
pub(crate) fn on_paired_computer_removed(
    paths: &GxserverPaths,
    device_id: &str,
    device_name: &str,
    retired_owner_device_ids: &[String],
) {
    let matches_entry = |entry: &Entry| -> bool {
        if entry.local.is_none() || entry.backup_removed {
            return false;
        }
        if entry.hub_paired_device_id.as_deref() == Some(device_id) {
            return true;
        }
        if entry
            .hub_owner_device_id
            .as_deref()
            .is_some_and(|owner| retired_owner_device_ids.iter().any(|r| r == owner))
        {
            return true;
        }
        entry.saved_hub.is_none()
            && entry.hub_paired_device_id.is_none()
            && !device_name.is_empty()
            && entry.hub_name == device_name
    };
    let to_notify: Vec<(Pair, Identity, bool)> = {
        let guard = node();
        let Some(state) = guard.as_ref() else { return };
        if state.path != file(paths) {
            return;
        }
        state
            .data
            .entries
            .iter()
            .filter(|e| matches_entry(e))
            .filter_map(|e| {
                Some((
                    e.pair.clone(),
                    e.local.clone()?,
                    e.backup_allowed(&state.paths),
                ))
            })
            .collect()
    };
    for (pair, local, backup) in to_notify {
        let _ = notify_remote_revocation(&pair, &local, RevokeKind::Backup, backup);
    }
    let mut guard = node();
    let Some(state) = guard.as_mut() else { return };
    if state.path != file(paths) {
        return;
    }
    let mut changed = false;
    for entry in &mut state.data.entries {
        if matches_entry(entry) {
            entry.backup_removed = true;
            changed = true;
        }
    }
    if changed && save(&state.path, &state.data).is_err() {
        eprintln!("[gxserver] could not save computer pair backup removal");
    }
}

pub(super) fn list() -> Vec<registry::ConnectedComputer> {
    // Asked before the pairs' lock (the order is in mesh/mod.rs).
    let known = super::mesh::known();
    let guard = node();
    let Some(state) = guard.as_ref() else {
        return vec![];
    };
    state
        .data
        .entries
        .iter()
        .filter_map(|e| {
            let other = e.other(&state.data.me)?;
            let enabled = e.enabled
                && access_permitted(
                    &state.paths,
                    &Peer::of(other, &known),
                    e.saved_other.as_deref(),
                    e.settings_recovery.as_deref(),
                    &state.data.known_machines,
                );
            Some(registry::ConnectedComputer::pair(
                &other.server_id,
                &other.name,
                enabled,
            ))
        })
        .collect()
}

/// What a link takes. SEE-ALSO: `newest_release_without` in older_link.rs, for a computer that is too
/// old for one of these.
pub(super) fn allowed(path: &str) -> bool {
    // gxserver's own (own_call.rs), so the relay's no doesn't speak for it.
    path == crate::outside_apps::OUTSIDE_APP_CALL_ENDPOINT
        || relay::relay_forwards(path)
            && matches!(
                path,
                "/api/listProjects"
                | "/api/listRecentProjects"
                | "/api/listSessions"
                | "/api/findSessions"
                // `ghostex sessions --computer` and `agents list` read each session's title and
                // state here. `link_reply` takes out git tokens and private notes.
                | "/api/readPresentationSnapshot"
                | "/api/readSessionChat"
                | "/api/readSessionChatQueue"
                | "/api/readVisualPageThumbnail"
                | "/api/createAgentSession"
                | "/api/createSession"
                | "/api/sendSessionChatMessage"
                | "/api/queueSessionChatPrompt"
                | "/api/health/server"
                | "/api/checkAgentSessionWrite"
                | "/api/startSessionProvider"
                | "/api/watchAgentMessageDelivery"
                | "/api/readSidebarHud"
                | "/api/listAgentTypes"
                | "/api/listCoordinators"
                | crate::free_computers::READ_ENDPOINT
                | crate::coordinators::agent_room::THREAD_ROOM_ENDPOINT
                | crate::accounts::reset_asks::READ_ENDPOINT
            )
}

#[derive(Serialize, Deserialize)]
struct Call {
    id: Id,
    path: String,
    body: Vec<u8>,
    /// The caller reads a reply whose body travels as bytes (link_wire.rs).
    #[serde(default)]
    bytes: bool,
    /// Whether the user acted there (user_acted.rs), said by the sending gxserver, never by the
    /// request it carries. An older one says nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user_acted: Option<bool>,
}

/// What the token of a call that came over a link starts with; it lives for that one call.
const LINK_TOKEN_PREFIX: &str = "gxpeer_pair_";

pub(super) fn is_link_token(token: &str) -> bool {
    token.starts_with(LINK_TOKEN_PREFIX)
}

pub(super) fn send(server: &str, path: &str, body: &[u8], user_acted: bool) -> Result<Reply> {
    ensure!(
        allowed(path),
        "This action isn't available over a computer pair."
    );
    // The mesh may have closed since the caller looked, and its no covers this link too.
    let meshed_off = super::mesh::off(server);
    // Asked before the pairs' lock (the order is in mesh/mod.rs).
    let known = super::mesh::known();
    let (row, me, backup, permitted) = {
        let guard = node();
        let state = guard.as_ref().context("Pair state unavailable.")?;
        let me = &state.data.me;
        let (row, other) = (state.data.entries.iter())
            .filter_map(|e| Some((e, e.other(me)?)))
            .find(|(_, other)| other.server_id == server)
            .context("This computer pair was removed.")?;
        let local = row
            .local
            .clone()
            .context("This computer pair was removed.")?;
        let backup = row.backup_allowed(&state.paths);
        let permitted = access_permitted(
            &state.paths,
            &Peer::of(other, &known),
            row.saved_other.as_deref(),
            row.settings_recovery.as_deref(),
            &state.data.known_machines,
        );
        (row.clone(), local, backup, permitted)
    };
    if !row.enabled || !permitted || meshed_off {
        return access_off_reply("Agent access is off for this computer in Devices.");
    }
    exchange_call(
        row.pair,
        &me,
        path,
        body,
        user_acted,
        backup,
        "Agent access is off on the other computer. Open Devices there to change it.",
        "The pair did not answer. Check Approved pairs on both computers and the backup computer.",
        &Recorded,
    )
}

pub(super) fn access_off_reply(message: &str) -> Result<Reply> {
    let error = crate::protocol::rpc_error("agentAccessOff", message, None);
    Ok((
        403,
        Some("application/json".into()),
        serde_json::to_vec(&error)?,
    ))
}

/// Sends one call over an approved link, once: direct, or through the hub only when the direct
/// connection never opened.
#[allow(clippy::too_many_arguments)]
pub(super) fn exchange_call(
    pair: Pair,
    me: &Identity,
    path: &str,
    body: &[u8],
    user_acted: bool,
    backup: bool,
    access_off: &str,
    no_answer: &'static str,
    ways: &dyn Ways,
) -> Result<Reply> {
    ensure!(
        allowed(path),
        "This action isn't available over a computer pair."
    );
    let request = serde_json::to_vec(&Call {
        id: pair.id,
        path: path.to_owned(),
        body: body.to_vec(),
        bytes: true,
        user_acted: Some(user_acted),
    })?;
    // Validate size locally before opening TLS or classifying failures as peer unreachability.
    ensure!(
        request.len() <= ghostex_pair_route::MESSAGE_LIMIT,
        "Pair message too large"
    );
    let peer_server_id = pair
        .ends
        .iter()
        .find(|end| *end != &me.public)
        .map(|end| end.server_id.clone());
    let started_epoch = peer_server_id.as_deref().map_or(0, |peer| {
        super::reachability::route_recovery_epoch(peer, super::reachability::Route::Pair)
    });
    let pair = for_tests_block_direct(pair, me)?;
    let (route, reply) = match ghostex_pair_route::exchange(&pair, me, &request, backup, ways) {
        Ok(result) => {
            if let Some(peer) = peer_server_id.as_deref() {
                super::reachability::record_success(peer, super::reachability::Route::Pair);
            }
            result
        }
        Err(e) if e.is::<ghostex_pair_route::AccessOff>() => {
            // Peer answered with AccessOff: it is reachable, so never enter offline cooldown.
            if let Some(peer) = peer_server_id.as_deref() {
                super::reachability::record_success(peer, super::reachability::Route::Pair);
            }
            return access_off_reply(access_off);
        }
        Err(e) => {
            // Only positively identified transport I/O failures (never `NoAnswer` after reach,
            // nor local validation / certificate mismatch errors) open offline cooldown.
            if e.downcast_ref::<NoAnswer>().is_none()
                && e.chain().any(|cause| cause.is::<std::io::Error>())
            {
                if let Some(peer) = peer_server_id.as_deref() {
                    super::reachability::record_transport_failure(
                        peer,
                        super::reachability::Route::Pair,
                        started_epoch,
                    );
                }
            }
            let why = no_answer_message(&e, no_answer);
            return Err(e.context(why));
        }
    };
    #[cfg(test)]
    println!("TRANSPORT {route:?}");
    ways.went(route);
    super::link_wire::read(&reply)
}

/// What to say when no answer came: only a computer that was never reached may be off.
fn no_answer_message(error: &anyhow::Error, not_reached: &'static str) -> &'static str {
    match error.downcast_ref::<NoAnswer>() {
        Some(NoAnswer::Busy) => {
            "That computer is on, but it is slow: its Ghostex is too busy to take this right now. Try again in a moment."
        }
        Some(NoAnswer::Slow) => {
            "That computer is on, but it is slow: it had not finished this after a minute. It may still be working on it, so check there before you try again."
        }
        Some(NoAnswer::CutOff) => {
            "That computer is on, but the connection closed before its answer arrived. Its Ghostex may be restarting. It may still have done this, so check there before you try again."
        }
        None => not_reached,
    }
}

/// The pair as given, unless a test has cut the direct way (`block_test_direct`).
pub(super) fn for_tests_block_direct(pair: Pair, _me: &Identity) -> Result<Pair> {
    #[cfg(test)]
    if BLOCK_DIRECT.load(std::sync::atomic::Ordering::SeqCst) {
        let mut blocked = pair;
        let peer = 1 - blocked.side(_me)?;
        blocked.ends[peer].address.set_port(0);
        return Ok(blocked);
    }
    Ok(pair)
}

// A short-lived local credential for the peer-only listener. Never goes over
// the network. Do not reuse, rotate or elevate any existing computer's grant.
struct Ticket {
    id: Id,
    server: String,
    until: Instant,
}
fn tickets() -> &'static Mutex<BTreeMap<String, Ticket>> {
    static T: OnceLock<Mutex<BTreeMap<String, Ticket>>> = OnceLock::new();
    T.get_or_init(Default::default)
}

pub(super) fn authorize(token: &str) -> Option<registry::PeerAuthorization> {
    if !is_link_token(token) {
        return None;
    }
    let map = tickets().lock().unwrap();
    let ticket = map.get(token)?;
    if super::mesh::is_mesh_link(&ticket.id) {
        let name = super::mesh::authorizes(&ticket.id, &ticket.server)
            .filter(|_| ticket.until >= Instant::now())?;
        return Some(registry::PeerAuthorization::Allowed {
            server_id: ticket.server.clone(),
            name,
        });
    }
    if super::mesh::shut_out(&ticket.server) {
        return None;
    }
    // Asked before the pairs' lock (the order is in mesh/mod.rs).
    let known = super::mesh::known();
    let guard = node();
    let state = guard.as_ref()?;
    let row = state.data.entries.iter().find(|e| {
        e.other(&state.data.me)
            .is_some_and(|p| p.server_id == ticket.server)
    })?;
    let other = row.other(&state.data.me)?;
    if ticket.until < Instant::now()
        || row.pair.id != ticket.id
        || !row.enabled
        || !access_permitted(
            &state.paths,
            &Peer::of(other, &known),
            row.saved_other.as_deref(),
            row.settings_recovery.as_deref(),
            &state.data.known_machines,
        )
    {
        return None;
    }
    Some(registry::PeerAuthorization::Allowed {
        server_id: ticket.server.clone(),
        name: other.name.clone(),
    })
}

fn lookup_pair(id: &Id) -> Option<(Pair, Permit)> {
    // Asked before the pairs' lock (the order is in mesh/mod.rs).
    let known = super::mesh::known();
    let mut guard = node();
    let state = guard.as_mut()?;
    prune_removed_hub_entries(state);
    let row = state.data.entries.iter().find(|e| &e.pair.id == id)?;
    let permit = if let Some(other) = row.other(&state.data.me) {
        let permitted = access_permitted(
            &state.paths,
            &Peer::of(other, &known),
            row.saved_other.as_deref(),
            row.settings_recovery.as_deref(),
            &state.data.known_machines,
        );
        Permit::Endpoint {
            me: row.local.clone()?,
            enabled: row.enabled && permitted,
            backup: row.backup_allowed(&state.paths),
        }
    } else if row.hub_id == state.data.me.server_id
        && row.pair.hub == state.data.me.address
        && row.local.is_none()
        && row.hub_ends_state(&state.paths) == HubEndsState::Active
    {
        Permit::Hub
    } else {
        return None;
    };
    Some((row.pair.clone(), permit))
}

struct Incoming;
impl Handler for Incoming {
    fn accepts_source(&self, source: IpAddr) -> bool {
        if super::mesh::accepts_source(source) {
            return true;
        }
        let guard = node();
        let Some(state) = guard.as_ref() else {
            return false;
        };
        state.data.entries.iter().any(|row| {
            row.pair.hub.ip() == source || row.pair.ends.iter().any(|e| e.address.ip() == source)
        })
    }
    fn mesh(&self, id: &Id, _sender: &str, message: Vec<u8>) -> Result<Vec<u8>> {
        super::mesh::answer(id, &message)
    }
    fn is_at(&self, _id: &Id, address: std::net::SocketAddr, source: IpAddr) -> bool {
        address.ip() == source || super::mesh::moved_to(address, source)
    }
    fn ways_to(&self, id: &Id, to: usize) -> Box<dyn Ways> {
        super::mesh::ways_to(id, to).map_or(Box::new(Recorded), |ways| Box::new(ways))
    }
    fn lookup(&self, id: &Id) -> Option<(Pair, Permit)> {
        if super::mesh::is_mesh_link(id) {
            return super::mesh::lookup(id);
        }
        let (pair, mut permit) = lookup_pair(id)?;
        // The mesh's no covers older links as well. Asked without the pairs' lock.
        if let Permit::Endpoint { me, enabled, .. } = &mut permit {
            let peer = pair.ends.iter().find(|e| *e != &me.public)?;
            *enabled = *enabled && !super::mesh::shut_out(&peer.server_id);
        }
        Some((pair, permit))
    }
    fn revoke(&self, id: &Id, sender: &str, kind: RevokeKind) -> Result<()> {
        // Only a signed removal ends a mesh link.
        ensure!(!super::mesh::is_mesh_link(id), "Unknown pair.");
        let mut guard = node();
        let state = guard.as_mut().context("Pair state unavailable.")?;
        let Some(index) = state.data.entries.iter().position(|e| &e.pair.id == id) else {
            return Ok(());
        };
        let mut next = state.data.clone();
        let row = &next.entries[index];
        let close = row.local.is_none() || kind == RevokeKind::Pair;
        if row.local.is_none() {
            ensure!(
                row.pair.ends.iter().any(|e| e.server_id == sender),
                "Unknown pair endpoint."
            );
            next.entries.remove(index);
            next.retired.insert(*id);
        } else {
            ensure!(
                row.other(&next.me).is_some_and(|o| o.server_id == sender),
                "Unknown pair endpoint."
            );
            match kind {
                RevokeKind::Pair => {
                    next.entries.remove(index);
                    next.retired.insert(*id);
                }
                RevokeKind::Backup => {
                    next.entries[index].backup_removed = true;
                }
            }
        }
        save(&state.path, &next)?;
        state.data = next;
        let connections = state.connections.clone();
        drop(guard);
        if close {
            connections.close_pair(id);
        }
        Ok(())
    }
    fn handle(&self, id: &Id, sender: &str, request: Vec<u8>) -> Result<Vec<u8>> {
        // Mutual TLS already authenticated `sender`: receiving a call proves the peer is reachable.
        super::reachability::record_success(sender, super::reachability::Route::Pair);
        let call: Call = serde_json::from_slice(&request)?;
        // Asked before the pairs' lock (the order is in mesh/mod.rs).
        let known = super::mesh::known();
        let permitted = if super::mesh::is_mesh_link(id) {
            super::mesh::authorizes(id, sender).is_some()
        } else if super::mesh::shut_out(sender) {
            false
        } else {
            let guard = node();
            let state = guard.as_ref().context("Pair state unavailable.")?;
            let (row, other) = (state.data.entries.iter())
                .filter(|e| &e.pair.id == id)
                .filter_map(|e| Some((e, e.other(&state.data.me)?)))
                .find(|(_, other)| other.server_id == sender)
                .context("Pair removed.")?;
            row.enabled
                && access_permitted(
                    &state.paths,
                    &Peer::of(other, &known),
                    row.saved_other.as_deref(),
                    row.settings_recovery.as_deref(),
                    &state.data.known_machines,
                )
        };
        ensure!(&call.id == id && permitted, "Request refused.");
        if !allowed(&call.path) {
            let reply = super::older_link::not_taken(&call.path)?;
            return super::link_wire::write(&reply, call.bytes, &super::this_computer_name());
        }
        let port = super::peer_listener::peer_listener_port().context("No peer listener")?;
        let token = format!(
            "{LINK_TOKEN_PREFIX}{}",
            hex::encode(rand::random::<[u8; 32]>())
        );
        tickets().lock().unwrap().insert(
            token.clone(),
            Ticket {
                id: *id,
                server: sender.to_owned(),
                until: Instant::now() + Duration::from_secs(10),
            },
        );
        let method = if call.path == "/api/health/server" {
            axum::http::Method::GET
        } else {
            axum::http::Method::POST
        };
        let result = relay::forward(
            &method,
            &format!("http://127.0.0.1:{port}{}", &call.path),
            &token,
            Some("1"),
            None,
            &hex::encode(rand::random::<[u8; 16]>()),
            None,
            call.user_acted,
            call.body,
        );
        tickets().lock().unwrap().remove(&token);
        let reply = super::link_reply::for_the_other_computer(&call.path, result?)?;
        super::link_wire::write(&reply, call.bytes, &super::this_computer_name())
    }
}

/// What this computer answers `sender`'s call over the link `id`, taken as the link hands it over.
/// `said`: what `sender`'s gxserver says about who acted; `None` as an older one, which says nothing.
#[cfg(test)]
pub(crate) fn take_call_for_tests(
    id: Id,
    sender: &str,
    path: &str,
    params: &Value,
    said: Option<bool>,
) -> (u16, Value) {
    let mut call = serde_json::json!({
        "id": id,
        "path": path,
        "body": serde_json::json!({ "params": params }).to_string().into_bytes(),
        "bytes": true,
    });
    if let Some(said) = said {
        call["user_acted"] = said.into();
    }
    let reply = Incoming
        .handle(&id, sender, serde_json::to_vec(&call).unwrap())
        .unwrap();
    let (status, _, body) = super::link_wire::read(&reply).unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Store, Value) {
        let me = LocalNode {
            server_id: "S1".into(),
            name: "First".into(),
            address: "100.70.0.1:55001".parse().unwrap(),
        };
        let other = Identity::new(
            "S2".into(),
            "Second".into(),
            "100.70.0.2:55002".parse().unwrap(),
        )
        .unwrap();
        let mut store = Store {
            me,
            entries: vec![],
            retired: Default::default(),
            pending: None,
            pending_removals: vec![],
            known_machines: Default::default(),
        };
        let prepared = store.edit(&json!({"action":"prepare"})).unwrap();
        let req = json!({"action":"allow","id":vec![0u8;32],"entry":{"pair":{"id":vec![0u8;32],"ends":[prepared["end"],other.public],"hub":"100.70.0.3:55003"},"hub_id":"S3","hub_name":"Main","enabled":true}});
        (store, req)
    }
    #[test]
    fn n1_hub_removal_survives_restart_and_delayed_delivery_cannot_undo_reapproval() {
        let (mut end, mut req) = fixture();
        let mut hub = end.clone();
        hub.me = LocalNode {
            server_id: "S3".into(),
            name: "Main".into(),
            address: "100.70.0.3:55003".parse().unwrap(),
        };
        let id = hub.edit(&json!({"action":"prepare"})).unwrap()["nonce"].clone();
        req["id"] = id.clone();
        req["entry"]["pair"]["id"] = id.clone();
        for store in [&mut hub, &mut end] {
            store.edit(&req).unwrap();
        }
        hub.edit(&json!({"action":"remove","id":id})).unwrap();
        let mut hub: Store = serde_json::from_slice(&serde_json::to_vec(&hub).unwrap()).unwrap();
        assert!(hub.entries.is_empty());
        assert_eq!(hub.pending_removals[0].servers, ["S1", "S2"]);
        let retry = json!({"action":"remove","removingHub":"S3","id":id});
        end.edit(&retry).unwrap();
        hub.edit(&json!({"action":"confirmRemoval","server":"S1","id":id}))
            .unwrap();
        assert_eq!(hub.pending_removals[0].servers, ["S2"]);
        let fresh = end.edit(&json!({"action":"prepare"})).unwrap();
        end.edit(&retry).unwrap();
        req["entry"]["pair"]["ends"][0] = fresh["end"].clone();
        req["id"] = fresh["nonce"].clone();
        req["entry"]["pair"]["id"] = fresh["nonce"].clone();
        end.edit(&req).unwrap();
        end.edit(&retry).unwrap();
        assert_eq!(end.entries.len(), 1);
        assert!(!end.entries[0].enabled);
        hub.edit(&json!({"action":"confirmRemoval","server":"S2","id":id}))
            .unwrap();
        assert!(hub.pending_removals.is_empty());
    }

    #[test]
    fn p2_only_possible_peer_rows_veto_access_and_name_the_blocker() {
        // The check reads the process's registered computers, which other tests fill.
        let _serial = crate::connected_computers::tests::serial();
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(dir.path().to_owned()));
        let file = crate::shared_settings_file::shared_settings_path(&paths);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&paths.app_state_dir).unwrap();
        let pins = paths.app_state_dir.join("owner-session-pins.json");
        let check = |row| {
            std::fs::write(&file, json!({"remoteMachines":[row]}).to_string()).unwrap();
            let end = end("S2", "Two", "100.70.0.2:55001");
            let links = LinksFile::default();
            saved_access_check(
                &paths,
                &Peer::new(&end),
                &links,
                None,
                None,
                &BTreeMap::new(),
            )
        };
        assert!(check(json!({"id":"new","name":"Other"})).is_ok());
        std::fs::write(&pins, r#"{"m":"S3"}"#).unwrap();
        assert!(check(json!({"id":"m","serverId":"S4","agentAccess":false})).is_ok());
        assert_eq!(
            check(json!({"id":"m","serverId":"S2","name":"Desk"})),
            Err(Some("Desk".into()))
        );
        assert_eq!(
            check(json!({"id":"new","name":"Laptop","agentAccess":false})),
            Err(Some("Laptop".into()))
        );
        std::fs::write(&pins, r#"{"m":"S2"}"#).unwrap();
        assert_eq!(
            check(json!({"id":"m","name":"Main","disabled":true})),
            Err(Some("Main".into()))
        );
    }

    fn end(server_id: &str, name: &str, address: &str) -> End {
        End {
            server_id: server_id.into(),
            name: name.into(),
            address: address.parse().unwrap(),
            certificate: vec![],
        }
    }

    /// An Easy Connect address the way tailcat writes one: the key at bytes 5 to 37.
    fn easy_address(key: u8, relay: u8) -> String {
        use base64::Engine;
        let bytes = [&[1u8, 2, 3, 4, 5][..], &[key; 32], &[relay; 40]].concat();
        let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        format!("tc{}", engine.encode(bytes))
    }

    #[test]
    fn a_switched_off_saved_computer_blocks_only_the_computer_it_is() {
        let _serial = crate::connected_computers::tests::serial();
        crate::connected_computers::tests::reset();
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(dir.path().to_owned()));
        let file = crate::shared_settings_file::shared_settings_path(&paths);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let ends = [
            end("S2", "Desk Two", "100.70.0.2:55001"),
            end("S3", "Laptop", "100.70.0.3:55001"),
        ];
        let mut links = LinksFile::default();
        // Which of the two computers `rows` keep agents off.
        let mut blocked = |rows: Value, linked: Option<Value>| -> Vec<&str> {
            std::fs::write(&file, json!({ "remoteMachines": rows }).to_string()).unwrap();
            links.outgoing = linked
                .map(|link| serde_json::from_value(link).unwrap())
                .into_iter()
                .collect();
            let no = |end: &&End| {
                let mut newer = Peer::default();
                if end.server_id == "S2" {
                    // Among the user's computers it goes by a newer address.
                    newer.also_at("100.70.0.22".parse().unwrap());
                }
                let peer = Peer::of(end, &Known::from([(end.server_id.clone(), newer)]));
                saved_access_check(&paths, &peer, &links, None, None, &BTreeMap::new()).is_err()
            };
            let ids = ends.iter().filter(no).map(|end| end.server_id.as_str());
            ids.collect()
        };
        let off = |more: Value| {
            let mut row = json!({"id":"m","name":"Old VM","sshHost":"192.168.9.9","disabled":true});
            let more = more.as_object().unwrap().clone();
            row.as_object_mut().unwrap().extend(more);
            row
        };
        // Nothing says it is one of them, so it blocks neither.
        assert!(blocked(json!([off(json!({}))]), None).is_empty());
        assert!(blocked(json!([off(json!({"agentAccess":false}))]), None).is_empty());
        assert!(blocked(json!([off(json!({"computerServerId":"S9"}))]), None).is_empty());
        // The same id, address, name or key: that one stays blocked, and only that one.
        for same in [
            json!({"computerServerId":"S2"}),
            json!({"sshHost":"100.70.0.2"}),
            json!({"sshHost":"me@100.70.0.22"}),
            json!({"name":"desk-two"}),
            json!({"sshHost":"Desk-Two.tail1234.ts.net."}),
            json!({"sshHost":"desk-two.local"}),
            // Set up again since: another id, still at the same address.
            json!({"computerServerId":"S9","sshHost":"100.70.0.2"}),
        ] {
            assert_eq!(blocked(json!([off(same.clone())]), None), ["S2"], "{same}");
        }
        // Another way to it is saved in an entry or a server link that is known to be it.
        let known = json!({"id":"k","name":"Work","sshHost":"192.168.9.9","computerServerId":"S2"});
        assert_eq!(blocked(json!([known, off(json!({}))]), None), ["S2"]);
        let link = json!({"address":easy_address(8, 1),"gxserverPort":1,"name":"Shed","keyFile":"k",
            "serverId":"S2","state":"linked","createdAtMs":1});
        let row = off(json!({"sshHost":"","easyConnectAddress":easy_address(8, 2)}));
        assert_eq!(blocked(json!([row]), Some(link)), ["S2"]);
        // A WSL distribution is a computer of its own, and so is a port of this one.
        let known = json!({"id":"k","name":"Work","sshHost":"localhost","sshPort":2201,
            "computerServerId":"S2"});
        let row = off(json!({"sshHost":"127.0.0.1","sshPort":2202}));
        assert!(blocked(json!([known, row]), None).is_empty());
        let row = off(json!({"sshHost":"100.70.0.2","wslDistribution":"Debian"}));
        assert!(blocked(json!([row]), None).is_empty());
        // Damage, too little to go by, and an entry that is on with its agents off: everyone.
        for all in [
            json!({"id":null}),
            json!({"id":7}),
            json!({"computerServerId":7}),
            json!({"computerServerId":"not an id"}),
            json!({"name":7}),
            json!({"sshHost":7}),
            json!({"sshHost":""}),
            json!({"easyConnectAddress":7}),
            json!({"wslDistribution":7}),
            json!({"disabled":"yes"}),
            json!({"serverId":7}),
            json!({"agentAccess":"no"}),
            json!({"disabled":false,"agentAccess":false}),
        ] {
            assert_eq!(
                blocked(json!([off(all.clone())]), None),
                ["S2", "S3"],
                "{all}"
            );
        }
    }

    #[test]
    fn n3_damage_repair_and_unmapped_saved_computers_veto_access() {
        let _serial = crate::connected_computers::tests::serial();
        crate::connected_computers::tests::reset();
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(dir.path().to_owned()));
        let file = crate::shared_settings_file::shared_settings_path(&paths);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let permits = |recovery: Option<&str>| {
            let end = end("S2", "Two", "100.70.0.2:55001");
            access_permitted(&paths, &Peer::new(&end), None, recovery, &BTreeMap::new())
        };
        let good = br#"{"remoteMachines":[{"id":"m","serverId":"S2","agentAccess":true}]}"#;
        std::fs::write(&file, good).unwrap();
        assert!(permits(None));
        // A live registration supplies the missing id without recursively
        // consulting the pair veto while the node mutex is held.
        std::fs::write(&file, br#"{"remoteMachines":[{"id":"m"}]}"#).unwrap();
        let registration = registry::Registration::from_params(
            &json!({
                "serverId":"S2","machineId":"m","baseUrl":"http://127.0.0.1:12345","token":"test"
            }),
            "S1",
        )
        .unwrap();
        registry::register(registration);
        {
            let _node = node();
            assert!(permits(None));
        }
        registry::unregister("S2");
        for bad in [
            r#"{"remoteMachines":[{"id":"m","agentAccess":false}]}"#,
            r#"{"remoteMachines":[{"id":"m","agentAccess":true}]}"#,
            r#"{"remoteMachines":false}"#,
            "[]",
            "{broken",
        ] {
            std::fs::write(&file, bad).unwrap();
            assert!(!permits(None));
        }
        // A different reader repairs to a stale backup. The old switch still cannot open it.
        std::fs::write(file.with_extension("json.bak"), good).unwrap();
        ghostex_paths::settings_file::read(&file).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), good);
        assert!(!permits(None));
        assert!(permits(settings_recovery(&paths).as_deref()));
    }

    #[test]
    fn never_approved_computer_cannot_claim_a_route() {
        let (mut s, mut req) = fixture();
        req["entry"]["pair"]["ends"][0]["serverId"] = json!("S4");
        assert!(s.edit(&req).is_err());
        assert!(s.entries.is_empty());
        assert!(!allowed("/api/computers/S4/relay/api/listSessions"));
        assert!(!allowed(ENDPOINT));
        // Between two gxservers only: no agent gets it through the relay.
        let own = crate::outside_apps::OUTSIDE_APP_CALL_ENDPOINT;
        assert!(allowed(own) && !relay::relay_forwards(own));
        for caller in [
            Principal::Anonymous,
            Principal::LocalAgent,
            Principal::Peer {
                server_id: "S1".into(),
                name: "Owner".into(),
                user_acted: None,
            },
        ] {
            let temp = tempfile::tempdir().unwrap();
            let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
            assert!(manage(
                &paths,
                "S1",
                &caller,
                &json!({"version":1,"action":"prepare"})
            )
            .is_err());
            assert!(!file(&paths).exists());
        }
    }
    #[test]
    fn removed_computer_cannot_replay_approval() {
        let (mut s, req) = fixture();
        s.edit(&req).unwrap();
        s.edit(&json!({"action":"remove","id":req["id"]})).unwrap();
        let mut restored: Store = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert!(restored.entries.is_empty());
        restored.edit(&json!({"action":"prepare"})).unwrap();
        assert!(restored.edit(&req).is_err());
        assert!(!serde_json::to_string(&restored)
            .unwrap()
            .contains("pending"));
    }
    #[test]
    fn older_version_and_peer_control_are_refused_before_setup() {
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        let owner = Principal::Owner {
            device_id: "owner".into(),
        };
        let error = manage(&paths, "S1", &owner, &json!({"action":"prepare"})).unwrap_err();
        assert!(error.to_string().contains("Update Ghostex"));
        assert!(!file(&paths).exists());
        assert!(!super::super::is_peer_allowed(ENDPOINT));
        for verb in [
            "/api/listSessions",
            "/api/readSessionChat",
            "/api/sendSessionChatMessage",
            "/api/checkAgentSessionWrite",
            "/api/createAgentSession",
            "/api/startSessionProvider",
        ] {
            assert!(allowed(verb), "{verb}");
        }
    }
    #[test]
    fn removing_saved_backup_disables_only_backup() {
        let (mut s, req) = fixture();
        s.edit(&req).unwrap();
        let row = &mut s.entries[0];
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        let settings = crate::shared_settings_file::shared_settings_path(&paths);
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        row.saved_hub = Some("saved-hub".into());
        std::fs::write(&settings, br#"{"remoteMachines":[{"id":"saved-hub"}]}"#).unwrap();
        assert!(row.backup_allowed(&paths));
        std::fs::write(&settings, br#"{"remoteMachines":[]}"#).unwrap();
        assert!(!row.backup_allowed(&paths));
        assert!(row.other(&s.me).is_some());
    }
    #[test]
    fn agent_access_requires_a_separate_explicit_choice() {
        let (mut store, mut approval) = fixture();
        approval["entry"].as_object_mut().unwrap().remove("enabled");
        let reply = store.edit(&approval).unwrap();
        assert_eq!(reply["enabled"], false);
        assert!(!store.entries[0].enabled);
        for invalid in [
            json!({"action":"access","id":approval["id"]}),
            json!({"action":"access","id":approval["id"],"enabled":"true"}),
        ] {
            assert!(store.edit(&invalid).is_err());
            assert!(!store.entries[0].enabled);
        }
        store
            .edit(&json!({"action":"access","id":approval["id"],"enabled":true}))
            .unwrap();
        assert!(store.entries[0].enabled);
        let mut saved = serde_json::to_value(&store).unwrap();
        saved["entries"][0]
            .as_object_mut()
            .unwrap()
            .remove("enabled");
        let restored: Store = serde_json::from_value(saved.clone()).unwrap();
        assert!(!restored.entries[0].enabled);
        assert!(restored.entries[0].other(&restored.me).is_some());
        for invalid in [Value::Null, json!("true"), json!(1), json!({})] {
            saved["entries"][0]["enabled"] = invalid;
            let restored: Store = serde_json::from_value(saved.clone()).unwrap();
            assert!(!restored.entries[0].enabled);
        }
    }
    #[test]
    fn h1_distinct_hosts_rejects_same_ip_endpoints_or_hub() {
        let a =
            Identity::new("S1".into(), "A".into(), "100.70.0.1:55001".parse().unwrap()).unwrap();
        let b_same =
            Identity::new("S2".into(), "B".into(), "100.70.0.1:55002".parse().unwrap()).unwrap();
        let b_diff =
            Identity::new("S2".into(), "B".into(), "100.70.0.2:55002".parse().unwrap()).unwrap();
        let same_ends = Pair {
            id: [1u8; 32],
            ends: [a.public.clone(), b_same.public],
            hub: "100.70.0.3:55003".parse().unwrap(),
        };
        assert!(validate_distinct_hosts(&same_ends, false).is_err());
        let same_hub = Pair {
            id: [2u8; 32],
            ends: [a.public.clone(), b_diff.public.clone()],
            hub: "100.70.0.1:55003".parse().unwrap(),
        };
        assert!(validate_distinct_hosts(&same_hub, false).is_err());
        let distinct = Pair {
            id: [3u8; 32],
            ends: [a.public, b_diff.public],
            hub: "100.70.0.3:55003".parse().unwrap(),
        };
        assert!(validate_distinct_hosts(&distinct, false).is_ok());
    }
    #[test]
    fn a_slow_computer_is_called_slow_and_only_an_unreached_one_may_be_off() {
        let off = "Check that it is on.";
        for reached in [NoAnswer::Busy, NoAnswer::Slow, NoAnswer::CutOff] {
            let message = no_answer_message(&anyhow::anyhow!("io").context(reached), off);
            assert!(message.starts_with("That computer is on, but"));
            assert_eq!(message.contains("it is slow"), reached != NoAnswer::CutOff);
        }
        assert_eq!(no_answer_message(&anyhow::anyhow!("io"), off), off);
    }
    #[test]
    fn switched_off_pair_stays_off_after_restart() {
        let (mut s, req) = fixture();
        s.edit(&req).unwrap();
        assert!(!s.entries[0].enabled);
        for on in [true, false] {
            s.edit(&json!({"action":"access","enabled":on,"id":req["id"]}))
                .unwrap();
            let restored: Store = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
            assert_eq!(restored.entries[0].enabled, on);
        }
    }
    #[test]
    fn m1_aborted_allow_rollback_retires_id_and_clears_pending() {
        let (mut s, req) = fixture();
        // Simulate rollback calling remove(id) on an endpoint whose allow never completed.
        s.edit(&json!({"action":"remove","id":req["id"]})).unwrap();
        assert!(
            s.pending.is_none(),
            "aborted rollback remove must clear armed pending identity"
        );
        assert!(
            s.retired.contains(&[0u8; 32]),
            "aborted rollback remove must retire the rolled-back pair id"
        );
        assert!(
            s.edit(&req).is_err(),
            "replaying allow immediately after rollback must fail"
        );
        // Even after a fresh prepare, the rolled-back pair id must remain retired.
        let fresh = s.edit(&json!({"action":"prepare"})).unwrap();
        let mut replay = req.clone();
        replay["entry"]["pair"]["ends"][0] = fresh["end"].clone();
        assert!(
            s.edit(&replay).is_err(),
            "replaying rolled-back pair id after fresh prepare must still fail"
        );
    }
    #[test]
    fn m4a_hub_enforces_prepare_nonce_and_rejects_duplicate_pairs() {
        let hub = LocalNode {
            server_id: "S3".into(),
            name: "Main".into(),
            address: "100.70.0.3:55003".parse().unwrap(),
        };
        let end_a = Identity::new(
            "S1".into(),
            "EndA".into(),
            "100.70.0.1:55001".parse().unwrap(),
        )
        .unwrap();
        let end_b = Identity::new(
            "S2".into(),
            "EndB".into(),
            "100.70.0.2:55002".parse().unwrap(),
        )
        .unwrap();
        let mut store = Store {
            me: hub,
            entries: vec![],
            retired: Default::default(),
            pending: None,
            pending_removals: vec![],
            known_machines: Default::default(),
        };
        let prepared = store.edit(&json!({"action":"prepare"})).unwrap();
        let nonce: Id = serde_json::from_value(prepared["nonce"].clone()).unwrap();
        let mut forged_id = nonce;
        forged_id[0] ^= 0xff;
        let forged_req = json!({
            "action": "allow",
            "id": forged_id,
            "entry": {
                "pair": {
                    "id": forged_id,
                    "ends": [end_a.public, end_b.public],
                    "hub": "100.70.0.3:55003"
                },
                "hub_id": "S3",
                "hub_name": "Main",
                "enabled": false
            }
        });
        assert!(
            store.edit(&forged_req).is_err(),
            "hub allow must reject a pair id that does not match its prepare nonce"
        );

        // Legitimate first pair succeeds with hub's prepare nonce.
        let prepared1 = store.edit(&json!({"action":"prepare"})).unwrap();
        let id1 = prepared1["nonce"].clone();
        let req1 = json!({
            "action": "allow",
            "id": id1,
            "entry": {
                "pair": {
                    "id": id1,
                    "ends": [end_a.public, end_b.public],
                    "hub": "100.70.0.3:55003"
                },
                "hub_id": "S3",
                "hub_name": "Main",
                "enabled": false
            }
        });
        store.edit(&req1).unwrap();
        assert_eq!(store.entries.len(), 1);

        // Duplicate pair for the same two endpoints (even reversed order) must be rejected on Hub.
        let prepared2 = store.edit(&json!({"action":"prepare"})).unwrap();
        let id2 = prepared2["nonce"].clone();
        let req2 = json!({
            "action": "allow",
            "id": id2,
            "entry": {
                "pair": {
                    "id": id2,
                    "ends": [end_b.public, end_a.public],
                    "hub": "100.70.0.3:55003"
                },
                "hub_id": "S3",
                "hub_name": "Main",
                "enabled": false
            }
        });
        assert!(
            store.edit(&req2).is_err(),
            "hub must reject duplicate relay entries for the same two endpoints"
        );
        assert_eq!(store.entries.len(), 1);
    }
    #[test]
    fn l3_store_persists_no_unused_private_key_after_removal() {
        let (mut s, req) = fixture();
        let fresh_json = serde_json::to_string(&s).unwrap();
        assert!(
            !fresh_json.contains("\"key\""),
            "fresh store must not persist unused private key"
        );
        assert!(
            !fresh_json.contains("\"certificate\""),
            "fresh store must not persist unused certificate"
        );
        s.edit(&req).unwrap();
        s.edit(&json!({"action":"remove","id":req["id"]})).unwrap();
        let after_remove = serde_json::to_string(&s).unwrap();
        assert!(
            !after_remove.contains("\"key\""),
            "store after removal must not retain any private key"
        );
        assert!(
            !after_remove.contains("\"certificate\""),
            "store after removal must not retain any certificate"
        );

        // Legacy Identity-shaped `me` still deserializes and strips unused key/cert on re-save.
        let legacy_me = Identity::new(
            "S9".into(),
            "Legacy".into(),
            "100.70.0.9:55009".parse().unwrap(),
        )
        .unwrap();
        let legacy_json = json!({
            "me": legacy_me,
            "entries": [],
            "retired": [],
        });
        let loaded: Store = serde_json::from_value(legacy_json).unwrap();
        assert_eq!(loaded.me.server_id, "S9");
        assert_eq!(loaded.me.name, "Legacy");
        assert_eq!(loaded.me.address, "100.70.0.9:55009".parse().unwrap());
        let resaved = serde_json::to_string(&loaded).unwrap();
        assert!(!resaved.contains("\"key\""));
        assert!(!resaved.contains("\"certificate\""));
    }
}

#[cfg(test)]
pub(crate) fn block_test_direct(block: bool) {
    BLOCK_DIRECT.store(block, std::sync::atomic::Ordering::SeqCst);
}
#[cfg(test)]
static BLOCK_DIRECT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
pub(crate) fn legacy_blocked(server: &str) -> bool {
    [
        registry::find(server),
        registry::find_by_server_or_machine("", Some("private-test")),
    ]
    .into_iter()
    .all(|c| c.is_some_and(|v| !v.agent_access && v.token().is_empty() && v.base_url.is_empty()))
}
