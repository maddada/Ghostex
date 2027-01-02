//! Follows every message a Native chat accepted until the agent's transcript shows it.
//!
//! CDXC:SessionChat 2026-12-26 WHY:
//! GitHub #2286: "accepted" from a Native host means the agent process was handed the message, and a
//! message handed over while it worked can still be lost with that process (a stop it did not
//! answer, a crash, a computer that slept). The Terminal watchdog (session_chat_watchdog) checks its
//! sends against the screen and skips Native, so such a message stood under "Thinking" for good. A
//! message an idle agent has not recorded gets the ordinary Not sent row with Retry. It must never be
//! said of a message the agent still has, because Retry would send it twice:
//! - The host is asked first: while it works, waits for an answer or still holds unrecorded
//!   messages (`unrecordedMessages`, acp/driver_claude/unrecorded.rs, acp/driver_opencode/
//!   accepted.rs) nothing is decided.
//! - The transcript is read once more right before the row is made, and the row keeps the time the
//!   message was sent, so Retry's own transcript check (`retire_instead_of_retry`) looks that far back.
//! - The list is kept in the `metadata` table: a gxserver restart forgets none.
//! Claude Code and OpenCode only: for the other Native agents nobody has measured how soon, or in what
//! words, a transcript records a message. The chat's own rule covers them (gx-chat-core
//! session/unrecorded.rs).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::coordinators::ThreadTranscriptPath;
use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::session_chat_send::SessionChatSendTarget;
use crate::storage::open_gxserver_database;

const LOOK_EVERY: Duration = Duration::from_secs(3);
/// How long the agent must be idle, with the message in no transcript, before it counts as lost.
/// Longer than the hosts take to give one up (8 s).
const LOST_AFTER_IDLE: Duration = Duration::from_secs(20);
/// The same where less is known: no transcript to read yet, or a running session whose host does
/// not answer (it reconnects within seconds after a gxserver restart, and a dead one is started
/// again within half a minute).
const LOST_AFTER_IDLE_UNSURE: Duration = Duration::from_secs(90);
const METADATA_KEY: &str = "nativeSendsUnrecorded";
const MAX_WATCHED: usize = 200;

pub(crate) const NOT_RECORDED: &str = "The agent stopped before it got to this message.";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WatchedSend {
    id: String,
    project_id: String,
    session_id: String,
    text: String,
    /// The text as the agent was given it, without Ghostex's notes, when that differs.
    delivered: Option<String>,
    image_paths: Vec<String>,
    sent_at_ms: i64,
    #[serde(default)]
    pause_on_recovery: bool,
}

#[derive(Default)]
struct Followed {
    /// Since when the agent has been as it is now, [`Agent::Busy`] left out.
    idle_since: Option<(Agent, Instant)>,
    transcript: ThreadTranscriptPath,
}

impl Followed {
    /// How long the agent has been `agent` without a break.
    ///
    /// CDXC:SessionChat 2026-12-30 WHY: The self-heal puts a chat whose host died to sleep before it
    /// starts it again. The time it had been silent counted for the sleep too, so what the host held
    /// was called Not sent a moment before it was brought back.
    fn idle_for(&mut self, agent: Agent) -> Duration {
        match self.idle_since {
            Some((was, since)) if was == agent => since.elapsed(),
            _ => {
                self.idle_since = Some((agent, Instant::now()));
                Duration::ZERO
            }
        }
    }
}

fn watched() -> &'static Mutex<Vec<WatchedSend>> {
    static WATCHED: OnceLock<Mutex<Vec<WatchedSend>>> = OnceLock::new();
    WATCHED.get_or_init(Default::default)
}

fn is_followed_agent(agent: Option<&str>) -> bool {
    matches!(agent, Some("claude" | "openclaude" | "opencode"))
}

