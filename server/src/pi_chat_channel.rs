//! The chat channel Ghostex's Pi and OMP extensions open (`CHAT_CHANNEL_SOURCE` in
//! agent_hooks/plugin_sources.rs).
//!
//! CDXC:PiChatChannel 2026-11-05 WHY:
//! Session Chat drove Pi by typing `/model`, `/thinking` and the message into its TUI and reading
//! the screen to confirm, which broke whenever Pi's screen changed (#423). The extension runs
//! inside the Pi process, where Pi's own API sets the model and thinking level and sends user
//! messages, so the chat hands it those commands instead and the TUI stays a normal Pi TUI on the
//! same conversation. The extension long-polls gxserver over the same local API, bearer token and
//! session ref its hook reports use, so nothing new listens and no new secret exists. Each command
//! gets one acknowledgement carrying Pi's own state afterwards. A Pi still running an older
//! extension never polls, so `live` is false and callers keep the screen path for it.

use std::{
    collections::{HashMap, VecDeque},
    sync::{mpsc, Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use serde_json::{json, Map, Value};
use tokio::sync::Notify;

use crate::{
    domain::DomainStateError,
    logging::{DiagnosticLogScenario, GxserverLogInput, GxserverLogger, LogLevel},
};

/// How long one poll waits for a command before answering with none.
const POLL_HOLD: Duration = Duration::from_secs(20);
/// A channel counts as open this long after its last poll ended, which covers the gap while the
/// extension runs a command or opens its next poll.
const LIVE_GRACE: Duration = Duration::from_secs(8);
/// A command nobody picked up within this is withdrawn, so the caller can still use the screen.
const PICKUP_TIMEOUT: Duration = Duration::from_secs(3);

struct Channel {
    agent: String,
    pid: Option<u64>,
    instance: Option<String>,
    version: u64,
    capabilities: Vec<String>,
    last_seen: Instant,
    polling: u32,
    queue: VecDeque<Value>,
    wake: Arc<Notify>,
    pending_approval_sync: bool,
}

enum Outcome {
    Done(Value),
    Refused(String),
    Unsupported(String),
    Withdrawn,
}

struct Waiter {
    channel_key: ChannelKey,
    reply: mpsc::Sender<Outcome>,
    picked: bool,
    is_state_probe: bool,
}

type ChannelKey = (String, String);

static CHANNELS: LazyLock<Mutex<HashMap<ChannelKey, Channel>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static WAITERS: LazyLock<Mutex<HashMap<String, Waiter>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Instances dropped by `close_for_session` (sleep / kill), kept briefly so a dying host's final
/// in-flight poll cannot re-register its channel after the session already transitioned to sleep.
const CLOSED_INSTANCE_TTL: Duration = Duration::from_secs(60);
static CLOSED_INSTANCES: LazyLock<Mutex<HashMap<(ChannelKey, String), Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// What an open channel said about itself on its last poll.
#[derive(Clone, Debug)]
pub(crate) struct ChannelInfo {
    pub agent: String,
    pub capabilities: Vec<String>,
}

impl ChannelInfo {
    pub(crate) fn supports(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|value| value == capability)
    }
}

#[derive(Debug)]
pub(crate) enum ChannelError {
    /// No extension took the command: safe to do the same thing through the screen.
    Unavailable(&'static str),
    /// The extension cannot do this one (a TUI-only slash command, an older Pi without the API);
    /// nothing ran, so the screen path is still safe.
    Unsupported(String),
    /// The extension ran the command and Pi refused it.
    Failed(String),
    /// The extension took the command but never answered; it may have run.
    NoAnswer,
}

impl std::fmt::Display for ChannelError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(reason) => write!(formatter, "chat channel unavailable: {reason}"),
            Self::Unsupported(message) => write!(formatter, "chat channel unsupported: {message}"),
            Self::Failed(message) => formatter.write_str(message),
            Self::NoAnswer => formatter.write_str("the agent took the command but did not answer"),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn key(project_id: &str, session_id: &str) -> ChannelKey {
    (project_id.to_string(), session_id.to_string())
}

/// The channel the session's agent has open now, if any.
pub(crate) fn live(project_id: &str, session_id: &str) -> Option<ChannelInfo> {
    let channels = lock(&CHANNELS);
    let channel = channels.get(&key(project_id, session_id))?;
    (channel.polling > 0 || channel.last_seen.elapsed() < LIVE_GRACE).then(|| ChannelInfo {
        agent: channel.agent.clone(),
        capabilities: channel.capabilities.clone(),
    })
}

/// The Native chats whose host is connected now.
pub(crate) fn live_native_chats() -> Vec<ChannelKey> {
    lock(&CHANNELS)
        .iter()
        .filter(|(_, channel)| {
            channel.agent.starts_with("acp:")
                && (channel.polling > 0 || channel.last_seen.elapsed() < LIVE_GRACE)
        })
        .map(|(key, _)| key.clone())
        .collect()
}

/// Mark an existing ACP channel so its very next poll pushes the persisted `acpApprovalLevel`
/// once (covering busy/slow `acp-host` dropouts where `instance` did not change).
pub(crate) fn mark_approval_sync_needed(project_id: &str, session_id: &str) {
    crate::acp::channel::invalidate_channel_state(project_id, session_id);
    let mut channels = lock(&CHANNELS);
    if let Some(channel) = channels.get_mut(&key(project_id, session_id)) {
        channel.pending_approval_sync = true;
        channel.wake.notify_one();
    }
}

/// Immediately drop any cached chat channel for `(project_id, session_id)` WITHOUT banning its
/// instance or clearing `startup_error` (used after a wake so a startup error reported by the new
/// host while wake was returning stays visible).
pub(crate) fn forget_for_session(project_id: &str, session_id: &str) {
    close_session_channel(project_id, session_id, false, false);
}

/// Immediately drop any cached chat channel for `(project_id, session_id)` WITHOUT banning its
/// instance, so a healthy live host reconnects on its very next poll.
pub(crate) fn close_for_session(project_id: &str, session_id: &str) {
    close_session_channel(project_id, session_id, false, true);
}

/// Immediately drop any cached chat channel for `(project_id, session_id)` after its host process
/// was actually stopped (non-declined sleep/kill/transition) and briefly reject polls from that
/// exact dying instance so a final in-flight poll cannot re-register the dead host.
pub(crate) fn close_and_ban_for_session(project_id: &str, session_id: &str) {
    close_session_channel(project_id, session_id, true, true);
}

fn close_session_channel(
    project_id: &str,
    session_id: &str,
    ban_instance: bool,
    clear_startup_error: bool,
) {
    if clear_startup_error {
        crate::acp::startup_error::clear(project_id, session_id);
    }
    crate::acp::channel::invalidate_channel_state(project_id, session_id);
    let target = key(project_id, session_id);
    // Remove the channel and record the banned instance atomically under the `CHANNELS` lock so a
    // poll from the dying host cannot slip in between and re-register itself.
    let removed = {
        let mut channels = lock(&CHANNELS);
        let removed = channels.remove(&target);
        if ban_instance {
            if let Some(instance) = removed.as_ref().and_then(|c| c.instance.clone()) {
                let now = Instant::now();
                let mut closed = lock(&CLOSED_INSTANCES);
                closed.retain(|_, at| now.duration_since(*at) < CLOSED_INSTANCE_TTL);
                closed.insert((target.clone(), instance), now);
            }
        }
        removed
    };
    if let Some(channel) = removed {
        channel.wake.notify_waiters();
        log_channel(
            "piChatChannel.closedOnLifecycle",
            &target,
            &channel.agent,
            channel.version,
            channel.pid,
        );
    }
}

/// Asked right before a command enters the queue: whether it should still go out. `Sync`, because
/// it is read on a blocking thread.
pub(crate) type StillWanted = Arc<dyn Fn() -> bool + Send + Sync>;

/// Set on a queued command that is Ghostex's own (`request_while`), so Stop can take it back.
const WITHDRAWABLE: &str = "withdrawable";

/// Takes back the commands `request_while` queued that no agent picked up yet; their senders read
/// `Unavailable` immediately instead of waiting for `PICKUP_TIMEOUT`. The caller has already made
/// `StillWanted` answer no, so with the check and the push under one lock nothing slips in behind
/// this, and any command already picked up (`drain`) stays untouched.
pub(crate) fn withdraw_unwanted(project_id: &str, session_id: &str) {
    crate::acp::channel::invalidate_channel_state(project_id, session_id);
    let mut withdrawn_ids = Vec::new();
    let mut channels = lock(&CHANNELS);
    if let Some(channel) = channels.get_mut(&key(project_id, session_id)) {
        channel.queue.retain(|command| {
            if command.get(WITHDRAWABLE).is_some() {
                if let Some(id) = command.get("id").and_then(Value::as_str) {
                    withdrawn_ids.push(id.to_string());
                }
                false
            } else {
                true
            }
        });
    }
    if !withdrawn_ids.is_empty() {
        let mut waiters = lock(&WAITERS);
        for id in withdrawn_ids {
            if let Some(waiter) = waiters.remove(&id) {
                let _ = waiter.reply.send(Outcome::Withdrawn);
            }
        }
    }
}

/// Hands `kind` to the session's extension and waits for its acknowledgement. Blocking: call it
/// from a blocking thread.
pub(crate) fn request(
    project_id: &str,
    session_id: &str,
    kind: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, ChannelError> {
    request_while(project_id, session_id, kind, params, timeout, None)
}

/// [`request`] for a command nobody typed: queued only while `wanted` says yes, and taken back by
/// [`withdraw_unwanted`] until the agent picks it up.
pub(crate) fn request_while(
    project_id: &str,
    session_id: &str,
    kind: &str,
    params: Value,
    timeout: Duration,
    wanted: Option<StillWanted>,
) -> Result<Value, ChannelError> {
    if live(project_id, session_id).is_none() {
        return Err(ChannelError::Unavailable("no open channel"));
    }
    let is_state_probe = kind == "state";
    struct MutationInvalidator<'a> {
        project_id: &'a str,
        session_id: &'a str,
        active: bool,
    }
    impl Drop for MutationInvalidator<'_> {
        fn drop(&mut self) {
            if self.active {
                crate::acp::channel::invalidate_channel_state(self.project_id, self.session_id);
            }
        }
    }
    if !is_state_probe {
        crate::acp::channel::invalidate_channel_state(project_id, session_id);
    }
    let _invalidate_on_return = MutationInvalidator {
        project_id,
        session_id,
        active: !is_state_probe,
    };
    let target_key = key(project_id, session_id);
    let id = format!("gx-{}", uuid::Uuid::new_v4());
    let (reply, answer) = mpsc::channel();
    lock(&WAITERS).insert(
        id.clone(),
        Waiter {
            channel_key: target_key.clone(),
            reply,
            picked: false,
            is_state_probe,
        },
    );
    {
        let mut channels = lock(&CHANNELS);
        let Some(channel) = channels.get_mut(&target_key) else {
            lock(&WAITERS).remove(&id);
            return Err(ChannelError::Unavailable("channel closed"));
        };
        let mut command = json!({ "id": id, "kind": kind, "params": params });
        if let Some(wanted) = wanted {
            if !wanted() {
                lock(&WAITERS).remove(&id);
                return Err(ChannelError::Unavailable("no longer wanted"));
            }
            command[WITHDRAWABLE] = json!(true);
        }
        channel.queue.push_back(command);
        channel.wake.notify_one();
    }
    let started = Instant::now();
    let pickup_deadline = started + PICKUP_TIMEOUT;
    let deadline = started + timeout.max(PICKUP_TIMEOUT);
    loop {
        let now = Instant::now();
        // No waiter: the agent has answered already, and its answer is read below.
        let picked = lock(&WAITERS).get(&id).is_none_or(|waiter| waiter.picked);
        let until = if picked { deadline } else { pickup_deadline };
        if now >= until {
            if picked {
                lock(&WAITERS).remove(&id);
                return answer
                    .try_recv()
                    .map_or(Err(ChannelError::NoAnswer), answered);
            }
            if picked_up_or_withdrawn(project_id, session_id, &id) {
                continue;
            }
            return Err(ChannelError::Unavailable(
                "the extension did not pick it up",
            ));
        }
        match answer.recv_timeout((until - now).min(Duration::from_millis(200))) {
            Ok(outcome) => return answered(outcome),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(ChannelError::NoAnswer),
        }
    }
}

fn answered(outcome: Outcome) -> Result<Value, ChannelError> {
    match outcome {
        Outcome::Done(result) => Ok(result),
        Outcome::Refused(message) => Err(ChannelError::Failed(message)),
        Outcome::Unsupported(message) => Err(ChannelError::Unsupported(message)),
        Outcome::Withdrawn => Err(ChannelError::Unavailable("withdrawn")),
    }
}

/// Whether the agent has the command after all (its waiter is gone once it answered); if not, takes it back and forgets its sender. One
/// step under the lock `drain` runs under: a command picked up at the last moment must not read as
/// one that never went out, which its sender would send again.
fn picked_up_or_withdrawn(project_id: &str, session_id: &str, id: &str) -> bool {
    let mut channels = lock(&CHANNELS);
    if let Some(channel) = channels.get_mut(&key(project_id, session_id)) {
        channel
            .queue
            .retain(|command| command.get("id").and_then(Value::as_str) != Some(id));
    }
    let mut waiters = lock(&WAITERS);
    if waiters.get(id).is_none_or(|waiter| waiter.picked) {
        return true;
    }
    waiters.remove(id);
    false
}

/// Counts a poll as waiting until its request ends, including when the extension hangs up.
struct PollGuard(ChannelKey);

impl Drop for PollGuard {
    fn drop(&mut self) {
        if let Some(channel) = lock(&CHANNELS).get_mut(&self.0) {
            channel.polling = channel.polling.saturating_sub(1);
            channel.last_seen = Instant::now();
        }
    }
}

fn read_string(params: &Map<String, Value>, name: &str) -> Option<String> {
    params
        .get(name)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn channel_key(params: &Map<String, Value>) -> Result<ChannelKey, DomainStateError> {
    let reference = read_string(params, "sessionRef").unwrap_or_default();
    match crate::agent_hooks::probing::parse_global_session_ref(&reference) {
        (Some(project_id), Some(session_id)) => Ok((project_id, session_id)),
        _ => Err(DomainStateError::bad_request(
            "The chat channel needs the session's GHOSTEX_GLOBAL_SESSION_REF.",
        )),
    }
}

fn drain(queue: &mut VecDeque<Value>) -> Vec<Value> {
    let commands = queue.drain(..).collect::<Vec<_>>();
    let mut waiters = lock(&WAITERS);
    for command in &commands {
        if let Some(waiter) = command
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| waiters.get_mut(id))
        {
            waiter.picked = true;
        }
    }
    commands
}

async fn read_persisted_acp_approval_level(
    state: &crate::server::AppState,
    project_id: &str,
    session_id: &str,
) -> Option<crate::acp::AcpApprovalLevel> {
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let pid = project_id.to_string();
    let sid = session_id.to_string();
    tokio::task::spawn_blocking(move || {
        let db = crate::storage::open_gxserver_database(&paths).ok()?;
        let repo = crate::domain::DomainRepository::new(&db, server_id.as_str());
        let session = repo.get_session(&pid, &sid).ok().flatten()?;
        crate::acp::approval::stored_session_approval_level(&session)
    })
    .await
    .ok()
    .flatten()
}

async fn poll(
    state: &crate::server::AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let channel_key = channel_key(params)?;
    let agent = read_string(params, "agent").unwrap_or_else(|| "pi".to_string());
    let pid = params.get("pid").and_then(Value::as_u64);
    let instance = read_string(params, "instance");
    let version = params.get("version").and_then(Value::as_u64).unwrap_or(0);
    let capabilities = params
        .get("capabilities")
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let is_acp = agent.starts_with("acp:");
    let agent_for_reconcile = agent.clone();
    let mut newly_registered = false;
    let mut needs_approval_sync = false;
    let registered = {
        let mut channels = lock(&CHANNELS);
        let banned = if let Some(ref inst) = instance {
            let mut closed = lock(&CLOSED_INSTANCES);
            let closed_key = (channel_key.clone(), inst.clone());
            if closed
                .get(&closed_key)
                .is_some_and(|at| at.elapsed() < CLOSED_INSTANCE_TTL)
            {
                true
            } else {
                closed.remove(&closed_key);
                false
            }
        } else {
            false
        };
        if banned {
            None
        } else {
            let channel = channels.entry(channel_key.clone()).or_insert_with(|| {
                newly_registered = true;
                needs_approval_sync = true;
                log_channel("piChatChannel.opened", &channel_key, &agent, version, pid);
                Channel {
                    agent: agent.clone(),
                    pid,
                    instance: instance.clone(),
                    version,
                    capabilities: Vec::new(),
                    last_seen: Instant::now(),
                    polling: 0,
                    queue: VecDeque::new(),
                    wake: Arc::new(Notify::new()),
                    pending_approval_sync: false,
                }
            });
            if channel.instance != instance {
                // The session's agent was restarted, or Pi replaced its runtime (/new, /resume, reload).
                newly_registered = true;
                needs_approval_sync = true;
                log_channel("piChatChannel.reopened", &channel_key, &agent, version, pid);
                channel.pid = pid;
                channel.instance = instance;
            }
            if std::mem::take(&mut channel.pending_approval_sync) {
                needs_approval_sync = true;
            }
            channel.agent = agent;
            channel.version = version;
            channel.capabilities = capabilities;
            channel.last_seen = Instant::now();
            if !channel.queue.is_empty() {
                Some((None, Some(drain(&mut channel.queue))))
            } else {
                Some((Some(channel.wake.clone()), None))
            }
        }
    };
    let Some((wake, immediate_commands)) = registered else {
        // Hold the answer briefly so a host that survived its stop does not spin-poll for 60 s.
        tokio::time::sleep(Duration::from_secs(1)).await;
        return Ok(json!({ "commands": [], "holdMs": 0 }));
    };
    if is_acp {
        crate::acp::startup_error::clear(&channel_key.0, &channel_key.1);
    }

    // Push the persisted ACP approval level ONCE on channel open/reconnect or when an earlier
    // live `"mode"` command timed out (`pending_approval_sync`). Normal polls never reconcile.
    let initial_approval_level = if is_acp && needs_approval_sync {
        crate::acp::channel::invalidate_channel_state(&channel_key.0, &channel_key.1);
        // Reconcile stored `nonCliMode`/`acpMode` with this authenticated live `acp-host` BEFORE
        // kicking the queue so any message queued on a half-switched session routes via Native.
        crate::acp::channel::reconcile_live_host_mode(
            state,
            &channel_key.0,
            &channel_key.1,
            &agent_for_reconcile,
            "channel_open",
        )
        .await;
        if newly_registered {
            // Reconcile stale `working`/prompt activity in SQLite against the live host's state
            // (covering gxserver restarts where a host's Stop hook was missed, including older
            // `acp-host` processes already running in zmx).
            crate::acp::channel::reconcile_live_host_activity(
                state.clone(),
                channel_key.0.clone(),
                channel_key.1.clone(),
                agent_for_reconcile.clone(),
            );
        }
        // Kick the chat queue right away so messages or thread reports queued while this session
        // was switching to Native drain as soon as the host channel comes online.
        crate::session_chat_queue_runtime::kick_session_chat_queue();
        read_persisted_acp_approval_level(state, &channel_key.0, &channel_key.1).await
    } else {
        None
    };

    // A live Claude host may have already left its read-only plan. Recheck the
    // user's current level, but never send Full for a saved Ask. Only the same
    // running host knows whether it already restored Skip after approval.
    let keep_restored = if newly_registered
        && agent_for_reconcile == "acp:claude"
        && initial_approval_level == Some(crate::acp::AcpApprovalLevel::Ask)
        && params.get("restoredSkipAfterPlan") == Some(&Value::Bool(true))
    {
        let (state, key) = (state.clone(), channel_key.clone());
        tokio::task::spawn_blocking(move || {
            crate::acp::channel::plan_exit::restore(&state, &key.0, &key.1)
        })
        .await
        .ok()
        .flatten()
            == Some(true)
    } else {
        false
    };

    if let Some(commands) = immediate_commands {
        let mut resp = json!({ "commands": commands });
        if is_acp && newly_registered {
            resp["newlyRegistered"] = json!(true);
        }
        if keep_restored {
            resp["keepRestoredSkip"] = json!(true);
        }
        if let Some(level) = initial_approval_level {
            resp["desiredApprovalLevel"] = json!(level.as_str());
        }
        return Ok(resp);
    }
    if initial_approval_level.is_some() || (is_acp && newly_registered) {
        let mut resp = json!({
            "commands": [],
            "holdMs": 0,
        });
        if is_acp && newly_registered {
            resp["newlyRegistered"] = json!(true);
        }
        if keep_restored {
            resp["keepRestoredSkip"] = json!(true);
        }
        if let Some(level) = initial_approval_level {
            resp["desiredApprovalLevel"] = json!(level.as_str());
        }
        return Ok(resp);
    }

    let wake = wake.expect("wake present when no immediate commands");
    enum PreHold {
        Commands(Vec<Value>),
        ApprovalSync,
        Hold,
    }
    let pre_hold = {
        let mut channels = lock(&CHANNELS);
        match channels.get_mut(&channel_key) {
            Some(channel) if !channel.queue.is_empty() => {
                PreHold::Commands(drain(&mut channel.queue))
            }
            Some(channel) if is_acp && channel.pending_approval_sync => {
                channel.pending_approval_sync = false;
                PreHold::ApprovalSync
            }
            Some(channel) => {
                channel.polling += 1;
                PreHold::Hold
            }
            None => PreHold::Hold,
        }
    };
    match pre_hold {
        PreHold::Commands(commands) => return Ok(json!({ "commands": commands })),
        PreHold::ApprovalSync => {
            if let Some(level) =
                read_persisted_acp_approval_level(state, &channel_key.0, &channel_key.1).await
            {
                return Ok(json!({
                    "commands": [],
                    "holdMs": 0,
                    "desiredApprovalLevel": level.as_str(),
                }));
            }
            // Persisted level absent; proceed to hold normally.
            if let Some(channel) = lock(&CHANNELS).get_mut(&channel_key) {
                channel.polling += 1;
            }
        }
        PreHold::Hold => {}
    }
    let guard = PollGuard(channel_key.clone());
    let hold_duration = params
        .get("holdMs")
        .and_then(Value::as_u64)
        .map(|ms| Duration::from_millis(ms.clamp(200, POLL_HOLD.as_millis() as u64)))
        .unwrap_or(POLL_HOLD);
    let _ = tokio::time::timeout(hold_duration, wake.notified()).await;
    let (commands, woken_for_approval_sync) = {
        let mut channels = lock(&CHANNELS);
        match channels.get_mut(&guard.0) {
            Some(channel) => (
                drain(&mut channel.queue),
                is_acp && std::mem::take(&mut channel.pending_approval_sync),
            ),
            None => (Vec::new(), false),
        }
    };
    drop(guard);
    let mut resp = json!({ "commands": commands, "holdMs": hold_duration.as_millis() as u64 });
    if woken_for_approval_sync {
        crate::acp::channel::invalidate_channel_state(&channel_key.0, &channel_key.1);
        if let Some(level) =
            read_persisted_acp_approval_level(state, &channel_key.0, &channel_key.1).await
        {
            resp["desiredApprovalLevel"] = json!(level.as_str());
        }
    }
    Ok(resp)
}

fn ack(params: &Map<String, Value>) -> Result<Value, DomainStateError> {
    let caller_key = channel_key(params)?;
    let id = read_string(params, "id")
        .ok_or_else(|| DomainStateError::bad_request("An acknowledgement names its command."))?;
    let waiter = {
        let mut waiters = lock(&WAITERS);
        match waiters.get(&id) {
            None => return Ok(json!({ "accepted": false })),
            Some(existing) if existing.channel_key != caller_key => {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: "That chat channel command belongs to another session.".to_string(),
                });
            }
            Some(_) => waiters.remove(&id),
        }
    };
    let Some(waiter) = waiter else {
        return Ok(json!({ "accepted": false }));
    };
    if !waiter.is_state_probe {
        crate::acp::channel::invalidate_channel_state(&caller_key.0, &caller_key.1);
    }
    let message =
        || read_string(params, "error").unwrap_or_else(|| "The agent refused it.".to_string());
    let outcome = if params.get("ok").and_then(Value::as_bool) == Some(true) {
        Outcome::Done(params.get("result").cloned().unwrap_or(Value::Null))
    } else if params.get("unsupported").and_then(Value::as_bool) == Some(true) {
        Outcome::Unsupported(message())
    } else {
        Outcome::Refused(message())
    };
    let _ = waiter.reply.send(outcome);
    Ok(json!({ "accepted": true }))
}

