//! Server links, the dialing side (GitHub #674; the decision is CDXC:ServerLinks 2026-12-05 in
//! server_links.rs): this gxserver keeps an Easy Connect tunnel to each computer it linked with,
//! asks it for its agents' grant every half minute (signed with this computer's pairing device key),
//! registers it as a connected computer, and, after `ghostex computers add` here, asks it to pair
//! back. It also answers `/api/serverLinks` for this computer's own CLI and apps.

use std::collections::{HashMap, HashSet};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::ghostex_cli::tailcat_tunnel::{start_tailcat_tunnel, TailcatForwardPlan, TailcatTunnel};
use crate::paths::GxserverPaths;
use crate::security::Principal;
use crate::server::AppState;

use super::computer_pairing::{
    computer_pairing_status, device_public_key, device_sign, load_or_create_device_key,
    start_computer_pairing_with, ComputerPairingCode, LinkPairing,
};
use super::server_links::{
    self as links, ConnectBackCode, LinkState, OutgoingLink, ReverseAsk, ServerLinkAsk,
    SERVER_LINK_ENDPOINT,
};

/// How often a linked computer is asked for a fresh grant (it lasts 180 s there). It is also how
/// soon one that went off is noticed (`note_away`).
const RENEW_EVERY: Duration = Duration::from_secs(30);
/// How often a pairing that waits for the owner is asked about.
const PAIRING_POLL_EVERY: Duration = Duration::from_secs(3);
/// A failed ask to pair back is tried again after this long.
const CONNECT_BACK_RETRY: Duration = Duration::from_secs(5 * 60);
/// An ended link stays listed this long, so `ghostex computers add` can say why.
const ENDED_KEPT_MS: u64 = 10 * 60 * 1000;
const ASK_TIMEOUT: Duration = Duration::from_secs(20);
/// An ask to pair back: the other computer dials this one inside it, and gives that 30 s itself
/// (`ASK_TIMEOUT` in computer_pairing.rs).
const CONNECT_BACK_ASK_TIMEOUT: Duration = Duration::from_secs(45);
/// A link the other computer or a refused request asks to renew early waits at least this long
/// after its last grant.
const EARLY_RENEWAL_AFTER: Duration = Duration::from_secs(5);
/// More than this between two beats of the dialer means this computer slept.
const ASLEEP: Duration = Duration::from_secs(15);
/// The door's helper restarts with a new key; the code waits for it like Connect a Computer does.
const DOOR_READY_TIMEOUT: Duration = Duration::from_secs(5);

/// One live link's tunnel and when it was last renewed.
struct LiveLink {
    tunnel: TailcatTunnel,
    local_port: u16,
    address: String,
    last_grant: Option<Instant>,
    /// Asked for early (`renew_early`, `note_woke`), before `RENEW_EVERY`.
    renew: bool,
    /// The tunnel is new: the next grant rotates the token (it must not outlive its tunnel).
    rotate: bool,
}

impl LiveLink {
    fn grant_due(&self) -> bool {
        self.renew || self.last_grant.is_none_or(|at| at.elapsed() >= RENEW_EVERY)
    }
}

fn live() -> &'static Mutex<HashMap<String, LiveLink>> {
    static LIVE: OnceLock<Mutex<HashMap<String, LiveLink>>> = OnceLock::new();
    LIVE.get_or_init(|| Mutex::new(HashMap::new()))
}

static STOPPED: AtomicBool = AtomicBool::new(false);

/// Stops every open server-link tunnel immediately (called from `gxserver` shutdown so a dying
/// server never races with detached dialer tasks and leaves helpers behind).
pub(crate) fn stop_all() {
    STOPPED.store(true, Ordering::SeqCst);
    let tunnels: Vec<TailcatTunnel> = live()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .drain()
        .map(|(_, link)| link.tunnel)
        .collect();
    for tunnel in tunnels {
        tunnel.stop();
    }
}

/// Only count an Easy Connect hit if the request used this dialer's current forward.
/// A paired computer can also have a direct SSH route.
pub(crate) fn uses_live_tunnel(server_id: &str, base_url: &str) -> bool {
    live()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(server_id)
        .is_some_and(|tunnel| base_url == format!("http://127.0.0.1:{}", tunnel.local_port))
}

pub(crate) fn diagnostic_address(server_id: &str) -> Option<String> {
    live()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(server_id)
        .map(|tunnel| format!("http://127.0.0.1:{}", tunnel.local_port))
}

fn polls() -> &'static Mutex<HashMap<String, Instant>> {
    static POLLS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    POLLS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Each ask to pair back: when it was last tried and how many tries failed in a row.
fn connect_back_tries() -> &'static Mutex<HashMap<String, (Instant, u32)>> {
    static TRIES: OnceLock<Mutex<HashMap<String, (Instant, u32)>>> = OnceLock::new();
    TRIES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// How long a link that can't be reached waits before its next try.
struct Backoff {
    retry_at: Instant,
    failures: u32,
    since: Instant,
}

/*
CDXC:ServerLinks 2026-12-24 WHY:
A link whose last renewal failed waits before the next (review of #674, finding 5). That wait grew to ten minutes and nothing ended it early, so a computer that was off for a while stayed unreachable for up to ten minutes after it was back. It now grows from 10 s to a minute, and to five minutes once the computer has been away for an hour (the desktop's own pace, remote_conn/reconnect_schedule.rs), and it ends at once when that computer asks here (`heard_from`), when this computer wakes (`note_woke`) or when Agent access is turned back on.
*/
fn backoff() -> &'static Mutex<HashMap<String, Backoff>> {
    static BACKOFF: OnceLock<Mutex<HashMap<String, Backoff>>> = OnceLock::new();
    BACKOFF.get_or_init(|| Mutex::new(HashMap::new()))
}

fn backing_off(server_id: &str) -> bool {
    backoff()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(server_id)
        .is_some_and(|wait| Instant::now() < wait.retry_at)
}

const BACKOFF_SHORT_MIN: Duration = Duration::from_secs(10);
const BACKOFF_SHORT_CAP: Duration = Duration::from_secs(60);
const BACKOFF_LONG_AFTER: Duration = Duration::from_secs(60 * 60);
const BACKOFF_LONG_CAP: Duration = Duration::from_secs(5 * 60);

/// Capped exponential backoff with ±20% jitter so multiple offline server links do not retry in
/// lockstep: `10s -> 20s -> 40s -> 60s` in the first hour (clamped to `[10s, 60s]`), then `5m`
/// (`[4m, 5m]`) once away for an hour.
fn backoff_delay(failures: u32, away_for: Duration, jitter_unit: f64) -> Duration {
    let (base, min, cap) = if away_for >= BACKOFF_LONG_AFTER {
        (
            BACKOFF_LONG_CAP,
            Duration::from_secs(4 * 60),
            BACKOFF_LONG_CAP,
        )
    } else {
        let raw = Duration::from_secs(10u64 << failures.min(3)).min(BACKOFF_SHORT_CAP);
        (raw, BACKOFF_SHORT_MIN, BACKOFF_SHORT_CAP)
    };
    let factor = 0.8 + 0.4 * jitter_unit.clamp(0.0, 1.0);
    let ms = ((base.as_millis() as f64) * factor)
        .round()
        .clamp(min.as_millis() as f64, cap.as_millis() as f64) as u64;
    Duration::from_millis(ms)
}

