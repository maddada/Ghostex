//! A coordinator's thread on another computer, relayed like a thread on this one: its computer
//! builds the thread's card and wait (`/api/readRemoteThreadWait`) and takes the answer the user
//! picked in the coordinator's chat (`answerSessionChatPrompt` with `peerRelay`); the coordinator's
//! computer shows them and sends the answer back.
//!
//! CDXC:Coordinators 2026-12-05 DECISION:
//! User (Q504 on the coordinator dots page): a worker on another computer gets the same treatment as one on the coordinator's computer, "Build it next, as its own change": its usage limit, sign-in, screen question and approval cards reach the coordinator's chat with the same buttons, and the answer goes back to that computer. Only that computer can build the card (the stored prompt, the screen reading and its own saved accounts are there), so the coordinator's supervisor asks it each pass (server/coordinator_remote_runtime.rs), and the card looks exactly like a local thread's. A computer without this endpoint answers nothing and keeps today's "answer it there".
//! SEE-ALSO: coordinators/relay.rs (the cards and the relayed answer), server/coordinator_remote_runtime.rs (the read), coordinators/panel.rs (`build_remote_row`), session_chat_send/answer_http.rs (both ends of the answer), server/route_http/dispatch.rs (`drop_unrelayed_card_answer`), server/security_gates.rs (`relayed_card_refusal`).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

use serde_json::{json, Map, Value};

use super::records::SessionKey;
use super::remote_threads::RemoteThreadKey;
use super::state::{
    classify_thread_session, thread_needs_user_approval, thread_wait_info, ThreadProgress,
    ThreadState, TurnAfterCard,
};
use crate::domain::{DomainRepository, DomainStateError};

/// The worker's computer: a thread's card and wait, for the coordinator on the computer asking.
pub const READ_REMOTE_THREAD_WAIT_ENDPOINT: &str = "/api/readRemoteThreadWait";
/// The worker's computer: repoints `remoteCoordinatorThreadOf` when the coordinator computer moves
/// a remote thread link to another coordinator on that same computer.
pub const REPOINT_REMOTE_THREAD_ENDPOINT: &str = "/api/repointRemoteCoordinatorThread";
/// `answerSessionChatPrompt`'s param naming the coordinator and card a user's pick on another
/// computer answers: `{ coordinator: { projectId, sessionId }, coordinatorTitle, key, label }`.
pub const PEER_RELAY_PARAM: &str = "peerRelay";

/*
CDXC:Security 2026-12-05 WHY:
A relayed answer is the user's click; agents never answer a relayed card (CDXC:Coordinators 2026-11-05 in relay.rs). Another computer reaches this one only as a peer, which its agents use too through its relay, so `peerRelay` alone cannot say who clicked. The coordinator's gxserver sends it on its own call with this header; a relay (this version's or an older one's) passes on only authorization, request id, content type, protocol version and the user-send headers, so an agent there cannot add it, and without it the param is dropped (route_http/dispatch.rs `drop_unrelayed_card_answer`) and the answer is an ordinary peer answer, which a relayed card refuses.
*/
/// The header only the coordinator's gxserver sends with `peerRelay` ([`send_relayed_answer`]).
pub const RELAYED_CARD_ANSWER_HEADER: &str = "x-ghostex-relayed-card-answer";

/// How long after a read a thread here is still in this computer's screen-wait pass.
const WATCH_MS: i64 = 30_000;
/// How long after a read showed a card agents are refused its answers here: as long as the
/// coordinator's chat may keep showing it while this computer does not answer (`HOLD_MS`). A read
/// that shows no card ends it at once.
const PEER_LIVE_MS: i64 = HOLD_MS;
/// How long the coordinator's supervisor leaves a thread whose computer answered no read alone (an
/// older Ghostex, or one that is not reachable right now).
const UNSUPPORTED_PAUSE_MS: i64 = 60_000;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn text(params: &Map<String, Value>, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

/// A thread here another computer's coordinator asked about: when, and the card it was shown.
struct PeerWatch {
    asked_ms: i64,
    live_key: Option<String>,
}

fn peer_watches() -> &'static Mutex<HashMap<SessionKey, PeerWatch>> {
    static WATCHES: OnceLock<Mutex<HashMap<SessionKey, PeerWatch>>> = OnceLock::new();
    WATCHES.get_or_init(Default::default)
}