fn close(params: &Map<String, Value>) -> Result<Value, DomainStateError> {
    let channel_key = channel_key(params)?;
    let instance = read_string(params, "instance");
    let mut channels = lock(&CHANNELS);
    if channels
        .get(&channel_key)
        .is_some_and(|channel| channel.instance == instance)
    {
        if let Some(channel) = channels.remove(&channel_key) {
            drop(channels);
            crate::acp::channel::invalidate_channel_state(&channel_key.0, &channel_key.1);
            log_channel(
                "piChatChannel.closed",
                &channel_key,
                &channel.agent,
                channel.version,
                channel.pid,
            );
        }
    }
    Ok(json!({ "closed": true }))
}

fn startup_error(
    state: &crate::server::AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (project_id, session_id) = channel_key(params)?;
    crate::acp::channel::invalidate_channel_state(&project_id, &session_id);
    let message = read_string(params, "message").ok_or_else(|| {
        DomainStateError::bad_request("A startup error report needs a non-empty message.")
    })?;
    let family = read_string(params, "family")
        .or_else(|| {
            read_string(params, "agent").map(|a| a.strip_prefix("acp:").unwrap_or(&a).to_string())
        })
        .unwrap_or_default();
    let is_auth = params
        .get("isAuth")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| crate::acp::startup_error::looks_like_auth_error(&message));
    // Before the record, which an account switch waiting on this start reads and fails on.
    let refused_at = chrono::Utc::now().timestamp_millis();
    crate::acp::startup_error::record(&project_id, &session_id, &family, &message, is_auth);
    if is_auth {
        let (mark_state, project, session) =
            (state.clone(), project_id.clone(), session_id.clone());
        tokio::task::spawn_blocking(move || {
            crate::accounts::login_expired::start_refused(
                &mark_state,
                &project,
                &session,
                refused_at,
            );
        });
    }
    if let Ok(mut cache) = state.session_chat_option_cache.lock() {
        cache.remove(&crate::server::session_observer_key(
            &project_id,
            &session_id,
        ));
    }
    crate::session_chat_options::schedule_session_chat_option_redetect(
        state,
        &project_id,
        &session_id,
        (!family.is_empty()).then_some(family.as_str()),
    );
    log(
        LogLevel::Warn,
        "piChatChannel.startupError",
        json!({
            "projectId": project_id,
            "sessionId": session_id,
            "family": family,
            "isAuth": is_auth,
            "firstLine": crate::acp::startup_error::first_line_for_log(&message),
        }),
    );
    Ok(json!({ "recorded": true }))
}