fn note_failure(server_id: &str) {
    let now = Instant::now();
    let mut backoff = backoff()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = backoff.entry(server_id.to_string()).or_insert(Backoff {
        retry_at: now,
        failures: 0,
        since: now,
    });
    let wait = backoff_delay(
        entry.failures,
        now.duration_since(entry.since),
        rand::random::<f64>(),
    );
    entry.failures = entry.failures.saturating_add(1);
    entry.retry_at = now + wait;
}

/// The next try comes after the shortest wait, for the first ten minutes.
fn retry_soon(server_id: &str) {
    if let Some(wait) = backoff()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(server_id)
        .filter(|wait| wait.since.elapsed() < Duration::from_secs(10 * 60))
    {
        wait.retry_at = Instant::now() + Duration::from_secs(10);
    }
}

fn note_success(server_id: &str) {
    backoff()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(server_id);
}

/// `server_id` just asked here with a checked signature, so it is on and online: a link of this
/// side that waits after a failure tries now. `new_tunnel`: its ask came over a tunnel it just
/// opened, as after a restart, which forgets the grant it gave this computer, so a new one is
/// asked for at once instead of within a minute. That ask goes over a tunnel this side already
/// has (`rotate` off), so the two never keep waking each other.
pub(crate) fn heard_from(server_id: &str, new_tunnel: bool) {
    let waited = backoff()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(server_id)
        .is_some();
    if new_tunnel {
        renew_early(server_id);
    }
    if waited {
        wake();
    }
}

/// Asks for a new grant now: the other computer refused the one this side holds, or its tunnel
/// didn't answer. Does nothing for a computer without a live link here.
pub(crate) fn renew_early(server_id: &str) {
    let due = live()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(server_id)
        .is_some_and(|open| {
            let due = open
                .last_grant
                .is_some_and(|at| at.elapsed() >= EARLY_RENEWAL_AFTER);
            open.renew |= due;
            due
        });
    if due {
        wake();
    }
}

/// This computer slept (its clocks stop meanwhile, so no timer here noticed): every link is asked
/// again now, since the other computers' grants lapse after three minutes.
fn note_woke() {
    backoff()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
    for open in live()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .values_mut()
    {
        open.renew = true;
    }
}

/// Asks to pair back stop after this many failures in a row (`ghostex computers` shows why).
const CONNECT_BACK_MAX_TRIES: u32 = 5;

/// An Easy Connect address as a code carries it: base64url-ish text (`tc…`), never an option
/// (a leading `-`), no spaces or control characters, of a sane length.
pub(crate) fn is_easy_connect_address(address: &str) -> bool {
    !address.is_empty()
        && address.len() <= 4096
        && !address.starts_with('-')
        && address.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '=' | '+' | '/')
        })
}

/// The key file a server link to `address` pairs and dials with.
fn key_file_for(paths: &GxserverPaths, address: &str) -> PathBuf {
    let id = hex::encode(&Sha256::digest(address.trim().as_bytes())[..8]);
    paths
        .root_dir
        .join("pairing")
        .join("link-keys")
        .join(format!("{id}-serverlink.json"))
}

/// Starts pairing this computer with the one behind `code`, asking for a server link. Answers
/// `{ pendingId, words, computerName }` once that computer shows it as waiting. `expected_key`:
/// that computer's pairing device key when it is already known (it asked us to pair back).
pub fn start_link_pairing(
    paths: &GxserverPaths,
    own_server_id: &str,
    code: ComputerPairingCode,
    connect_back: bool,
    expected_key: Option<String>,
    expected_server_id: Option<String>,
) -> Result<Value> {
    // It reaches tailcat's command line: refused before anything runs (review of #674, finding 11).
    if !is_easy_connect_address(&code.address) {
        bail!("That code's Easy Connect address isn't valid.");
    }
    if code.name.chars().count() > 80 || code.name.chars().any(char::is_control) {
        bail!("That code's computer name isn't valid.");
    }
    let key_file = key_file_for(paths, &code.address);
    if let Some(parent) = key_file.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let address = code.address.clone();
    let port = code.port;
    let started = start_computer_pairing_with(
        paths,
        code,
        None,
        Some(LinkPairing {
            own_server_id: own_server_id.to_string(),
            key_file: key_file.clone(),
        }),
    )?;
    let pending_id = started
        .get("pendingId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let cancel = |message: &str| -> Result<Value> {
        super::computer_pairing::cancel_computer_pairing(&pending_id);
        bail!("{message}")
    };
    if started.get("serverLink").and_then(Value::as_bool) != Some(true) {
        return cancel("The other computer's Ghostex is too old for server links. Update Ghostex there, then try again.");
    }
    let server_id = started
        .get("serverId")
        .and_then(Value::as_str)
        .filter(|id| crate::connected_computers::is_server_id(id))
        .map(str::to_string);
    let peer_key = started
        .get("deviceKey")
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty())
        .map(str::to_string);
    let (Some(server_id), Some(peer_key)) = (server_id, peer_key) else {
        return cancel("The other computer sent an unreadable answer.");
    };
    if server_id == own_server_id {
        return cancel("That code is this computer's own.");
    }
    if expected_key.as_deref().is_some_and(|key| key != peer_key) {
        return cancel("The computer that answered isn't the one that asked to link.");
    }
    // Pairing back: it must be the server id this computer pinned for it (review of #674, finding 3).
    if expected_server_id
        .as_deref()
        .is_some_and(|expected| expected != server_id)
    {
        return cancel(
            "The computer that answered names another server id than the one it linked with.",
        );
    }
    // A computer the desktop app connects here can't also be a server link (its grant slot and
    // registration are the app's): the same rule the door side keeps.
    let linked_here = {
        let file = links::read(paths);
        file.pin_for_server(&server_id).is_some() || file.outgoing_for_server(&server_id).is_some()
    };
    if !linked_here
        && (crate::connected_computers::find(&server_id).is_some()
            || crate::connected_computers::has_grant(&server_id))
    {
        return cancel("That computer is already connected here through the Ghostex app, so it can't link as a server too.");
    }
    // Another link already holds that server id under a different key: refused, not replaced.
    let held = links::read(paths).outgoing.iter().any(|link| {
        link.server_id.as_deref() == Some(server_id.as_str())
            && link.peer_device_key.as_deref() != Some(peer_key.as_str())
            && link.state != LinkState::Ended
    });
    if held {
        return cancel("Another computer is already linked here under that computer's server id.");
    }
    let name = started
        .get("computerName")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let pin = started
        .get("pin")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|pin| !pin.is_empty())
        .map(str::to_string);
    let words: Vec<String> = started
        .get("words")
        .and_then(Value::as_array)
        .map(|words| {
            words
                .iter()
                .filter_map(|word| word.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    forget_retry_timers(Some(&server_id));
    links::update(paths, |file| {
        file.outgoing.retain(|link| link.address != address);
        file.outgoing.push(OutgoingLink {
            address: address.clone(),
            gxserver_port: port,
            name: name.clone(),
            key_file,
            server_id: Some(server_id.clone()),
            peer_device_key: Some(peer_key),
            state: LinkState::Pairing,
            pending_id: Some(pending_id.clone()),
            pin: pin.clone(),
            words: words.clone(),
            connect_back,
            reverse: None,
            error: None,
            created_at_ms: crate::security::now_ms(),
        });
    });
    wake();
    Ok(json!({
        "pendingId": pending_id,
        "pin": pin,
        "words": words,
        "computerName": name,
        "serverId": server_id,
    }))
}

/// This gxserver's server id, for asks sent where no request state is at hand (a removal).
static OWN_SERVER_ID: OnceLock<String> = OnceLock::new();

fn wake_signal() -> &'static tokio::sync::Notify {
    static WAKE: OnceLock<tokio::sync::Notify> = OnceLock::new();
    WAKE.get_or_init(tokio::sync::Notify::new)
}

fn wake() {
    wake_signal().notify_one();
}

/// Dials the linked computer called `name` (or with that server id) again now, however long its
/// failures made it wait; answers its name. `None` when several have that name.
pub(crate) fn reconnect_now(paths: &GxserverPaths, name: &str) -> Option<String> {
    let mut found: Vec<_> = links::read(paths)
        .outgoing
        .into_iter()
        .filter(|link| {
            link.state == LinkState::Linked
                && (link.name.eq_ignore_ascii_case(name)
                    || link
                        .server_id
                        .as_deref()
                        .is_some_and(|id| id.eq_ignore_ascii_case(name)))
        })
        .collect();
    if found.len() > 1 {
        return None;
    }
    let link = found.pop()?;
    let server_id = link.server_id.as_deref()?;
    note_success(server_id);
    // A grant from a moment ago would count as fresh, and nothing would be dialed.
    if let Some(open) = live()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(server_id)
    {
        open.last_grant = None;
    }
    wake();
    Some(link.name)
}

fn in_flight_links() -> &'static Mutex<HashSet<String>> {
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()))
}