/// The threads here another computer's coordinator asked about lately: the screen-wait pass reads
/// their screens as it reads this computer's own threads (server/coordinator_runtime/).
pub fn watched_peer_threads() -> Vec<SessionKey> {
    let now = now_ms();
    let mut watches = peer_watches()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    watches.retain(|_, watch| now - watch.asked_ms < WATCH_MS);
    watches.keys().cloned().collect()
}

/// Whether a thread here shows its card in another computer's coordinator's chat: agents are then
/// refused its answers, as for a thread of a coordinator here (relay.rs `thread_card_waits_on_user`).
pub(crate) fn peer_card_waits_on_user(project_id: &str, session_id: &str) -> bool {
    let now = now_ms();
    peer_watches()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|((project, session), watch)| {
            session == session_id
                && (project_id.is_empty() || project == project_id)
                && watch.live_key.is_some()
                && now - watch.asked_ms < PEER_LIVE_MS
        })
}

/// Whether `session` here was started by the coordinator `coordinator` on the computer
/// `server_id` (`start-thread --computer`, kept as launch_env.rs `REMOTE_COORDINATOR_THREAD_KEY`).
pub(crate) fn started_by_peer_coordinator(
    session: &Value,
    server_id: &str,
    coordinator: &SessionKey,
) -> bool {
    crate::agents::subworker_links::is_subworker_of_computer(session, server_id)
        || !server_id.is_empty()
            && super::remote_coordinator_of_session(session).is_some_and(|started_by| {
                started_by
                    == crate::ids::create_global_session_ref(
                        server_id,
                        &coordinator.0,
                        &coordinator.1,
                    )
            })
}

/// The card this computer would relay for `session` now, when it waits on one.
pub(crate) fn peer_thread_card(session: &Value) -> Option<Value> {
    card_and_turn(session).0
}

/// [`peer_thread_card`], and what is known of the turn of the session's agent.
pub(super) fn card_and_turn(session: &Value) -> (Option<Value>, TurnAfterCard) {
    let state = classify_thread_session(
        Some(session),
        ThreadProgress {
            resolved: false,
            has_run: true,
        },
        &crate::presentation::now_iso(),
        false,
    );
    let card = (state == ThreadState::Waiting)
        .then(|| super::relay::relay_card(session))
        .flatten();
    (card, TurnAfterCard::of(session, state))
}

/*
CDXC:Coordinators 2026-12-05 WHY:
Right after a relayed answer was applied here, the screen reading the card is built from could still be one taken before the thread redrew (the detector keeps a reading a few seconds), so the coordinator's chat showed the answered prompt again as a new card for two seconds, which then ended as "answered in the thread" in its Recent drawer. For `ANSWER_SETTLE_MS` after an answer from another computer, the read carries no card.
*/
/// How long after an answer from another computer a thread here shows that computer no card.
const ANSWER_SETTLE_MS: i64 = 6_000;

fn answered_threads() -> &'static Mutex<HashMap<SessionKey, i64>> {
    static ANSWERED: OnceLock<Mutex<HashMap<SessionKey, i64>>> = OnceLock::new();
    ANSWERED.get_or_init(Default::default)
}

/// An answer the user picked on another computer was applied to the thread `thread` here.
pub(crate) fn note_peer_answer_applied(thread: &SessionKey) {
    let now = now_ms();
    let mut answered = answered_threads()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    answered.retain(|_, at| now - *at < ANSWER_SETTLE_MS);
    answered.insert(thread.clone(), now);
}

fn answered_lately(thread: &SessionKey) -> bool {
    let now = now_ms();
    answered_threads()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(thread)
        .is_some_and(|at| now - *at < ANSWER_SETTLE_MS)
}

/// `/api/readRemoteThreadWait`, from the coordinator's computer (`senderServerId`, set by gxserver
/// from the peer's token): `{ state, wait, needsApproval, card, jobRuns }` for a thread its coordinator
/// started here, read the way the coordinator's panel reads a thread on its own computer.
pub fn read_remote_thread_wait(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let sender = text(params, super::SENDER_SERVER_ID_PARAM);
    let thread = (text(params, "projectId"), text(params, "sessionId"));
    let coordinator = (
        text(params, "coordinatorProjectId"),
        text(params, "coordinatorSessionId"),
    );
    let not_a_thread =
        || DomainStateError::not_found("That session is not a thread of that coordinator.");
    let session = repository
        .get_session(&thread.0, &thread.1)?
        .ok_or_else(not_a_thread)?;
    if !started_by_peer_coordinator(&session, &sender, &coordinator) {
        return Err(not_a_thread());
    }
    super::dismissed_cards::note_peer(&sender, &thread, params);
    let mut read = peer_read(thread.clone(), &session);
    super::remote_agent_change::insert_agent_change(&mut read, &thread, params);
    Ok(read)
}

