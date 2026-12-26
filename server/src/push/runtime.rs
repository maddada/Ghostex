use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Condvar, Mutex, MutexGuard, PoisonError,
    },
    thread::JoinHandle,
    time::Duration,
};

use serde_json::{json, Value};

use crate::{
    client_presence::{quiet_phone_while_active_enabled, ActivePresence, ClientPresence},
    domain::DomainRepository,
    logging::{GxserverLogInput, GxserverLogger, LogLevel},
    paths::GxserverPaths,
    session_approval::session_has_question,
    storage::open_gxserver_database,
};

use super::{
    events::classify_needs_input,
    expo::{ExpoClient, Failure, ReceiptState, ReceiptsOutcome, SendOutcome},
    limiter::prune_budgets,
    message::{
        alert_message, alert_text, silent_message, AgentStartEvent, AlertEvent, AlertKind,
        ALERT_TTL_MS, SILENT_TTL_MS,
    },
    registration::pairing_key_bytes,
    relay_alert,
    relay_registrations::{drop_unpaired_relay_registrations, pairing_stands, ApnsRoute},
    sounds::DEFAULT_SOUND,
    store::{
        token_fingerprint, AlertChoice, PendingReceipt, PushRegistration, PushRegistrationStore,
        PushStoreData,
    },
};
use crate::live_activity::relay::RelayClient;

/// Alert jobs (one per event and phone) waiting to be sent, retried or fanned out.
pub(crate) const ALERT_QUEUE_CAPACITY: usize = 64;
/// The waits before the first and the second retry; there is no third.
const RETRY_DELAYS_MS: [i64; 2] = [1_000, 2_000];
/// A notice this soon after the last one to the same phone shows without the sound.
const BURST_QUIET_MS: i64 = 30_000;
pub(crate) const RECEIPT_DELAY_MS: i64 = 15 * 60_000;
pub(crate) const RECEIPT_KEEP_MS: i64 = 24 * 3_600_000;
const RECEIPT_BATCH: usize = 100;

/// Wall-clock milliseconds; tests drive their own.
pub(crate) trait PushClock: Send + Sync {
    fn now_ms(&self) -> i64;
}

pub(crate) struct SystemClock;

impl PushClock for SystemClock {
    fn now_ms(&self) -> i64 {
        chrono::Utc::now().timestamp_millis()
    }
}

/// One alert for one phone. The phone is named by its computer id and the fingerprint of the
/// token the job was made for, so a rotation or an unregistration ends it.
struct AlertJob {
    event: Arc<AlertEvent>,
    machine_id: String,
    token_hash: String,
    sends: usize,
    /// How often this alert waited because the paired devices could not be read (`charge_budget`).
    pairing_waits: usize,
    not_before: i64,
    expires_at: i64,
}

struct SilentJob {
    session_id: String,
    machine_id: String,
    token_hash: String,
    sends: usize,
    not_before: i64,
    expires_at: i64,
}

#[derive(Default)]
struct Queue {
    events: VecDeque<AlertEvent>,
    start: Option<AgentStartEvent>,
    jobs: Vec<AlertJob>,
    silent_jobs: Vec<SilentJob>,
    stopping: bool,
    poked: bool,
    idle: bool,
    overflowing: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    idle_changed: Condvar,
    paths: GxserverPaths,
    clock: Arc<dyn PushClock>,
    client: ExpoClient,
    /// The push relay's alert route, for phones that registered an APNs device token.
    relay: RelayClient,
    /// Whether the damaged relay registrations file was logged since it was last readable.
    relay_damage_logged: AtomicBool,
    /// Set once the cleanup of unpaired relay registrations (push/relay_registrations.rs) has run
    /// since gxserver started; until then no push goes to a relay phone bound to a paired device.
    relay_cleaned: AtomicBool,
    /// Whether the cleanup's failure was logged since it last ran or since gxserver started.
    relay_cleanup_failure_logged: AtomicBool,
    /// Whether alerts waiting for unreadable paired devices were logged since those last read.
    pairings_unreadable_logged: AtomicBool,
    logger: Arc<GxserverLogger>,
    presence: Arc<ClientPresence>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn warn(&self, event: &str, code: &str) {
        let _ = self.logger.log(GxserverLogInput {
            level: LogLevel::Warn,
            event: event.to_string(),
            server_id: None,
            request_id: None,
            client: None,
            duration_ms: None,
            error: None,
            details: Some(json!({ "code": code })),
        });
    }

    fn info(&self, event: &str, details: Value) {
        let _ = self.logger.log_record(GxserverLogInput {
            level: LogLevel::Info,
            event: event.to_string(),
            server_id: None,
            request_id: None,
            client: None,
            duration_ms: None,
            error: None,
            details: Some(details),
        });
    }