/// A Native host took a message: logs it, and follows it when its loss can be told. `text` is the
/// message as written, `delivered` with its pills written out, `handed_over` what the host was
/// given: Ghostex's notes included, a skill pill turned into its `/name`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn accepted(
    state: &AppState,
    target: &SessionChatSendTarget,
    agent: Option<&str>,
    text: &str,
    delivered: &str,
    handed_over: &str,
    image_paths: &[String],
    sent_at_ms: i64,
    interrupt: bool,
    answer: &Value,
) {
    crate::session_chat_send_diagnostics::record_send_recovery(
        state,
        "sessionChatNativeSendAccepted",
        &target.project_id,
        &target.session_id,
        &accepted_words(interrupt, answer),
        &[],
    );
    // Commands the agent runs itself leave no row to look for.
    let runs_itself = [text, delivered, handed_over]
        .iter()
        .any(|text| text.trim_start().starts_with(['/', '!']))
        || answer.get("compacted").is_some()
        || answer.get("compacting").is_some();
    if runs_itself || !is_followed_agent(agent) {
        return;
    }
    let send = WatchedSend {
        id: uuid::Uuid::new_v4().to_string(),
        project_id: target.project_id.clone(),
        session_id: target.session_id.clone(),
        text: text.to_string(),
        delivered: (delivered != text).then(|| delivered.to_string()),
        image_paths: image_paths.to_vec(),
        sent_at_ms,
        pause_on_recovery: false,
    };
    change(state, |sends| {
        sends.push(send);
        if sends.len() > MAX_WATCHED {
            sends.remove(0);
        }
    });
}

/// The activity flag can be cleared by a new turn or wake before the old host's messages are settled.
/// Remember Stop only on the messages already handed over, including across a server restart.
pub(crate) fn pause_held(state: &AppState, project_id: &str, session_id: &str) {
    if !holds(project_id, session_id) {
        return;
    }
    change(state, |sends| {
        for send in sends {
            if send.project_id == project_id && send.session_id == session_id {
                send.pause_on_recovery = true;
            }
        }
    });
}

fn accepted_words(interrupt: bool, answer: &Value) -> String {
    let is = |key: &str| answer.get(key).and_then(Value::as_bool) == Some(true);
    let mut words = if is("midTurn") {
        "The agent took the message into its running turn.".to_string()
    } else if is("interruptedTurn") {
        "The message interrupted the running turn.".to_string()
    } else if interrupt {
        "The message was sent with Interrupt; no turn was reported as running.".to_string()
    } else {
        "The message started a turn.".to_string()
    };
    if is("restartedAgent") {
        words.push_str(" The agent did not stop in time and was restarted.");
    }
    if let Some(count) = answer
        .get("sentAgain")
        .and_then(Value::as_u64)
        .filter(|count| *count > 0)
    {
        words.push_str(&format!(
            " {count} earlier message(s) it had not recorded were sent again."
        ));
    }
    words
}

fn change(state: &AppState, edit: impl FnOnce(&mut Vec<WatchedSend>)) {
    let Ok(mut sends) = watched().lock() else {
        return;
    };
    edit(&mut sends);
    if let Ok(db) = open_gxserver_database(&state.paths) {
        let _ = store(&db, &sends);
    }
}

fn store(db: &Connection, sends: &[WatchedSend]) -> rusqlite::Result<usize> {
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        rusqlite::params![
            METADATA_KEY,
            serde_json::to_string(sends).unwrap_or_else(|_| "[]".to_string()),
            crate::domain::now_iso(),
        ],
    )
}

fn stored(db: &Connection) -> Vec<WatchedSend> {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [METADATA_KEY],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|text| serde_json::from_str(&text).ok())
    .unwrap_or_default()
}

pub(crate) fn spawn(state: Arc<AppState>, mut shutdown: tokio::sync::broadcast::Receiver<()>) {
    tokio::spawn(async move {
        if let Ok(db) = open_gxserver_database(&state.paths) {
            let kept = stored(&db);
            if let Ok(mut sends) = watched().lock() {
                sends.splice(0..0, kept);
            }
        }
        let mut followed: HashMap<String, Followed> = HashMap::new();
        loop {
            tokio::select! {
                _ = shutdown.recv() => return,
                _ = tokio::time::sleep(LOOK_EVERY) => {}
            }
            let sends = watched()
                .lock()
                .map(|sends| sends.clone())
                .unwrap_or_default();
            followed.retain(|id, _| sends.iter().any(|send| send.id == *id));
            let look_state = state.clone();
            let mut looked = std::mem::take(&mut followed);
            followed = tokio::task::spawn_blocking(move || {
                look(&look_state, sends, &mut looked);
                looked
            })
            .await
            .unwrap_or_default();
        }
    });
}

