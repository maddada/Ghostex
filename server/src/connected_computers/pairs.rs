//! CDXC:RemotePairing 2026-12-20 DECISION:
//! Q2061, direct with the main computer as backup. Each computer's owner
//! authorizes the same pair. The main computer copies encrypted bytes only.
//! A pair never turns into an SSH login, an owner token or a chain of relays.
use super::{registry, relay};
use crate::{paths::GxserverPaths, security::Principal};
use anyhow::{bail, ensure, Context, Result};
use ghostex_pair_route::{End, Handler, Identity, Pair, Permit};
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
type Reply = (u16, Option<String>, Vec<u8>);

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
    saved_ends: [Option<String>; 2],
}
fn explicit_access<'de, D: serde::Deserializer<'de>>(input: D) -> Result<bool, D::Error> {
    Ok(Value::deserialize(input)?.as_bool() == Some(true))
}

#[derive(Clone, Serialize, Deserialize)]
struct Store {
    me: Identity,
    entries: Vec<Entry>,
    #[serde(skip)]
    pending: Option<(Identity, Instant)>,
    #[serde(default)]
    retired: std::collections::BTreeSet<Id>,
}
struct State {
    path: PathBuf,
    paths: GxserverPaths,
    data: Store,
}
static NODE: Mutex<Option<State>> = Mutex::new(None);
static INIT: Mutex<()> = Mutex::new(());
fn node() -> std::sync::MutexGuard<'static, Option<State>> {
    NODE.lock().unwrap_or_else(|e| e.into_inner())
}
#[cfg(test)]
pub(crate) fn reset_for_tests() {
    *node() = None;
    tickets().lock().unwrap_or_else(|e| e.into_inner()).clear();
}
fn file(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join("pairing").join("approved-pairs.json")
}

fn tailnet(ip: IpAddr) -> bool {
    matches!(ip,IpAddr::V4(v) if v.octets()[0]==100 && (64..128).contains(&v.octets()[1]))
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
    if let Some(computer) = registry::find(server_id)
        .filter(|c| c.direction == registry::Direction::Outbound)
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
    let bytes = serde_json::to_vec(data)?;
    crate::remote_access::server_links::write_private(path, &bytes);
    ensure!(std::fs::read(path)? == bytes, "Couldn't save the pair.");
    Ok(())
}

pub(crate) fn restore(paths: &GxserverPaths, server: &str) {
    if file(paths).is_file() {
        let _ = start(paths, server);
    }
}
fn start(paths: &GxserverPaths, server: &str) -> Result<()> {
    let _guard = INIT.lock().unwrap_or_else(|e| e.into_inner());
    let path = file(paths);
    if let Some(state) = node().as_ref() {
        ensure!(state.path == path, "Different computer profile.");
        return Ok(());
    }
    let (data, listener) = match std::fs::read(&path) {
        Ok(bytes) => {
            let data: Store = serde_json::from_slice(&bytes)?;
            ensure!(
                data.me.public.server_id == server && tailnet(data.me.public.address.ip()),
                "This link belongs to a different computer."
            );
            for row in &data.entries {
                row.pair.validate()?;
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
                            && row.pair.hub == data.me.public.address),
                    "Wrong endpoint"
                );
            }
            // Always load the deny rules, including during startup before
            // Tailscale has brought up its interface.
            let listener = TcpListener::bind(data.me.public.address).ok();
            (data, listener)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let ip = crate::remote_access::read_tailscale_status()
                .ip
                .and_then(|s| s.parse::<IpAddr>().ok())
                .filter(|ip| tailnet(*ip))
                .context("Connect all three computers to Tailscale first.")?;
            let listener = TcpListener::bind((ip, 0))?;
            let me = Identity::new(
                server.to_owned(),
                super::this_computer_name(),
                listener.local_addr()?,
            )?;
            let data = Store {
                me,
                entries: vec![],
                pending: None,
                retired: Default::default(),
            };
            save(&path, &data)?;
            (data, Some(listener))
        }
        Err(e) => return Err(e.into()),
    };
    let address = data.me.public.address;
    *node() = Some(State {
        path,
        data,
        paths: paths.clone(),
    });
    std::thread::Builder::new()
        .name("gx-pair-listen".into())
        .spawn(move || {
            let mut first = listener;
            loop {
                if let Some(socket) = first.take().or_else(|| TcpListener::bind(address).ok()) {
                    let _ = ghostex_pair_route::listen(socket, Arc::new(Incoming));
                }
                std::thread::sleep(Duration::from_secs(20));
            }
        })?;
    Ok(())
}

