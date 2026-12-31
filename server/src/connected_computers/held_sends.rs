//! Messages held on this computer for a chat whose computer is offline, sent by this gxserver on
//! its own once that computer is connected again (`holdSessionChatSend`,
//! `listHeldSessionChatSends`, `cancelHeldSessionChatSend`).
//!
//! CDXC:RemoteMachines 2026-11-08 DECISION:
//! The user, on the red "Couldn't reach Ghostex" line a chat showed while its computer (a Windows PC) was switched off, picked from the offline-notice page: a message sent while the computer is offline is held ("hold"), the hold lives on THIS computer's gxserver ("gxserver") so it goes out even with the app closed or after a restart, and it waits at most 24 hours ("24h"), after which it goes back to the chat box with a note. Held messages of the session's own computer could not do it: that computer is the one that is off.
//! SEE-ALSO: packages/gx-chat-core/src/session/computer.rs (the chat's half: when a send is held,
//! the held rows and Cancel), registry.rs (`register` wakes the delivery when a computer is back).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio::sync::Notify;

use crate::{
    domain::read_domain_rpc_params,
    paths::GxserverPaths,
    protocol::{rpc_error, rpc_success},
    server::{routed_json, AppState, RoutedResponse},
};

use super::registry::{self, ConnectedComputer};

pub(crate) const HELD_SEND_ENDPOINTS: &[&str] = &[
    "/api/holdSessionChatSend",
    "/api/listHeldSessionChatSends",
    "/api/cancelHeldSessionChatSend",
];

/// How long a message waits for its computer: the same day a message waiting for an agent to
/// start gets, and the time the other computer remembers a send's id for (so a held copy of a
/// send that did land there is answered from the first attempt, not typed twice).
const HOLD_LIMIT_MS: i64 = 24 * 60 * 60 * 1000;
/// How often the waiting messages are looked at besides a computer registering again.
const SWEEP_EVERY: Duration = Duration::from_secs(15);
/// Base and maximum exponential retry backoff when a computer holding messages is offline.
const RETRY_BACKOFF_BASE: Duration = Duration::from_secs(15);
const RETRY_BACKOFF_CAP: Duration = Duration::from_secs(5 * 60);
/// A computer that does not answer its health check this fast is not back yet; the send itself
/// may then wait as long as any chat send does.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(5);
const SEND_TIMEOUT: Duration = Duration::from_secs(16 * 60);
const MAX_HELD: usize = 200;
const MAX_TEXT_BYTES: usize = 256 * 1024;
const FILE_NAME: &str = "held-computer-sends.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeldSend {
    id: String,
    /// The other computer's gxserver, when the client knew it.
    #[serde(default)]
    server_id: String,
    /// The desktop app's own id for the computer, for a client that knew only that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    machine_id: Option<String>,
    computer_name: String,
    project_id: String,
    session_id: String,
    text: String,
    #[serde(default)]
    image_paths: Vec<String>,
    /// The chat send's own id, so a send that did reach the computer is never typed twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    send_request_id: Option<String>,
    held_at_ms: i64,
    /// The user sent it, not an agent here (user_acted.rs).
    #[serde(default)]
    user_acted: bool,
    /// Why it came back unsent; the chat puts it back in the box with this note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    returned: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct HeldFile {
    #[serde(default)]
    sends: Vec<HeldSend>,
    /// Every computer this one has been connected to, by server id, so a phone can tell which of
    /// its computers can hold a message for one that is offline (`knowsComputer`).
    #[serde(default)]
    known: BTreeMap<String, KnownComputer>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct KnownComputer {
    name: String,
    last_seen_ms: i64,
    /// Whether it has a battery, once it said so (`note_laptop`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    laptop: Option<bool>,
}

/// How stale the stored "last seen" of a connected computer may get before it is written again.
const KNOWN_WRITE_EVERY_MS: i64 = 5 * 60 * 1000;

#[derive(Clone, Debug)]
struct RetryBackoff {
    failures: u32,
    retry_at: Instant,
    recovery_epoch: u64,
}

/// Capped exponential backoff with ±20% jitter (`15s -> 30s -> 60s -> 120s -> 240s -> cap 300s`),
/// clamped within `[RETRY_BACKOFF_BASE, RETRY_BACKOFF_CAP]`.
fn retry_backoff_delay(failures: u32, jitter_unit: f64) -> Duration {
    if failures == 0 {
        return Duration::ZERO;
    }
    let shift = failures.saturating_sub(1).min(5);
    let base_ms = RETRY_BACKOFF_BASE
        .saturating_mul(1u32 << shift)
        .min(RETRY_BACKOFF_CAP)
        .as_millis() as f64;
    let clamped_unit = jitter_unit.clamp(0.0, 1.0);
    let factor = 0.8 + 0.4 * clamped_unit;
    let jittered_ms = (base_ms * factor).round().clamp(
        RETRY_BACKOFF_BASE.as_millis() as f64,
        RETRY_BACKOFF_CAP.as_millis() as f64,
    ) as u64;
    Duration::from_millis(jittered_ms)
}

#[derive(Default)]
struct Store {
    path: Option<PathBuf>,
    file: HeldFile,
    /// Messages whose delivery is running now; Cancel waits for it.
    sending: HashSet<String>,
    /// Per-computer capped exponential backoff while offline; cleared immediately on registration,
    /// new hold, or reachability recovery.
    backoff: HashMap<String, RetryBackoff>,
    /// Monotonic local reset counter per computer bumped on `note_registered` and new `hold()` so
    /// an already-in-flight failed attempt cannot reinstate a cleared backoff.
    reset_gen: HashMap<String, u64>,
}