/// What the agent is doing about the messages it was given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Agent {
    /// It works, waits for the user, or its host still holds messages it follows itself.
    Busy,
    Idle,
    /// The session says it runs, but its host does not answer, or its terminal is gone and nobody
    /// put it to sleep: the self-heal is about to start it again.
    Silent,
}

fn agent_now(session: &Value, project_id: &str, session_id: &str) -> Agent {
    if crate::presentation::effective_lifecycle_state(session) != "running" {
        return if session["lifecycleState"] == "running" {
            Agent::Silent
        } else {
            Agent::Idle
        };
    }
    match crate::acp::channel::channel_state(project_id, session_id) {
        Some(host) => host_now(&host),
        None => Agent::Silent,
    }
}

fn host_now(host: &Value) -> Agent {
    let holds = host.get("unrecordedMessages").and_then(Value::as_u64) > Some(0);
    let asks = host
        .get("pendingPermission")
        .is_some_and(|request| !request.is_null());
    if holds || asks || host.get("working").and_then(Value::as_bool) != Some(false) {
        Agent::Busy
    } else {
        Agent::Idle
    }
}

/// Whether a message counts as lost. `recorded` is what the transcript says, `None` without one.
fn is_lost(recorded: Option<bool>, agent: Agent, idle_for: Duration) -> bool {
    let after = if recorded.is_none() || agent == Agent::Silent {
        LOST_AFTER_IDLE_UNSURE
    } else {
        LOST_AFTER_IDLE
    };
    recorded != Some(true) && agent != Agent::Busy && idle_for >= after
}

fn recorded(
    session: &Value,
    send: &WatchedSend,
    transcript: &mut ThreadTranscriptPath,
) -> Option<bool> {
    if send.text.trim().is_empty() {
        return crate::coordinators::transcript_records_images_only_message(
            session,
            send.sent_at_ms,
            transcript,
        );
    }
    let mut answer = None;
    for text in [Some(&send.text), send.delivered.as_ref()]
        .into_iter()
        .flatten()
    {
        let needles = crate::coordinators::delivery_needles(text);
        let found = crate::coordinators::transcript_records_message(
            session,
            &needles,
            send.sent_at_ms,
            transcript,
        );
        if found == Some(true) {
            return found;
        }
        answer = answer.or(found);
    }
    answer
}

/// BLOCKING. One look at every followed message.
fn look(state: &AppState, sends: Vec<WatchedSend>, followed: &mut HashMap<String, Followed>) {
    if sends.is_empty() {
        return;
    }
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let mut agents: HashMap<(String, String), Agent> = HashMap::new();
    let mut paused: HashMap<(String, String), Vec<WatchedSend>> = HashMap::new();
    for send in sends {
        let session = match repository.get_session(&send.project_id, &send.session_id) {
            Ok(Some(session)) => session,
            Ok(None) => {
                change(state, |sends| sends.retain(|kept| kept.id != send.id));
                continue;
            }
            Err(_) => continue,
        };
        let follow = followed.entry(send.id.clone()).or_default();
        let found = recorded(&session, &send, &mut follow.transcript);
        if found == Some(true) {
            change(state, |sends| sends.retain(|kept| kept.id != send.id));
            continue;
        }
        let agent = *agents
            .entry((send.project_id.clone(), send.session_id.clone()))
            .or_insert_with(|| agent_now(&session, &send.project_id, &send.session_id));
        if agent == Agent::Busy {
            follow.idle_since = None;
            continue;
        }
        let idle_for = follow.idle_for(agent);
        if !is_lost(found, agent, idle_for)
            || recorded(&session, &send, &mut Default::default()) == Some(true)
        {
            continue;
        }
        if send.pause_on_recovery || user_stopped(&session) {
            paused
                .entry((send.project_id.clone(), send.session_id.clone()))
                .or_default()
                .push(send);
            continue;
        }
        let _one = deciding();
        let still = watched().lock().is_ok_and(|sends| {
            sends
                .iter()
                .any(|kept| kept.id == send.id && !kept.pause_on_recovery)
        });
        if !still {
            // Put back into the queue meanwhile.
            continue;
        }
        change(state, |sends| sends.retain(|kept| kept.id != send.id));
        not_sent(state, &session, &send);
    }
    // A host that restarted just its child can give up the messages without another chat wake.
    for ((project, session), sends) in paused {
        let _one = deciding();
        let restore = sends.iter().map(|send| (send, true)).collect::<Vec<_>>();
        let result = restore_queue(state, &db, &sends, &restore);
        drop(_one);
        if result.is_ok() {
            crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                state, &project, &session,
            );
        }
    }
}