struct InFlightLinkGuard(String);

impl Drop for InFlightLinkGuard {
    fn drop(&mut self) {
        in_flight_links()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.0);
    }
}

/// Starts keeping this computer's server links up: every few seconds while a pairing waits, and
/// a fresh grant from each linked computer every half minute.
pub(crate) fn start(state: Arc<AppState>) {
    STOPPED.store(false, Ordering::SeqCst);
    let _ = OWN_SERVER_ID.set(state.metadata.server_id.clone());
    links::note_serving_since(crate::security::now_ms());
    // Reads the store once, so `has_links` knows whether there is anything to keep up.
    let _ = links::read(&state.paths);
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        static PREP_RUNNING: AtomicBool = AtomicBool::new(false);
        let mut tick = crate::ticks::steady_interval(PAIRING_POLL_EVERY);
        let mut last_beat_ms = crate::security::now_ms();
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tick.tick() => {}
                () = wake_signal().notified() => {}
            }
            let now_ms = crate::security::now_ms();
            if now_ms.saturating_sub(last_beat_ms) > ASLEEP.as_millis() as u64 {
                note_woke();
            }
            last_beat_ms = now_ms;
            // Nothing to keep up: no sweep, no file read (review of #674, finding 10).
            if !links::has_links() {
                continue;
            }
            if PREP_RUNNING.swap(true, Ordering::SeqCst) {
                continue;
            }
            let prep_state = state.clone();
            let due_links = tokio::task::spawn_blocking(move || {
                let links = sweep_prepare(&prep_state);
                PREP_RUNNING.store(false, Ordering::SeqCst);
                links
            })
            .await
            .unwrap_or_default();
            for link in due_links {
                let admitted = in_flight_links()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .insert(link.address.clone());
                if !admitted {
                    continue;
                }
                let guard = InFlightLinkGuard(link.address.clone());
                let link_state = state.clone();
                tokio::task::spawn_blocking(move || {
                    let _guard = guard;
                    match link.state {
                        LinkState::Pairing => poll_pairing(&link_state, &link),
                        LinkState::Linked => keep_linked(&link_state, &link),
                        LinkState::Ended => {}
                    }
                });
            }
        }
        stop_all();
    });
}

fn sweep_prepare(state: &AppState) -> Vec<OutgoingLink> {
    let paths = &state.paths;
    let now_ms = crate::security::now_ms();
    if let Ok(db) = crate::storage::open_gxserver_database(paths) {
        links::prune_pins(paths, &db);
    }
    // Links that can't be read just now are kept as they are, tunnels too, until they can.
    static UNREADABLE: AtomicBool = AtomicBool::new(false);
    let mut file = match links::read_checked(paths) {
        Ok(file) => file,
        Err(error) => {
            if !UNREADABLE.swap(true, Ordering::SeqCst) {
                eprintln!("[gxserver] server links can't be read {error}; they are kept as they are until they can");
            }
            return Vec::new();
        }
    };
    if UNREADABLE.swap(false, Ordering::SeqCst) {
        // The other computers were refused meanwhile. This side's asks tell them it answers again
        // (`heard_from`).
        note_woke();
    }
    // Ended links are listed a while, then dropped.
    if file
        .outgoing
        .iter()
        .any(|link| link.state == LinkState::Ended && link.created_at_ms + ENDED_KEPT_MS < now_ms)
    {
        links::update(paths, |file| {
            file.outgoing.retain(|link| {
                link.state != LinkState::Ended || link.created_at_ms + ENDED_KEPT_MS >= now_ms
            })
        });
    }
    // Tunnels of links that are gone close (outside the `live` lock).
    let removed_tunnels: Vec<TailcatTunnel> = {
        let keep: Vec<String> = file
            .outgoing
            .iter()
            .filter(|link| link.state == LinkState::Linked)
            .filter_map(|link| link.server_id.clone())
            .collect();
        let mut live = live()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let drop_ids: Vec<String> = live
            .keys()
            .filter(|server_id| !keep.contains(server_id))
            .cloned()
            .collect();
        drop_ids
            .into_iter()
            .filter_map(|server_id| live.remove(&server_id).map(|link| link.tunnel))
            .collect()
    };
    for tunnel in removed_tunnels {
        tunnel.stop();
    }
    let outgoing = std::mem::take(&mut file.outgoing);
    outgoing
        .into_iter()
        .filter(|link| link_has_due_work(state, &file, link))
        .collect()
}

