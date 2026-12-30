//! Runs this computer's Easy Connect door for the user's other computers, and dials theirs, while
//! Tailscale is off or missing on one side (`easy.rs` says when and whom).
//!
//! CDXC:RemotePairing 2026-12-26 WHY:
//! - The door leads to a listener of its own on this computer's loopback, not to gxserver's: it
//!   answers only links of the mesh, and those check the other computer's certificate.
//! - A tailcat client always accepts a connection at once, so whether anybody is there shows only
//!   in the TLS handshake. A computer that is just off would cost that wait on every call, so a
//!   door that didn't answer is left alone for a while.
//! - Two clients on one key push each other off the relay, so each door is dialled with one of a
//!   few keys of this computer's own.
//!
//! CDXC:RemotePairing 2026-12-26 WHY:
//! The door is on the relay picked in Settings, and Tailscale's public relays are the fallback
//! here too (the 2026-11-06 DECISION in tailcat/types.rs). Everybody knows the second address
//! beforehand, because while the relay is down there may be no way left to say it. The helper
//! behind it runs only while it can be needed: while the relay doesn't answer this computer, or
//! another one was reached only that way, and a while longer, until all have found back. The
//! picked relay is always tried first, and the check-in every minute goes back to it.
use super::{easy::Owed, mesh, sync, Id, State, BROKEN};
use crate::{
    connected_computers::pairs,
    paths::GxserverPaths,
    tailcat::{
        group::{
            group_dir, group_helper, group_key, known_group_key, relay_host, GroupHelper, GroupKey,
        },
        relay_probe::{read_key_relay_node, relay_answers, KeyRelayNode},
        TailcatRuntime,
    },
};
use anyhow::{bail, Result};
use ghostex_pair_route::{
    easy::{no_tailscale, Door},
    mesh::MemberId,
    Handler, Pair, Permit, RevokeKind, Route, To, Ways,
};
use ghostex_paths::tailcat_forward::{relay_hosts, ForwardProbe, ForwardSpec, TailcatForward};
use std::{
    cell::Cell,
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, MutexGuard, OnceLock,
    },
    time::{Duration, Instant},
};

const EVERY: Duration = Duration::from_secs(60);
/// The answer that brought the off, or the news that this computer is out, still goes through.
const LAST_ANSWER: Duration = Duration::from_secs(1);
/// How long a door may take to answer the first time (the two ends find each other over the relay)
/// and once it did.
const FIRST_ANSWER: Duration = Duration::from_secs(20);
const NEXT_ANSWER: Duration = Duration::from_secs(8);
/// While a door answered this recently, calls go there before Tailscale is tried.
const LATELY: Duration = Duration::from_secs(60);
/// The main computer's door answered in the check-in every minute, or the one before.
const HUB_ANSWERED: Duration = Duration::from_secs(130);
const IDLE: Duration = Duration::from_secs(3 * 60);
const TAILSCALE_READ_FOR: Duration = Duration::from_secs(20);
const INSTALLS_AGAIN: Duration = Duration::from_secs(60 * 60);
/// How long a door that didn't answer is left alone, longer each time.
const PAUSES: [u64; 7] = [10, 30, 60, 2 * 60, 5 * 60, 10 * 60, 15 * 60];
/// A relay that doesn't answer is asked again this soon before the backup opens.
const ASKED_AGAIN: Duration = Duration::from_secs(15);
/// How old a relay's last answer may be for the door here, and for a call that got none: that one
/// waited longer than this, so what the relay said before it doesn't count.
const RELAY_ANSWER: Duration = Duration::from_secs(50);
const RELAY_ANSWER_NOW: Duration = Duration::from_secs(5);
/// How long the backup stays open after it was needed last.
const BACKUP_STAYS: Duration = Duration::from_secs(5 * 60);