/// A Native host's report that its agent refused to start because it is updating itself, sent
/// on every retry while it waits (acp/agent_updating.rs). Replaces any failed start on record, so
/// the queued message waits as "updating" instead of "couldn't start".
fn agent_updating(params: &Map<String, Value>) -> Result<Value, DomainStateError> {
    let (project_id, session_id) = channel_key(params)?;
    crate::acp::channel::invalidate_channel_state(&project_id, &session_id);
    let family = read_string(params, "family").unwrap_or_default();
    crate::acp::startup_error::clear_failed_start(&project_id, &session_id);
    if crate::acp::agent_updating::note(&project_id, &session_id, &family) {
        log(
            LogLevel::Info,
            "piChatChannel.agentUpdating",
            json!({
                "projectId": project_id,
                "sessionId": session_id,
                "family": family,
            }),
        );
    }
    Ok(json!({ "recorded": true }))
}

/// The host says its agent's model or effort just changed (acp/options_changed.rs): read the
/// options again now and push them to every open chat, instead of waiting for the next scheduled
/// read, which is up to 30 s away once the agent is idle.
fn options_changed(
    state: &crate::server::AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (project_id, session_id) = channel_key(params)?;
    crate::acp::channel::invalidate_channel_state(&project_id, &session_id);
    let family = read_string(params, "family")
        .or_else(|| {
            live(&project_id, &session_id)
                .and_then(|info| crate::acp::acp_family_from_channel_agent(&info.agent))
        })
        .ok_or_else(|| DomainStateError::bad_request("optionsChanged needs the agent's family."))?;
    // The redetect reads past the option cache on its own; keeping the entry keeps a running
    // background job's start time, which the next read inherits from it.
    let scheduled = crate::session_chat_options::schedule_session_chat_option_redetect(
        state,
        &project_id,
        &session_id,
        Some(family.as_str()),
    );
    Ok(json!({ "scheduled": scheduled }))
}

