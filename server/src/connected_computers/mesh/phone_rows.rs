//! Follows on this computer what the others say about the user's phones: lets a phone in here that
//! was let in on one of them, and takes one out that was taken out anywhere.
//!
//! CDXC:RemotePairing 2026-12-26 WHY:
//! A pairing that came this way is known by its id alone (`ghostex_pair_route::phones::is_row`), so
//! one that no approval stands behind any more goes, also when the list of phones was lost. While
//! this computer's Agent access is off, or it is in no mesh, no phone gets in this way, and
//! whatever it paired with itself stays.
//!
//! CDXC:RemotePairing 2026-12-26 WHY:
//! What was taken out goes by its mark, not by the time: a mark that is new here ends every pairing
//! of that phone, and one made by hand after that stays. That also holds while this computer is in
//! no mesh, so one that was taken out itself still follows what it was told last.
use super::{mesh, phone_lines, sync, State, BROKEN};
use crate::{
    remote_access::{
        cached_remote_access_identity, cached_tailscale_status, easy_connect_addresses,
        mesh_phones::{self, Added, Tools},
        read_ssh_access_status, ssh_port_for_pairing, PairedDeviceStatus, RemoteAccessPlatform,
        RemotePairedDeviceRecord, RemotePairingRepository,
    },
    tailcat::{read_tailcat_status_payload_for_paths, tailcat_gxserver_api_port},
};
use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ghostex_pair_route::{
    mesh::{Access, Mesh},
    phones::{is_row, out_id, row_id, short_key, Card, EasyAddress, Followed, Host, Outs},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Condvar, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

const EVERY: Duration = Duration::from_secs(60);
/// The SSH server writes a line in its log each time it is asked.
const SSH_ASKED_EVERY: Duration = Duration::from_secs(5 * 60);

static TOOLS: OnceLock<Tools> = OnceLock::new();
static DUE: Mutex<bool> = Mutex::new(false);
static RING: Condvar = Condvar::new();
/// One at a time: the rounds, and a click in Settings.
static FOLLOWING: Mutex<()> = Mutex::new(());

/// Called once while gxserver starts. Without it (in tests) no pairing here is touched.
pub(crate) fn use_phones(tools: Tools) {
    let _ = TOOLS.set(tools);
    run();
}

pub(super) fn wake() {
    *DUE.lock().unwrap_or_else(|e| e.into_inner()) = true;
    RING.notify_all();
}

fn run() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return wake();
    }
    let spawned = std::thread::Builder::new()
        .name("gx-mesh-phones".into())
        .spawn(|| loop {
            *DUE.lock().unwrap_or_else(|e| e.into_inner()) = false;
            if let Err(error) = follow(None) {
                eprintln!("[gxserver] could not follow the phones of your computers: {error:#}");
            }
            let due = DUE.lock().unwrap_or_else(|e| e.into_inner());
            let _ = RING.wait_timeout_while(due, EVERY, |due| !*due);
        });
    if spawned.is_err() {
        STARTED.store(false, Ordering::SeqCst);
    }
}

/// One click in Settings on this computer: lets in the phones that wait for an administrator, and
/// takes away what is left of those that are out.
pub(super) fn with_prompt(phone: &str) -> Result<()> {
    follow(Some(phone))
}

#[derive(Default)]
struct Wanted {
    /// By the id of its pairing here: the approval, and the phone.
    rows: BTreeMap<String, (String, Card)>,
    /// The marks this computer has yet to follow.
    out: Outs,
    /// The device keys among them that are in again by now, also here.
    in_again: BTreeSet<String>,
    /// Other computers want to know how phones get here.
    told: bool,
}

impl State {
    /// Whether phones the others let in may use this computer.
    pub(super) fn takes_phones(&self) -> bool {
        let me = self.saved.joined.as_ref().and_then(super::Joined::listed);
        me.is_some_and(|me| me.access == Access::On && !me.doubled)
            && self.mesh().is_some_and(|m| !m.crowded() && !m.full())
            && !BROKEN.load(Ordering::SeqCst)
    }

    fn wanted(&self) -> Wanted {
        let phones = self.phones.phones();
        let live = phones.live().filter(|_| self.takes_phones());
        let rows: BTreeMap<_, _> = live
            .map(|(phone, card)| {
                let id = phone.id();
                (row_id(&self.server_id, &id), (id, card))
            })
            .collect();
        Wanted {
            told: !rows.is_empty(),
            in_again: rows
                .values()
                .map(|(_, card)| card.device_key.clone())
                .collect(),
            rows,
            out: self.phones.unfollowed(),
        }
    }
}