fn lock<T>(of: &'static Mutex<T>) -> MutexGuard<'static, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

/// The helpers' own runtime. Without it (in tests) no helper is ever started.
static HELPERS: OnceLock<(TailcatRuntime, tokio::runtime::Handle)> = OnceLock::new();

/// Called once while gxserver starts, on its async runtime.
pub(crate) fn use_helpers(helpers: TailcatRuntime) {
    let _ = HELPERS.set((helpers, tokio::runtime::Handle::current()));
}

#[derive(Clone)]
struct Own {
    helper: GroupHelper,
    relay: Option<String>,
    port: u16,
}
static OWN: Mutex<Option<Own>> = Mutex::new(None);

/// Why this computer has no door yet, for Settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Helper {
    #[default]
    Unknown,
    Ready,
    /// The helper is being downloaded, or built on a Mac.
    Installing,
    Missing,
}
static HELPER: Mutex<Helper> = Mutex::new(Helper::Unknown);

impl Helper {
    pub(super) fn now() -> Self {
        *lock(&HELPER)
    }
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Ready => "ready",
            Self::Installing => "installing",
            Self::Missing => "missing",
        }
    }
}

/// This computer's helper, keys and port, made the first time. Starts the download of the helper
/// when there is none.
fn own(paths: &GxserverPaths) -> Option<Own> {
    let (runtime, async_runtime) = HELPERS.get()?;
    let mut known = lock(&OWN);
    let relay = relay_host(paths);
    if let Some(own) = known.as_ref() {
        if own.relay == relay && own.helper.binary.is_file() {
            return Some(own.clone());
        }
    }
    let Some(binary) = crate::tailcat::resolve_client_tailcat_binary() else {
        static TRIED: Mutex<Option<Instant>> = Mutex::new(None);
        let mut tried = lock(&TRIED);
        let running = crate::tailcat::install::installation_status().running;
        if !running && tried.is_none_or(|at| at.elapsed() > INSTALLS_AGAIN) {
            *tried = Some(Instant::now());
            let _in_runtime = async_runtime.enter();
            crate::tailcat::install::start_installation(paths.clone(), runtime.clone());
        }
        *lock(&HELPER) = if crate::tailcat::install::installation_status().running {
            Helper::Installing
        } else {
            Helper::Missing
        };
        return None;
    };
    let made = group_helper(paths, binary).and_then(|helper| {
        Ok(Own {
            helper,
            relay,
            port: listen(paths)?,
        })
    });
    match made {
        Ok(own) => {
            *lock(&HELPER) = Helper::Ready;
            let mut backup = lock(&BACKUP);
            if backup.key.is_none() {
                backup.key = known_group_key(paths, None);
            }
            drop(backup);
            *known = Some(own.clone());
            Some(own)
        }
        Err(error) => {
            *lock(&HELPER) = Helper::Missing;
            eprintln!("[gxserver] could not set up Easy Connect between your computers: {error:#}");
            None
        }
    }
}

/// The port behind the door, on this computer's loopback, the same one every time if it is free.
fn listen(paths: &GxserverPaths) -> Result<u16> {
    static PORT: Mutex<Option<u16>> = Mutex::new(None);
    let mut port = lock(&PORT);
    if let Some(port) = *port {
        return Ok(port);
    }
    let file = group_dir(paths).join("port.txt");
    let last = std::fs::read_to_string(&file).ok();
    let last = last.and_then(|text| text.trim().parse::<u16>().ok());
    let here = |port| TcpListener::bind((Ipv4Addr::LOCALHOST, port));
    let listener = match last.map(here) {
        Some(Ok(listener)) => listener,
        _ => here(0)?,
    };
    let bound = listener.local_addr()?.port();
    std::fs::write(&file, bound.to_string())?;
    std::thread::Builder::new()
        .name("gx-mesh-door".into())
        .spawn(move || {
            let (incoming, connections) = pairs::incoming();
            let connections = connections.unwrap_or_default();
            let _ = ghostex_pair_route::listen_at_door(
                listener,
                Arc::new(AtDoor(incoming)),
                connections,
            );
        })?;
    *port = Some(bound);
    Ok(bound)
}