/// `/api/agentChatChannel`: `poll`, `ack`, `close`, `trust`, `readGrants`, `startupError`,
/// `agentUpdating`, `rateLimits`, `optionsChanged` and `outOfMemory`.
pub(crate) async fn dispatch(
    state: &crate::server::AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    match read_string(params, "action").as_deref() {
        Some("poll") => poll(state, params).await,
        Some("ack") => ack(params),
        Some("close") => close(params),
        Some("trust") => trust(state, params),
        Some("readGrants") => read_grants(state, params),
        Some("startupError") => startup_error(state, params),
        Some("agentUpdating") => agent_updating(params),
        Some("optionsChanged") => options_changed(state, params),
        // Linux ended the agent because memory ran out (acp/out_of_memory.rs).
        Some("outOfMemory") => {
            let (project_id, session_id) = channel_key(params)?;
            crate::acp::channel::invalidate_channel_state(&project_id, &session_id);
            let is = |name: &str| params.get(name).and_then(Value::as_bool) == Some(true);
            crate::server::agent_ended_by_kernel(
                state,
                (project_id, session_id),
                read_string(params, "family"),
                is("wasWorking"),
                is("startedAgain"),
            );
            Ok(json!({ "recorded": true }))
        }
        Some("screenInput") => {
            let (project_id, session_id) = channel_key(params)?;
            crate::free_computers::note_native_tool(&project_id, &session_id, params);
            Ok(json!({ "recorded": true }))
        }
        // A Native agent used OpenCode Browse (acp/screen_input.rs).
        Some("ownBrowser") => {
            crate::achievements::note(state, "look-no-hands");
            Ok(json!({ "recorded": true }))
        }
        Some("rateLimits") => {
            let (project_id, session_id) = channel_key(params)?;
            Ok(crate::accounts::live_usage::record(
                state,
                &project_id,
                &session_id,
                params,
            ))
        }
        _ => Err(DomainStateError::bad_request(
            "The chat channel action is poll, ack, close, trust, readGrants, startupError, agentUpdating, rateLimits, optionsChanged, screenInput or ownBrowser.",
        )),
    }
}