    fn log_skipped_active(&self, event: &AlertEvent, machine_id: &str, active: &ActivePresence) {
        let details = match active {
            ActivePresence::Local { age_ms } => json!({
                "reason": "computerActive",
                "activeSource": "local",
                "activeAgeMs": age_ms,
                "kind": event.kind.wire(),
                "sessionId": event.session_id,
                "notificationId": event.notification_id,
                "machineId": machine_id,
            }),
            ActivePresence::Peer { server_id, age_ms } => json!({
                "reason": "computerActive",
                "activeSource": "peer",
                "peerServerId": server_id,
                "activeAgeMs": age_ms,
                "kind": event.kind.wire(),
                "sessionId": event.session_id,
                "notificationId": event.notification_id,
                "machineId": machine_id,
            }),
        };
        self.info("pushAlertSkipped", details);
    }

    /// An alert about to go out, to Expo or to the push relay alike.
    fn log_alert_sending(&self, event: &AlertEvent, machine_id: &str) {
        self.info(
            "pushAlertSending",
            json!({
                "kind": event.kind.wire(),
                "sessionId": event.session_id,
                "notificationId": event.notification_id,
                "machineId": machine_id,
            }),
        );
    }

    /// A refusal from the push service: its code and its own words, as it gave them (never a token; the log's
    /// sanitizer cuts any out again).
    fn warn_failure(&self, event: &str, failure: &Failure) {
        let mut details = serde_json::Map::new();
        details.insert("pushErrorCode".into(), json!(failure.code));
        if let Some(message) = &failure.message {
            details.insert("pushErrorMessage".into(), json!(message));
        }
        let _ = self.logger.log(GxserverLogInput {
            level: LogLevel::Warn,
            event: event.to_string(),
            server_id: None,
            request_id: None,
            client: None,
            duration_ms: None,
            error: None,
            details: Some(Value::Object(details)),
        });
    }
}

/// CDXC:Notifications 2026-10-31 WHY:
/// One worker thread sends every push, so the hook that committed a feed row only queues it and never waits on the network. Alerts go before start messages, at most 64 alert jobs wait (a full queue drops the newest with one warning per overflow), and start messages coalesce into one pending wake per phone, so they never take an alert's place.
/// Each send checks the phone again first: an unregistered or rotated token, a removed pairing (phones on the push relay, `pairing_stands`), a switched-off kind or a spent budget ends the job. While the paired devices cannot be read, an alert to a paired phone on the relay waits, at most until it expires; before the cleanup at the start has run it is skipped instead (`relay_cleanup_done`). A message expires an hour (alerts) or a minute (start messages) after its event; up to two retries on rate limits, server errors or no answer wait 1 s and then 2 s, or longer if Expo or the phone's budget asks, never past that expiry, and resend the same feed row id. A request already handed to Expo cannot be taken back.
/// Receipts are read about 15 minutes after a send and kept 24 hours in the private store, so they are checked after a restart too; a dead token is deleted only while it is still the phone's current one. When the store cannot be read or written during a receipt reading, the next one waits another 15 minutes instead of asking Expo again at once. A stop drops the queued messages (the feed keeps the rows, and nothing is replayed later) and waits at most for the request in flight, which times out after 5 s.
/// A phone that registered an APNs device token is sent to through the push relay instead (push/relay_alert.rs), through the same queue, checks, budget and retries. The relay has no receipts: its "token gone" answer is the only one that deletes the registration, and its other refusals are logged or retried like Expo's.
pub(crate) struct PushRuntime {
    shared: Arc<Shared>,
    worker: Mutex<Option<(JoinHandle<()>, mpsc::Receiver<()>)>>,
}

impl PushRuntime {
    pub(crate) fn start(
        paths: GxserverPaths,
        logger: Arc<GxserverLogger>,
        presence: Arc<ClientPresence>,
    ) -> Self {
        Self::start_with_presence(
            paths,
            logger,
            Arc::new(SystemClock),
            ExpoClient::new(),
            presence,
        )
    }

    #[cfg(test)]
    pub(crate) fn start_with(
        paths: GxserverPaths,
        logger: Arc<GxserverLogger>,
        clock: Arc<dyn PushClock>,
        client: ExpoClient,
    ) -> Self {
        Self::start_with_presence(
            paths,
            logger,
            clock,
            client,
            Arc::new(ClientPresence::new()),
        )
    }