/// What another computer reads of the session `thread` it started here (a coordinator's thread, or a
/// subworker, agents/subworker_links/remote.rs): its state, its wait and the card to show there, which is
/// watched from then on.
pub(crate) fn peer_read(thread: SessionKey, session: &Value) -> Value {
    let state = classify_thread_session(
        Some(session),
        ThreadProgress {
            resolved: false,
            has_run: true,
        },
        &crate::presentation::now_iso(),
        false,
    );
    let wait = thread_wait_info(session, state).map(|info| {
        json!({
            "kind": info.kind.as_str(),
            "summary": info.summary,
            "resetsAt": info.resets_at,
            "autoRecover": info.auto_recover,
            "needsUser": info.needs_user,
        })
    });
    let mut card = (state == ThreadState::Waiting && !answered_lately(&thread))
        .then(|| super::relay::relay_card_to_show(session))
        .flatten();
    // Snoozed here, so its coordinator's chat puts it off too (session_snoozed_waits.rs).
    if let (Some(card), Some(back)) = (
        card.as_mut(),
        crate::session_snoozed_waits::thread_back_at(session),
    ) {
        card["snoozedUntil"] = json!(back);
    }
    let gave_up = crate::session_self_heal::gave_up_sessions()
        .get(&thread)
        .copied();
    peer_watches()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(
            thread,
            PeerWatch {
                asked_ms: now_ms(),
                live_key: card
                    .as_ref()
                    .and_then(|card| card["key"].as_str())
                    .map(str::to_string),
            },
        );
    let failed_since = (state == ThreadState::Waiting)
        .then(|| {
            super::state::worker_failure_since(session)
                .or_else(|| gave_up.and_then(super::iso_from_ms))
        })
        .flatten();
    json!({
        "state": state.as_str(),
        "failedSince": failed_since,
        "failureAlreadyAlerts": gave_up.is_some() || session.pointer("/runtimeSettings/accountRecovery/trigger")
            .and_then(Value::as_str) == Some("accountDisabled"),
        "turnIsOver": TurnAfterCard::of(session, state).is_over(),
        "wait": wait,
        "needsApproval": state == ThreadState::Waiting && thread_needs_user_approval(session),
        "card": card,
        // Its background job still runs, so its coordinator's computer does not remind it of it.
        "jobRuns": crate::presentation::session_background_work_detected_at(session).is_some()
            || crate::session_details::agent_job_runs(session),
        // A script it started outside its agent's list, which only its words can tie to its wait.
        "scriptRuns": state != ThreadState::Working && super::idle_wait::own_script_runs(session),
    })
}