/// What this session's coordinator handed it to read (coordinators/read_grants.rs) plus this
/// session's own saved connector-answers folder (connectors/agent/long_answer.rs), asked by its
/// own Native host when the agent flags a read outside the project. The route lets a session ask
/// only for itself, and a Native session only with its host's channel secret.
fn read_grants(
    state: &crate::server::AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (project_id, session_id) = channel_key(params)?;
    let db =
        crate::storage::open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: error.to_string(),
        })?;
    let grants = crate::coordinators::read_grants(&db, &project_id, &session_id);
    let mut rows = crate::coordinators::grants_json(&grants);
    if let Some(dir) =
        crate::connectors::connector_answers_dir_if_present(&state.paths, &project_id, &session_id)
    {
        if let Some(list) = rows.as_array_mut() {
            list.push(json!({
                "path": dir.to_string_lossy(),
                "folder": true,
            }));
        }
    }
    Ok(json!({ "grants": rows }))
}

/// Pi's `project_trust` check, asked by the extension before Pi draws its trust dialog: a folder
/// the user chose Trust and Remember for (session_chat_trust_memory.rs) is trusted at once, so the
/// dialog never appears and nothing is typed to answer it. Any other folder stays `undecided` and
/// Pi shows its own dialog, which the chat's trust card answers on screen as before.
fn trust(
    state: &crate::server::AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (project_id, session_id) = channel_key(params)?;
    let db =
        crate::storage::open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: error.to_string(),
        })?;
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    let remembered = crate::session_chat_trust_memory::session_folders_remembered(
        &repository,
        &project_id,
        &session_id,
    ) || read_string(params, "cwd")
        .is_some_and(|cwd| crate::session_chat_trust_memory::folders_remembered(&[cwd]));
    log(
        LogLevel::Info,
        "piChatChannel.trust",
        json!({ "projectId": project_id, "sessionId": session_id, "remembered": remembered }),
    );
    Ok(json!({ "trusted": if remembered { "yes" } else { "undecided" } }))
}