/// What comes in through the door: check-ins and calls of the mesh's own links, and nothing else.
struct AtDoor<H>(H);

impl<H: Handler> Handler for AtDoor<H> {
    fn lookup(&self, id: &Id) -> Option<(Pair, Permit)> {
        let (open, just_shut) = {
            let guard = mesh();
            let state = guard.as_ref()?;
            (state.easy_on(), state.easy.just_shut())
        };
        if BROKEN.load(Ordering::SeqCst) || !super::is_mesh_link(id) || !(open || just_shut) {
            return None;
        }
        let (pair, mut permit) = self.0.lookup(id)?;
        if !open {
            match &mut permit {
                Permit::Endpoint { enabled, .. } => *enabled = false,
                Permit::Hub => return None,
            }
        }
        Some((pair, permit))
    }
    fn mesh(&self, id: &Id, sender: &str, message: Vec<u8>) -> Result<Vec<u8>> {
        self.0.mesh(id, sender, message)
    }
    fn handle(&self, id: &Id, sender: &str, request: Vec<u8>) -> Result<Vec<u8>> {
        self.0.handle(id, sender, request)
    }
    fn revoke(&self, _id: &Id, _sender: &str, _kind: RevokeKind) -> Result<()> {
        bail!("Unknown pair.")
    }
    fn ways_to(&self, id: &Id, to: usize) -> Box<dyn Ways> {
        self.0.ways_to(id, to)
    }
}

static DUE: Mutex<bool> = Mutex::new(false);
static RING: Condvar = Condvar::new();

/// Something about the doors changed: looks at it now.
pub(super) fn wake() {
    *lock(&DUE) = true;
    RING.notify_all();
}

/// Keeps the door as the mesh says, once per gxserver.
pub(super) fn run(paths: &GxserverPaths) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if HELPERS.get().is_none() || STARTED.swap(true, Ordering::SeqCst) {
        return wake();
    }
    let paths = paths.clone();
    let watched = paths.clone();
    let _ = std::thread::Builder::new()
        .name("gx-mesh-relay".into())
        .spawn(move || watch_relay(&watched));
    let spawned = std::thread::Builder::new()
        .name("gx-mesh-doors".into())
        .spawn(move || loop {
            *lock(&DUE) = false;
            keep(&paths);
            let due = lock(&DUE);
            let _ = RING.wait_timeout_while(due, EVERY, |due| !*due);
        });
    if spawned.is_err() {
        STARTED.store(false, Ordering::SeqCst);
    }
}

/// This computer's door is open.
static OPEN: AtomicBool = AtomicBool::new(false);

/// The door's second address, on Tailscale's public relays.
struct Backup {
    key: Option<GroupKey>,
    until: Option<Instant>,
}
static BACKUP: Mutex<Backup> = Mutex::new(Backup {
    key: None,
    until: None,
});

fn backup_needed() {
    let until = lock(&BACKUP).until.replace(Instant::now() + BACKUP_STAYS);
    if until.is_none_or(|until| until < Instant::now()) {
        wake();
    }
}

/// Makes the second address and watches whether the picked relay answers.
fn watch_relay(paths: &GxserverPaths) {
    let mut silent = false;
    loop {
        let own = lock(&OWN).clone().filter(|_| OPEN.load(Ordering::SeqCst));
        let relay =
            own.and_then(|own| Some((read_key_relay_node(&own.helper.door.key_file)?, own)));
        let mut wait = ASKED_AGAIN;
        if let Some((node, own)) = relay {
            wait = EVERY;
            if lock(&BACKUP).key.is_none() {
                match group_key(paths, &own.helper.binary, None) {
                    Ok(key) => {
                        lock(&BACKUP).key = Some(key);
                        wake();
                    }
                    Err(error) => eprintln!("[gxserver] no second Easy Connect address for your computers yet: {error:#}"),
                }
            }
            // Asked anew, not the answer from a moment ago.
            let age = if silent { Duration::ZERO } else { RELAY_ANSWER };
            let answers = crate::network_status::is_offline() || relay_answers(&node, age);
            match (answers, silent) {
                (true, _) => {}
                (false, false) => wait = ASKED_AGAIN,
                (false, true) => backup_needed(),
            }
            silent = !answers;
        }
        std::thread::sleep(wait);
    }
}