impl Store {
    fn clear_backoff(&mut self, server_id: &str) {
        if server_id.is_empty() {
            return;
        }
        self.backoff.remove(server_id);
        let gen = self.reset_gen.entry(server_id.to_string()).or_insert(0);
        *gen = gen.wrapping_add(1);
    }

    fn current_reset_gen(&self, server_id: &str) -> u64 {
        self.reset_gen.get(server_id).copied().unwrap_or(0)
    }

    fn record_failure_backoff(
        &mut self,
        server_id: &str,
        attempt_epoch: u64,
        started_reset_gen: u64,
        now: Instant,
        jitter_unit: f64,
    ) {
        if self.current_reset_gen(server_id) != started_reset_gen {
            return;
        }
        let entry = self
            .backoff
            .entry(server_id.to_string())
            .or_insert(RetryBackoff {
                failures: 0,
                retry_at: now,
                recovery_epoch: attempt_epoch,
            });
        if entry.recovery_epoch != attempt_epoch {
            entry.failures = 0;
            entry.recovery_epoch = attempt_epoch;
            entry.retry_at = now;
        }
        // Coalesce concurrent probe failures from sibling chats in the same sweep wave: do not
        // double-advance the backoff ladder while an active retry deadline is already set.
        if entry.retry_at > now {
            return;
        }
        entry.failures = entry.failures.saturating_add(1);
        entry.retry_at = now + retry_backoff_delay(entry.failures, jitter_unit);
    }
}

fn store() -> MutexGuard<'static, Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn wake() -> &'static Notify {
    static WAKE: OnceLock<Notify> = OnceLock::new();
    WAKE.get_or_init(Notify::new)
}

/// A computer registered: remember it (for `knowsComputer`), reset any offline retry backoff
/// immediately, and look at its waiting messages.
pub(crate) fn note_registered(server_id: &str, name: &str) {
    let mut store = store();
    store.clear_backoff(server_id);
    if store.path.is_some() {
        let now = now_ms();
        let stale = store.file.known.get(server_id).is_none_or(|known| {
            known.name != name || now - known.last_seen_ms > KNOWN_WRITE_EVERY_MS
        });
        if stale {
            let laptop = store
                .file
                .known
                .get(server_id)
                .and_then(|known| known.laptop);
            store.file.known.insert(
                server_id.to_string(),
                KnownComputer {
                    name: name.to_string(),
                    last_seen_ms: now,
                    laptop,
                },
            );
            save(&store);
        }
    }
    drop(store);
    nudge_delivery();
}

/// The name of a computer this one has been connected to, also while it can't be reached.
pub(crate) fn known_name(server_id: &str) -> Option<String> {
    store()
        .file
        .known
        .get(server_id)
        .map(|known| known.name.clone())
}

/// Whether the computer is a laptop; `None` until it said so. Kept in the file, so it is still
/// known when gxserver starts while the laptop sleeps.
pub(crate) fn known_laptop(server_id: &str) -> Option<bool> {
    store().file.known.get(server_id)?.laptop
}

/// Keeps whether a computer this one has been connected to has a battery.
pub(crate) fn note_laptop(server_id: &str, name: &str, laptop: bool) {
    let mut store = store();
    let known = store
        .file
        .known
        .entry(server_id.to_string())
        .or_insert_with(|| KnownComputer {
            name: name.to_string(),
            last_seen_ms: now_ms(),
            laptop: None,
        });
    if known.laptop == Some(laptop) {
        return;
    }
    known.laptop = Some(laptop);
    if store.path.is_some() {
        save(&store);
    }
}

/// A message was just held: look at the waiting messages now.
pub(crate) fn nudge_delivery() {
    wake().notify_one();
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// A computer this one has been connected to, and when it last was: `(server id, name, ms)`.
/// Read from the file, so the CLI on this computer can list the ones that are offline now
/// (`ghostex project status`) without a newer gxserver; gxserver writes it at least every
/// `KNOWN_WRITE_EVERY_MS` while a computer stays connected.
pub fn read_known_computers(state_dir: &Path) -> Vec<(String, String, i64)> {
    std::fs::read_to_string(state_dir.join(FILE_NAME))
        .ok()
        .and_then(|text| serde_json::from_str::<HeldFile>(&text).ok())
        .map(|file| {
            file.known
                .into_iter()
                .map(|(server_id, known)| (server_id, known.name, known.last_seen_ms))
                .collect()
        })
        .unwrap_or_default()
}

/// Loads the file the first time this gxserver touches it.
fn opened(state_dir: &Path) -> MutexGuard<'static, Store> {
    let mut store = store();
    if store.path.is_none() {
        let path = state_dir.join(FILE_NAME);
        store.file = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        store.path = Some(path);
    }
    store
}

fn save(store: &Store) {
    let Some(path) = store.path.as_ref() else {
        return;
    };
    let Ok(text) = serde_json::to_string_pretty(&store.file) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let temporary = path.with_extension(format!("json.{}.tmp", std::process::id()));
    if std::fs::write(&temporary, text).is_ok() && std::fs::rename(&temporary, path).is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
}