    pub(crate) fn start_with_presence(
        paths: GxserverPaths,
        logger: Arc<GxserverLogger>,
        clock: Arc<dyn PushClock>,
        client: ExpoClient,
        presence: Arc<ClientPresence>,
    ) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            wake: Condvar::new(),
            idle_changed: Condvar::new(),
            paths,
            clock,
            client,
            relay: relay_alert::alert_client(),
            relay_damage_logged: AtomicBool::new(false),
            relay_cleaned: AtomicBool::new(false),
            relay_cleanup_failure_logged: AtomicBool::new(false),
            pairings_unreadable_logged: AtomicBool::new(false),
            logger,
            presence,
        });
        let (done_tx, done_rx) = mpsc::channel();
        let worker_shared = shared.clone();
        let worker = std::thread::Builder::new()
            .name("gxserver-push".into())
            .spawn(move || {
                run(&worker_shared);
                let _ = done_tx.send(());
            })
            .ok()
            .map(|handle| (handle, done_rx));
        Self {
            shared,
            worker: Mutex::new(worker),
        }
    }

    /// Queues a committed feed row for every phone whose switch for its kind is on.
    pub(crate) fn enqueue_alert(&self, event: AlertEvent) {
        if !event.is_valid() {
            self.shared.warn("pushEventRejected", "invalidIds");
            return;
        }
        let mut queue = self.shared.lock();
        if queue.stopping {
            return;
        }
        if queue.events.len() + queue.jobs.len() >= ALERT_QUEUE_CAPACITY {
            note_overflow(&self.shared, &mut queue);
            return;
        }
        queue.events.push_back(event);
        poke(&self.shared, &mut queue);
    }

    /// Queues the background-only start message; a newer start replaces one not yet fanned out.
    pub(crate) fn enqueue_agent_start(&self, event: AgentStartEvent) {
        if !super::registration::is_printable_id(
            &event.session_id,
            super::registration::SESSION_ID_MAX,
        ) {
            self.shared.warn("pushEventRejected", "invalidIds");
            return;
        }
        let mut queue = self.shared.lock();
        if queue.stopping {
            return;
        }
        queue.start = Some(event);
        poke(&self.shared, &mut queue);
    }

    /// Drops everything queued and waits up to `wait` for the worker to finish its request in
    /// flight. Returns whether it finished.
    pub(crate) fn stop(&self, wait: Duration) -> bool {
        {
            let mut queue = self.shared.lock();
            queue.stopping = true;
            queue.events.clear();
            queue.start = None;
            queue.jobs.clear();
            queue.silent_jobs.clear();
            self.shared.wake.notify_all();
        }
        let Some((handle, done)) = self
            .worker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return true;
        };
        match done.recv_timeout(wait) {
            Err(mpsc::RecvTimeoutError::Timeout) => false,
            _ => {
                let _ = handle.join();
                true
            }
        }
    }

    /// Makes the worker look at the clock again.
    #[cfg(test)]
    pub(crate) fn wake(&self) {
        let mut queue = self.shared.lock();
        poke(&self.shared, &mut queue);
    }

    /// Waits until the worker has nothing due at the current time.
    #[cfg(test)]
    pub(crate) fn wait_until_idle(&self, timeout: Duration) -> bool {
        let queue = self.shared.lock();
        let (queue, result) = self
            .shared
            .idle_changed
            .wait_timeout_while(queue, timeout, |queue| !queue.idle)
            .unwrap_or_else(PoisonError::into_inner);
        drop(queue);
        !result.timed_out()
    }
}

impl Drop for PushRuntime {
    fn drop(&mut self) {
        let mut queue = self.shared.lock();
        queue.stopping = true;
        self.shared.wake.notify_all();
    }
}

fn poke(shared: &Shared, queue: &mut Queue) {
    queue.poked = true;
    queue.idle = false;
    shared.wake.notify_all();
}

fn note_overflow(shared: &Shared, queue: &mut Queue) {
    if !queue.overflowing {
        queue.overflowing = true;
        shared.warn("pushQueueFull", "alertDropped");
    }
}

fn run(shared: &Shared) {
    relay_cleanup_done(shared);
    let mut next_receipt_due = PushRegistrationStore::open(&shared.paths)
        .read()
        .ok()
        .and_then(|data| {
            note_relay_file(shared, &data);
            earliest_receipt(&data)
        });
    loop {
        let (events, start) = {
            let mut queue = shared.lock();
            loop {
                if queue.stopping {
                    return;
                }
                let now = shared.clock.now_ms();
                let due = queue.poked
                    || !queue.events.is_empty()
                    || queue.start.is_some()
                    || queue.jobs.iter().any(|job| job.not_before <= now)
                    || queue.silent_jobs.iter().any(|job| job.not_before <= now)
                    || next_receipt_due.is_some_and(|due| due <= now);
                if due {
                    queue.poked = false;
                    queue.idle = false;
                    break;
                }
                let next = queue
                    .jobs
                    .iter()
                    .map(|job| job.not_before)
                    .chain(queue.silent_jobs.iter().map(|job| job.not_before))
                    .chain(next_receipt_due)
                    .min();
                queue.idle = true;
                shared.idle_changed.notify_all();
                queue = match next {
                    Some(at) => {
                        let wait = Duration::from_millis((at - now).max(1) as u64);
                        shared
                            .wake
                            .wait_timeout(queue, wait)
                            .unwrap_or_else(PoisonError::into_inner)
                            .0
                    }
                    None => shared
                        .wake
                        .wait(queue)
                        .unwrap_or_else(PoisonError::into_inner),
                };
            }
            (std::mem::take(&mut queue.events), queue.start.take())
        };
        if !events.is_empty() || start.is_some() {
            fan_out(shared, events, start);
        }
        while let Some(job) = take_due_alert(shared) {
            send_alert(shared, job, &mut next_receipt_due);
        }
        while let Some(job) = take_due_silent(shared) {
            send_silent(shared, job, &mut next_receipt_due);
        }
        if next_receipt_due.is_some_and(|due| due <= shared.clock.now_ms()) {
            read_receipts(shared, &mut next_receipt_due);
        }
    }
}