fn keep(paths: &GxserverPaths) {
    let Some((helpers, _)) = HELPERS.get() else {
        return;
    };
    if let Some(state) = mesh().as_mut() {
        state.easy.save_again();
        state.phones.save_again();
    }
    let has_others = |state: &State| state.mesh().is_some_and(|mesh| mesh.members().len() > 1);
    let wanted = mesh()
        .as_ref()
        .is_some_and(|state| state.easy_on() && has_others(state));
    drop_idle_dialers();
    if !wanted {
        if OPEN.swap(false, Ordering::SeqCst) {
            std::thread::sleep(LAST_ANSWER);
            helpers.serve_group(None);
            hang_up(|_| true);
        }
        // Some may only hear through their door that it is off, or that they are out.
        if mesh().as_ref().is_some_and(State::has_to_tell) {
            own(paths);
        }
        return;
    }
    let Some(own) = own(paths) else { return };
    let without = mesh()
        .as_ref()
        .is_some_and(|state| state.recorded_without_tailscale());
    // When Tailscale doesn't say, what was said before stays.
    let door = match without.then(tailscale_now) {
        Some(Err(())) => None,
        at => Some(note(&own, at.and_then(|at| at.ok().flatten()))),
    };
    let signed = mesh().as_mut().is_some_and(|state| {
        let door = door.or_else(|| {
            let tailscale = state.own_door().and_then(|door| door.tailscale);
            Some(note(&own, tailscale))
        });
        door.is_some_and(|door| state.sign_door(door))
    });
    if signed {
        sync::wake();
    }
    let keys: Vec<String> = {
        let guard = mesh();
        // It was turned off meanwhile: `wake` brings this back here.
        let Some(state) = guard.as_ref().filter(|state| state.easy_on()) else {
            return;
        };
        let me = state.view.as_ref().map(|view| view.me.as_str());
        let others = state.easy.doors().iter().filter(|(id, _)| Some(*id) != me);
        others.flat_map(|(_, door)| door.keys).collect()
    };
    if keys.is_empty() {
        helpers.serve_group(None);
        return OPEN.store(false, Ordering::SeqCst);
    }
    OPEN.store(true, Ordering::SeqCst);
    let backup = {
        let backup = lock(&BACKUP);
        let needed = own.relay.is_some() && backup.until.is_some_and(|at| at > Instant::now());
        backup.key.clone().filter(|_| needed)
    };
    helpers.serve_group(Some((&own.helper, backup.as_ref(), own.port, keys)));
}

fn note(own: &Own, tailscale: Option<SocketAddr>) -> Door {
    Door {
        address: own.helper.door.address.clone(),
        backup: match own.relay {
            Some(_) => lock(&BACKUP).key.as_ref().map(|key| key.address.clone()),
            None => None,
        },
        port: own.port,
        keys: own.helper.dial.iter().map(|(_, key)| key.clone()).collect(),
        // Only for one whose records name no address on Tailscale.
        tailscale,
        n: 0,
    }
}

/// Whether Tailscale works on this computer now, as far as it says.
pub(super) fn has_tailscale() -> bool {
    !matches!(tailscale_now(), Ok(None))
}