static LOGGER: std::sync::OnceLock<GxserverLogger> = std::sync::OnceLock::new();

/// Opening and closing are routine (Agent Activity diagnostics); a fallback to the screen is a
/// warning, so every chat action still driving a Pi screen shows in the log.
fn log(level: LogLevel, event: &str, details: Value) {
    let logger = LOGGER.get_or_init(|| GxserverLogger::new(crate::paths::get_gxserver_paths(None)));
    let entry = GxserverLogInput {
        level,
        event: event.to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(details),
    };
    let _ = match level {
        LogLevel::Info => logger.log_routine(DiagnosticLogScenario::AgentActivity, entry),
        _ => logger.log(entry),
    };
}

fn log_channel(event: &str, channel_key: &ChannelKey, agent: &str, version: u64, pid: Option<u64>) {
    log(
        LogLevel::Info,
        event,
        json!({
            "projectId": channel_key.0,
            "sessionId": channel_key.1,
            "agent": agent,
            "extensionVersion": version,
            "pid": pid,
        }),
    );
}

/// Names a Pi session through Pi's own `setSessionName`, so its title is not typed into the TUI as
/// `/name`. False when the caller has to type it: no channel, or the extension could not.
pub(crate) async fn set_session_name(project_id: &str, session_id: &str, title: &str) -> bool {
    let (project, session, title) = (
        project_id.to_string(),
        session_id.to_string(),
        title.to_string(),
    );
    tokio::task::spawn_blocking(move || set_session_name_blocking(&project, &session, &title))
        .await
        .unwrap_or(false)
}