/// Fast in-memory check so idle ticks spawn zero blocking tasks while due links run in parallel.
fn link_has_due_work(state: &AppState, file: &links::LinksFile, link: &OutgoingLink) -> bool {
    match link.state {
        LinkState::Ended => false,
        LinkState::Pairing => {
            let Some(pending_id) = link.pending_id.as_deref() else {
                return false;
            };
            let polls = polls()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            polls
                .get(pending_id)
                .is_none_or(|at| at.elapsed() >= PAIRING_POLL_EVERY)
        }
        LinkState::Linked => {
            let Some(server_id) = link.server_id.as_deref() else {
                return false;
            };
            if file.access_off.contains(server_id) {
                let has_live = live()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .contains_key(server_id);
                let registered_on = crate::connected_computers::find(server_id)
                    .is_none_or(|computer| computer.agent_access);
                return has_live || registered_on;
            }
            let grant_due = live()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(server_id)
                .is_none_or(LiveLink::grant_due);
            if grant_due && !backing_off(server_id) {
                return true;
            }
            connect_back_due(state, file, link, server_id)
        }
    }
}

fn connect_back_due(
    state: &AppState,
    file: &links::LinksFile,
    link: &OutgoingLink,
    server_id: &str,
) -> bool {
    if !link.connect_back
        || link
            .reverse
            .as_ref()
            .is_some_and(|r| r.error.is_none() || r.settled())
        || file.pin_for_server(server_id).is_some()
    {
        return false;
    }
    if !state.security.has_owner_device() {
        return !link.reverse.as_ref().is_some_and(|r| r.waits_for_owner);
    }
    if link.peer_device_key.is_none() {
        return false;
    }
    let tries = connect_back_tries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((last, failures)) = tries.get(server_id).copied() else {
        return true;
    };
    failures < CONNECT_BACK_MAX_TRIES && (failures == 0 || last.elapsed() >= CONNECT_BACK_RETRY)
}

fn poll_pairing(state: &AppState, link: &OutgoingLink) {
    let Some(pending_id) = link.pending_id.clone() else {
        return;
    };
    {
        let mut polls = polls()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if polls
            .get(&pending_id)
            .is_some_and(|at| at.elapsed() < PAIRING_POLL_EVERY)
        {
            return;
        }
        polls.insert(pending_id.clone(), Instant::now());
    }
    let answer = match computer_pairing_status(&state.paths, &pending_id) {
        Ok(answer) => answer,
        Err(error) => {
            end(&state.paths, link, &format!("{error:#}"));
            return;
        }
    };
    let status = answer
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("expired");
    match status {
        "pending" => {}
        "approved" if answer.get("serverLink").and_then(Value::as_str) == Some("linked") => {
            let address = link.address.clone();
            links::update(&state.paths, |file| {
                if let Some(saved) = file.outgoing.iter_mut().find(|l| l.address == address) {
                    saved.state = LinkState::Linked;
                    saved.pending_id = None;
                    saved.error = None;
                }
            });
            crate::audit::record(
                crate::audit::Action::new(
                    "computers.serverLink",
                    format!("Linked this computer's agents with {}", link.name),
                )
                .target(link.name.clone()),
                crate::audit::Actor::Ghostex,
                crate::audit::Outcome::Done,
                None,
            );
            wake();
        }
        "approved" => {
            let why = answer
                .get("serverLinkReason")
                .and_then(Value::as_str)
                .unwrap_or("The other computer paired this one without a server link.");
            end(&state.paths, link, why);
        }
        "denied" => end(&state.paths, link, "It was denied on the other computer."),
        "unreachable" => end(
            &state.paths,
            link,
            "The other computer stopped answering before the link finished. Run ghostex computers add again with a new code.",
        ),
        _ => end(
            &state.paths,
            link,
            "Nobody approved it in time. Run ghostex computers add again with a new code.",
        ),
    }
}

fn end(paths: &GxserverPaths, link: &OutgoingLink, why: &str) {
    // An owner's approval held for this link's way back goes with it (server_link_back.rs).
    if let Some(server_id) = &link.server_id {
        super::server_link_back::forget(server_id);
    }
    let address = link.address.clone();
    links::update(paths, |file| {
        if let Some(saved) = file.outgoing.iter_mut().find(|l| l.address == address) {
            saved.state = LinkState::Ended;
            saved.pending_id = None;
            saved.error = Some(why.to_string());
            saved.created_at_ms = crate::security::now_ms();
        }
    });
}

/// The tunnel to a linked computer, opened (or opened again) when needed; its local port.
/// Never holds the global `live()` mutex while spawning or stopping tailcat.
fn ensure_tunnel(link: &OutgoingLink, server_id: &str) -> Result<u16> {
    if STOPPED.load(Ordering::SeqCst) {
        anyhow::bail!("gxserver is shutting down");
    }
    let stale_tunnel = {
        let mut live = live()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(open) = live.get(server_id) {
            if open.address == link.address {
                return Ok(open.local_port);
            }
            live.remove(server_id).map(|old| old.tunnel)
        } else {
            None
        }
    };
    if let Some(stale) = stale_tunnel {
        stale.stop();
    }
    let binary = crate::tailcat::resolve_client_tailcat_binary()
        .ok_or_else(|| anyhow!("no Easy Connect helper on this computer"))?;
    let local_port = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
    let plan = TailcatForwardPlan {
        address_blob: link.address.clone(),
        base_url: format!("http://127.0.0.1:{local_port}"),
        local_port,
        remote_port: link.gxserver_port,
        client_key: Some(link.key_file.clone()),
    };
    let tunnel = start_tailcat_tunnel(&binary, &plan).map_err(|error| anyhow!("{error}"))?;
    let (chosen_port, discard) = {
        let mut live = live()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if STOPPED.load(Ordering::SeqCst) {
            drop(live);
            tunnel.stop();
            anyhow::bail!("gxserver is shutting down");
        }
        if let Some(existing) = live.get(server_id) {
            if existing.address == link.address {
                (existing.local_port, Some(tunnel))
            } else {
                let replaced = live.insert(
                    server_id.to_string(),
                    LiveLink {
                        tunnel,
                        local_port,
                        address: link.address.clone(),
                        last_grant: None,
                        renew: false,
                        rotate: true,
                    },
                );
                (local_port, replaced.map(|old| old.tunnel))
            }
        } else {
            live.insert(
                server_id.to_string(),
                LiveLink {
                    tunnel,
                    local_port,
                    address: link.address.clone(),
                    last_grant: None,
                    renew: false,
                    rotate: true,
                },
            );
            (local_port, None)
        }
    };
    if let Some(discard) = discard {
        discard.stop();
    }
    Ok(chosen_port)
}

fn drop_tunnel(server_id: &str) {
    let removed = live()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(server_id);
    if let Some(link) = removed {
        link.tunnel.stop();
    }
}

/*
CDXC:ServerLinks 2026-12-24 WHY:
The user picked "A computer that just went off still looks connected": a linked computer stayed listed, and agents kept being sent to it, until its registration ran out after three minutes, although its tunnel was already closed. Once a new tunnel doesn't reach it either, the registration made over the old one goes. One that the desktop app made over its own connection stays: only the address of this link's tunnel is taken out. The next grant brings it back.
*/
fn note_away(server_id: &str, registered_at: Option<&str>) {
    if registered_at.is_some_and(|url| crate::connected_computers::forget_address(server_id, url)) {
        eprintln!("[gxserver] server link: {server_id} went off");
    }
}