/// Logs once that `push-relay-registrations.json` is damaged, so its phones get no pushes until it
/// is deleted (push/relay_registrations.rs), and again if it breaks after being readable.
fn note_relay_file(shared: &Shared, data: &PushStoreData) {
    if !data.relay_file.damaged {
        shared.relay_damage_logged.store(false, Ordering::Relaxed);
    } else if !shared.relay_damage_logged.swap(true, Ordering::Relaxed) {
        shared.warn("pushRelayStoreDamaged", "relayRegistrations");
    }
}

/// Whether the cleanup of unpaired relay registrations has run since gxserver started, running it
/// now when it has not; a failure is logged once until the cleanup succeeds.
///
/// CDXC:Notifications 2026-12-07 WHY: removing a paired device revokes its pushes (ai/security-tokens-and-approvals.md, `/api/removePairedDevice`), but an older gxserver after going back unpairs a phone without knowing push-relay-registrations.json, and this cleanup drops that phone's entry at the next start (the sender also asks for the pairing before every push, `pairing_stands`). When the cleanup failed at the start (the paired devices or the store unreadable or unwritable), delivery went on to every stored relay phone, so an unpaired one kept getting alerts whose names its key opens. Until the cleanup has run, no push goes to a relay phone bound to a paired device; each fan-out tries again. Expo phones and relay phones registered without a paired device are not held back.
fn relay_cleanup_done(shared: &Shared) -> bool {
    if shared.relay_cleaned.load(Ordering::Relaxed) {
        return true;
    }
    if drop_unpaired_relay_registrations(&shared.paths).is_some() {
        shared.relay_cleaned.store(true, Ordering::Relaxed);
        return true;
    }
    if !shared
        .relay_cleanup_failure_logged
        .swap(true, Ordering::Relaxed)
    {
        shared.warn("pushRelayCleanupFailed", "relayPushesHeld");
    }
    false
}

/// A phone on the relay bound to a paired device, which the cleanup checks (`relay_cleanup_done`).
fn awaits_relay_cleanup(registration: &PushRegistration) -> bool {
    registration.apns.is_some() && registration.device_id.is_some()
}

/// Turns events into one job per phone that wants them.
fn fan_out(shared: &Shared, events: VecDeque<AlertEvent>, start: Option<AgentStartEvent>) {
    let now = shared.clock.now_ms();
    let relay_cleaned = relay_cleanup_done(shared);
    let data = match PushRegistrationStore::open(&shared.paths).read() {
        Ok(data) => data,
        Err(_) => {
            shared.warn("pushStoreUnreadable", "fanOut");
            return;
        }
    };
    note_relay_file(shared, &data);
    if data.registrations.is_empty() {
        return;
    }
    let computer_quiet_on = quiet_phone_while_active_enabled(&shared.paths);
    let active_presence = computer_quiet_on
        .then(|| shared.presence.active_source())
        .flatten();
    let mut jobs = Vec::new();
    for event in events {
        let expires_at = event.occurred_at_ms.min(now) + ALERT_TTL_MS;
        if expires_at <= now {
            continue;
        }
        let effective_kind = alert_kind_at_send(shared, &event, false);
        let event = Arc::new(event);
        for registration in &data.registrations {
            if !relay_cleaned && awaits_relay_cleanup(registration) {
                continue;
            }
            if event.delivery_at_send(effective_kind, registration) == AlertChoice::Off {
                continue;
            }
            // CDXC:Notifications 2026-12-06 DECISION (W281, Q713-Q716): drop alert pushes (no
            // backfill) while the user interacted with Ghostex on this or any connected computer
            // in the last 2 minutes and the setting is on. Security alerts always go through.
            if !event.kind.bypasses_quiet_while_active()
                && registration.quiet_while_active.unwrap_or(true)
            {
                if let Some(active) = active_presence.as_ref() {
                    shared.log_skipped_active(&event, &registration.machine_id, active);
                    continue;
                }
            }
            jobs.push(AlertJob {
                event: event.clone(),
                machine_id: registration.machine_id.clone(),
                token_hash: token_fingerprint(&registration.token),
                sends: 0,
                pairing_waits: 0,
                not_before: now,
                expires_at,
            });
        }
    }
    let silent_jobs: Vec<SilentJob> = start
        .map(|start| {
            let expires_at = start.occurred_at_ms.min(now) + SILENT_TTL_MS;
            data.registrations
                .iter()
                .filter(|registration| {
                    // The start message only wakes an iPhone's background task; Android has none.
                    // Every phone on the push relay is an iPhone, whatever `channels` it sent.
                    expires_at > now
                        && (relay_cleaned || !awaits_relay_cleanup(registration))
                        && (registration.apns.is_some()
                            || !data.channels.contains_key(&registration.machine_id))
                })
                .map(|registration| SilentJob {
                    session_id: start.session_id.clone(),
                    machine_id: registration.machine_id.clone(),
                    token_hash: token_fingerprint(&registration.token),
                    sends: 0,
                    not_before: now,
                    expires_at,
                })
                .collect()
        })
        .unwrap_or_default();
    let mut queue = shared.lock();
    if queue.stopping {
        return;
    }
    for job in jobs {
        if queue.events.len() + queue.jobs.len() >= ALERT_QUEUE_CAPACITY {
            note_overflow(shared, &mut queue);
            break;
        }
        queue.jobs.push(job);
    }
    for job in silent_jobs {
        queue
            .silent_jobs
            .retain(|pending| pending.machine_id != job.machine_id);
        queue.silent_jobs.push(job);
    }
}