/// What a client sees of one held message.
fn view(send: &HeldSend, sending: bool) -> Value {
    json!({
        "id": send.id,
        "text": send.text,
        "imagePaths": send.image_paths,
        "heldAtMs": send.held_at_ms,
        "computerName": send.computer_name,
        "sendRequestId": send.send_request_id,
        "returned": send.returned,
        "sending": sending,
    })
}

pub(crate) fn handle_held_sends_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
    user_acted: bool,
) -> RoutedResponse {
    let refuse = |status: StatusCode, code: &str, message: String, endpoint: String, id: String| {
        routed_json(Some(endpoint), status, rpc_error(code, message, Some(id)))
    };
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => {
            return refuse(
                StatusCode::BAD_REQUEST,
                "badRequest",
                error.message,
                endpoint_path,
                request_id,
            );
        }
    };
    let result = match endpoint_path.as_str() {
        "/api/holdSessionChatSend" => hold(&state.paths, &params, user_acted),
        "/api/cancelHeldSessionChatSend" => cancel(&state.paths.app_state_dir, &params),
        _ => Ok(list(&state.paths.app_state_dir, &params)),
    };
    match result {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err((code, message)) => refuse(
            StatusCode::BAD_REQUEST,
            code,
            message,
            endpoint_path,
            request_id,
        ),
    }
}

fn text_param(params: &Map<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn hold(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
    user_acted: bool,
) -> Result<Value, (&'static str, String)> {
    let bad = |message: &str| ("badRequest", message.to_string());
    let project_id =
        text_param(params, "projectId").ok_or_else(|| bad("projectId is required."))?;
    let session_id =
        text_param(params, "sessionId").ok_or_else(|| bad("sessionId is required."))?;
    let server_id = text_param(params, "serverId").unwrap_or_default();
    let machine_id = text_param(params, "machineId");
    if server_id.is_empty() && machine_id.is_none() {
        return Err(bad("serverId or machineId is required."));
    }
    if !server_id.is_empty() && !registry::is_server_id(&server_id) {
        return Err(bad("serverId is not a gxserver server id."));
    }
    let text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let image_paths: Vec<String> = params
        .get("imagePaths")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    if text.trim().is_empty() && image_paths.is_empty() {
        return Err(bad("There is nothing to send."));
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err(bad("The message is too long to hold."));
    }
    let computer_name = text_param(params, "computerName").unwrap_or_else(|| {
        if server_id.is_empty() {
            "The computer".to_string()
        } else {
            server_id.clone()
        }
    });
    let send_request_id = text_param(params, "sendRequestId");
    let mut store = opened(&paths.app_state_dir);
    // The chat asks again with the same send id after a retry: it is the same message.
    if let Some(existing) = send_request_id.as_deref().and_then(|wanted| {
        store.file.sends.iter().find(|send| {
            send.returned.is_none()
                && send.session_id == session_id
                && send.send_request_id.as_deref() == Some(wanted)
        })
    }) {
        let sending = store.sending.contains(&existing.id);
        return Ok(json!({ "held": view(existing, sending) }));
    }
    if store.file.sends.len() >= MAX_HELD {
        return Err((
            "tooManyHeld",
            "Too many messages are already waiting for computers that are offline.".to_string(),
        ));
    }
    let held_at_ms = now_ms();
    let send = HeldSend {
        id: format!("held-{held_at_ms}-{:08x}", rand::random::<u32>()),
        server_id,
        machine_id,
        computer_name,
        project_id,
        session_id,
        text,
        image_paths,
        send_request_id,
        held_at_ms,
        user_acted,
        returned: None,
    };
    let answer = json!({ "held": view(&send, false) });
    let reset_server_id = if !send.server_id.is_empty() {
        Some(send.server_id.clone())
    } else {
        registry::find_by_server_or_machine("", send.machine_id.as_deref())
            .map(|computer| computer.server_id)
            .or_else(|| saved_server_id(paths, send.machine_id.as_deref()))
    };
    if let Some(sid) = reset_server_id.as_deref() {
        store.clear_backoff(sid);
    }
    store.file.sends.push(send);
    save(&store);
    drop(store);
    nudge_delivery();
    Ok(answer)
}

fn list(state_dir: &Path, params: &Map<String, Value>) -> Value {
    let project_id = text_param(params, "projectId");
    let session_id = text_param(params, "sessionId");
    let store = opened(state_dir);
    let sends: Vec<Value> = store
        .file
        .sends
        .iter()
        .filter(|send| project_id.as_deref().is_none_or(|id| id == send.project_id))
        .filter(|send| session_id.as_deref().is_none_or(|id| id == send.session_id))
        .map(|send| view(send, store.sending.contains(&send.id)))
        .collect();
    let mut answer = json!({ "sends": sends });
    // A phone asks each of its computers whether it was ever connected to the one that is off.
    if let Some(server_id) = text_param(params, "serverId") {
        answer["knowsComputer"] = json!(store.file.known.contains_key(&server_id));
    }
    answer
}

/// Takes a message off hold (Cancel), or clears one that came back unsent once the chat put it
/// back in the box. Answers its text.
fn cancel(state_dir: &Path, params: &Map<String, Value>) -> Result<Value, (&'static str, String)> {
    let id = text_param(params, "id").ok_or(("badRequest", "id is required.".to_string()))?;
    let mut store = opened(state_dir);
    if store.sending.contains(&id) {
        return Err((
            "heldSendInProgress",
            "It's being sent now, so it can't be cancelled.".to_string(),
        ));
    }
    let Some(index) = store.file.sends.iter().position(|send| send.id == id) else {
        return Ok(json!({ "cancelled": false }));
    };
    let send = store.file.sends.remove(index);
    save(&store);
    Ok(json!({
        "cancelled": true,
        "text": send.text,
        "imagePaths": send.image_paths,
    }))
}

/// Starts the delivery: every 15 s, and at once when a computer registers again.
pub(crate) fn start_held_send_delivery(state: Arc<AppState>) {
    drop(opened(&state.paths.app_state_dir));
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut tick = crate::ticks::steady_interval(SWEEP_EVERY);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tick.tick() => {}
                () = wake().notified() => {}
            }
            for (computer, sends) in due(&state.paths) {
                tokio::task::spawn_blocking(move || deliver_in_order(&computer, sends));
            }
        }
    });
}