/// The name of a computer this one is linked with and may use, whether it answers now or not.
pub(crate) fn linked_name(paths: &GxserverPaths, server_id: &str) -> Option<String> {
    let file = links::read(paths);
    file.outgoing
        .into_iter()
        .find(|link| {
            link.state == LinkState::Linked && link.server_id.as_deref() == Some(server_id)
        })
        .filter(|_| !file.access_off.contains(server_id))
        .map(|link| link.name)
}

/// A signed ask to the linked computer through its tunnel: the answer, or the refusal's code and
/// words.
fn ask(
    paths: &GxserverPaths,
    local_port: u16,
    own_server_id: &str,
    to_server_id: &str,
    op: &str,
    rotate: bool,
    code: Option<ConnectBackCode>,
) -> std::result::Result<Value, (String, String)> {
    let key =
        load_or_create_device_key(paths).map_err(|e| ("internal".into(), format!("{e:#}")))?;
    let public = device_public_key(&key).map_err(|e| ("internal".into(), format!("{e:#}")))?;
    let mut signed = ServerLinkAsk {
        op: op.to_string(),
        device_key: public,
        to_server_id: to_server_id.to_string(),
        from_server_id: own_server_id.to_string(),
        name: crate::connected_computers::this_computer_name(),
        timestamp_ms: crate::security::now_ms(),
        rotate,
        signature: String::new(),
        code,
    };
    signed.signature =
        device_sign(&key, &signed.payload()).map_err(|e| ("internal".into(), format!("{e:#}")))?;
    let mut params = json!({
        "op": signed.op,
        "deviceKey": signed.device_key,
        "toServerId": signed.to_server_id,
        "fromServerId": signed.from_server_id,
        "name": signed.name,
        "timestampMs": signed.timestamp_ms,
        "rotate": signed.rotate,
        "signature": signed.signature,
    });
    if let Some(code) = &signed.code {
        params["code"] = json!(code);
    }
    let body = json!({
        "requestId": format!("server-link-{}", uuid::Uuid::new_v4().simple()),
        "protocolVersion": crate::constants::GXSERVER_PROTOCOL_VERSION,
        "params": params,
    });
    let base = format!("http://127.0.0.1:{local_port}");
    // The tunnel's port must still be ours before anything is sent through it.
    ghostex_paths::loopback_owner::check_url(&base).map_err(|_| {
        (
            "foreignListener".to_string(),
            "Another program holds the tunnel's port.".to_string(),
        )
    })?;
    let response = crate::http_agent::answering_agent()
        .post(format!("{base}{SERVER_LINK_ENDPOINT}"))
        .header("content-type", "application/json")
        .header(
            "x-gxserver-protocol-version",
            crate::constants::GXSERVER_PROTOCOL_VERSION.to_string(),
        )
        .config()
        .timeout_global(Some(if op == "connectBack" {
            CONNECT_BACK_ASK_TIMEOUT
        } else {
            ASK_TIMEOUT
        }))
        .http_status_as_error(false)
        .build()
        .send(body.to_string().as_str())
        .map_err(|error| ("unreachable".to_string(), error.to_string()))?;
    let answer: Value = crate::http_agent::read_json(response).unwrap_or(Value::Null);
    if answer.get("ok") == Some(&Value::Bool(true)) {
        return Ok(answer.get("result").cloned().unwrap_or(Value::Null));
    }
    Err((
        answer
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("unreachable")
            .to_string(),
        answer
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("no answer")
            .to_string(),
    ))
}

/// One ask for a grant through the link's tunnel: its port, whether that tunnel carried a grant
/// before, and the answer. `Err` when there is no tunnel.
#[allow(clippy::type_complexity)]
fn ask_for_grant(
    paths: &GxserverPaths,
    own_server_id: &str,
    link: &OutgoingLink,
    server_id: &str,
) -> Result<(u16, bool, std::result::Result<Value, (String, String)>)> {
    let port = ensure_tunnel(link, server_id)?;
    let (rotate, worked_before) = live()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(server_id)
        .map_or((false, false), |open| {
            (open.rotate, open.last_grant.is_some())
        });
    let answer = ask(paths, port, own_server_id, server_id, "grant", rotate, None);
    Ok((port, worked_before, answer))
}

fn keep_linked(state: &AppState, link: &OutgoingLink) {
    let Some(server_id) = link.server_id.clone() else {
        return;
    };
    let paths = &state.paths;
    let own = state.metadata.server_id.clone();
    // This computer's own switch is off for it: registered off, no tunnel, nothing asked.
    match links::access_off(paths, &server_id) {
        Ok(false) => {}
        Ok(true) => {
            drop_tunnel(&server_id);
            register_off(&server_id, &link.name, false);
            return;
        }
        // Not known just now: nothing is asked, and the next beat looks again.
        Err(_) => return,
    }
    let due = live()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&server_id)
        .is_none_or(LiveLink::grant_due);
    if !due || backing_off(&server_id) {
        maybe_connect_back(state, link, &server_id);
        return;
    }
    let registered_at = diagnostic_address(&server_id);
    let (local_port, answer) = {
        let mut asked = ask_for_grant(paths, &own, link, &server_id);
        // A tunnel that worked before and doesn't answer is most often only a stale one (the other
        // computer restarted, the network changed, this one slept): a new one is tried at once.
        if let Ok((_, true, Err((code, _)))) = &asked {
            if code == "unreachable" {
                drop_tunnel(&server_id);
                asked = ask_for_grant(paths, &own, link, &server_id);
            }
        }
        match asked {
            Ok((port, _, answer)) => (port, answer),
            Err(error) => {
                note_away(&server_id, registered_at.as_deref());
                note_failure(&server_id);
                eprintln!(
                    "[gxserver] server link to {}: no tunnel ({error:#})",
                    link.name
                );
                return;
            }
        }
    };
    match answer {
        Ok(answer) => {
            if let Some(open) = live()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_mut(&server_id)
            {
                open.last_grant = Some(Instant::now());
                open.renew = false;
                open.rotate = false;
            }
            note_success(&server_id);
            // Pinned at pairing: an answer naming another server id is refused.
            if answer.get("serverId").and_then(Value::as_str) != Some(server_id.as_str()) {
                eprintln!(
                    "[gxserver] server link to {}: it answered with another server id; refused",
                    link.name
                );
                return;
            }
            let name = answer
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .unwrap_or(&link.name)
                .to_string();
            match (
                answer.get("agentAccess").and_then(Value::as_bool),
                answer.get("peerToken").and_then(Value::as_str),
            ) {
                (Some(true), Some(token)) => {
                    crate::connected_computers::register(
                        crate::connected_computers::Registration {
                            server_id: server_id.clone(),
                            name,
                            base_url: format!("http://127.0.0.1:{local_port}"),
                            token: token.to_string(),
                            direction: crate::connected_computers::Direction::Outbound,
                            agent_access: true,
                            ttl: crate::connected_computers::DEFAULT_REGISTRATION_TTL,
                            owner: false,
                            off_on_other_computer: false,
                            machine_id: None,
                            waiting: None,
                            platform: answer
                                .get("platform")
                                .and_then(Value::as_str)
                                .filter(|platform| {
                                    crate::connected_computers::is_platform(platform)
                                })
                                .map(str::to_string),
                        },
                    );
                }
                _ => register_off(&server_id, &name, true),
            }
            maybe_connect_back(state, link, &server_id);
        }
        // Only that computer, through the tunnel to the address the user's code named, can say
        // this: it removed this computer, so the link ends both ways here too (the user's 3A).
        Err((code, _)) if code == links::NOT_PAIRED => {
            eprintln!(
                "[gxserver] server link to {}: it no longer has this computer; ending the link",
                link.name
            );
            end_both_ways(state, link);
        }
        Err((code, message)) => {
            if code == "unreachable" {
                // A new tunnel next time, and a new token with it.
                drop_tunnel(&server_id);
                note_away(&server_id, registered_at.as_deref());
            }
            note_failure(&server_id);
            if code == "internal" {
                // It is there and answers, but can't look the link up just now: asked again soon.
                retry_soon(&server_id);
            }
            eprintln!("[gxserver] server link to {}: {code}: {message}", link.name);
        }
    }
}