fn follow(prompt: Option<&str>) -> Result<()> {
    let Some(tools) = TOOLS.get() else {
        return Ok(());
    };
    let _one = FOLLOWING.lock().unwrap_or_else(|e| e.into_inner());
    // No other computers, or a copy that can't be read: nobody comes in through them.
    let wanted = mesh().as_ref().map(State::wanted).unwrap_or_default();
    let db = crate::storage::open_gxserver_database(&tools.paths)?;
    let paired = RemotePairingRepository::new(&db).list_devices()?;
    let key = |device: &RemotePairedDeviceRecord| {
        device.device_key.as_ref().map(|key| key.public_key.clone())
    };
    let phone = |device: &&RemotePairedDeviceRecord| {
        device.status == PairedDeviceStatus::Paired && device.api_token_hash.is_some()
    };
    let own: BTreeMap<String, &RemotePairedDeviceRecord> = paired
        .iter()
        .filter(|device| !is_row(&device.id))
        .filter(phone)
        .filter_map(|device| Some((key(device)?, device)))
        .collect();
    // Taken out on another computer. One that is in again on all of them keeps its pairing.
    let out = |device: &RemotePairedDeviceRecord| {
        key(device).is_some_and(|k| wanted.out.contains_key(&k) && !wanted.in_again.contains(&k))
    };
    let mut over: Vec<&RemotePairedDeviceRecord> = paired
        .iter()
        .filter(|device| !is_row(&device.id) && out(device))
        .collect();
    let rows = paired.iter().filter(|device| is_row(&device.id));
    // One that paired with this computer itself needs no second pairing.
    over.extend(rows.filter(|device| {
        !wanted.rows.contains_key(&device.id) || key(device).is_some_and(|k| own.contains_key(&k))
    }));
    let over: Vec<RemotePairedDeviceRecord> = over.into_iter().cloned().collect();
    let gone: BTreeSet<&str> = over.iter().map(|device| device.id.as_str()).collect();
    let still_own: BTreeSet<String> = own
        .iter()
        .filter(|(_, device)| !gone.contains(device.id.as_str()))
        .map(|(key, _)| key.clone())
        .collect();
    let own_login: Vec<&String> = own
        .iter()
        .filter(|(key, device)| still_own.contains(*key) && device.is_over_ssh())
        .map(|(key, _)| key)
        .collect();
    let (mut failed, mut still_here) = (None, BTreeSet::new());
    for device in &over {
        // One that can't go now doesn't hold up the others.
        let line_left = |id: &str| {
            phone_lines::keep(
                &tools.paths,
                id,
                phone_lines::Line {
                    name: device.name.clone(),
                    key: key(device).unwrap_or_default(),
                },
            )
        };
        match mesh_phones::remove(tools, &db, &device.id, line_left) {
            Ok(()) => {
                note(&device.name, "can’t use this computer any more");
                if phone_lines::read(&tools.paths).contains_key(&device.id) {
                    note_here(
                        &device.name,
                        crate::audit::PHONE_KEY_LEFT,
                        "can still sign in to {here} over SSH",
                    );
                }
            }
            Err(error) => {
                still_here.extend(key(device));
                failed = Some(error);
            }
        }
    }
    let followed: Outs = wanted
        .out
        .iter()
        .filter(|(key, _)| !still_here.contains(*key))
        .map(|(key, marks)| (key.clone(), marks.clone()))
        .collect();
    for id in phone_lines::read(&tools.paths).keys() {
        // Without a click only where nobody has to be asked, such as a file that couldn't be written.
        let gone = match prompt {
            Some(_) => mesh_phones::remove_line(id).map(|()| true)?,
            None => mesh_phones::remove_line_without_prompt(id),
        };
        if gone {
            phone_lines::gone(&tools.paths, id)?;
        }
    }
    let (mut ready, mut waiting) = (vec![], BTreeSet::new());
    let mut here = still_own.clone();
    here.extend(still_here);
    for (row, (approval, card)) in &wanted.rows {
        if still_own.contains(&card.device_key) {
            continue;
        }
        let new = paired.iter().all(|device| device.id != *row);
        let asked = prompt == Some(approval.as_str());
        match mesh_phones::add(tools, &db, row, card, asked) {
            Ok(Added::Ready) => {
                ready.push(approval.clone());
                here.insert(card.device_key.clone());
                if new {
                    note(&card.name, "can use this computer, too");
                    let mut guard = mesh();
                    if (guard.as_mut())
                        .is_some_and(|state| state.phones.came_with_the_update(&card.device_key))
                    {
                        drop(guard);
                        note_here(&card.name, crate::audit::PHONE_CAME, "can use {here} now");
                    }
                }
            }
            Ok(Added::NeedsPrompt) => {
                waiting.insert(approval.clone());
            }
            Err(error) => failed = Some(error),
        }
    }
    let host = wanted
        .told
        .then(|| host(tools, ready, waiting.iter().cloned().collect()));
    let lines = phone_lines::read(&tools.paths);
    let told = {
        let mut guard = mesh();
        let Some(state) = guard.as_mut() else {
            return Ok(());
        };
        state.phones.waiting = waiting;
        state.phones.drop_cards(&still_own);
        state.phones.followed(followed);
        state.drop_closed();
        let unfollowed = state.phones.unfollowed();
        let outs = state.phones.phones().all_outs().iter();
        let short = |keys: &mut dyn Iterator<Item = &String>| -> BTreeSet<String> {
            keys.take(Followed::MOST)
                .map(|key| short_key(key))
                .collect()
        };
        let news = state.sign_followed(Followed {
            outs: outs
                .filter(|(key, _)| !unfollowed.contains_key(*key))
                .map(|(key, marks)| out_id(key, marks))
                .take(Followed::MOST)
                .collect(),
            paired: short(&mut here.iter()),
            lines: short(&mut lines.values().map(|line| &line.key)),
            // Fewer, so the four of them fit.
            own_login: short(&mut own_login.into_iter().take(Followed::MOST / 2)),
            n: 0,
        });
        // Only while this is still what it says.
        let host = host.transpose()?.filter(|_| state.takes_phones());
        host.is_some_and(|host| state.sign_host(host)) | news
    };
    if told {
        sync::wake();
    }
    failed.map_or(Ok(()), Err)
}