/// Held while it is decided what becomes of a lost message: the look above and [`put_back`] would
/// both bring it back.
fn deciding() -> std::sync::MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|error| error.into_inner())
}

/// What the transcript of a stopped agent says about a message.
pub(crate) enum Written {
    Yes,
    No,
    /// It is there and can't be read, or not far enough back.
    Unknown,
}

/// BLOCKING. [`Written`] for a message of any agent: `text` as it was written, `delivered` as the
/// agent got it.
pub(crate) fn written_down(
    session: &Value,
    text: &str,
    delivered: &str,
    images: &[String],
    sent_at_ms: i64,
) -> Written {
    let send = WatchedSend {
        id: String::new(),
        project_id: String::new(),
        session_id: String::new(),
        text: text.to_string(),
        delivered: (delivered != text).then(|| delivered.to_string()),
        image_paths: images.to_vec(),
        sent_at_ms,
        pause_on_recovery: false,
    };
    written(session, &send)
}

fn written(session: &Value, send: &WatchedSend) -> Written {
    for again in [true, false] {
        let mut transcript = ThreadTranscriptPath::default();
        match recorded(session, send, &mut transcript) {
            Some(true) => return Written::Yes,
            Some(false) if transcript.ended_early() => return Written::Unknown,
            Some(false) => return Written::No,
            None if !transcript.file().is_some_and(|file| file.is_file()) => return Written::No,
            None if again => std::thread::sleep(Duration::from_secs(1)),
            None => {}
        }
    }
    Written::Unknown
}

/// BLOCKING. Puts what the stopped agent of the chat `session` was given and never recorded back
/// into the queue, in front, for a chat that moves: a Not sent row would come when the chat here is
/// closed. `paused` for one whose turn the user stopped, `had` names the words that need no
/// second one. One that nobody can tell about is paused too: the user decides. Asks `stopped` only
/// when there is such a message, and answers whether that holds.
pub(crate) fn put_back(
    state: &AppState,
    db: &Connection,
    session: &Value,
    paused: bool,
    had: impl Fn(&str) -> bool,
    stopped: impl FnOnce() -> bool,
) -> Result<bool, crate::domain::DomainStateError> {
    let of = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let (project_id, session_id) = (of("projectId"), of("sessionId"));
    let _one = deciding();
    let sends: Vec<WatchedSend> = watched()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .filter(|send| send.project_id == project_id && send.session_id == session_id)
        .cloned()
        .collect();
    if sends.is_empty() {
        return Ok(true);
    }
    if !stopped() {
        return Ok(false);
    }
    let mut restore = Vec::new();
    for send in &sends {
        if had(&send.text) {
            continue;
        }
        match written(session, send) {
            Written::Yes => continue,
            Written::No => restore.push((send, paused)),
            Written::Unknown => restore.push((send, true)),
        }
    }
    restore_queue(state, db, &sends, &restore)?;
    Ok(true)
}