/// `set_session_name` from a blocking thread.
pub(crate) fn set_session_name_blocking(project_id: &str, session_id: &str, title: &str) -> bool {
    let supported = live(project_id, session_id).map(|channel| channel.supports("name"));
    if supported != Some(true) {
        let reason = if supported.is_none() {
            "no chat channel (older extension or agent not running)"
        } else {
            "extension cannot name the session"
        };
        log_screen_fallback(project_id, session_id, "rename", reason);
        return false;
    }
    let named = request(
        project_id,
        session_id,
        "name",
        json!({ "name": title }),
        Duration::from_secs(5),
    );
    match named {
        Ok(_) => true,
        // Naming twice is harmless, so any failure leaves it to the typed command.
        Err(reason) => {
            log_screen_fallback(project_id, session_id, "rename", &reason.to_string());
            false
        }
    }
}

/// Records that a chat action used the terminal because the session's agent has no channel, so
/// the remaining screen-driven Pi sessions can be found in the log.
pub(crate) fn log_screen_fallback(project_id: &str, session_id: &str, action: &str, reason: &str) {
    log(
        LogLevel::Warn,
        "piChatChannel.screenFallback",
        json!({
            "projectId": project_id,
            "sessionId": session_id,
            "action": action,
            "reason": reason,
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sender told "not picked up" sends again, so a command that left in its last moment must
    /// never be reported that way.
    #[test]
    fn a_command_picked_up_at_the_last_moment_is_not_taken_back() {
        let target = key("P-pickup", "G-pickup");
        let queue = |id: &str| {
            let (reply, _) = mpsc::channel();
            lock(&WAITERS).insert(
                id.to_string(),
                Waiter {
                    channel_key: target.clone(),
                    reply,
                    picked: false,
                    is_state_probe: false,
                },
            );
            lock(&CHANNELS)
                .entry(target.clone())
                .or_insert_with(|| Channel {
                    agent: "acp:claude".to_string(),
                    pid: None,
                    instance: None,
                    version: 1,
                    capabilities: Vec::new(),
                    last_seen: Instant::now(),
                    polling: 0,
                    queue: VecDeque::new(),
                    wake: Arc::new(Notify::new()),
                    pending_approval_sync: false,
                })
                .queue
                .push_back(json!({ "id": id, "kind": "send" }));
        };
        let poll = || drain(&mut lock(&CHANNELS).get_mut(&target).unwrap().queue).len();

        queue("late");
        assert_eq!(poll(), 1);
        assert!(picked_up_or_withdrawn(&target.0, &target.1, "late"));
        // Answered just as fast.
        lock(&WAITERS).remove("late");
        assert!(picked_up_or_withdrawn(&target.0, &target.1, "late"));
        queue("never");
        assert!(!picked_up_or_withdrawn(&target.0, &target.1, "never"));
        assert_eq!(poll(), 0);

        lock(&CHANNELS).remove(&target);
    }
}