/// How a computer can be reached now: over its own connection, its approved link, or both.
///
/// CDXC:RemoteMachines 2026-12-28 WHY:
/// A message held for a computer that came back only over its link waited for its own connection, up to the whole day, while the chat beside it worked. Both ways carry the same `sendRequestId`, and the other computer answers a repeated id with the first attempt's result (session_chat_send_requests.rs), so a message whose answer got lost on one way can go over the other in a later round without arriving twice. The own connection goes first; in the same round the link follows only when nothing was sent, as in relay.rs.
struct Ways {
    server_id: String,
    own: Option<ConnectedComputer>,
    link: bool,
}

enum Reach {
    Now(Ways),
    /// Not connected, or this computer is still checking its links after a start: it keeps waiting.
    NotYet,
    /// Agent access is off, so the message goes back to the chat box with this.
    Off(String),
}

/// The server id this computer's settings keep for a saved computer.
///
/// CDXC:RemoteMachines 2026-12-29 WHY: the desktop app forgets a computer's server id with its own connection, so it holds a message under its own id for that computer alone. A link is known only by the server id, and without this the message still waited for the own connection while the chat beside it worked over the link.
fn saved_server_id(paths: &GxserverPaths, machine_id: Option<&str>) -> Option<String> {
    super::pairs::saved_server_id(paths, machine_id?)
}

fn reach(
    send: &HeldSend,
    links: &[ConnectedComputer],
    saved: impl Fn(&str) -> Option<String>,
) -> Reach {
    let own = registry::find_by_server_or_machine(&send.server_id, send.machine_id.as_deref());
    let server_id = match &own {
        Some(own) => own.server_id.clone(),
        None if send.server_id.is_empty() => send
            .machine_id
            .as_deref()
            .and_then(saved)
            .unwrap_or_default(),
        None => send.server_id.clone(),
    };
    let link = links.iter().find(|link| link.server_id == server_id);
    choose(server_id, own, link, |server_id| {
        super::mesh::checking(server_id) && !super::mesh::off(server_id)
    })
}

fn choose(
    server_id: String,
    own: Option<ConnectedComputer>,
    link: Option<&ConnectedComputer>,
    checking: impl Fn(&str) -> bool,
) -> Reach {
    match (&own, link) {
        // What the own connection says about access wins over the link.
        (Some(own), _) if !own.agent_access || own.base_url.is_empty() => {
            Reach::Off(super::relay::access_off_message(own))
        }
        (None, None) => Reach::NotYet,
        (None, Some(link)) if !link.agent_access => {
            if checking(&server_id) {
                Reach::NotYet
            } else {
                Reach::Off(super::relay::access_off_message(link))
            }
        }
        _ => Reach::Now(Ways {
            server_id,
            link: link.is_some_and(|link| link.agent_access),
            own,
        }),
    }
}

/// The messages that can go now, grouped per computer and chat in the order they were held, and
/// marked as sending. Ends the holds that are past their day.
fn due(paths: &GxserverPaths) -> Vec<(Ways, Vec<HeldSend>)> {
    // The links have locks of their own, so they are read before the store's.
    let links = registry::approved_links();
    let mut store = store();
    if store.path.is_none() {
        return Vec::new();
    }
    let Store {
        ref mut file,
        ref mut sending,
        ref mut backoff,
        ref mut reset_gen,
        ..
    } = *store;
    let now = now_ms();
    let mut changed = false;
    let mut groups: BTreeMap<(String, String, String), (Ways, Vec<HeldSend>)> = BTreeMap::new();
    let busy: HashSet<(String, String)> = file
        .sends
        .iter()
        .filter(|send| sending.contains(&send.id))
        .map(|send| (send.project_id.clone(), send.session_id.clone()))
        .collect();
    for send in file.sends.iter_mut() {
        if send.returned.is_some() {
            continue;
        }
        if now - send.held_at_ms > HOLD_LIMIT_MS {
            send.returned = Some(format!(
                "Not sent: {} was offline for a day.",
                send.computer_name
            ));
            changed = true;
            continue;
        }
        // A chat whose earlier message is still going waits for it, so the order holds.
        if busy.contains(&(send.project_id.clone(), send.session_id.clone())) {
            continue;
        }
        let computer = match reach(send, &links, |machine_id| {
            saved_server_id(paths, Some(machine_id))
        }) {
            Reach::Now(ways) => ways,
            Reach::NotYet => continue,
            Reach::Off(why) => {
                send.returned = Some(format!("Not sent: {why}"));
                changed = true;
                continue;
            }
        };
        if send.server_id.is_empty() {
            send.server_id = computer.server_id.clone();
            changed = true;
        }
        let current_epoch = super::reachability::recovery_epoch(&computer.server_id);
        if let Some(wait) = backoff.get(&computer.server_id) {
            if wait.recovery_epoch != current_epoch {
                backoff.remove(&computer.server_id);
            } else if Instant::now() < wait.retry_at {
                continue;
            }
        }
        groups
            .entry((
                computer.server_id.clone(),
                send.project_id.clone(),
                send.session_id.clone(),
            ))
            .or_insert_with(|| (computer, Vec::new()))
            .1
            .push(send.clone());
    }
    if !backoff.is_empty() {
        backoff.retain(|sid, _| {
            file.sends
                .iter()
                .any(|send| send.returned.is_none() && send.server_id == *sid)
        });
    }
    if reset_gen.len() > 256 {
        let active: HashSet<String> = file
            .sends
            .iter()
            .filter(|send| send.returned.is_none() && !send.server_id.is_empty())
            .map(|send| send.server_id.clone())
            .collect();
        reset_gen.retain(|sid, _| active.contains(sid));
    }
    for (_, sends) in groups.values() {
        for send in sends {
            sending.insert(send.id.clone());
        }
    }
    if changed {
        save(&store);
    }
    groups.into_values().collect()
}