/// Commit the handoff from the watch list to the queue in one transaction. The scheduler must
/// never be able to claim a recovered row between its insertion and its pause.
fn restore_queue(
    state: &AppState,
    db: &Connection,
    sends: &[WatchedSend],
    restore: &[(&WatchedSend, bool)],
) -> Result<(), crate::domain::DomainStateError> {
    use crate::session_chat_queue as queue;
    let Some(first_send) = sends.first() else {
        return Ok(());
    };
    let mut watched = watched().lock().unwrap_or_else(|error| error.into_inner());
    let mut kept = watched.clone();
    kept.retain(|kept| !sends.iter().any(|send| send.id == kept.id));
    queue::with_write_tx(db, |db| {
        let (project, session) = (&first_send.project_id, &first_send.session_id);
        let mut waiting = queue::read_snapshot(db, project, session)?.queue;
        let mut first = Vec::new();
        for &(send, paused) in restore {
            let Some(current) = watched.iter().find(|kept| kept.id == send.id) else {
                continue;
            };
            let pause = paused || current.pause_on_recovery;
            // Match each existing row at most once, even for repeated identical messages.
            if let Some(index) = waiting.iter().position(|row| {
                row.text == send.text && row.image_paths.len() == send.image_paths.len()
            }) {
                let row = waiting.remove(index);
                if pause && row.state == queue::SESSION_CHAT_QUEUE_STATE_SENDING {
                    // Its receipt can still retire the row. Keep watching until that settles.
                    let mut pending = current.clone();
                    pending.pause_on_recovery = true;
                    kept.push(pending);
                } else if pause
                    && row.state == queue::SESSION_CHAT_QUEUE_STATE_QUEUED
                    && !row.paused
                {
                    queue::set_prompt_paused(db, project, session, &row.id, true)?;
                }
                continue;
            }
            let (text, images) = with_what_is_left(&send.text, &send.image_paths);
            let put = queue::append_prompt(
                Some(&state.paths),
                db,
                project,
                session,
                &text,
                false,
                &images,
                None,
                None,
            )?;
            if pause {
                queue::set_prompt_paused(db, project, session, &put.id, true)?;
            }
            first.push(put.id);
        }
        if !first.is_empty() {
            queue::reorder_queue(db, project, session, &first)?;
        }
        store(db, &kept).map_err(crate::domain::sql_error)?;
        Ok(())
    })?;
    *watched = kept;
    Ok(())
}

/// BLOCKING. The one door to [`host_died`] for every way a chat is started again: both callers of the
/// lifecycle endpoints that can wake a chat ask here first (`dispatch_zmx_lifecycle_http_blocking`,
/// `accounts::endpoint::cycle`).
///
/// CDXC:SessionChat 2026-12-30 WHY: It was called where the queue and the self-heal wake a chat. The
/// queue's sender also restarts one itself (send_heal.rs, a sleep and a wake): when that came first,
/// the new host was up before anybody looked, and the held messages ended as Not sent after all.
pub(crate) fn before_start(state: &AppState, endpoint_path: &str, params: &Map<String, Value>) {
    let is = |key: &str| params.get(key) == Some(&Value::Bool(true));
    let starts = matches!(
        endpoint_path,
        "/api/wakeSession" | "/api/startSessionProvider"
    );
    if !starts || is("asleep") {
        return;
    }
    let Ok(chat) = crate::zmx::read_lifecycle_params(params) else {
        return;
    };
    if !holds(&chat.project_id, &chat.session_id) {
        return;
    }
    let session = open_gxserver_database(&state.paths).ok().and_then(|db| {
        DomainRepository::new(&db, state.metadata.server_id.as_str())
            .get_session(&chat.project_id, &chat.session_id)
            .ok()
            .flatten()
    });
    // A chat closed by now is not started again, so what it holds stays as it is.
    let stays_closed =
        |session: &Value| is("unlessClosed") && session["lifecycleState"] == "stopped";
    if let Some(session) = session.filter(|session| !stays_closed(session)) {
        host_died(state, &session);
    }
}

fn holds(project_id: &str, session_id: &str) -> bool {
    watched().lock().is_ok_and(|sends| {
        (sends.iter()).any(|send| send.project_id == project_id && send.session_id == session_id)
    })
}