impl Entry {
    // A saved connection and the main computer's pairing can be removed
    // independently. A missing or disabled saved hub cannot forward traffic.
    fn backup_allowed(&self, paths: &GxserverPaths) -> bool {
        if self.backup_removed {
            return false;
        }
        let Some(machine) = &self.saved_hub else {
            return true;
        };
        crate::shared_settings_file::read_shared_settings_arc(paths)
            .and_then(|s| {
                s["remoteMachines"].as_array().map(|rows| {
                    rows.iter()
                        .any(|r| r["id"] == *machine && r["disabled"] != true)
                })
            })
            .unwrap_or(false)
    }

    fn other(&self, me: &Identity) -> Option<&End> {
        let local = self.local.as_ref()?;
        if local.public.server_id != me.public.server_id
            || local.public.address != me.public.address
        {
            return None;
        }
        Some(&self.pair.ends[1 - self.pair.side(local).ok()?])
    }
}
impl Store {
    fn edit(&mut self, params: &Value) -> Result<Value> {
        let action = params["action"].as_str().unwrap_or_default();
        if action == "prepare" {
            // One fresh identity per approval. Removal destroys the credential the other
            // endpoint pinned, including when that endpoint is offline during removal.
            let fresh = Identity::new(
                self.me.public.server_id.clone(),
                self.me.public.name.clone(),
                self.me.public.address,
            )?;
            let result = json!({"version":1,"end":fresh.public,"nonce":rand::random::<[u8;32]>()});
            self.pending = Some((fresh, Instant::now() + Duration::from_secs(120)));
            return Ok(result);
        }
        let id: Id = serde_json::from_value(params["id"].clone())?;
        let index = self.entries.iter().position(|e| e.pair.id == id);
        match action {
            "allow" => {
                let mut entry: Entry = serde_json::from_value(params["entry"].clone())?;
                let (identity, until) = self.pending.take().context("Review this pair again.")?;
                ensure!(
                    until > Instant::now() && !self.retired.contains(&id),
                    "This approval expired or was removed."
                );
                entry.local = None;
                let p = &entry.pair;
                p.validate()?;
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
                if self.me.public.server_id == entry.hub_id {
                    ensure!(
                        p.hub == self.me.public.address,
                        "The main computer changed."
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
                let row = &mut self.entries[index.context("Pair removed.")?];
                ensure!(
                    row.other(&self.me).is_some(),
                    "Remove backup on an endpoint."
                );
                row.backup_removed = true;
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
                if let Some(i) = index {
                    self.entries.remove(i);
                    self.retired.insert(id);
                }
            }
            _ => bail!(UPDATE),
        }
        Ok(json!({"version":1}))
    }
}

pub(crate) fn manage(
    paths: &GxserverPaths,
    server: &str,
    caller: &Principal,
    params: &Value,
) -> Result<Value> {
    ensure!(
        matches!(caller, Principal::Owner { .. }),
        "Only a signed-in owner can approve or change a computer pair."
    );
    ensure!(params["version"] == 1, UPDATE);
    if params["action"] == "list" {
        if file(paths).is_file() {
            start(paths, server)?;
        }
        return Ok(json!({"version":1,"pairs":summary()}));
    }
    start(paths, server)?;
    if params["action"] == "access" && params["enabled"] == true {
        let server_id = {
            let guard = node();
            let state = guard.as_ref().context("Pair state unavailable.")?;
            let id: Id = serde_json::from_value(params["id"].clone())?;
            state
                .data
                .entries
                .iter()
                .find(|e| e.pair.id == id)
                .and_then(|row| row.other(&state.data.me))
                .context("Pair removed.")?
                .server_id
                .clone()
        };
        ensure!(
            registry::switch_permits(&server_id)
                && !crate::remote_access::server_links::access_off(paths, &server_id),
            "Turn on Agent access for the saved computer first."
        );
    }
    let mut saved_ends = [None, None];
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
            registry::find(hub_id).and_then(|c| c.machine_id)
        }
    } else {
        None
    };
    let mut guard = node();
    let state = guard.as_mut().context("Pair state unavailable.")?;
    ensure!(
        params["expected"] == state.data.me.public.server_id,
        "The computer changed. Check Devices again."
    );
    let mut next = state.data.clone();
    let result = next.edit(params)?;
    if params["action"] == "allow" {
        let added = next.entries.last_mut().context("Pair missing")?;
        added.saved_hub = saved_hub;
        added.saved_ends = saved_ends;
    }
    let audit_event = if params["action"] != "prepare" {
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
    if params["action"] == "prepare" {
        state.data.pending = next.pending;
    } else {
        save(&state.path, &next)?;
        state.data = next;
    }
    drop(guard);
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
    let guard = node();
    let Some(state) = guard.as_ref() else {
        return vec![];
    };
    let me = &state.data.me;
    state
        .data
        .entries
        .iter()
        .map(|e| {
            json!({
                "id":e.pair.id,"names":e.pair.ends.each_ref().map(|p|&p.name),
                "servers":e.pair.ends.each_ref().map(|p|&p.server_id),
                "backupRemoved":!e.backup_allowed(&state.paths),"hub":e.hub_name,"hubId":e.hub_id,"enabled":e.enabled,
                "other":e.other(me).map(|o|&o.server_id)
            })
        })
        .collect()
}

pub(super) fn off(server: &str) -> bool {
    selected(server).is_some_and(|(e, _)| !e.enabled)
}

// An explicit switch-off must outlive the desktop registration's three-minute lease.
pub(crate) fn disable(server: &str) {
    let mut guard = node();
    let Some(state) = guard.as_mut() else { return };
    let data = &mut state.data;
    let mut changed = false;
    for row in &mut data.entries {
        if row.enabled && row.other(&data.me).is_some_and(|p| p.server_id == server) {
            row.enabled = false;
            changed = true;
        }
    }
    if changed {
        if let Err(e) = save(&state.path, &state.data) {
            eprintln!("Could not persist Agent access off: {e}");
        }
    }
}
// A server link may disappear while the other computers are offline. Never
// restore the backup just because the main computer was added again later.
pub(super) fn remember_saved_hub(server: &str, machine: &str) {
    let mut guard = node();
    let Some(state) = guard.as_mut() else { return };
    let mut changed = false;
    for entry in &mut state.data.entries {
        if entry.hub_id == server && entry.local.is_some() && entry.saved_hub.is_none() {
            entry.saved_hub = Some(machine.to_owned());
            changed = true;
        }
    }
    if changed {
        if let Err(error) = save(&state.path, &state.data) {
            eprintln!("Could not remember saved backup: {error}");
        }
    }
}
pub(crate) fn forget_backup(paths: &GxserverPaths, server: &str) {
    let mut guard = node();
    let Some(state) = guard.as_mut() else { return };
    if state.path != file(paths) {
        return;
    }
    let mut changed = false;
    for entry in &mut state.data.entries {
        if entry.hub_id == server && entry.local.is_some() && !entry.backup_removed {
            entry.backup_removed = true;
            changed = true;
        }
    }
    if changed {
        if let Err(error) = save(&state.path, &state.data) {
            eprintln!("Could not save removal of pair backup: {error}");
        }
    }
}

fn selected(server: &str) -> Option<(Entry, Identity)> {
    let guard = node();
    let state = guard.as_ref()?;
    let me = &state.data.me;
    let entry = state
        .data
        .entries
        .iter()
        .find(|e| e.other(me).is_some_and(|p| p.server_id == server))?;
    Some((entry.clone(), entry.local.clone()?))
}

pub(super) fn list() -> Vec<registry::ConnectedComputer> {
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
            Some(registry::ConnectedComputer::pair(
                &other.server_id,
                &other.name,
                e.enabled,
            ))
        })
        .collect()
}