enum Delivery {
    Sent,
    /// Not answered in a way that says it arrived: tried again under the same id, later each time.
    Backoff,
    /// The computer answered over HTTP (`401` token rotation or `503`/`serverStarting`), so it is
    /// reachable; wait for the next sweep without escalating backoff.
    Wait,
    /// The computer answered with a refusal (the chat was closed there, for one); the message
    /// goes back to the chat box with it.
    Refused(String),
}

fn deliver_in_order(computer: &Ways, sends: Vec<HeldSend>) {
    let mut attempt_epoch = super::reachability::recovery_epoch(&computer.server_id);
    let started_reset_gen = store().current_reset_gen(&computer.server_id);
    let mut stopped = false;
    let mut failed = false;
    for send in sends {
        let outcome = if stopped {
            Delivery::Wait
        } else {
            deliver(computer, &send, |path, body| {
                super::relay::send_over_link(&computer.server_id, path, body, send.user_acted)
            })
        };
        let mut store = store();
        store.sending.remove(&send.id);
        match outcome {
            Delivery::Sent => {
                store.backoff.remove(&computer.server_id);
                store.file.sends.retain(|held| held.id != send.id);
                save(&store);
                drop(store);
                attempt_epoch = super::reachability::recovery_epoch(&computer.server_id);
                continue;
            }
            Delivery::Refused(reason) => {
                store.backoff.remove(&computer.server_id);
                if let Some(held) = store.file.sends.iter_mut().find(|held| held.id == send.id) {
                    held.returned = Some(format!("Not sent: {reason}"));
                }
            }
            Delivery::Backoff => {
                failed = true;
                stopped = true;
            }
            Delivery::Wait => {
                stopped = true;
            }
        }
        save(&store);
    }
    if failed && super::reachability::recovery_epoch(&computer.server_id) == attempt_epoch {
        store().record_failure_backoff(
            &computer.server_id,
            attempt_epoch,
            started_reset_gen,
            Instant::now(),
            rand::random::<f64>(),
        );
    }
}

const SEND_ROUTE: &str = "/api/sendSessionChatMessage";

/// One attempt: over the own connection, and over the link when that isn't there or took nothing.
fn deliver(
    computer: &Ways,
    send: &HeldSend,
    over_link: impl Fn(&str, &[u8]) -> anyhow::Result<super::pairs::Reply>,
) -> Delivery {
    let body = send_body(send);
    if let Some(own) = &computer.own {
        match deliver_directly(own, &body, send.user_acted) {
            Direct::Ended(outcome) => return outcome,
            Direct::NothingSent(outcome) if !computer.link => return outcome,
            Direct::NothingSent(_) => {}
        }
    }
    match over_link(SEND_ROUTE, &body) {
        Ok((status, _, answer)) => match outcome_of(status, &answer) {
            // Over a link this also means that the other computer just woke up and is checking its
            // links, so the message isn't given back for it.
            Answer::Refused { code, .. } if code == "agentAccessOff" => Delivery::Backoff,
            answer => answer.into(),
        },
        // The exchange keeps the link's own record of what it could not reach.
        Err(_) => Delivery::Backoff,
    }
}

/// The request as either way carries it. Its id is what keeps it from arriving twice, so a send
/// whose client gave none goes under the hold's.
fn send_body(send: &HeldSend) -> Vec<u8> {
    let mut params = json!({
        "projectId": send.project_id,
        "sessionId": send.session_id,
        "text": send.text,
        "sendRequestId": send.send_request_id.as_deref().unwrap_or(&send.id),
    });
    if !send.image_paths.is_empty() {
        params["imagePaths"] = json!(send.image_paths);
    }
    json!({ "params": params }).to_string().into_bytes()
}

enum Direct {
    /// The message left, or the computer said what to do.
    Ended(Delivery),
    /// The message did not leave, so another way may take it now.
    NothingSent(Delivery),
}