/// BLOCKING. Before the agent of the chat `session` is started again: what its host took along when
/// it died goes back into the queue, in front, and out by itself once the agent runs. A message
/// waits in the host for as long as the agent works or compacts.
///
/// CDXC:SessionChat 2026-12-30 DECISION:
/// User, after sending while a chat compacted: "whatever I sent, I have to send it again. It didn't send, which sucks."
/// A host killed in the middle of a compaction left every message it held as Not sent, behind the
/// ones that waited in the queue. Only with proof that the host is gone and its agent with it (one
/// that outlives it for a moment can still write a message down, which would then go out twice), and
/// only what the transcript lacks; after a Stop the messages wait for the user, as in a chat that
/// moves.
pub(crate) fn host_died(state: &AppState, session: &Value) {
    let of = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let (project_id, session_id) = (of("projectId"), of("sessionId"));
    if !holds(project_id, session_id) {
        return;
    }
    let Ok(zmx_name) = crate::zmx::provider_zmx_session_name(session) else {
        return;
    };
    // A sleep stops the old host in the background.
    crate::zmx::provider::wait_for_pending_teardown(&zmx_name);
    let back = bring_back(state, session, || {
        crate::acp::channel::live(project_id, session_id, "send").is_none()
            && crate::acp::host_lock::is_host_lock_held(&state.paths, &zmx_name).is_none()
            && (!crate::acp::session_is_acp(session)
                || crate::acp::ensure_dead_host_child_stopped(&state.paths, project_id, session_id)
                    .is_ok())
    });
    if back {
        crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
            state, project_id, session_id,
        );
    }
}

fn user_stopped(session: &Value) -> bool {
    session.pointer("/runtimeSettings/agentActivity/userInterrupted") == Some(&Value::Bool(true))
}

/// Answers whether the messages are decided: back in the queue, or in the transcript after all.
fn bring_back(state: &AppState, session: &Value, gone: impl FnOnce() -> bool) -> bool {
    let put = open_gxserver_database(&state.paths)
        .map_err(|error| error.to_string())
        .and_then(|db| {
            put_back(state, &db, session, user_stopped(session), |_| false, gone)
                .map_err(|error| error.message)
        });
    put.unwrap_or_else(|error| {
        eprintln!("[session-chat] messages of a dead host stay followed: {error}");
        false
    })
}

/// The message with the pictures that are still on the disk, and a word about each other one: a
/// missing one would refuse the whole message.
pub(crate) fn with_what_is_left(text: &str, images: &[String]) -> (String, Vec<String>) {
    let (there, gone): (Vec<_>, Vec<_>) =
        (images.iter().cloned()).partition(|image| std::path::Path::new(image).is_file());
    let mut text = text.to_string();
    for image in gone {
        let name = std::path::Path::new(&image).file_name().unwrap_or_default();
        let name = name.to_string_lossy();
        text.push_str(&format!(
            "\n\n(Its picture {name} is gone and didn't come along.)"
        ));
    }
    (text.trim_start().to_string(), there)
}

/// Makes the Not sent row, unless the message already waits or failed in the queue.
fn not_sent(state: &AppState, session: &Value, send: &WatchedSend) {
    let queue = crate::session_chat_queue::read_session_chat_queue_snapshot(
        &state.paths,
        &send.project_id,
        &send.session_id,
    );
    if queue
        .queue
        .iter()
        .any(|row| row.text == send.text && row.image_paths.len() == send.image_paths.len())
    {
        return;
    }
    let target = SessionChatSendTarget {
        project_id: send.project_id.clone(),
        session_id: send.session_id.clone(),
        zmx_name: String::new(),
        session: session.clone(),
    };
    let made = crate::session_chat_send_wake::queue_failed_send(
        state,
        &target,
        &send.text,
        &send.image_paths,
        Some(send.sent_at_ms),
        NOT_RECORDED,
    );
    crate::session_chat_send_diagnostics::record_send_recovery(
        state,
        "sessionChatNativeSendNotRecorded",
        &send.project_id,
        &send.session_id,
        &match made {
            Ok(()) => "The agent is idle and its transcript never recorded a message it had accepted; the message is Not sent with Retry.".to_string(),
            Err(error) => format!("The agent never recorded a message it had accepted, and its Not sent row could not be made: {}", error.message),
        },
        &[],
    );
}

#[cfg(test)]
#[path = "session_chat_native_watch_tests.rs"]
mod tests;