/// `/api/repointRemoteCoordinatorThread`, from the coordinator's computer (`senderServerId`, set
/// by gxserver from the peer's token): updates `remoteCoordinatorThreadOf` from
/// `previousCoordinator*` to `coordinator*` when the session here belongs to that previous
/// coordinator on the calling computer. Idempotent when it already names the new coordinator.
pub fn repoint_remote_thread(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<(Value, Option<SessionKey>), DomainStateError> {
    let sender = text(params, super::SENDER_SERVER_ID_PARAM);
    if sender.is_empty() {
        return Err(DomainStateError {
            code: "forbidden",
            message:
                "Only the thread's coordinator computer may update its remote coordinator link."
                    .to_string(),
        });
    }
    let thread = (text(params, "projectId"), text(params, "sessionId"));
    let previous = (
        text(params, "previousCoordinatorProjectId"),
        text(params, "previousCoordinatorSessionId"),
    );
    let next = (
        text(params, "coordinatorProjectId"),
        text(params, "coordinatorSessionId"),
    );
    if thread.0.is_empty()
        || thread.1.is_empty()
        || previous.0.is_empty()
        || previous.1.is_empty()
        || next.0.is_empty()
        || next.1.is_empty()
    {
        return Err(DomainStateError::bad_request(
            "Repointing a remote thread needs projectId, sessionId, previousCoordinatorProjectId, previousCoordinatorSessionId, coordinatorProjectId, and coordinatorSessionId.",
        ));
    }
    let not_a_thread =
        || DomainStateError::not_found("That session is not a thread of that coordinator.");
    let session = repository
        .get_session(&thread.0, &thread.1)?
        .ok_or_else(not_a_thread)?;
    let expected_previous =
        crate::ids::create_global_session_ref(&sender, &previous.0, &previous.1);
    let next_ref = crate::ids::create_global_session_ref(&sender, &next.0, &next.1);
    let current = super::remote_coordinator_of_session(&session);
    if current.as_deref() == Some(next_ref.as_str()) {
        return Ok((
            json!({
                "updated": false,
                "coordinatorRef": next_ref,
            }),
            None,
        ));
    }
    if current.as_deref() != Some(expected_previous.as_str()) {
        return Err(not_a_thread());
    }
    let mut runtime = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    runtime.insert(
        super::REMOTE_COORDINATOR_THREAD_KEY.to_string(),
        Value::String(next_ref.clone()),
    );
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(thread.0));
    update.insert("sessionId".to_string(), json!(thread.1));
    update.insert("runtimeSettings".to_string(), Value::Object(runtime));
    repository.update_session(&update)?;
    Ok((
        json!({
            "updated": true,
            "coordinatorRef": next_ref,
        }),
        Some(thread),
    ))
}

/// What the supervisor last read of a thread on another computer
/// ([`READ_REMOTE_THREAD_WAIT_ENDPOINT`]'s answer) and when; none when its computer answered no read.
fn remote_reads() -> &'static Mutex<HashMap<RemoteThreadKey, (Value, i64)>> {
    static READS: OnceLock<Mutex<HashMap<RemoteThreadKey, (Value, i64)>>> = OnceLock::new();
    READS.get_or_init(Default::default)
}

/// Which card it is and whether it is snoozed there: what a coordinator's chat is told of at once.
pub(crate) fn card_state(card: &Value) -> [Value; 2] {
    [card["key"].clone(), card["snoozedUntil"].clone()]
}

/// `read` as its computer sent it, with a key of this computer's own on its card, so no two threads'
/// cards share one here. Its computer still gets the key it knows (`peerKey`,
/// `RelayedAnswer::peer_relay`). Once per read, where it comes in: what is kept here is compared with
/// the next one ([`card_state`]).
pub(crate) fn with_own_key(thread: &RemoteThreadKey, mut read: Value) -> Value {
    if let Some(card) = read.get_mut("card").and_then(Value::as_object_mut) {
        if let Some(theirs) = card.get("key").and_then(Value::as_str).map(str::to_string) {
            let (server, project, session) = thread;
            let own = super::relay::short_hash(&format!("{server}:{project}:{session}:{theirs}"));
            card.insert("key".into(), json!(own));
            card.insert("peerKey".into(), json!(theirs));
        }
    }
    read
}

/// Records the supervisor's read of the thread `key` (`None`: nothing to show from it).
pub fn note_remote_thread_read(key: &RemoteThreadKey, read: Option<Value>) {
    let mut reads = remote_reads()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let card = |read: Option<&Value>| {
        read.map(|read| card_state(&read["card"]))
            .unwrap_or_default()
    };
    if card(reads.get(key).map(|(read, _)| read)) != card(read.as_ref()) {
        super::card_wake::thread_card_changed();
    }
    match read {
        Some(read) => {
            reads.insert(key.clone(), (read, now_ms()));
        }
        None => {
            reads.remove(key);
            drop(reads);
            idle_reads()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(key);
        }
    }
}

/*
CDXC:Coordinators 2026-12-05 WHY:
A read that fails once (the tunnel dropping for a few seconds, the other computer restarting) took the card off the coordinator's chat, which settled it as "answered in the thread", and the next read showed it again as a new card. The last read is kept while the thread's computer does not answer, for at most `HOLD_MS`; a click meanwhile says that computer could not be reached.
*/
/// How long the last read of a thread stays while its computer does not answer.
const HOLD_MS: i64 = 10 * 60_000;

/// Whether the thread `key` has a read to keep while its computer does not answer.
pub fn hold_remote_thread_read(key: &RemoteThreadKey) -> bool {
    remote_thread_read(key).is_some()
}