fn note(phone: &str, what: &str) {
    crate::audit::record(
        crate::audit::Action::new("computers.phone", format!("{phone} {what}"))
            .target(phone.to_owned()),
        crate::audit::Actor::Ghostex,
        crate::audit::Outcome::Done,
        None,
    );
}

/// Somebody has to look at this computer, `{here}`, and may be anywhere: this one reaches the bell
/// and the other phones.
fn note_here(phone: &str, action: &'static str, what: &str) {
    let what = what.replace("{here}", &super::super::this_computer_name());
    crate::audit::record(
        crate::audit::Action::new(action, format!("{phone} {what}")).target(phone.to_owned()),
        crate::audit::Actor::Ghostex,
        crate::audit::Outcome::Done,
        None,
    );
}

/// How a phone reaches this computer now.
fn host(tools: &Tools, ready: Vec<String>, waiting: Vec<String>) -> Result<Host> {
    static SSH: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let easy = read_tailcat_status_payload_for_paths(&tools.paths, &tools.tailcat);
    let who = cached_remote_access_identity().context("Could not read this computer's name.")?;
    let ssh_port = ssh_port_for_pairing(&easy.ports);
    let ssh = {
        let mut asked = SSH.lock().unwrap_or_else(|e| e.into_inner());
        match *asked {
            Some((at, ssh)) if at.elapsed() < SSH_ASKED_EVERY => ssh,
            _ => {
                let ssh = read_ssh_access_status(ssh_port).enabled;
                *asked = Some((Instant::now(), ssh));
                ssh
            }
        }
    };
    let address = cached_tailscale_status().reachable_address();
    let addresses = if easy.enabled {
        easy_connect_addresses(&easy)
    } else {
        vec![]
    };
    Ok(Host {
        user: who.username,
        platform: platform(who.platform).to_owned(),
        ssh_port,
        ssh,
        port: tailcat_gxserver_api_port(),
        tailscale: address.and_then(|(_, ip)| ip?.parse().ok()),
        easy: addresses
            .into_iter()
            .map(|at| EasyAddress {
                address: at.address,
                relay: at.relay,
                kind: at.kind.to_owned(),
            })
            .collect(),
        ready,
        waiting,
        n: 0,
    })
}

fn platform(of: RemoteAccessPlatform) -> &'static str {
    match of {
        RemoteAccessPlatform::Macos => "macos",
        RemoteAccessPlatform::Windows => "windows",
        RemoteAccessPlatform::Linux => "linux",
    }
}

/// The device key ids of the phones that may use all of the computers.
pub(crate) fn phones_everywhere() -> BTreeSet<String> {
    let guard = mesh();
    let state = guard.as_ref().filter(|state| state.takes_phones());
    let live = state
        .into_iter()
        .flat_map(|state| state.phones.phones().live());
    live.filter_map(|(_, card)| STANDARD.decode(card.device_key).ok())
        .map(|key| crate::security::approver_key_id(&key))
        .collect()
}

/// For [`State::mesh`]'s other users: which of `mesh`'s computers phones may use.
pub(super) fn open_to_phones(mesh: &Mesh, id: &str) -> bool {
    mesh.member(id)
        .is_some_and(|m| m.access == Access::On && !m.doubled)
}