pub(super) fn allowed(path: &str) -> bool {
    relay::relay_forwards(path)
        && matches!(
            path,
            "/api/listProjects"
                | "/api/listRecentProjects"
                | "/api/listSessions"
                | "/api/findSessions"
                | "/api/readSessionChat"
                | "/api/readSessionChatQueue"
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
        )
}

#[derive(Serialize, Deserialize)]
struct Call {
    id: Id,
    path: String,
    body: Vec<u8>,
}

pub(super) fn send(server: &str, path: &str, body: &[u8]) -> Result<Reply> {
    ensure!(
        allowed(path),
        "This action isn't available over a computer pair."
    );
    let (row, me) = selected(server).context("This computer pair was removed.")?;
    ensure!(
        row.enabled && registry::switch_permits(server),
        "Agent access is off."
    );
    let request = serde_json::to_vec(&Call {
        id: row.pair.id,
        path: path.to_owned(),
        body: body.to_vec(),
    })?;
    let backup = {
        let guard = node();
        let state = guard.as_ref().context("Pair state unavailable.")?;
        row.backup_allowed(&state.paths)
    };
    let pair = row.pair;
    #[cfg(test)]
    let pair = if BLOCK_DIRECT.load(std::sync::atomic::Ordering::SeqCst) {
        let mut blocked = pair;
        let peer = 1 - blocked.side(&me)?;
        blocked.ends[peer].address.set_port(0);
        blocked
    } else {
        pair
    };
    let (route,reply)=match ghostex_pair_route::exchange(&pair,&me,&request,backup){
        Ok(result)=>result,
        Err(e) if e.is::<ghostex_pair_route::AccessOff>()=>{
            let error=crate::protocol::rpc_error("agentAccessOff","Agent access is off on the other computer. Open Devices there to change it.",None);
            return Ok((403,Some("application/json".into()),serde_json::to_vec(&error)?))
        }
        Err(e)=>return Err(e.context("The pair did not answer. Check Approved pairs on both computers and the backup computer.")),
    };
    #[cfg(test)]
    println!("TRANSPORT {route:?}");
    let _ = route;
    Ok(serde_json::from_slice(&reply)?)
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
    if !token.starts_with("gxpeer_pair_") {
        return None;
    }
    let map = tickets().lock().unwrap();
    let ticket = map.get(token)?;
    let (row, me) = selected(&ticket.server)?;
    if ticket.until < Instant::now()
        || row.pair.id != ticket.id
        || !row.enabled
        || !registry::switch_permits(&ticket.server)
    {
        return None;
    }
    Some(registry::PeerAuthorization::Allowed {
        server_id: ticket.server.clone(),
        name: row.other(&me)?.name.clone(),
    })
}