/// The supervisor's last read of the thread `key`, while it is not older than `HOLD_MS`.
pub fn remote_thread_read(key: &RemoteThreadKey) -> Option<Value> {
    let now = now_ms();
    let mut reads = remote_reads()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    reads.retain(|_, (_, at)| now - *at < HOLD_MS);
    reads.get(key).map(|(read, _)| read.clone())
}

/// The threads on other computers whose card shows here.
pub(crate) fn remote_threads_with_cards() -> std::collections::HashSet<RemoteThreadKey> {
    remote_reads()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|(_, (read, _))| read["card"].is_object())
        .map(|(key, _)| key.clone())
        .collect()
}

/// Whether a thread's card from another computer is snoozed there, which hardly ever is so.
pub(crate) fn any_remote_card_snoozed() -> bool {
    remote_reads()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
        .any(|(read, _)| read["card"]["snoozedUntil"].is_i64())
}

/// The card the thread `key` on another computer waits on, from the supervisor's last read.
pub fn remote_thread_card(key: &RemoteThreadKey) -> Option<Value> {
    remote_thread_read(key)
        .and_then(|read| read.get("card").cloned())
        .filter(Value::is_object)
}

/// An idle thread is read each pass for this long after it went idle (its computer may need a few
/// seconds to see a usage limit or a question on its screen), then every `IDLE_READ_MS`.
const IDLE_SETTLE_MS: i64 = 30_000;
const IDLE_READ_MS: i64 = 30_000;

/// When each idle thread went idle and was last read.
fn idle_reads() -> &'static Mutex<HashMap<RemoteThreadKey, (i64, i64)>> {
    static IDLE: OnceLock<Mutex<HashMap<RemoteThreadKey, (i64, i64)>>> = OnceLock::new();
    IDLE.get_or_init(Default::default)
}

/// Whether the supervisor reads the thread `key` this pass: always unless it is `idle` with no
/// card, which is read each pass for `IDLE_SETTLE_MS` and then every `IDLE_READ_MS`.
pub fn remote_read_due(key: &RemoteThreadKey, idle: bool) -> bool {
    let shows_card = idle && remote_thread_card(key).is_some();
    let mut idle_reads = idle_reads().lock().unwrap_or_else(PoisonError::into_inner);
    if !idle {
        idle_reads.remove(key);
        return true;
    }
    let now = now_ms();
    let (since, last) = idle_reads.entry(key.clone()).or_insert((now, 0));
    let due = shows_card || now - *since < IDLE_SETTLE_MS || now - *last >= IDLE_READ_MS;
    if due {
        *last = now;
    }
    due
}

fn unsupported() -> &'static Mutex<HashMap<RemoteThreadKey, i64>> {
    static UNSUPPORTED: OnceLock<Mutex<HashMap<RemoteThreadKey, i64>>> = OnceLock::new();
    UNSUPPORTED.get_or_init(Default::default)
}

/// Whether the last read of the subworker `key` said it waits for an approval.
pub(crate) fn remote_subworker_waits(key: &RemoteThreadKey) -> bool {
    remote_thread_read(key).is_some_and(|read| read["needsApproval"] == true)
}

/// Whether the supervisor leaves the thread `key` unread for now.
pub fn remote_relay_paused(key: &RemoteThreadKey) -> bool {
    unsupported()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(key)
        .is_some_and(|until| now_ms() < *until)
}

/// The thread `key`'s computer answered no read (an older Ghostex, or a thread started before it
/// kept its coordinator): it is left alone for a while and keeps today's "answer it there".
pub fn pause_remote_relay(key: &RemoteThreadKey) {
    let now = now_ms();
    let mut paused = unsupported().lock().unwrap_or_else(PoisonError::into_inner);
    paused.retain(|_, until| now < *until);
    paused.insert(key.clone(), now + UNSUPPORTED_PAUSE_MS);
}