fn register_off(server_id: &str, name: &str, other_computer: bool) {
    crate::connected_computers::register(crate::connected_computers::Registration {
        server_id: server_id.to_string(),
        name: name.to_string(),
        base_url: String::new(),
        token: String::new(),
        direction: crate::connected_computers::Direction::Outbound,
        agent_access: false,
        ttl: crate::connected_computers::DEFAULT_REGISTRATION_TTL,
        owner: !other_computer,
        off_on_other_computer: other_computer,
        machine_id: None,
        waiting: None,
        platform: None,
    });
}

/// The other computer removed this one: its row here and this side's link go too.
fn end_both_ways(state: &AppState, link: &OutgoingLink) {
    let paths = &state.paths;
    // Only the row this computer pinned for that link (review of #674, finding 1): another
    // pairing of the same computer (Connect a Computer, with its SSH key line and Easy Connect
    // key) is left as it is.
    let Ok(pinned) =
        links::pinned_row_for_key(paths, link.peer_device_key.as_deref().unwrap_or_default())
    else {
        // The links can't be read just now: it ends at its next ask.
        return;
    };
    if let Some((device_id, pin)) = pinned {
        if let Ok(db) = crate::storage::open_gxserver_database(paths) {
            if let Ok(Some(removed)) = super::paired_devices::remove_paired_device(
                paths,
                &db,
                &state.tailcat_runtime,
                &state.device_api_tokens,
                &device_id,
            ) {
                links::on_device_removed(paths, &removed.id, Some(pin), false);
            }
        }
    }
    forget_link(paths, link, false);
}

/// Stops this side's link (its tunnel, its registration), telling the other computer when
/// `tell` (signed `unlink`, best effort), and drops it from the store.
pub fn forget_link(paths: &GxserverPaths, link: &OutgoingLink, tell: bool) -> bool {
    let mut told = false;
    if let Some(pending_id) = &link.pending_id {
        super::computer_pairing::cancel_computer_pairing(pending_id);
    }
    if let Some(server_id) = &link.server_id {
        crate::connected_computers::pairs::forget_computer(paths, server_id);
        if tell && link.state == LinkState::Linked {
            let own = OWN_SERVER_ID.get().cloned();
            if let (Some(own), Ok(port)) = (own, ensure_tunnel(link, server_id)) {
                match ask(paths, port, &own, server_id, "unlink", false, None) {
                    Ok(_) => told = true,
                    Err((code, message)) => eprintln!("[gxserver] server link to {}: couldn't tell it ({code}: {message}); it ends there at its next renewal", link.name),
                }
            }
        }
        drop_tunnel(server_id);
        crate::connected_computers::unregister(server_id);
        crate::connected_computers::revoke_grant(server_id, false, Duration::from_secs(10));
    }
    let address = link.address.clone();
    links::update(paths, |file| file.outgoing.retain(|l| l.address != address));
    forget_retry_timers(link.server_id.as_deref());
    // Its own Easy Connect key goes with it (review of #674, finding 12), only from the folder
    // this file makes them in.
    if link
        .key_file
        .starts_with(paths.root_dir.join("pairing").join("link-keys"))
        && link
            .key_file
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with("-serverlink.json"))
    {
        let _ = std::fs::remove_file(&link.key_file);
    }
    told
}

/// A link that ends (or starts again) waits on no timer of the one before it, and an owner's
/// approval held for its way back goes with it (review of #1258, finding 1).
fn forget_retry_timers(server_id: Option<&str>) {
    if let Some(server_id) = server_id {
        super::server_link_back::forget(server_id);
        connect_back_tries()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(server_id);
        backoff()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(server_id);
    }
}