fn take_due_alert(shared: &Shared) -> Option<AlertJob> {
    let mut queue = shared.lock();
    let now = shared.clock.now_ms();
    if queue.stopping {
        return None;
    }
    if queue.jobs.is_empty() && queue.events.is_empty() {
        queue.overflowing = false;
    }
    let index = queue.jobs.iter().position(|job| job.not_before <= now)?;
    Some(queue.jobs.remove(index))
}

fn take_due_silent(shared: &Shared) -> Option<SilentJob> {
    let mut queue = shared.lock();
    let now = shared.clock.now_ms();
    if queue.stopping {
        return None;
    }
    let index = queue
        .silent_jobs
        .iter()
        .position(|job| job.not_before <= now)?;
    Some(queue.silent_jobs.remove(index))
}

/// The phone's current token when the job still applies to it, after charging its budget.
enum Admission {
    /// The phone's token and relay route, its "Show session names" switch, the sound this one
    /// plays, if any, and the Android channel it goes to.
    Send {
        token: String,
        apns: Option<ApnsRoute>,
        session_names: bool,
        hide_project_names: bool,
        sound: Option<String>,
        channel: Option<String>,
    },
    Later(i64),
    /// The paired devices cannot be read now, or the alert waited for them and its session's gap
    /// still runs: an alert is tried again until it expires, a start message is dropped.
    Wait,
    Drop,
}