/// Gives a waiting thread's row on another computer what a local thread's row has: the wait its
/// computer read (kind, summary, reset time, whether it needs the user) and its card, which
/// `track_approvals` takes off the row. A question stays the coordinator's ("Sent you its
/// question", panel.rs), and a computer that answered no read leaves the row as it was.
pub fn decorate_remote_row(row: &mut Value, key: &RemoteThreadKey, unreachable: bool) {
    // A thread whose computer stopped answering keeps the card it showed (`HOLD_MS`).
    if unreachable {
        if let Some(card) = remote_thread_card(key) {
            row["relay"] = card;
        }
        return;
    }
    if row["state"] != "waiting" {
        return;
    }
    let Some(read) = remote_thread_read(key) else {
        return;
    };
    if read["state"] != "waiting" {
        return;
    }
    if let Some(wait) = read.get("wait").filter(|wait| wait.is_object()) {
        if wait["kind"] == "question" {
            return;
        }
        row["waitKind"] = wait["kind"].clone();
        if let Some(summary) = wait["summary"].as_str().filter(|text| !text.is_empty()) {
            row["waitSummary"] = json!(summary);
            row["detail"] = json!(summary);
        }
        if let Some(resets_at) = wait["resetsAt"].as_str() {
            row["waitResetsAt"] = json!(resets_at);
        }
        if wait["autoRecover"] == true {
            row["waitAutoRecover"] = json!(true);
        }
        row["waitNeedsUser"] = json!(wait["needsUser"] == true);
    }
    if read["needsApproval"] == true {
        row["needsApproval"] = json!(true);
    }
    if let Some(card) = read.get("card").filter(|card| card.is_object()) {
        row["relay"] = card.clone();
    }
}

/// BLOCKING (one request to `computer`): the answer the user picked on a relayed card of the thread
/// there, with `peerRelay` and [`RELAYED_CARD_ANSWER_HEADER`]. `Err` carries that computer's own
/// words when it refused, or says it could not be reached.
pub(crate) fn send_relayed_answer(
    computer: &crate::connected_computers::ConnectedComputer,
    params: Value,
) -> Result<Value, String> {
    let unreachable = || format!("{} could not be reached. Try again.", computer.name);
    ghostex_paths::loopback_owner::check_url(&computer.base_url).map_err(|_| unreachable())?;
    let body = json!({
        "params": params,
        "protocolVersion": crate::constants::GXSERVER_PROTOCOL_VERSION,
    });
    let response = crate::http_agent::answering_agent()
        .post(format!("{}/api/answerSessionChatPrompt", computer.base_url))
        .header("authorization", format!("Bearer {}", computer.token()))
        .header("content-type", "application/json")
        .header(
            crate::constants::GXSERVER_PROTOCOL_HEADER,
            crate::constants::GXSERVER_PROTOCOL_VERSION.to_string(),
        )
        .header(RELAYED_CARD_ANSWER_HEADER, "1")
        .config()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .build()
        .send(body.to_string())
        .map_err(|_| unreachable())?;
    let status = response.status();
    // A refused token (the link dropped) says nothing about the card: the user is told the
    // computer could not be reached. A refusal is that computer's answer, in its own words, even
    // when its status is 500 (gxserver sends `invalidState`, "The agent's screen changed", so).
    if status.as_u16() == 401 {
        return Err(unreachable());
    }
    let envelope = crate::http_agent::read_json::<Value>(response).ok();
    if status.is_success() {
        return envelope
            .map(|envelope| envelope.get("result").cloned().unwrap_or(Value::Null))
            .ok_or_else(unreachable);
    }
    let refusal = envelope.as_ref().and_then(|envelope| {
        (envelope["product"] == "gxserver" && envelope["error"] != "internalError")
            .then(|| envelope["message"].as_str())
            .flatten()
            .map(str::trim)
            .filter(|message| !message.is_empty())
            .map(str::to_string)
    });
    Err(refusal.unwrap_or_else(|| {
        if status.as_u16() == 403 {
            format!("{} turned that answer down.", computer.name)
        } else {
            unreachable()
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_of_older_computers_get_keys_of_their_own() {
        let read = || json!({"card": {"key": "same", "kind": "permission"}});
        let on = |server: &str, session: &str| {
            with_own_key(&(server.into(), "P1".into(), session.into()), read())["card"].clone()
        };
        let cards = [on("S-a", "G1"), on("S-a", "G2"), on("S-b", "G1")];
        assert!(cards[0]["key"] != cards[1]["key"] && cards[0]["key"] != cards[2]["key"]);
        assert!(cards.iter().all(|card| card["peerKey"] == "same"));
        let none = with_own_key(
            &("S-a".into(), "P1".into(), "G1".into()),
            json!({"card": null}),
        );
        assert!(none["card"].is_null());
    }
}