struct Incoming;
impl Handler for Incoming {
    fn lookup(&self, id: &Id) -> Option<(Pair, Permit)> {
        let guard = node();
        let state = guard.as_ref()?;
        let row = state.data.entries.iter().find(|e| &e.pair.id == id)?;
        let permit = if row.other(&state.data.me).is_some() {
            Permit::Endpoint {
                me: row.local.clone()?,
                enabled: row.enabled,
                backup: row.backup_allowed(&state.paths),
            }
        } else if row.hub_id == state.data.me.public.server_id
            && row.pair.hub == state.data.me.public.address
            && row.local.is_none()
        {
            Permit::Hub
        } else {
            return None;
        };
        Some((row.pair.clone(), permit))
    }
    fn handle(&self, id: &Id, sender: &str, request: Vec<u8>) -> Result<Vec<u8>> {
        let call: Call = serde_json::from_slice(&request)?;
        ensure!(
            &call.id == id && allowed(&call.path) && registry::switch_permits(sender),
            "Request refused."
        );
        let port = super::peer_listener::peer_listener_port().context("No peer listener")?;
        let token = format!("gxpeer_pair_{}", hex::encode(rand::random::<[u8; 32]>()));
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
            call.body,
        );
        tickets().lock().unwrap().remove(&token);
        Ok(serde_json::to_vec(&result?)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Store, Value) {
        let me = Identity::new(
            "S1".into(),
            "First".into(),
            "100.70.0.1:55001".parse().unwrap(),
        )
        .unwrap();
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
        };
        let prepared = store.edit(&json!({"action":"prepare"})).unwrap();
        let req = json!({"action":"allow","id":vec![0u8;32],"entry":{"pair":{"id":vec![0u8;32],"ends":[prepared["end"],other.public],"hub":"100.70.0.3:55003"},"hub_id":"S3","hub_name":"Main","enabled":true}});
        (store, req)
    }
    #[test]
    fn never_approved_computer_cannot_claim_a_route() {
        let (mut s, mut req) = fixture();
        req["entry"]["pair"]["ends"][0]["serverId"] = json!("S4");
        assert!(s.edit(&req).is_err());
        assert!(s.entries.is_empty());
        assert!(!allowed("/api/computers/S4/relay/api/listSessions"));
        assert!(!allowed(ENDPOINT));
        for caller in [
            Principal::Anonymous,
            Principal::LocalAgent,
            Principal::Peer {
                server_id: "S1".into(),
                name: "Owner".into(),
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
        let a = Identity::new("S1".into(), "A".into(), "100.70.0.1:55001".parse().unwrap()).unwrap();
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