fn send_alert(shared: &Shared, mut job: AlertJob, next_receipt_due: &mut Option<i64>) {
    let now = shared.clock.now_ms();
    if now >= job.expires_at {
        return;
    }
    let waited = job.pairing_waits > 0;
    let effective_kind = alert_kind_at_send(shared, &job.event, !waited);
    let active_presence = (!job.event.kind.bypasses_quiet_while_active()
        && quiet_phone_while_active_enabled(&shared.paths))
    .then(|| shared.presence.active_source())
    .flatten();
    let mut skipped_active = false;
    let admission = charge_budget(shared, &job.machine_id, &job.token_hash, |data| {
        let registration = data.registration(&job.machine_id)?;
        let delivery = job.event.delivery_at_send(effective_kind, registration);
        if delivery == AlertChoice::Off {
            return None;
        }
        if active_presence.is_some() && registration.quiet_while_active.unwrap_or(true) {
            skipped_active = true;
            return None;
        }
        let chose_choices = registration.alerts.is_some();
        let (token, session_names) = (registration.token.clone(), registration.session_names);
        let (apns, hide_project_names) =
            (registration.apns.clone(), registration.hide_project_names);
        let first = job.sends == 0;
        let budget = data.budgets.entry(job.machine_id.clone()).or_default();
        // CDXC:Notifications 2026-11-11 DECISION: several notices close together play one sound: for a phone
        // that sent its choices, a notice within 30 s of the last one to it shows without the sound.
        let plays = delivery == AlertChoice::Sound
            && !(chose_choices && budget.alerted_within(now, BURST_QUIET_MS));
        // An alert that waited for the paired devices comes late through no doing of its own, so it
        // waits for its turn where a fresh one is dropped.
        if first && !budget.session_free(&job.event.session_id, now) {
            return waited.then_some(Admission::Wait);
        }
        let slot = budget.alert_slot_at(now);
        if slot > now {
            return Some(if (first && !waited) || slot >= job.expires_at {
                Admission::Drop
            } else {
                Admission::Later(slot)
            });
        }
        budget.record_alert(now, first.then_some(job.event.session_id.as_str()));
        let sound = plays.then(|| {
            data.sounds
                .get(&job.machine_id)
                .map_or(DEFAULT_SOUND, |sounds| sounds.for_kind(effective_kind))
                .to_string()
        });
        let channel = data
            .channels
            .get(&job.machine_id)
            .map(|channels| channels.for_push(effective_kind, plays).to_string());
        Some(Admission::Send {
            token,
            apns,
            session_names,
            hide_project_names,
            sound,
            channel,
        })
    });
    let (token, apns, session_names, hide_project_names, sound, channel) = match admission {
        Admission::Send {
            token,
            apns,
            session_names,
            hide_project_names,
            sound,
            channel,
        } => (
            token,
            apns,
            session_names,
            hide_project_names,
            sound,
            channel,
        ),
        Admission::Later(at) => {
            job.not_before = at;
            requeue(shared, |queue| queue.jobs.push(job));
            return;
        }
        Admission::Wait => {
            let step = job.pairing_waits.min(RETRY_DELAYS_MS.len() - 1);
            job.not_before = now + RETRY_DELAYS_MS[step];
            job.pairing_waits += 1;
            requeue(shared, |queue| queue.jobs.push(job));
            return;
        }
        Admission::Drop => {
            if skipped_active {
                if let Some(active) = active_presence.as_ref() {
                    shared.log_skipped_active(&job.event, &job.machine_id, active);
                }
            }
            return;
        }
    };
    let broadcast = crate::session_chat_notice::screenshot_mode_on_at(&shared.paths);
    let outcome = if let Some(route) = apns {
        let envelope = route
            .pairing_key
            .as_deref()
            .and_then(pairing_key_bytes)
            .and_then(|key| {
                let (title, body) = alert_text(
                    &job.event,
                    effective_kind,
                    session_names,
                    hide_project_names,
                    broadcast,
                );
                let sealed = relay_alert::seal_alert(&key, &title, body);
                if sealed.is_none() {
                    // Without a fresh nonce the text is not sent at all: the relay's fixed words go alone.
                    shared.warn("pushEnvelopeUnsealed", "alert");
                }
                sealed
            });
        let request = relay_alert::alert_request(
            &token,
            route.environment,
            &job.machine_id,
            &job.event,
            effective_kind.relay_kind(),
            event_secs(job.expires_at, ALERT_TTL_MS),
            sound.as_deref(),
            envelope,
        );
        drop(token);
        shared.log_alert_sending(&job.event, &job.machine_id);
        relay_alert::send_outcome(shared.relay.send(&request))
    } else {
        let ttl_secs = remaining_secs(job.expires_at, now);
        let Some(message) = alert_message(
            &token,
            &job.machine_id,
            &job.event,
            session_names,
            hide_project_names,
            broadcast,
            sound.as_deref(),
            channel.as_deref(),
            effective_kind,
            ttl_secs,
        ) else {
            shared.warn("pushMessageTooLarge", "alert");
            return;
        };
        drop(token);
        shared.log_alert_sending(&job.event, &job.machine_id);
        let outcome = shared.client.send(&message);
        drop(message);
        outcome
    };
    job.sends += 1;
    if let Some(at) = after_send(
        shared,
        outcome,
        &job.machine_id,
        &job.token_hash,
        job.sends,
        job.expires_at,
        next_receipt_due,
    ) {
        job.not_before = at;
        requeue(shared, |queue| queue.jobs.push(job));
    }
}

/// The kind an approval, question or waiting event is sent as: what its session waits on when the
/// push goes out (approval, then question, then plain wait, as `classify_needs_input` ranks them),
/// since an approval or a question can come, or be answered, after the row was written; any other
/// kind as it came. A worker's question (`worker`) is never sent as an approval: a worker's
/// approval has its own route, to the coordinator (Q3243). Without its session (gone, or the
/// database unreadable) the event keeps its kind; `report` logs an unreadable database (the send
/// does, the fan-out does not).
fn alert_kind_at_send(shared: &Shared, event: &AlertEvent, report: bool) -> AlertKind {
    if !matches!(
        event.kind,
        AlertKind::Approval | AlertKind::Question | AlertKind::NeedsInput
    ) {
        return event.kind;
    }
    let session = open_gxserver_database(&shared.paths).ok().and_then(|db| {
        DomainRepository::new(&db, "")
            .get_session(&event.project_id, &event.session_id)
            .ok()
    });
    let session = session.unwrap_or_else(|| {
        if report {
            shared.warn("pushSessionUnreadable", "alert");
        }
        None
    });
    match session {
        None => event.kind,
        Some(session) if event.worker => {
            if session_has_question(&session) {
                AlertKind::Question
            } else {
                AlertKind::NeedsInput
            }
        }
        Some(session) => classify_needs_input(&session),
    }
}