fn deliver_directly(computer: &ConnectedComputer, body: &[u8], user_acted: bool) -> Direct {
    use super::reachability::{record_success, record_transport_failure, Route};
    let base = &computer.base_url;
    let epoch = super::reachability::route_recovery_epoch(&computer.server_id, Route::Direct);
    let unreachable = || {
        record_transport_failure(&computer.server_id, Route::Direct, epoch);
        Direct::NothingSent(Delivery::Backoff)
    };
    // The token goes only to a listener of this account (ghostex_paths::loopback_owner).
    if computer.check_listener(base).is_err() {
        return Direct::NothingSent(Delivery::Backoff);
    }
    let agent = crate::http_agent::answering_agent();
    let authorization = format!("Bearer {}", computer.token());
    match agent
        .get(format!("{base}/api/health/server"))
        .header("authorization", &authorization)
        .header(
            crate::constants::GXSERVER_PROTOCOL_HEADER,
            &crate::constants::GXSERVER_PROTOCOL_VERSION.to_string(),
        )
        .config()
        .timeout_global(Some(HEALTH_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .call()
    {
        Ok(response) if response.status().is_success() => {}
        Ok(response) if response.status().as_u16() == 401 => {
            return Direct::NothingSent(Delivery::Wait);
        }
        Ok(response) if response.status().as_u16() == 503 => return Direct::Ended(Delivery::Wait),
        Ok(_) => return Direct::NothingSent(Delivery::Backoff),
        Err(error) if crate::http_agent::never_connected(&error) => return unreachable(),
        Err(_) => return Direct::NothingSent(Delivery::Backoff),
    }
    let response = match agent
        .post(format!("{base}{SEND_ROUTE}"))
        .header("authorization", &authorization)
        .header("content-type", "application/json")
        .header(
            crate::constants::GXSERVER_PROTOCOL_HEADER,
            &crate::constants::GXSERVER_PROTOCOL_VERSION.to_string(),
        )
        .header(
            super::user_acted::HEADER,
            super::user_acted::header_value(user_acted),
        )
        .config()
        .timeout_global(Some(SEND_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .send(body)
    {
        Ok(response) => response,
        Err(error) if crate::http_agent::never_connected(&error) => return unreachable(),
        Err(_) => return Direct::Ended(Delivery::Backoff),
    };
    let status = response.status().as_u16();
    let mut bytes = Vec::new();
    if std::io::Read::read_to_end(&mut response.into_body().into_reader(), &mut bytes).is_err() {
        return Direct::Ended(Delivery::Backoff);
    }
    if status == 401 {
        return Direct::NothingSent(Delivery::Wait);
    }
    let outcome = Delivery::from(outcome_of(status, &bytes));
    if matches!(outcome, Delivery::Sent) {
        record_success(&computer.server_id, Route::Direct);
    }
    Direct::Ended(outcome)
}

/// What the other computer's answer to a send says, whichever way it came.
enum Answer {
    Sent,
    Unreachable,
    NotReady,
    Refused { code: String, why: String },
}

impl From<Answer> for Delivery {
    fn from(answer: Answer) -> Self {
        match answer {
            Answer::Sent => Self::Sent,
            Answer::Unreachable => Self::Backoff,
            Answer::NotReady => Self::Wait,
            Answer::Refused { why, .. } => Self::Refused(why),
        }
    }
}

fn outcome_of(status: u16, bytes: &[u8]) -> Answer {
    let answer: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
    if (200..300).contains(&status) && answer.get("ok") == Some(&Value::Bool(true)) {
        return Answer::Sent;
    }
    let code = answer.get("error").and_then(Value::as_str).unwrap_or("");
    if matches!(code, "computerUnreachable" | "unreachable") {
        return Answer::Unreachable;
    }
    // Still starting, a link that dropped mid-call, or a token the desktop app has not renewed
    // yet (a grant lasts three minutes between renewals): try again on the next round. Any other
    // refusal the computer named (the chat was closed there, its agent is not running) is final.
    if status == 401 || code.is_empty() || code == "serverStarting" {
        return Answer::NotReady;
    }
    Answer::Refused {
        code: code.to_string(),
        why: answer
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("the computer refused it.")
            .to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_backoff_grows_exponentially_with_bounded_jitter_and_cap() {
        assert_eq!(retry_backoff_delay(0, 0.5), Duration::ZERO);
        // Midpoint jitter (0.5 => 1.0x) matches exact powers of two capped at 300s.
        assert_eq!(retry_backoff_delay(1, 0.5), Duration::from_secs(15));
        assert_eq!(retry_backoff_delay(2, 0.5), Duration::from_secs(30));
        assert_eq!(retry_backoff_delay(3, 0.5), Duration::from_secs(60));
        assert_eq!(retry_backoff_delay(4, 0.5), Duration::from_secs(120));
        assert_eq!(retry_backoff_delay(5, 0.5), Duration::from_secs(240));
        assert_eq!(retry_backoff_delay(6, 0.5), Duration::from_secs(300));
        assert_eq!(retry_backoff_delay(20, 0.5), Duration::from_secs(300));

        // Jitter bounds stay within ±20% and clamped to [15s, 300s].
        assert_eq!(retry_backoff_delay(1, 0.0), Duration::from_secs(15));
        assert_eq!(retry_backoff_delay(1, 1.0), Duration::from_secs(18));
        assert_eq!(retry_backoff_delay(3, 0.0), Duration::from_secs(48));
        assert_eq!(retry_backoff_delay(3, 1.0), Duration::from_secs(72));
        assert_eq!(retry_backoff_delay(10, 0.0), Duration::from_secs(240));
        assert_eq!(retry_backoff_delay(10, 1.0), Duration::from_secs(300));
    }

    #[test]
    fn offline_backoff_cuts_attempts_coalesces_waves_and_resets_immediately() {
        // Simulate 600s of offline sweeps (before: 40 attempts at flat 15s; after: <= 6 attempts).
        let mut elapsed = Duration::ZERO;
        let mut attempts_60s = 0u32;
        let mut attempts_600s = 0u32;
        let mut failures = 0u32;
        while elapsed <= Duration::from_secs(600) {
            if elapsed <= Duration::from_secs(60) {
                attempts_60s += 1;
            }
            attempts_600s += 1;
            failures += 1;
            elapsed += retry_backoff_delay(failures, 0.5);
        }
        assert_eq!(attempts_60s, 3);
        assert_eq!(attempts_600s, 6);

        // Concurrent failures in the same sweep wave advance the ladder only once.
        let mut local = Store::default();
        let now = Instant::now();
        let started_gen = local.current_reset_gen("S-peer");
        for _ in 0..6 {
            local.record_failure_backoff("S-peer", 0, started_gen, now, 0.5);
        }
        let entry = local.backoff.get("S-peer").unwrap();
        assert_eq!(entry.failures, 1);
        assert_eq!(entry.retry_at, now + Duration::from_secs(15));

        // A new hold / clear_backoff bumps reset_gen so a stale in-flight failure is ignored.
        local.clear_backoff("S-peer");
        assert!(!local.backoff.contains_key("S-peer"));
        local.record_failure_backoff("S-peer", 0, started_gen, now, 0.5);
        assert!(!local.backoff.contains_key("S-peer"));

        // Verify note_registered clears active backoff immediately.
        let sid = format!("S-held-backoff-test-{}", rand::random::<u32>());
        {
            let mut s = store();
            s.backoff.insert(
                sid.clone(),
                RetryBackoff {
                    failures: 5,
                    retry_at: Instant::now() + Duration::from_secs(240),
                    recovery_epoch: 0,
                },
            );
        }
        assert!(store().backoff.contains_key(&sid));
        note_registered(&sid, "Peer");
        assert!(!store().backoff.contains_key(&sid));
    }

    fn held(send_request_id: Option<&str>) -> HeldSend {
        serde_json::from_value(json!({
            "id": "held-1", "serverId": "S2", "computerName": "Work Mac", "projectId": "P1",
            "sessionId": "G1", "text": "Hello", "sendRequestId": send_request_id, "heldAtMs": 1,
        }))
        .unwrap()
    }

    fn own(base_url: &str) -> ConnectedComputer {
        let mut computer = ConnectedComputer::pair("S2", "Work Mac", true);
        computer.base_url = base_url.to_string();
        computer
    }

    /// Answers one request per entry with that text, and closes the connection.
    fn computer_that_answers(answers: Vec<&'static str>) -> String {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 4096];
                let _ = std::io::Read::read(&mut stream, &mut request);
                let _ = std::io::Write::write_all(&mut stream, answer.as_bytes());
            }
        });
        url
    }

    const HEALTHY: &str = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}";

    /// How it ended, and the ids the link was asked to send.
    fn deliver_with(
        own: Option<ConnectedComputer>,
        answer: (u16, Value),
    ) -> (Delivery, Vec<Value>) {
        let asked = std::cell::RefCell::new(Vec::new());
        let ways = Ways {
            server_id: "S2".to_string(),
            own,
            link: true,
        };
        let outcome = deliver(&ways, &held(Some("send-1")), |path, body| {
            assert_eq!(path, SEND_ROUTE);
            let body: Value = serde_json::from_slice(body).unwrap();
            asked
                .borrow_mut()
                .push(body["params"]["sendRequestId"].clone());
            Ok((answer.0, None, answer.1.to_string().into_bytes()))
        });
        (outcome, asked.into_inner())
    }

    #[test]
    fn a_held_message_goes_over_the_link_only_when_nothing_was_sent() {
        let took = || (200, json!({ "ok": true }));
        // No own connection, and one that nobody answers.
        let closed = {
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            format!("http://{}", listener.local_addr().unwrap())
        };
        for own in [None, Some(own(&closed))] {
            let (outcome, asked) = deliver_with(own, took());
            assert!(matches!(outcome, Delivery::Sent));
            assert_eq!(asked, [json!("send-1")]);
        }
        // The computer took the message and the answer got lost: it may be there already.
        let cut = own(&computer_that_answers(vec![HEALTHY, ""]));
        let (outcome, asked) = deliver_with(Some(cut), took());
        assert!(matches!(outcome, Delivery::Backoff));
        assert!(asked.is_empty());
    }

    #[test]
    fn a_link_that_is_still_checked_keeps_the_message_and_a_refusal_gives_it_back() {
        let refused = |code: &str| (403, json!({ "ok": false, "error": code, "message": "No." }));
        let (outcome, _) = deliver_with(None, refused("agentAccessOff"));
        assert!(matches!(outcome, Delivery::Backoff));
        let (outcome, _) = deliver_with(None, refused("invalidState"));
        assert!(matches!(outcome, Delivery::Refused(why) if why == "No."));

        let off = ConnectedComputer::pair("S2", "Work Mac", false);
        let choose = |own, link, checking| choose("S2".to_string(), own, link, |_| checking);
        assert!(matches!(choose(None, None, false), Reach::NotYet));
        assert!(matches!(choose(None, Some(&off), true), Reach::NotYet));
        assert!(matches!(choose(None, Some(&off), false), Reach::Off(_)));
        let on = ConnectedComputer::pair("S2", "Work Mac", true);
        assert!(matches!(choose(None, Some(&on), false), Reach::Now(ways) if ways.link));
        // The own connection's switch is off: the link is no way around it.
        assert!(matches!(
            choose(Some(off.clone()), Some(&on), false),
            Reach::Off(_)
        ));
    }

    /// As the desktop app holds one while the computer is away: under its own id for it alone.
    fn held_by_app(machine_id: &str) -> HeldSend {
        let mut send = held(Some("send-1"));
        send.server_id = String::new();
        send.machine_id = Some(machine_id.to_string());
        send
    }

    /// This computer's settings with these saved computers: `(id, name, server id)`.
    fn settings_with(
        computers: &[(&str, &str, Option<&str>)],
    ) -> (tempfile::TempDir, GxserverPaths) {
        let home = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
        let machines: Vec<Value> = computers
            .iter()
            .map(|(id, name, server_id)| {
                json!({ "id": id, "name": name, "computerServerId": server_id })
            })
            .collect();
        let file = crate::shared_settings_file::shared_settings_path(&paths);
        assert!(file.starts_with(home.path()));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, json!({ "remoteMachines": machines }).to_string()).unwrap();
        (home, paths)
    }

    #[test]
    fn a_message_held_under_the_apps_own_id_finds_only_its_computers_link() {
        let (_home, paths) = settings_with(&[
            ("remote-held-a", "Work Mac", Some("S2")),
            ("remote-held-b", "Work Mac", Some("S3")),
            ("remote-held-new", "Work Mac", None),
        ]);
        let links = ["S2", "S3", "S4"].map(|id| ConnectedComputer::pair(id, "Work Mac", true));
        let to = |machine_id: &str| match reach(&held_by_app(machine_id), &links, |id| {
            saved_server_id(&paths, Some(id))
        }) {
            Reach::Now(ways) => {
                assert!(ways.link && ways.own.is_none());
                Some(ways.server_id)
            }
            Reach::NotYet => None,
            Reach::Off(why) => panic!("{why}"),
        };
        // Two computers of one name: each message goes to its own.
        assert_eq!(to("remote-held-a").as_deref(), Some("S2"));
        assert_eq!(to("remote-held-b").as_deref(), Some("S3"));
        // Not connected there yet, or not saved here: it waits, and no other computer gets it.
        assert_eq!(to("remote-held-new"), None);
        assert_eq!(to("remote-held-gone"), None);
        let mut nameless = held_by_app("");
        assert!(matches!(
            reach(&nameless, &links, |id| saved_server_id(&paths, Some(id))),
            Reach::NotYet
        ));
        nameless.machine_id = None;
        assert!(matches!(
            reach(&nameless, &links, |id| saved_server_id(&paths, Some(id))),
            Reach::NotYet
        ));
    }

    #[test]
    fn a_message_held_under_the_apps_own_id_goes_once_when_both_ways_are_back() {
        let _turn = super::super::tests::serial();
        const TOOK: &str =
            "HTTP/1.1 200 OK\r\ncontent-length: 11\r\nconnection: close\r\n\r\n{\"ok\":true}";
        let (_home, paths) =
            settings_with(&[("remote-held-both", "Work Mac", Some("S-held-both"))]);
        let send = held_by_app("remote-held-both");
        let links = [ConnectedComputer::pair("S-held-both", "Work Mac", true)];
        let try_with = |answers: Vec<&'static str>| {
            registry::register(registry::Registration {
                server_id: "S-held-both".to_string(),
                name: "Work Mac".to_string(),
                base_url: computer_that_answers(answers),
                token: "token".to_string(),
                direction: registry::Direction::Outbound,
                agent_access: true,
                ttl: Duration::from_secs(60),
                owner: false,
                off_on_other_computer: false,
                machine_id: Some("remote-held-both".to_string()),
                waiting: None,
                platform: None,
            });
            let Reach::Now(ways) = reach(&send, &links, |id| saved_server_id(&paths, Some(id)))
            else {
                panic!("both ways are there");
            };
            assert!(ways.link && ways.own.is_some() && ways.server_id == "S-held-both");
            let asked = std::cell::Cell::new(0);
            let outcome = deliver(&ways, &send, |_, _| {
                asked.set(asked.get() + 1);
                Ok((200, None, json!({ "ok": true }).to_string().into_bytes()))
            });
            (outcome, asked.get())
        };
        // The own connection took it, or took it and its answer got lost: the link sends nothing.
        assert!(matches!(try_with(vec![HEALTHY, TOOK]), (Delivery::Sent, 0)));
        assert!(matches!(
            try_with(vec![HEALTHY, ""]),
            (Delivery::Backoff, 0)
        ));
    }

    #[test]
    fn a_send_without_an_id_keeps_one_id_over_every_attempt() {
        let id = |send: &HeldSend| -> Value {
            serde_json::from_slice::<Value>(&send_body(send)).unwrap()["params"]["sendRequestId"]
                .clone()
        };
        assert_eq!(id(&held(None)), json!("held-1"));
        assert_eq!(id(&held(Some("send-1"))), json!("send-1"));
    }
}