/// This computer's door for the place it is about to take, waiting up to `limit` for the helper.
/// `None` when it isn't there by then.
pub(super) fn details(paths: &GxserverPaths, limit: Duration) -> Option<Door> {
    let until = Instant::now() + limit;
    loop {
        if let Some(own) = own(paths) {
            let mut door = note(&own, None);
            door.n = super::now_ms().unsigned_abs();
            return Some(door);
        }
        if Instant::now() >= until || Helper::now() == Helper::Missing {
            return None;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Where this computer is on Tailscale, asked at most every [`TAILSCALE_READ_FOR`]. `Err` when
/// Tailscale didn't say. It may take seconds, so never under the mesh's lock.
fn tailscale_now() -> std::result::Result<Option<SocketAddr>, ()> {
    type Read = (Instant, std::result::Result<Option<SocketAddr>, ()>);
    static READ: Mutex<Option<Read>> = Mutex::new(None);
    if let Some((at, address)) = *lock(&READ) {
        if at.elapsed() < TAILSCALE_READ_FOR {
            return address;
        }
    }
    let address = pairs::tailscale_now();
    *lock(&READ) = Some((Instant::now(), address));
    address
}

struct Dialer {
    member: MemberId,
    address: String,
    port: u16,
    slot: usize,
    forward: TailcatForward,
    used: Instant,
}
static DIALERS: Mutex<Vec<Dialer>> = Mutex::new(Vec::new());

/// How the doors dialled so far answered.
#[derive(Clone, Copy, Default)]
struct Answered {
    last: Option<Instant>,
    failed: usize,
    not_before: Option<Instant>,
    /// The next call goes to its second address.
    backup: bool,
    /// While that one works: how often the first one was tried in vain, and when it is next.
    first_failed: usize,
    first_again: Option<Instant>,
}
static ANSWERED: Mutex<BTreeMap<MemberId, Answered>> = Mutex::new(BTreeMap::new());

fn lately(member: &str) -> bool {
    let answered = lock(&ANSWERED).get(member).copied().unwrap_or_default();
    answered.last.is_some_and(|at| at.elapsed() < LATELY)
}

/// `member` was heard from, or the network may be another one: its door is worth a try again.
pub(super) fn try_again(member: Option<&str>) {
    let mut answered = lock(&ANSWERED);
    for (id, one) in answered.iter_mut() {
        if member.is_none_or(|member| member == id) {
            (one.failed, one.not_before) = (0, None);
            one.backup &= one.last.is_some();
            if member.is_none() {
                (one.first_failed, one.first_again) = (0, one.backup.then(Instant::now));
            }
        }
    }
}

fn drop_idle_dialers() {
    lock(&DIALERS).retain(|dialer| {
        let keeps = dialer.forward.open_connections() > 0 || dialer.used.elapsed() < IDLE;
        if !keeps {
            dialer.forward.stop();
        }
        keeps
    });
}

fn hang_up(on: impl Fn(&Dialer) -> bool) {
    lock(&DIALERS).retain(|dialer| {
        let goes = on(dialer);
        if goes {
            dialer.forward.stop();
        }
        !goes
    });
}

/// Stops every open mesh door forwarder on `gxserver` shutdown.
pub(crate) fn stop_all() {
    hang_up(|_| true);
}

/// Whether the relay of the door at `address` answers this computer. Offline, that says nothing.
fn its_relay_answers(address: &str) -> bool {
    let Some(own) = lock(&OWN).clone() else {
        return true;
    };
    let host = relay_hosts(&own.helper.binary, address).into_iter().next();
    let node = host.map(|host| KeyRelayNode {
        host,
        ..KeyRelayNode::default()
    });
    crate::network_status::is_offline()
        || node.is_none_or(|node| relay_answers(&node, RELAY_ANSWER_NOW))
}

/// A connection to the door of `end`, and how long its first answer may take. On a `round`, one
/// that is reached at its second address is looked for at the first again.
fn dial(end: &End, round: bool) -> Option<(TcpStream, Duration)> {
    let (member, door) = (end.id.as_str(), end.door.as_ref()?);
    let answered = lock(&ANSWERED).get(member).copied().unwrap_or_default();
    if answered.not_before.is_some_and(|at| Instant::now() < at) {
        return None;
    }
    let first_due = answered.first_again.is_some_and(|at| Instant::now() >= at);
    let looks = answered.backup && round && first_due && its_relay_answers(&door.address);
    let backup = door.backup.as_ref().filter(|_| answered.backup && !looks);
    end.backup.set(backup.is_some());
    let address = backup.unwrap_or(&door.address);
    let own = lock(&OWN).clone()?;
    let mut dialers = lock(&DIALERS);
    // It has another address now.
    dialers.retain(|dialer| {
        let known = dialer.address == door.address || Some(&dialer.address) == door.backup.as_ref();
        let old = dialer.member == member && !(known && dialer.port == door.port);
        if old {
            dialer.forward.stop();
        }
        !old
    });
    let there = |dialer: &&mut Dialer| dialer.member == member && dialer.address == *address;
    let local = match dialers.iter_mut().find(there) {
        Some(dialer) => {
            dialer.used = Instant::now();
            dialer.forward.local_port()
        }
        None => {
            if dialers.len() >= own.helper.dial.len() {
                let free = |dialer: &&Dialer| dialer.forward.open_connections() == 0;
                let oldest = dialers.iter().filter(free).min_by_key(|dialer| dialer.used);
                let oldest = oldest?.slot;
                dialers.retain(|dialer| {
                    let goes = dialer.slot == oldest;
                    if goes {
                        dialer.forward.stop();
                    }
                    !goes
                });
            }
            let free = |slot: &usize| dialers.iter().all(|dialer| dialer.slot != *slot);
            let slot = (0..own.helper.dial.len()).find(free)?;
            let key = own.helper.dial[slot].0.clone();
            let forward = TailcatForward::start(
                TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?,
                ForwardSpec {
                    binary_path: own.helper.binary.clone(),
                    address_blob: address.clone(),
                    remote_port: door.port,
                    // Any word but the greeting closes the connection at once, which is an answer.
                    probe: ForwardProbe::HttpGet("/"),
                },
                Arc::new(move || Some(key.clone())),
                Arc::new(|_| {}),
            )
            .ok()?;
            let local = forward.local_port();
            dialers.push(Dialer {
                member: member.to_owned(),
                address: address.clone(),
                port: door.port,
                slot,
                forward,
                used: Instant::now(),
            });
            local
        }
    };
    drop(dialers);
    let at = SocketAddr::from((Ipv4Addr::LOCALHOST, local));
    let socket = TcpStream::connect_timeout(&at, Duration::from_secs(2)).ok()?;
    let patience = match answered.last {
        Some(at) if at.elapsed() < IDLE && !looks => NEXT_ANSWER,
        _ => FIRST_ANSWER,
    };
    Some((socket, patience))
}

/// One end of a way: where its door is, and whether it may be used.
#[derive(Clone)]
struct End {
    id: MemberId,
    door: Option<Door>,
    /// The last call went to its second address.
    backup: Cell<bool>,
}

/// The ways to a computer of the mesh, and to the main one between.
pub(in crate::connected_computers) struct MeshWays {
    peer: End,
    hub: Option<End>,
    /// The round every minute tries Tailscale first, so it goes back there by itself.
    round: bool,
}

impl MeshWays {
    fn end(&self, to: To) -> Option<&End> {
        match to {
            To::Peer => Some(&self.peer),
            To::Hub => self.hub.as_ref(),
        }
    }

    fn door_of(&self, to: To) -> Option<(&str, &Door)> {
        let end = self.end(to)?;
        Some((&end.id, end.door.as_ref()?))
    }

    /// Only to say what `owed` says: `id` is in no list any more.
    pub(super) fn to_owed(id: &str, owed: &Owed) -> Self {
        Self {
            peer: End {
                id: id.to_owned(),
                door: Some(owed.door.clone()),
                backup: Cell::default(),
            },
            hub: None,
            round: true,
        }
    }
}

/// A round trip and Tailscale's own handshake, also over one of its relays.
const TAILSCALE_ALONE: Duration = Duration::from_millis(500);

impl Ways for MeshWays {
    fn tailscale(&self, to: To, recorded: SocketAddr) -> Option<SocketAddr> {
        let door = self.door_of(to).map(|(_, door)| door);
        if door.is_some() && tailscale_now() == Ok(None) {
            return None;
        }
        if no_tailscale(recorded.ip()) {
            return door?.tailscale;
        }
        Some(recorded)
    }
    fn door(&self, to: To) -> Option<(TcpStream, Duration)> {
        dial(self.end(to)?, self.round)
    }
    /// The round each minute is what brings the calls back to Tailscale, also to a slow one.
    fn head_start(&self) -> Duration {
        if self.round {
            Duration::from_secs(3)
        } else {
            TAILSCALE_ALONE
        }
    }
    fn door_first(&self, to: To) -> bool {
        !self.round && self.door_of(to).is_some_and(|(id, _)| lately(id))
    }
    fn door_answered(&self, to: To, answered: bool) -> bool {
        let Some(end) = self.end(to) else {
            return false;
        };
        let Some(door) = &end.door else {
            return false;
        };
        let by_backup = end.backup.get();
        let now = Instant::now();
        let pause = |failed: usize| Duration::from_secs(PAUSES[failed.min(PAUSES.len() - 1)]);
        if answered {
            let mut known = lock(&ANSWERED);
            let one = known.entry(end.id.clone()).or_default();
            *one = Answered {
                last: Some(now),
                backup: by_backup,
                first_failed: one.first_failed,
                first_again: one.first_again.or(Some(now + EVERY)),
                ..Answered::default()
            };
            if !by_backup {
                (one.first_failed, one.first_again) = (0, None);
                return false;
            }
            drop(known);
            // It may be the other one that the relay doesn't answer, and it needs a way here too.
            backup_needed();
            return false;
        }
        let known = lock(&ANSWERED).get(&end.id).copied().unwrap_or_default();
        let lately = known.last.is_some_and(|at| at.elapsed() < HUB_ANSWERED);
        if to == To::Hub && lately && (by_backup || its_relay_answers(&door.address)) {
            // The main computer is there, so it's the one behind it that is off. Its own links stay.
            return false;
        }
        // The next try starts from new.
        let used = if by_backup {
            door.backup.as_ref()
        } else {
            Some(&door.address)
        };
        hang_up(|dialer| dialer.member == end.id && Some(&dialer.address) == used);
        // Without the relay there is no sense in waiting for it.
        let another = !by_backup && door.backup.is_some();
        let at_once = another && !its_relay_answers(&door.address);
        if at_once {
            // Most likely it is the relay of this computer's door, too.
            backup_needed();
        }
        let mut known = lock(&ANSWERED);
        let one = known.entry(end.id.clone()).or_default();
        if another && one.backup && one.last.is_some() {
            one.first_again = Some(now + pause(one.first_failed).max(EVERY));
            one.first_failed += 1;
            return true;
        }
        // It may be only that computer which the relay doesn't answer, and it can't say so. One that
        // is off comes back by itself, so its second address gets two tries out of three.
        let second = door.backup.is_some() && one.failed % 3 != 2;
        *one = Answered {
            failed: one.failed + usize::from(!at_once),
            not_before: (!at_once).then(|| now + pause(one.failed)),
            backup: at_once || second,
            ..Answered::default()
        };
        at_once
    }
    fn went(&self, route: Route) {
        // Tailscale works again, so it comes first again.
        if route == Route::Direct {
            if let Some(one) = lock(&ANSWERED).get_mut(&self.peer.id) {
                (one.last, one.backup) = (None, false);
            }
        }
    }
    fn hub_patience(&self) -> Duration {
        // The main computer may have to go through that one's door.
        match self.peer.door {
            Some(_) => FIRST_ANSWER,
            None => Duration::from_secs(5),
        }
    }
}

impl State {
    fn recorded_without_tailscale(&self) -> bool {
        let me = self.saved.joined.as_ref().and_then(super::Joined::listed);
        me.is_some_and(|me| no_tailscale(me.member.end.address.ip()))
    }

    fn has_to_tell(&self) -> bool {
        let off = !self.easy_on();
        !self.easy.owed().is_empty()
            || off && (self.easy.doors().iter()).any(|(id, _)| self.easy.has_to_hear(id))
    }

    /// The ways from here to the computer in place `other`. Off, only a `round` still goes to a
    /// door, to say so to one that hasn't heard.
    pub(super) fn ways(&self, other: &str, round: bool) -> MeshWays {
        let on = self.easy_on();
        let end = |id: &str, dials: bool| End {
            id: id.to_owned(),
            door: self.easy.doors().get(id).filter(|_| dials),
            backup: Cell::default(),
        };
        MeshWays {
            peer: end(other, on || round && self.easy.has_to_hear(other)),
            hub: self.mesh().map(|mesh| end(mesh.hub(), on)),
            round,
        }
    }
}

/// For the main computer: the ways to end `to` of link `id`, whose bytes it passes on.
pub(in crate::connected_computers) fn ways_to(id: &Id, to: usize) -> Option<MeshWays> {
    let (pair, _) = super::lookup(id)?;
    let guard = mesh();
    let state = guard.as_ref()?;
    let end = pair.ends.get(to)?;
    let mut members = state.mesh()?.members().iter();
    let member = members.find(|m| m.member.end == *end)?;
    Some(state.ways(&member.id, false))
}

/// Whether `source` is where the computer recorded at `address` is on Tailscale now. One that had
/// none when it was let in says so with its door.
pub(in crate::connected_computers) fn moved_to(address: SocketAddr, source: IpAddr) -> bool {
    if !no_tailscale(address.ip()) {
        return false;
    }
    let guard = mesh();
    let Some(state) = guard.as_ref() else {
        return false;
    };
    let mut members = state.mesh().into_iter().flat_map(|mesh| mesh.members());
    let member = members.find(|m| m.member.end.address == address);
    let door = member.and_then(|member| state.easy.doors().get(&member.id));
    door.and_then(|door| door.tailscale)
        .is_some_and(|at| at.ip() == source)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// It was reached at its second address, doesn't answer at the first one, and names no second
    /// one any more: there is nothing left to try, and the call ends.
    #[test]
    fn a_door_without_a_second_address_is_not_tried_again() {
        let ways = |id: &str, backup: Option<String>| MeshWays {
            peer: End {
                id: id.to_owned(),
                door: Some(Door {
                    address: format!("tc{}", "A".repeat(40)),
                    backup,
                    port: 40_000,
                    keys: Vec::new(),
                    tailscale: None,
                    n: 1,
                }),
                backup: Cell::new(false),
            },
            hub: None,
            round: true,
        };
        let another = |id: &str, backup: Option<String>| {
            let answered = Answered {
                last: Some(Instant::now()),
                backup: true,
                ..Answered::default()
            };
            lock(&ANSWERED).insert(id.to_owned(), answered);
            ways(id, backup).door_answered(To::Peer, false)
        };
        let second = format!("tc{}", "B".repeat(40));
        assert!(another("has-a-second-address", Some(second)));
        assert!(!another("has-none-any-more", None));
        let known = lock(&ANSWERED).get("has-none-any-more").copied().unwrap();
        assert!(!known.backup && known.not_before.is_some());
    }
}