fn send_silent(shared: &Shared, mut job: SilentJob, next_receipt_due: &mut Option<i64>) {
    let now = shared.clock.now_ms();
    if now >= job.expires_at {
        return;
    }
    let admission = charge_budget(shared, &job.machine_id, &job.token_hash, |data| {
        let registration = data.registration(&job.machine_id)?;
        let (token, apns) = (registration.token.clone(), registration.apns.clone());
        let budget = data.budgets.entry(job.machine_id.clone()).or_default();
        if !budget.silent_slot_free(now) {
            return Some(Admission::Drop);
        }
        budget.record_silent(now);
        Some(Admission::Send {
            token,
            apns,
            session_names: false,
            hide_project_names: false,
            sound: None,
            channel: None,
        })
    });
    let Admission::Send { token, apns, .. } = admission else {
        return;
    };
    let outcome = if let Some(route) = apns {
        let request = relay_alert::background_request(
            &token,
            route.environment,
            event_secs(job.expires_at, SILENT_TTL_MS),
        );
        drop(token);
        relay_alert::send_outcome(shared.relay.send(&request))
    } else {
        let ttl_secs = remaining_secs(job.expires_at, now);
        let Some(message) = silent_message(&token, &job.machine_id, &job.session_id, ttl_secs)
        else {
            shared.warn("pushMessageTooLarge", "start");
            return;
        };
        drop(token);
        let outcome = shared.client.send(&message);
        drop(message);
        outcome
    };
    job.sends += 1;
    if let Some(at) = after_send(
        shared,
        outcome,
        &job.machine_id,
        &job.token_hash,
        job.sends,
        job.expires_at,
        next_receipt_due,
    ) {
        job.not_before = at;
        requeue(shared, |queue| {
            if !queue
                .silent_jobs
                .iter()
                .any(|pending| pending.machine_id == job.machine_id)
            {
                queue.silent_jobs.push(job);
            }
        });
    }
}

/// Checks the phone's registration and its pairing against the job under the store lock and lets
/// `decide` charge its budget. The lock is released before any request. `decide` changes only the
/// budgets, so only `push-registrations.json` is replaced, after `push-sounds.json` and
/// `push-channels.json` when an entry that gave way goes (`write_main_only`).
fn charge_budget(
    shared: &Shared,
    machine_id: &str,
    token_hash: &str,
    decide: impl FnOnce(&mut PushStoreData) -> Option<Admission>,
) -> Admission {
    let now = shared.clock.now_ms();
    let store = PushRegistrationStore::open(&shared.paths);
    let mut data = match store.read() {
        Ok(data) => data,
        Err(_) => {
            shared.warn("pushStoreUnreadable", "send");
            return Admission::Drop;
        }
    };
    note_relay_file(shared, &data);
    let Some(registration) = data
        .registration(machine_id)
        .filter(|registration| token_fingerprint(&registration.token) == token_hash)
    else {
        return Admission::Drop;
    };
    // Asked under the store lock, which unpairing holds until the phone's row is gone.
    match pairing_stands(&shared.paths, registration) {
        Ok(true) => {
            if awaits_relay_cleanup(registration) {
                shared
                    .pairings_unreadable_logged
                    .store(false, Ordering::Relaxed);
            }
        }
        Ok(false) => return Admission::Drop,
        Err(_) => {
            if !shared
                .pairings_unreadable_logged
                .swap(true, Ordering::Relaxed)
            {
                shared.warn("pushPairingsUnreadable", "relayPushesWait");
            }
            return Admission::Wait;
        }
    }
    prune_budgets(&mut data.budgets, now);
    let admission = decide(&mut data).unwrap_or(Admission::Drop);
    if matches!(admission, Admission::Send { .. }) && store.write_main_only(&data).is_err() {
        shared.warn("pushStoreUnwritable", "send");
        return Admission::Drop;
    }
    admission
}

/// Records the ticket or the dead token; returns when to retry, if at all.
fn after_send(
    shared: &Shared,
    outcome: SendOutcome,
    machine_id: &str,
    token_hash: &str,
    sends: usize,
    expires_at: i64,
    next_receipt_due: &mut Option<i64>,
) -> Option<i64> {
    let now = shared.clock.now_ms();
    match outcome {
        SendOutcome::Accepted(id) => {
            let receipt = PendingReceipt {
                id,
                machine_id: machine_id.to_string(),
                token_hash: token_hash.to_string(),
                due_at: now + RECEIPT_DELAY_MS,
                expires_at: now + RECEIPT_KEEP_MS,
            };
            let due_at = receipt.due_at;
            if update_store(shared, |data| {
                data.receipts.push(receipt);
                true
            }) {
                *next_receipt_due = Some(next_receipt_due.map_or(due_at, |due| due.min(due_at)));
            }
            None
        }
        SendOutcome::Sent => None,
        SendOutcome::DeviceNotRegistered => {
            update_store(shared, |data| data.remove_if_token(machine_id, token_hash));
            None
        }
        SendOutcome::Retry { after, code } => {
            let Some(delay) = RETRY_DELAYS_MS.get(sends - 1) else {
                shared.warn_failure("pushSendGaveUp", &code);
                return None;
            };
            let after_ms = after.map_or(0, |after| after.as_millis() as i64);
            let at = now + (*delay).max(after_ms);
            if at >= expires_at {
                shared.warn_failure("pushSendExpired", &code);
                return None;
            }
            Some(at)
        }
        SendOutcome::Failed(code) => {
            shared.warn_failure("pushSendFailed", &code);
            None
        }
    }
}