/// After `ghostex computers add` here linked this computer to that one: once, ask it to pair back
/// with a code only its device key can spend; its pairing then waits for this computer's owner.
fn maybe_connect_back(state: &AppState, link: &OutgoingLink, server_id: &str) {
    // Asked and waiting, or denied or refused here (settled): not asked again.
    if !link.connect_back
        || link
            .reverse
            .as_ref()
            .is_some_and(|r| r.error.is_none() || r.settled())
    {
        return;
    }
    // Already linked back (a pin for it here): nothing to ask.
    if links::read(&state.paths)
        .pin_for_server(server_id)
        .is_some()
    {
        return;
    }
    // No owner here yet: its card could only be refused (CDXC:ServerLinks 2026-12-03 at
    // `no_owner_refusal`), so it isn't asked, and is asked once this computer has an owner.
    if !state.security.has_owner_device() {
        let why = links::no_owner_refusal(&this_name(), &link.name);
        let noted = link
            .reverse
            .as_ref()
            .is_some_and(|r| r.waits_for_owner && r.error.as_deref() == Some(why.as_str()));
        if !noted {
            let address = link.address.clone();
            links::update(&state.paths, |file| {
                if let Some(saved) = file.outgoing.iter_mut().find(|l| l.address == address) {
                    saved.reverse = Some(ReverseAsk {
                        pin: None,
                        words: Vec::new(),
                        asked_at_ms: crate::security::now_ms(),
                        error: Some(why),
                        waits_for_owner: true,
                        denied: false,
                        refused: false,
                    });
                }
            });
        }
        return;
    }
    // Retried after a wait, and not after repeated failures (review of #674, finding 6).
    {
        let mut tries = connect_back_tries()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // No try yet counts as one just now with no failures, which is due at once below.
        // Subtracting the wait from `now` panicked in Windows' first minutes after a boot.
        let (last, failures) = tries
            .get(server_id)
            .copied()
            .unwrap_or_else(|| (Instant::now(), 0));
        if failures >= CONNECT_BACK_MAX_TRIES
            || (failures > 0 && last.elapsed() < CONNECT_BACK_RETRY)
        {
            return;
        }
        tries.insert(server_id.to_string(), (Instant::now(), failures + 1));
    }
    let Some(peer_key) = link.peer_device_key.clone() else {
        return;
    };
    let outcome = (|| -> std::result::Result<Value, String> {
        // The tunnel first: this computer's pairing door opens only once that computer can be
        // asked through it.
        let port = ensure_tunnel(link, server_id).map_err(|error| format!("{error:#}"))?;
        let code = this_computer_code(state, &peer_key)?;
        ask(
            &state.paths,
            port,
            &state.metadata.server_id,
            server_id,
            "connectBack",
            false,
            Some(code),
        )
        .map_err(|(_, message)| message)
    })();
    if outcome.is_ok() {
        // Asked: not asked again unless it fails later on.
        if let Some(entry) = connect_back_tries()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(server_id)
        {
            entry.1 = CONNECT_BACK_MAX_TRIES;
        }
    }
    let reverse = match outcome {
        Ok(answer) => ReverseAsk {
            pin: answer
                .get("pin")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|pin| !pin.is_empty())
                .map(str::to_string),
            words: answer
                .get("words")
                .and_then(Value::as_array)
                .map(|words| {
                    words
                        .iter()
                        .filter_map(|word| word.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            asked_at_ms: crate::security::now_ms(),
            error: None,
            waits_for_owner: false,
            denied: false,
            refused: false,
        },
        Err(error) => ReverseAsk {
            pin: None,
            words: Vec::new(),
            asked_at_ms: crate::security::now_ms(),
            error: Some(error),
            waits_for_owner: false,
            denied: false,
            refused: false,
        },
    };
    let address = link.address.clone();
    links::update(&state.paths, |file| {
        if let Some(saved) = file.outgoing.iter_mut().find(|l| l.address == address) {
            saved.reverse = Some(reverse);
        }
    });
}

/// This computer's Easy Connect code for `peer_key` only, with the pairing door open for it.
fn this_computer_code(
    state: &AppState,
    peer_key: &str,
) -> std::result::Result<ConnectBackCode, String> {
    let deadline = Instant::now() + DOOR_READY_TIMEOUT;
    crate::tailcat::hold_tailcat_pairing_window_open(&state.paths, &state.tailcat_runtime);
    let _ = state
        .tailcat_runtime
        .wait_for_open_door(deadline.saturating_duration_since(Instant::now()));
    state
        .tailcat_runtime
        .wait_for_public_address(deadline.saturating_duration_since(Instant::now()));
    let status =
        crate::tailcat::read_tailcat_status_payload_for_paths(&state.paths, &state.tailcat_runtime);
    let address = super::easy_connect_addresses::public_pairing_address(&status).ok_or_else(|| {
        "Easy Connect is off on this computer. Turn it on (ghostex tailcat enable), then try again."
            .to_string()
    })?;
    let identity = super::probe_cache::cached_remote_access_identity()
        .map_err(|error| format!("{error:#}"))?;
    Ok(ConnectBackCode {
        address,
        port: crate::tailcat::tailcat_gxserver_api_port(),
        secret: state
            .remote_pairing_runtime
            .bind_secret(peer_key, crate::security::now_ms()),
        name: identity.computer_name,
    })
}

/// `/api/serverLinks` for this computer's own CLI and apps: `list`, `add`, `remove`,
/// `setAgentAccess`.
pub(crate) fn answer_local(
    state: &AppState,
    caller: &Principal,
    params: &Value,
) -> std::result::Result<Value, (u16, String)> {
    let paths = &state.paths;
    let op = params.get("op").and_then(Value::as_str).unwrap_or("list");
    let server_id_param = || {
        params
            .get("serverId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .ok_or((400, "serverId is required.".to_string()))
    };
    // Opening a door (a new link, Agent access back on) is for this computer's own clients only:
    // the token file in your terminal, the app's owner session or a paired phone, never an
    // agent's session token (Fable 5.2's review; `may_show_pairing_code`'s rule).
    let may_open =
        || super::http::may_show_pairing_code(&state.security, caller, crate::security::now_ms());
    match op {
        "list" => Ok(list(state)),
        "add" => {
            if !may_open() {
                return Err((
                    403,
                    "Run ghostex computers add in your own terminal, not in a Ghostex session."
                        .to_string(),
                ));
            }
            let text = params
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let code = super::pairing_code::decode_easy_connect_code_text(text)
                .ok_or((400, "That isn't a computer's code. On the other computer run ghostex computer-code (or click Connect a Computer) and paste the code it shows.".to_string()))?;
            let Some(secret) = code.secret.clone() else {
                return Err((400, "That code can't pair a computer by itself. On the other computer run ghostex computer-code and paste the code it prints.".to_string()));
            };
            let code = ComputerPairingCode {
                address: code.address,
                port: code.port,
                secret,
                name: code.name,
            };
            let mut started =
                start_link_pairing(paths, &state.metadata.server_id, code, true, None, None)
                    .map_err(|error| (400, format!("{error:#}")))?;
            // No owner here yet: the link back can't be approved here, said up front
            // (CDXC:ServerLinks 2026-12-03 at `no_owner_refusal`).
            if !state.security.has_owner_device() {
                let other = started
                    .get("computerName")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                started["linkBackBlocked"] = json!(links::no_owner_refusal(&this_name(), &other));
            }
            Ok(started)
        }
        "remove" => {
            let server_id = server_id_param()?;
            remove(state, &server_id)
        }
        "setAgentAccess" => {
            let server_id = server_id_param()?;
            let on = params.get("on").and_then(Value::as_bool).unwrap_or(true);
            if on && !may_open() {
                return Err((403, "Only you can turn Agent access back on: in Ghostex, on your phone, or with ghostex in your own terminal.".to_string()));
            }
            let not_saved = || {
                (
                    500,
                    "Agent access couldn't be saved. Try again.".to_string(),
                )
            };
            let known = {
                let file = links::read_checked(paths).map_err(|_| not_saved())?;
                file.pin_for_server(&server_id).is_some()
                    || file.outgoing_for_server(&server_id).is_some()
            };
            if !known {
                return Err((404, "No server link names that computer.".to_string()));
            }
            links::update(paths, |file| {
                if on {
                    file.access_off.remove(&server_id);
                } else {
                    file.access_off.insert(server_id.clone());
                }
            });
            if !on {
                crate::connected_computers::pairs::disable(&server_id);
                crate::connected_computers::revoke_grant(
                    &server_id,
                    false,
                    Duration::from_secs(10),
                );
                drop_tunnel(&server_id);
                // Off for now, but the next ask would find it on.
                if links::access_off(paths, &server_id) != Ok(true) {
                    return Err(not_saved());
                }
            } else {
                note_success(&server_id);
                if let Some(open) = live()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .get_mut(&server_id)
                {
                    open.renew = true;
                }
            }
            crate::audit::record(
                crate::audit::Action::new(
                    "computers.serverLinkAccess",
                    if on {
                        "Turned Agent access back on for a server link"
                    } else {
                        "Turned Agent access off for a server link"
                    },
                )
                .target(server_id.clone()),
                crate::audit::Actor::current(),
                crate::audit::Outcome::Done,
                None,
            );
            wake();
            Ok(list(state))
        }
        _ => Err((400, "Unknown op.".to_string())),
    }
}

fn remove(state: &AppState, server_id: &str) -> std::result::Result<Value, (u16, String)> {
    let paths = &state.paths;
    let file = links::read(paths);
    let pin = file.pin_for_server(server_id).map(|(id, _)| id.clone());
    let outgoing = file.outgoing_for_server(server_id).cloned();
    if pin.is_none() && outgoing.is_none() {
        return Err((404, "No server link names that computer.".to_string()));
    }
    // Tell it first, while this side's tunnel is still there.
    let told = outgoing
        .as_ref()
        .is_some_and(|link| forget_link(paths, link, true));
    if let Some(device_id) = pin {
        let link_pin = links::pin_of(paths, &device_id);
        let db =
            crate::storage::open_gxserver_database(paths).map_err(|e| (500, format!("{e:#}")))?;
        if let Some(removed) = super::paired_devices::remove_paired_device(
            paths,
            &db,
            &state.tailcat_runtime,
            &state.device_api_tokens,
            &device_id,
        )
        .map_err(|e| (500, format!("{e:#}")))?
        {
            links::on_device_removed(paths, &removed.id, link_pin, false);
        }
    }
    links::update(paths, |file| {
        file.access_off.remove(server_id);
    });
    crate::connected_computers::pairs::forget_computer(paths, server_id);
    crate::connected_computers::revoke_grant(server_id, false, Duration::from_secs(10));
    crate::connected_computers::unregister(server_id);
    crate::audit::record(
        crate::audit::Action::new("pairing.remove", "Ended a server link")
            .target(server_id.to_string()),
        crate::audit::Actor::current(),
        crate::audit::Outcome::Done,
        None,
    );
    let mut answer = list(state);
    // Whether the other computer heard it now; otherwise it ends its side when it next asks.
    answer["told"] = json!(told);
    Ok(answer)
}

/// The name the other computer's cards show for this one (its pairing ask's own name).
fn this_name() -> String {
    super::probe_cache::cached_remote_access_identity()
        .map(|identity| identity.computer_name)
        .unwrap_or_else(|_| crate::connected_computers::this_computer_name())
}

/// Every server link here, both ways, by the other computer's server id.
pub(super) fn list(state: &AppState) -> Value {
    let file = links::read(&state.paths);
    let mut rows: Vec<Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for link in &file.outgoing {
        let server_id = link.server_id.clone().unwrap_or_default();
        let pin = file.pin_for_server(&server_id);
        seen.push(server_id.clone());
        rows.push(json!({
            "serverId": server_id,
            "name": link.name,
            "state": link.state,
            "pin": link.pin,
            "words": link.words,
            "error": link.error,
            // This side reaches it (its agents can use that computer).
            "outgoing": link.state == LinkState::Linked,
            "reachable": crate::connected_computers::find(&server_id).is_some_and(|c| c.agent_access),
            // It reaches this side (pinned here, and its grant is live).
            "incoming": pin.is_some(),
            "incomingLive": crate::connected_computers::has_grant(&server_id),
            "deviceId": pin.map(|(id, _)| id.clone()),
            "reverse": link.reverse.as_ref().map(|reverse| json!({
                "pin": reverse.pin,
                "words": reverse.words,
                "error": reverse.error,
                "askedAtMs": reverse.asked_at_ms,
                "waitsForOwner": reverse.waits_for_owner,
                "denied": reverse.denied,
                "refused": reverse.refused,
            })),
            "agentAccess": !file.access_off.contains(&server_id),
        }));
    }
    for (device_id, pin) in &file.door {
        if seen.contains(&pin.server_id) {
            continue;
        }
        rows.push(json!({
            "serverId": pin.server_id,
            "name": pin.name,
            "state": "incomingOnly",
            "outgoing": false,
            "reachable": false,
            "incoming": true,
            "incomingLive": crate::connected_computers::has_grant(&pin.server_id),
            "deviceId": device_id,
            "agentAccess": !file.access_off.contains(&pin.server_id),
        }));
    }
    json!({
        "serverId": state.metadata.server_id,
        // The name the other computer's cards show for this one (its pairing ask's own name).
        "name": this_name(),
        "links": rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_link_backoff_grows_with_bounded_jitter_and_caps() {
        assert_eq!(
            backoff_delay(0, Duration::ZERO, 0.5),
            Duration::from_secs(10)
        );
        assert_eq!(
            backoff_delay(1, Duration::from_secs(10), 0.5),
            Duration::from_secs(20)
        );
        assert_eq!(
            backoff_delay(2, Duration::from_secs(30), 0.5),
            Duration::from_secs(40)
        );
        assert_eq!(
            backoff_delay(3, Duration::from_secs(70), 0.5),
            Duration::from_secs(60)
        );
        assert_eq!(
            backoff_delay(9, Duration::from_secs(600), 0.5),
            Duration::from_secs(60)
        );
        assert_eq!(
            backoff_delay(9, Duration::from_secs(3600), 0.5),
            Duration::from_secs(300)
        );

        // Bounded ±20% jitter clamped to [10s, 60s] (<1h) and [240s, 300s] (>=1h).
        assert_eq!(
            backoff_delay(0, Duration::ZERO, 0.0),
            Duration::from_secs(10)
        );
        assert_eq!(
            backoff_delay(0, Duration::ZERO, 1.0),
            Duration::from_secs(12)
        );
        assert_eq!(
            backoff_delay(2, Duration::from_secs(30), 0.0),
            Duration::from_secs(32)
        );
        assert_eq!(
            backoff_delay(2, Duration::from_secs(30), 1.0),
            Duration::from_secs(48)
        );
        assert_eq!(
            backoff_delay(3, Duration::from_secs(70), 0.0),
            Duration::from_secs(48)
        );
        assert_eq!(
            backoff_delay(3, Duration::from_secs(70), 1.0),
            Duration::from_secs(60)
        );
        assert_eq!(
            backoff_delay(9, Duration::from_secs(3600), 0.0),
            Duration::from_secs(240)
        );
        assert_eq!(
            backoff_delay(9, Duration::from_secs(3600), 1.0),
            Duration::from_secs(300)
        );
    }

    #[test]
    fn server_link_backoff_resets_immediately_on_heard_from_woke_and_success() {
        let sid = format!("S-dialer-backoff-{}", rand::random::<u32>());
        note_failure(&sid);
        assert!(backing_off(&sid));
        heard_from(&sid, false);
        assert!(!backing_off(&sid));

        note_failure(&sid);
        assert!(backing_off(&sid));
        note_woke();
        assert!(!backing_off(&sid));

        note_failure(&sid);
        assert!(backing_off(&sid));
        note_success(&sid);
        assert!(!backing_off(&sid));
    }
}