fn read_receipts(shared: &Shared, next_receipt_due: &mut Option<i64>) {
    let now = shared.clock.now_ms();
    let mut due_ids: Vec<String> = Vec::new();
    let mut stored = update_store(shared, |data| {
        let before = data.receipts.len();
        data.receipts.retain(|receipt| receipt.expires_at > now);
        due_ids = data
            .receipts
            .iter()
            .filter(|receipt| receipt.due_at <= now)
            .take(RECEIPT_BATCH)
            .map(|receipt| receipt.id.clone())
            .collect();
        data.receipts.len() != before
    });
    if !due_ids.is_empty() {
        let ids: Vec<&str> = due_ids.iter().map(String::as_str).collect();
        let outcome = shared.client.receipts(&ids);
        let now = shared.clock.now_ms();
        stored &= update_store(shared, |data| {
            settle_receipts(shared, data, &due_ids, outcome, now);
            true
        });
    }
    let reloaded = if stored {
        PushRegistrationStore::open(&shared.paths).read().ok()
    } else {
        None
    };
    *next_receipt_due = match reloaded {
        Some(data) => earliest_receipt(&data),
        // The store could not be read or written, so it still holds the due times this reading
        // could not settle; reading them back would ask Expo again at once, in a loop.
        None => Some(shared.clock.now_ms() + RECEIPT_DELAY_MS),
    };
}

fn settle_receipts(
    shared: &Shared,
    data: &mut PushStoreData,
    due_ids: &[String],
    outcome: ReceiptsOutcome,
    now: i64,
) {
    let mut dead: Vec<(String, String)> = Vec::new();
    match outcome {
        ReceiptsOutcome::Read(states) => data.receipts.retain_mut(|receipt| {
            if !due_ids.contains(&receipt.id) {
                return true;
            }
            match states.get(&receipt.id) {
                Some(ReceiptState::Delivered) => false,
                Some(ReceiptState::DeviceNotRegistered) => {
                    dead.push((receipt.machine_id.clone(), receipt.token_hash.clone()));
                    false
                }
                Some(ReceiptState::Failed(code)) => {
                    shared.warn_failure("pushReceiptFailed", code);
                    false
                }
                None => {
                    receipt.due_at = now + RECEIPT_DELAY_MS;
                    receipt.due_at < receipt.expires_at
                }
            }
        }),
        ReceiptsOutcome::Retry(code) => {
            shared.warn_failure("pushReceiptsUnavailable", &code);
            data.receipts.retain_mut(|receipt| {
                if due_ids.contains(&receipt.id) {
                    receipt.due_at = now + RECEIPT_DELAY_MS;
                }
                receipt.due_at < receipt.expires_at
            });
        }
        ReceiptsOutcome::Failed(code) => {
            shared.warn_failure("pushReceiptsFailed", &code);
            data.receipts
                .retain(|receipt| !due_ids.contains(&receipt.id));
        }
    }
    for (machine_id, token_hash) in dead {
        data.remove_if_token(&machine_id, &token_hash);
    }
}

/// Reads, changes and (when `change` says so) writes the store; false when it could not. A change
/// that keeps every registration (a receipt stored, settled or expired) replaces only
/// `push-registrations.json`, after `push-sounds.json` and `push-channels.json` when an entry that
/// gave way goes (`write_main_only`), so separate choices that cannot be saved never hold up
/// receipts; one that removes a registration (a dead token) writes everything, which also clears
/// the removed phone's sound, channels and separate choices.
fn update_store(shared: &Shared, change: impl FnOnce(&mut PushStoreData) -> bool) -> bool {
    let store = PushRegistrationStore::open(&shared.paths);
    let Ok(mut data) = store.read() else {
        shared.warn("pushStoreUnreadable", "update");
        return false;
    };
    let registrations = data.registrations.clone();
    if !change(&mut data) {
        return true;
    }
    let written = if data.registrations == registrations {
        store.write_main_only(&data)
    } else {
        store.write(&data)
    };
    if written.is_err() {
        shared.warn("pushStoreUnwritable", "update");
        return false;
    }
    true
}

fn requeue(shared: &Shared, put_back: impl FnOnce(&mut Queue)) {
    let mut queue = shared.lock();
    if !queue.stopping {
        put_back(&mut queue);
    }
}

fn earliest_receipt(data: &PushStoreData) -> Option<i64> {
    data.receipts.iter().map(|receipt| receipt.due_at).min()
}

/// Whole seconds left until `expires_at`, rounded up so a message is never sent with ttl 0.
fn remaining_secs(expires_at: i64, now: i64) -> i64 {
    (expires_at - now + 999) / 1000
}

/// The event's time in unix seconds, as the push relay takes it: the job's expiry less the
/// message's lifetime.
fn event_secs(expires_at: i64, ttl_ms: i64) -> i64 {
    (expires_at - ttl_ms).div_euclid(1000)
}
