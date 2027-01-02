//! The supervisor for threads on another computer: every three seconds it reads those computers'
//! sessions over the connection the desktop app keeps to them, and tells each coordinator here when
//! its thread there finished a turn, started waiting on an answer, or was closed, with the same
//! reports a thread on this computer sends.
//!
//! CDXC:RemoteMachines 2026-11-03 WHY:
//! The other computer's gxserver cannot reach this one on its own (the desktop app's tunnel only goes out) and may predate threads on another computer, so this side watches: it reads the other computer's presentation snapshot, which every gxserver serves, and that computer's chat for the final message or the question. Nothing is installed or changed there, and a report is marked delivered only after the coordinator took it, as for local threads.
//! SEE-ALSO: server/src/coordinators/remote_threads.rs (the link and bookkeeping), server/src/server/coordinator_runtime/ (the same supervisor for local threads), server/src/connected_computers/ (how the other computer is reached).

use super::*;
use std::collections::BTreeMap;

use crate::connected_computers::ConnectedComputer;
use crate::coordinators::{
    agent_message, list_remote_threads, prompt_summary, record_remote_thread_progress,
    record_remote_thread_report, remote_chat_last_row, remote_chat_reading,
    remote_screen_fingerprint, remote_undelivered_messages, report_body,
    set_remote_thread_resolved, MessageSender, RemoteAgentChange, RemoteStallDue, RemoteStallWatch,
    RemoteThreadKey, RemoteThreadRecord, RemoteUndelivered, StallNudge, ThreadReport,
    REMOTE_STALL_CHAT_ROWS, REMOTE_UNDELIVERED_CHECK_EVERY_MS,
};
use crate::session_chat_interactive::SessionChatInteractivePrompt;

const TICK: Duration = Duration::from_secs(3);
/// How often a card shown here is read again on its thread's computer.
const CARD_TICK: Duration = Duration::from_secs(1);
/// As for local threads: hooks dip between tool calls, so a turn counts as finished only after
/// the thread stayed out of work this long.
const FINISH_STABILITY_MS: i64 = 4_000;
/// How many of a thread's last rows a report is read from.
const REPORTED_CHAT_ROWS: u64 = 30;
const REMOTE_READ_TIMEOUT: Duration = Duration::from_secs(15);
/// The longest message id a report's send id carries as it is; a longer one is hashed.
const MESSAGE_ID_IN_SEND_ID_MAX: usize = 64;
/// Force a full peer snapshot re-read after this long while any cached remote session is still
/// `"working"`, so wall-clock title-spinner expiry on the peer cannot stay cached indefinitely.
const WORKING_SNAPSHOT_CACHE_MAX_AGE_MS: i64 = 10_000;
/// Bounded safety max-age for all cached peer snapshots (including idle ones), so wall-clock
/// transitions such as `snoozedUntil` expiry or external DB edits on the peer can never remain
/// stale indefinitely.
const IDLE_SNAPSHOT_CACHE_MAX_AGE_MS: i64 = 60_000;

/// What one pass saw of a thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RemoteObservation {
    Working,
    /// A question or approval waits on its chat.
    Waiting,
    /// Out of work (idle or done with its turn).
    Idle,
    Sleeping,
    /// Its session was closed or is gone.
    Closed,
}

impl RemoteObservation {
    fn as_state(&self, observed_working: bool) -> &'static str {
        match self {
            RemoteObservation::Working => "working",
            RemoteObservation::Waiting => "waiting",
            RemoteObservation::Idle if observed_working => "working",
            RemoteObservation::Idle => "finished",
            RemoteObservation::Sleeping => "sleeping",
            RemoteObservation::Closed => "closed",
        }
    }
}

/// Classifies a thread from its row in the other computer's presentation snapshot.
pub(super) fn observe_remote_session(session: Option<&Value>) -> RemoteObservation {
    let Some(session) = session else {
        return RemoteObservation::Closed;
    };
    match session
        .get("lifecycleState")
        .and_then(Value::as_str)
        .unwrap_or("running")
    {
        "running" => {}
        "sleeping" => return RemoteObservation::Sleeping,
        _ => return RemoteObservation::Closed,
    }
    if remote_wait_kind(session) == Some("approval") || remote_has_card(session) {
        return RemoteObservation::Waiting;
    }
    // CDXC:Coordinators 2026-11-29 WHY: an open page or form from an earlier reply
    // (`pendingQuestionCount`, which the other computer counts because it does not know the session
    // is a thread) made a working thread read "waiting", so its turns were never reported and its
    // row asked the user to open the thread. A working thread is working; an idle one with an open
    // page or form waits, and its report carries that reply with the page moved here
    // (visual_pages/forward.rs).
    if session.get("activity").and_then(Value::as_str) == Some("working") {
        return RemoteObservation::Working;
    }
    if session
        .get("pendingQuestionCount")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        > 0
    {
        RemoteObservation::Waiting
    } else {
        RemoteObservation::Idle
    }
}

/// A question card waits on its chat (an ask-user tool call).
fn remote_has_card(session: &Value) -> bool {
    ghostex_gx_protocol::session_has_question(
        0,
        session.get("awaitingAnswer").and_then(Value::as_bool) == Some(true),
    )
}

/// What a running thread there waits on: `"approval"` (only its own chat can answer it) or
/// `"question"` (a question card, or an open page or form, which its coordinator answers).
fn remote_wait_kind(session: &Value) -> Option<&'static str> {
    if session.get("awaitingApproval").and_then(Value::as_bool) == Some(true) {
        return Some("approval");
    }
    let open = session
        .get("pendingQuestionCount")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        > 0;
    (remote_has_card(session) || open).then_some("question")
}

/// The agent of a row in the other computer's presentation snapshot.
fn remote_session_agent(session: &Value) -> Option<&str> {
    session
        .get("agentId")
        .or_else(|| session.get("agentName"))
        .and_then(Value::as_str)
}

/// Whether an OpenCode thread on another computer is still running its turn by OpenCode's own
/// record: the chat's `lifecycle`, which that computer's gxserver reads from OpenCode's service.
///
/// CDXC:RemoteMachines 2026-11-10 WHY:
/// GitHub #538: a computer on Ghostex 11.2.1 reads OpenCode's working only from its TUI plugin, which reports nothing while the TUI shows another page, so its row said idle and the coordinator here listed the thread as Finished for the 15 minutes it went on working. That computer's own fix (opencode_turn_activity.rs, which reports working from the service) needs it updated; until then this side checks the service's record through the chat before it reports such a thread finished. The check runs only on the pass that would report it, and an unreadable chat leaves the report as it was.
///
/// CDXC:Coordinators 2026-12-24 WHY:
/// Every agent's transcript is asked now, as the local supervisor asks it (`read_turn` in coordinator_runtime/turn_reading.rs): a Claude thread whose status left "working" in the middle of a long command was reported as finished. A turn that was cut off never ends in its transcript, so for the others this holds a report back for one idle round only.
fn remote_turn_running(computer: &ConnectedComputer, thread: &RemoteThreadRecord) -> bool {
    remote_rpc(
        computer,
        "/api/readSessionChat",
        json!({
            "projectId": thread.project_id,
            "sessionId": thread.session_id,
            "limit": 1,
            "omitPictures": true,
        }),
    )
    .is_some_and(|chat| chat.pointer("/lifecycle/state").and_then(Value::as_str) == Some("working"))
}

/// The id and text of the last assistant message in a `readSessionChat` answer.
pub(super) fn last_assistant_message(chat: &Value) -> Option<(Option<String>, String)> {
    chat.get("messages")
        .and_then(Value::as_array)?
        .iter()
        .rev()
        .filter(|message| message.get("role").and_then(Value::as_str) == Some("assistant"))
        .filter(|message| message.get("queued").and_then(Value::as_bool) != Some(true))
        .find_map(|message| {
            let text = message
                .get("blocks")
                .and_then(Value::as_array)?
                .iter()
                .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
            (!text.is_empty()).then(|| {
                (
                    message
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    text,
                )
            })
        })
}

/// What a computer that watches the thread `key` of this one from elsewhere sees of it: read with
/// the same calls, so its marks can be compared with what that computer reads itself
/// (coordinator_move/workers.rs).
pub(crate) async fn shown_elsewhere(
    state: &Arc<AppState>,
    key: &(String, String),
) -> crate::coordinator_move::Shown {
    let ids = json!({ "projectId": key.0, "sessionId": key.1 });
    let snapshot = internal_rpc(
        state,
        "/api/readPresentationSnapshot",
        json!({ "onlySessions": [ids], "sessionsOnly": true }),
    )
    .await
    .unwrap_or_default();
    let session = snapshot
        .pointer("/snapshot/sessions/0")
        .cloned()
        .unwrap_or_default();
    let chat = internal_rpc(
        state,
        "/api/readSessionChat",
        json!({ "projectId": key.0, "sessionId": key.1, "limit": REPORTED_CHAT_ROWS }),
    )
    .await
    .unwrap_or_default();
    crate::coordinator_move::Shown {
        title: session["title"].as_str().unwrap_or_default().to_string(),
        reply: last_assistant_message(&chat),
        activity_ms: activity_marker_ms(&session),
    }
}

/// Whether nothing but a compaction followed the chat's last reply: no turn ran, whatever its row
/// showed meanwhile (CDXC:Coordinators 2026-12-23 in notification_feed/body.rs).
fn only_compacted_since_reply(chat: &Value) -> bool {
    use ghostex_gx_chat_core::transcript::noise::is_compaction_user_text;
    let Some(messages) = chat.get("messages").and_then(Value::as_array) else {
        return false;
    };
    let mut compacted = false;
    for message in messages.iter().rev() {
        if message.get("queued").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let text = message
            .get("blocks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(" ");
        match message.get("role").and_then(Value::as_str) {
            Some("system") => {}
            Some("user") if is_compaction_user_text(&text) => compacted = true,
            Some("assistant") if !text.trim().is_empty() => return compacted,
            _ => return false,
        }
    }
    false
}

/// When the row last moved: the later of its meaningful-activity and last-active times. It only
/// moves forward, so a turn that ended between two passes still shows as newer than the last
/// report.
pub(super) fn activity_marker_ms(session: &Value) -> Option<i64> {
    ["meaningfulActivityAt", "lastActiveAt"]
        .iter()
        .filter_map(|key| session.get(*key).and_then(Value::as_str))
        .filter_map(iso_ms)
        .max()
}

fn iso_ms(value: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value.trim())
        .ok()
        .map(|time| time.timestamp_millis())
}

/// The question a `readSessionChat` answer shows, with the key it is reported once by.
pub(super) fn waiting_prompt(chat: &Value) -> Option<(String, String)> {
    let prompt = chat.get("prompt").filter(|prompt| !prompt.is_null())?;
    let summary = serde_json::from_value::<SessionChatInteractivePrompt>(prompt.clone())
        .map(|prompt| prompt_summary(&prompt))
        .unwrap_or_else(|_| "It is waiting on an answer in its chat.".to_string());
    Some((
        format!("prompt:{}", short_hash(&prompt.to_string())),
        summary,
    ))
}

/// What a waiting thread there really asks, with the key it is reported once by, when no card of
/// its chat says it: `None` when nothing names a question or an approval, so nothing is reported.
///
/// CDXC:Coordinators 2026-12-24 WHY:
/// "It asked a question in its chat." was the wording for everything without a card, so threads that asked nothing were reported as waiting for an answer: two finished ones with an old open page while their computer's link came back after a restart (the chat could not be read), and one in the middle of a ten-minute command whose status had left "working" (a Native chat, whose every question is a card). An unreadable chat now says nothing: the next pass reads it again, and the key of the report already made stays.
/// `chat_read` says the thread's chat was read; `read` is its computer's own reading of its wait.
pub(super) fn wait_without_prompt(
    session: Option<&Value>,
    chat_read: bool,
    read: Option<&Value>,
) -> Option<(String, String)> {
    // An open page or form is reported as the reply that holds it, and a question card in the
    // card's own words, so both need the chat.
    if !chat_read && session.is_some_and(|session| remote_wait_kind(session) == Some("question")) {
        return None;
    }
    let summary = read
        .and_then(|read| read["wait"]["summary"].as_str())
        .map(str::trim)
        .filter(|summary| !summary.is_empty())
        .map(str::to_string);
    if let Some(card) = read.and_then(|read| read["card"]["key"].as_str()) {
        return Some((
            format!("relay:{card}"),
            summary.unwrap_or_else(|| "It asked a question in its chat.".to_string()),
        ));
    }
    let key = read
        .and_then(|read| read["failedSince"].as_str())
        .map_or_else(
            || "remote-question".to_string(),
            |since| format!("failed:{since}"),
        );
    if session.is_some_and(|session| remote_wait_kind(session) == Some("approval")) {
        return Some((
            key,
            summary
                .unwrap_or_else(|| "It is waiting for an approval on its own screen.".to_string()),
        ));
    }
    if session.is_some_and(|session| remote_wait_kind(session) == Some("question")) {
        return Some((key, "It asked a question in its chat.".to_string()));
    }
    // A wait only its computer can name: a usage limit, a sign-in, a secret, an agent that
    // exited, or a terminal prompt.
    (read.is_some_and(|read| read["state"] == "waiting") && !native_asks_nothing(session, read))
        .then_some(summary)
        .flatten()
        .map(|summary| (key, summary))
}

/// A Native chat its computer calls waiting although no question, approval or notice of it is
/// open: only its status left "working". Computers from before 2026-12-24 say so.
fn native_asks_nothing(session: Option<&Value>, read: Option<&Value>) -> bool {
    session.is_some_and(|session| {
        session.get("nonCliMode").and_then(Value::as_bool) == Some(true)
            && remote_wait_kind(session).is_none()
    }) && read.is_some_and(|read| {
        read["card"].is_null()
            && matches!(
                read["wait"]["kind"].as_str(),
                None | Some("approval" | "question")
            )
    })
}

/// A reply's id as a send id carries it.
///
/// CDXC:RemoteMachines 2026-12-26 WHY:
/// A Codex reply is named by its transcript's whole path, so the report's send id passed the 128 characters a send takes (session_chat_send_requests.rs): it was refused each time, the coordinator never heard that the thread finished, and the wait after each refusal held up its other threads' reports too.
fn short_message_id(id: &str) -> String {
    if id.len() <= MESSAGE_ID_IN_SEND_ID_MAX {
        id.to_string()
    } else {
        short_hash(id)
    }
}

/// The first 16 hex characters of the text's SHA-256.
fn short_hash(text: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(text.as_bytes()))
        .chars()
        .take(16)
        .collect()
}

/// The thread's reply with each Live page it shows (pasted OR published with `ghostex show`
/// without pasting the block, Q676) published here as its coordinator's page (read from its
/// computer by page id), and the note the report adds about them (visual_pages/forward.rs).
async fn forward_remote_pages(
    state: &Arc<AppState>,
    report: &PendingRemoteReport,
    text: String,
) -> (String, Option<String>) {
    let remote_published_ids: Vec<String> = report
        .session
        .as_ref()
        .and_then(|session| session.pointer("/runtimeSettings/sessionChatPublishedPages"))
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if !crate::visual_pages::has_page_blocks(&text) && remote_published_ids.is_empty() {
        return (text, None);
    }
    let (forward_state, computer) = (state.clone(), report.computer.clone());
    let (project_id, session_id) = report.thread.coordinator_key();
    let coordinator_ref = crate::ids::create_global_session_ref(
        state.metadata.server_id.as_str(),
        &project_id,
        &session_id,
    );
    let thread_key = format!(
        "{}:{}:{}",
        report.thread.server_id, report.thread.project_id, report.thread.session_id
    );
    let original = text.clone();
    tokio::task::spawn_blocking(move || {
        let extra_ids: Vec<String> = if remote_published_ids.is_empty() {
            Vec::new()
        } else {
            let already = crate::storage::open_gxserver_database(&forward_state.paths)
                .ok()
                .map(|db| crate::visual_pages::read_forwarded_thread_pages(&db, &thread_key))
                .unwrap_or_default();
            remote_published_ids
                .into_iter()
                .filter(|id| !already.contains(&id.to_ascii_lowercase()))
                .collect()
        };
        if !crate::visual_pages::has_page_blocks(&original) && extra_ids.is_empty() {
            return (original, None);
        }
        let (forwarded, handled) = crate::visual_pages::forward_unpasted_thread_pages(
            &forward_state,
            &coordinator_ref,
            &original,
            &extra_ids,
            |id| {
                remote_rpc(
                    &computer,
                    crate::visual_pages::READ_VISUAL_PAGE_ENDPOINT,
                    json!({ "pageId": id }),
                )
                .and_then(|answer| crate::visual_pages::ForwardPage::from_answer(&answer))
                .map(|page| {
                    page.with_videos(|params| {
                        remote_rpc(
                            &computer,
                            crate::visual_pages::READ_VISUAL_PAGE_ENDPOINT,
                            params,
                        )
                    })
                })
            },
            |id| {
                remote_rpc(
                    &computer,
                    crate::visual_pages::READ_VISUAL_PAGE_ENDPOINT,
                    json!({ "pageId": id }),
                )
                .and_then(|answer| crate::visual_pages::ForwardPage::from_unpasted_answer(&answer))
                .map(|page| {
                    page.with_videos(|params| {
                        remote_rpc(
                            &computer,
                            crate::visual_pages::READ_VISUAL_PAGE_ENDPOINT,
                            params,
                        )
                    })
                })
            },
        );
        if !handled.is_empty() {
            if let Ok(db) = crate::storage::open_gxserver_database(&forward_state.paths) {
                crate::visual_pages::note_forwarded_thread_pages(&db, &thread_key, &handled);
            }
        }
        let note = crate::visual_pages::forwarded_note(&forwarded);
        (forwarded.message, note)
    })
    .await
    .unwrap_or((text, None))
}

/// Idle-cue watch for a remote thread whose last turn ended with an unfinished cue
/// (`classify_remote_idle_cue`, W181 Q1119 `remote-recovery-parity`).
#[derive(Clone, Debug)]
pub(super) struct RemoteIdleWatch {
    pub(super) since: i64,
    pub(super) cue: &'static str,
    pub(super) reported_rounds: u32,
    /// The turn it ended with was its answer to the job reminder.
    pub(super) answered: bool,
    /// A job it waits on was seen running since.
    pub(super) saw_job: bool,
}

impl RemoteIdleWatch {
    /// The round due now. As for a thread here (`WaitedJobs` in coordinators/idle_wait.rs), a job
    /// that runs holds the clock, and a reminder it answered is not repeated until a job ends.
    pub(super) fn due(&mut self, job_runs: bool, script_runs: bool, now: i64) -> Option<u32> {
        let waits = self.cue == crate::coordinators::REMOTE_WAITING_CUE;
        if job_runs || (waits && script_runs) {
            self.since = now;
            self.reported_rounds = 0;
            self.saw_job = true;
            return None;
        }
        if waits && self.answered && !self.saw_job {
            return None;
        }
        let round = self.reported_rounds.saturating_add(1);
        (now.saturating_sub(self.since) >= i64::from(round) * crate::coordinators::idle_round_ms())
            .then_some(round)
    }
}

/// Whether the newest prompt of a remote thread's chat passes `is`: its last turn answered it.
fn chat_answers(chat: &Value, is: fn(&str) -> bool) -> bool {
    newest_prompt(chat).is_some_and(is)
}

/// The newest prompt the chat took.
fn newest_prompt(chat: &Value) -> Option<&str> {
    chat.get("messages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .rev()
        .filter(|message| message["role"] == "user" && message["queued"] != true)
        .find_map(|message| {
            let blocks = message["blocks"].as_array()?;
            if blocks.iter().any(|block| block["type"] == "tool-result") {
                return None;
            }
            blocks
                .iter()
                .filter(|block| block["type"] == "text")
                .find_map(|block| {
                    block["text"]
                        .as_str()
                        .filter(|text| !text.trim().is_empty())
                })
        })
}

/// Cached response of `/api/readPresentationSnapshot` (`onlySessions` + `sessionsOnly`) for one
/// connected computer, enabling `ifRevision` gating on unchanged 3s polls.
#[derive(Clone, Debug)]
pub(super) struct CachedRemoteSnapshot {
    keys: Vec<(String, String)>,
    poll_revision: String,
    sessions: Vec<Value>,
    fetched_at_ms: i64,
}

#[derive(Default)]
pub(super) struct RemoteSupervisorMemory {
    pub(super) not_working_since: HashMap<RemoteThreadKey, i64>,
    pub(super) in_flight: HashSet<RemoteThreadKey>,
    /// Each working thread's output clock (coordinators/remote_stall.rs).
    pub(super) stalls: HashMap<RemoteThreadKey, RemoteStallWatch>,
    /// Each thread's stretch of work (coordinators/long_task.rs).
    pub(super) long_tasks: HashMap<RemoteThreadKey, crate::coordinators::LongTaskWatch>,
    /// Idle-cue watches for remote threads that stopped mid-task (parity with local `IdleWatch`).
    pub(super) remote_idles: HashMap<RemoteThreadKey, RemoteIdleWatch>,
    /// Per-coordinator backoff `(failures, retry_after_ms)` after failed remote report sends.
    pub(super) retry_after: HashMap<(String, String), (u32, i64)>,
    /// When an idle thread's queue there was last read for messages it marked Not sent
    /// (coordinators/remote_undelivered.rs).
    pub(super) queue_checked_at: HashMap<RemoteThreadKey, i64>,
    /// The queue rows already reported as not delivered. In memory only: after a restart a row is
    /// reported under the same send id, which the coordinator's send ledger types once.
    pub(super) undelivered_reported: HashSet<(RemoteThreadKey, String)>,
    /// Remote finished turns already read while their coordinator was compacting and found to be
    /// non-urgent, keyed by activity marker so we do not re-fetch their chat on every tick.
    pub(super) held_by_compaction: HashMap<RemoteThreadKey, Option<i64>>,
    /// Last `sessionsOnly` snapshot fetched from each connected computer, keyed by `server_id`,
    /// for backward-compatible `ifRevision` poll gating.
    pub(super) remote_snapshots: HashMap<String, CachedRemoteSnapshot>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum RemoteReport {
    Finished,
    Waiting,
    Closed,
    /// Working with no new output for a round, its transcript's turn still open: the first round
    /// nudges the thread.
    Stalled {
        due: RemoteStallDue,
    },
    /// Working by its hooks, but no output for a round and its transcript's turn ended: a finished
    /// turn the other computer's hooks never reported (issue #475).
    TurnEnded {
        due: RemoteStallDue,
    },
    /// Busy on one task for long with parts of it left (coordinators/long_task.rs).
    LongTask {
        due: crate::coordinators::LongTaskDue,
    },
    /// Idle after saying it was waiting or carrying on: round 1 nudges (if `auto_heal`), round 2+
    /// wakes the coordinator.
    IdleCue {
        round: u32,
        since: i64,
        cue: &'static str,
    },
    /// A worker that sits idle without a word (coordinators/worker_words.rs).
    WithoutAWord {
        overdue: crate::coordinators::Overdue,
    },
    /// One or more messages its coordinator sent that the other computer's queue marked Not sent,
    /// coalesced into a single report per thread.
    Undelivered(Vec<RemoteUndelivered>),
    /// The user gave it another agent before its last turn was reported.
    AgentChanged(RemoteAgentChange),
}

pub(super) struct PendingRemoteReport {
    pub(super) thread: RemoteThreadRecord,
    computer: ConnectedComputer,
    session: Option<Value>,
    pub(super) kind: RemoteReport,
    marker: Option<i64>,
}

/// The computers a pass is running for.
pub(super) type PolledComputers = Arc<Mutex<HashSet<String>>>;

struct ComputerPollGuard {
    in_flight: PolledComputers,
    server_id: String,
}

impl ComputerPollGuard {
    /// `None` while another one runs for that computer.
    fn admit(in_flight: &PolledComputers, server_id: &str) -> Option<Self> {
        in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(server_id.to_string())
            .then(|| Self {
                in_flight: in_flight.clone(),
                server_id: server_id.to_string(),
            })
    }
}

impl Drop for ComputerPollGuard {
    fn drop(&mut self) {
        let mut guard = self
            .in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.remove(&self.server_id);
    }
}

fn unsent_sweep_due(now: i64) -> bool {
    static LAST: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    let last = LAST.load(std::sync::atomic::Ordering::Relaxed);
    let due = now - last >= crate::coordinators::test_scaled(30_000);
    if due {
        LAST.store(now, std::sync::atomic::Ordering::Relaxed);
    }
    due
}

pub(crate) fn start_coordinator_remote_runtime(state: Arc<AppState>) {
    let memory = Arc::new(Mutex::new(RemoteSupervisorMemory::default()));
    let polling_computers: PolledComputers = Arc::default();
    let rechecked_computers: PolledComputers = Arc::default();
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut clock = crate::ticks::steady_interval(TICK);
        let mut card_clock = crate::ticks::steady_interval(CARD_TICK);
        loop {
            let recheck = tokio::select! {
                _ = shutdown.recv() => break,
                _ = clock.tick() => false,
                _ = card_clock.tick() => true,
            };
            let with_cards = crate::coordinators::remote_threads_with_cards();
            if recheck && with_cards.is_empty() {
                continue;
            }
            let listing_state = state.clone();
            let by_computer = tokio::task::spawn_blocking(move || {
                open_remote_threads_by_computer(&listing_state)
            })
            .await
            .unwrap_or_default();
            // Workers here whose coordinator is on another computer: what they said while that one
            // was out of reach (coordinator_remote_note.rs).
            if !recheck && unsent_sweep_due(now_ms()) {
                let sending_state = state.clone();
                tokio::task::spawn_blocking(move || {
                    super::coordinator_remote_note::send_unsent_words(&sending_state)
                });
            }
            for (server_id, mut threads) in by_computer {
                let polled = if recheck {
                    threads.retain(|thread| with_cards.contains(&thread.key()));
                    &rechecked_computers
                } else {
                    &polling_computers
                };
                if threads.is_empty() {
                    continue;
                }
                let Some(poll_guard) = ComputerPollGuard::admit(polled, &server_id) else {
                    continue;
                };
                let task_state = state.clone();
                let task_memory = memory.clone();
                let task_polling = polling_computers.clone();
                tokio::spawn(async move {
                    let _guard = poll_guard;
                    let ticking_state = task_state.clone();
                    let ticking_memory = task_memory.clone();
                    let reports = tokio::task::spawn_blocking(move || {
                        if recheck {
                            recheck_cards(
                                &ticking_state,
                                &ticking_memory,
                                &task_polling,
                                &server_id,
                                threads,
                            )
                        } else {
                            tick_computer(
                                &ticking_state,
                                &ticking_memory,
                                &server_id,
                                threads,
                                now_ms(),
                            )
                        }
                    })
                    .await
                    .unwrap_or_default();
                    for report in reports {
                        tokio::spawn(deliver(task_state.clone(), task_memory.clone(), report));
                    }
                });
            }
        }
    });
}

/// Reads the cards that `threads` of one computer show here again, and gives a thread whose card
/// changed there its whole pass now. A read is one small row, so an unchanged card costs little;
/// a pass already running for that computer is left to finish, and the next read looks again.
pub(super) fn recheck_cards(
    state: &AppState,
    memory: &Mutex<RemoteSupervisorMemory>,
    polling: &PolledComputers,
    server_id: &str,
    threads: Vec<RemoteThreadRecord>,
) -> Vec<PendingRemoteReport> {
    let Some(computer) =
        crate::connected_computers::find(server_id).filter(|computer| computer.agent_access)
    else {
        return Vec::new();
    };
    let changed = threads_with_changed_cards(&computer, threads);
    if changed.is_empty() {
        return Vec::new();
    }
    let Some(_guard) = ComputerPollGuard::admit(polling, server_id) else {
        return Vec::new();
    };
    tick_computer(state, memory, server_id, changed, now_ms())
}

/// Those of `threads` whose card on `computer` is not the one shown here.
pub(super) fn threads_with_changed_cards(
    computer: &ConnectedComputer,
    threads: Vec<RemoteThreadRecord>,
) -> Vec<RemoteThreadRecord> {
    threads
        .into_iter()
        .filter(|thread| {
            let shown = crate::coordinators::remote_thread_card(&thread.key());
            read_thread_wait(computer, thread).is_some_and(|read| {
                let shown = shown.as_ref().map(crate::coordinators::card_state);
                shown.unwrap_or_default() != crate::coordinators::card_state(&read["card"])
            })
        })
        .collect()
}

/// The thread's wait and card as its own computer reads them.
fn read_thread_wait(computer: &ConnectedComputer, thread: &RemoteThreadRecord) -> Option<Value> {
    let (coordinator_project, coordinator_session) = thread.coordinator_key();
    let mut params = json!({
        "projectId": thread.project_id,
        "sessionId": thread.session_id,
        "coordinatorProjectId": coordinator_project,
        "coordinatorSessionId": coordinator_session,
    });
    if let Some(told) = crate::coordinators::told_agent_change(&thread.key()) {
        params[crate::coordinators::AGENT_CHANGE_ACK_PARAM] = json!(told);
    }
    if let Some(card) = crate::coordinators::dismissed_remote_card(&thread.key()) {
        params[crate::coordinators::DISMISSED_CARD_PARAM] = json!(card);
    }
    remote_rpc(
        computer,
        crate::coordinators::READ_REMOTE_THREAD_WAIT_ENDPOINT,
        params,
    )
    .map(|read| crate::coordinators::with_own_key(&thread.key(), read))
}

pub(crate) fn remote_rpc(computer: &ConnectedComputer, path: &str, params: Value) -> Option<Value> {
    remote_rpc_response(computer, path, params, false)
        .filter(|(status, _)| status.is_success())
        .and_then(|(_, envelope)| envelope.get("result").cloned())
}

/// [`remote_rpc`] for an answer that takes its computer longer than a read.
pub(super) fn remote_rpc_within(
    computer: &ConnectedComputer,
    path: &str,
    params: Value,
    timeout: Duration,
) -> Option<Value> {
    let response = send_remote_rpc_within(computer, path, params, false, timeout)?;
    if !response.status().is_success() {
        return None;
    }
    let envelope: Value = crate::http_agent::read_json(response).ok()?;
    envelope.get("result").cloned()
}

/// Best-effort peer sync after a remote thread moves from one local coordinator to another.
/// Returns `true` when the remote computer answered OK (updated or already pointing at the new
/// coordinator), and `false` cleanly when offline, waiting, lacking agent access, older (404), or
/// when the remote session does not carry the previous coordinator ref.
pub(crate) async fn sync_moved_remote_thread_peer(
    moved: crate::coordinators::MovedRemoteThread,
) -> bool {
    let Some(computer) = crate::connected_computers::find(&moved.key.0)
        .filter(|computer| computer.agent_access && computer.waiting.is_none())
    else {
        return false;
    };
    let key = moved.key.clone();
    let params = json!({
        "projectId": moved.key.1,
        "sessionId": moved.key.2,
        "previousCoordinatorProjectId": moved.previous_coordinator.0,
        "previousCoordinatorSessionId": moved.previous_coordinator.1,
        "coordinatorProjectId": moved.coordinator.0,
        "coordinatorSessionId": moved.coordinator.1,
    });
    let synced = tokio::task::spawn_blocking(move || {
        remote_rpc(
            &computer,
            crate::coordinators::REPOINT_REMOTE_THREAD_ENDPOINT,
            params,
        )
        .is_some()
    })
    .await
    .unwrap_or(false);
    if synced {
        crate::coordinators::note_remote_thread_read(&key, None);
    }
    synced
}

/// Remote page answers use the same request ID on every POST, including after a tunnel drops.
#[crate::one_copy]
pub(crate) async fn deliver_remote_page_answers(
    server_id: &str,
    project_id: &str,
    session_id: &str,
    message: String,
    request_id: &str,
    as_user: bool,
) -> Result<(), String> {
    let offline = || "The chat's computer could not be reached.".to_string();
    let computer = crate::connected_computers::find(server_id).ok_or_else(offline)?;
    let mut params = json!({
        "projectId": project_id,
        "sessionId": session_id,
        "text": message,
        "sendRequestId": request_id,
    });
    if as_user {
        params[crate::session_chat_send::sender_mark::RELAYED_USER_SEND] = json!(true);
    }
    let response = tokio::task::spawn_blocking(move || {
        remote_rpc_response(&computer, "/api/sendSessionChatMessage", params, as_user)
    })
    .await
    .ok()
    .flatten()
    .ok_or_else(offline)?;
    match response.0 {
        status if status.is_success() && response.1["result"]["notSent"] != true => Ok(()),
        status if status.as_u16() == 404 => {
            Err("The original chat could not be found.".to_string())
        }
        _ => Err("The chat's computer could not accept your answers.".to_string()),
    }
}

/// Sends a message on to a chat that moved to the computer `server_id` (joined_chat/moved_away.rs).
/// `None` when it can't be reached from here, or doesn't let this computer's agents in.
pub(crate) async fn send_to_moved_chat(
    server_id: &str,
    path: &'static str,
    params: Value,
) -> Option<(ureq::http::StatusCode, Value)> {
    send_to_other_computer(server_id, path, params, false).await
}

/// A message to a chat on the computer `server_id`; `as_user` when one of the user's own devices
/// sent it. `None` when it can't be reached from here, or doesn't let this computer's agents in.
pub(crate) async fn send_to_other_computer(
    server_id: &str,
    path: &'static str,
    mut params: Value,
    as_user: bool,
) -> Option<(ureq::http::StatusCode, Value)> {
    if as_user {
        params[crate::session_chat_send::sender_mark::RELAYED_USER_SEND] = json!(true);
    }
    // A send answers once the agent took it, which a busy one may do minutes later: giving up
    // earlier would call a message that did arrive "not sent".
    const SEND_TIMEOUT: Duration = Duration::from_secs(5 * 60);
    let computer = crate::connected_computers::find(server_id)
        .filter(|computer| computer.agent_access && computer.waiting.is_none())?;
    tokio::task::spawn_blocking(move || {
        let response = send_remote_rpc_within(&computer, path, params, as_user, SEND_TIMEOUT)?;
        let status = response.status();
        Some((status, crate::http_agent::read_json(response).ok()?))
    })
    .await
    .ok()
    .flatten()
}

/// [`remote_rpc`] with that computer's clock (ms) as its answer's `Date` header said.
pub(super) fn remote_rpc_dated(
    computer: &ConnectedComputer,
    path: &str,
    params: Value,
) -> Option<(Value, Option<i64>)> {
    let response = send_remote_rpc(computer, path, params, false)?;
    if !response.status().is_success() {
        return None;
    }
    let clock = response
        .headers()
        .get("date")
        .and_then(|date| chrono::DateTime::parse_from_rfc2822(date.to_str().ok()?).ok())
        .map(|date| date.timestamp_millis());
    let envelope: Value = crate::http_agent::read_json(response).ok()?;
    Some((envelope.get("result").cloned()?, clock))
}

fn remote_rpc_response(
    computer: &ConnectedComputer,
    path: &str,
    params: Value,
    as_user: bool,
) -> Option<(ureq::http::StatusCode, Value)> {
    let response = send_remote_rpc(computer, path, params, as_user)?;
    let status = response.status();
    Some((status, crate::http_agent::read_json(response).ok()?))
}

fn send_remote_rpc(
    computer: &ConnectedComputer,
    path: &str,
    params: Value,
    as_user: bool,
) -> Option<ureq::http::Response<ureq::Body>> {
    send_remote_rpc_within(computer, path, params, as_user, REMOTE_READ_TIMEOUT)
}

fn send_remote_rpc_within(
    computer: &ConnectedComputer,
    path: &str,
    params: Value,
    as_user: bool,
    timeout: Duration,
) -> Option<ureq::http::Response<ureq::Body>> {
    // The grant goes only to a listener of this account: once the tunnel drops, its port could be
    // someone else's (ghostex_paths::loopback_owner, as relay.rs and settings_sync do).
    ghostex_paths::loopback_owner::check_url(&computer.base_url).ok()?;
    let body = json!({ "params": params, "protocolVersion": GXSERVER_PROTOCOL_VERSION });
    let mut request = crate::http_agent::answering_agent()
        .post(format!("{}{path}", computer.base_url))
        .header("authorization", format!("Bearer {}", computer.token()))
        .header("content-type", "application/json")
        .header(
            crate::constants::GXSERVER_PROTOCOL_HEADER,
            GXSERVER_PROTOCOL_VERSION.to_string(),
        )
        .header(
            crate::connected_computers::user_acted::HEADER,
            crate::connected_computers::user_acted::header_value(false),
        );
    if as_user {
        request = request.header(
            crate::session_chat_send::sender_mark::RELAYED_USER_SEND_HEADER,
            "1",
        );
    }
    request
        .config()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .send(body.to_string())
        .ok()
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(test)]
pub(super) fn tick(
    state: &AppState,
    memory: &Mutex<RemoteSupervisorMemory>,
) -> Vec<PendingRemoteReport> {
    tick_at(state, memory, now_ms())
}

pub(super) fn open_remote_threads_by_computer(
    state: &AppState,
) -> BTreeMap<String, Vec<RemoteThreadRecord>> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return BTreeMap::new();
    };
    let Ok(threads) = list_remote_threads(&db) else {
        return BTreeMap::new();
    };
    // A worker that follows its coordinator here was stopped for that: nothing it finished. What it
    // said before comes with it (coordinator_move/crew.rs).
    let following = crate::coordinator_move::followers_on_their_way(&db);
    let mut by_computer: BTreeMap<String, Vec<RemoteThreadRecord>> = BTreeMap::new();
    let known: std::collections::HashSet<RemoteThreadKey> =
        threads.iter().map(RemoteThreadRecord::key).collect();
    for thread in threads {
        let its = (
            thread.server_id.clone(),
            thread.project_id.clone(),
            thread.session_id.clone(),
        );
        if thread.resolved_at.is_some() || following.contains(&its) {
            continue;
        }
        if !super::coordinator_runtime::coordinator_is_open(state, &thread.coordinator_key()) {
            continue;
        }
        by_computer
            .entry(thread.server_id.clone())
            .or_default()
            .push(thread);
    }
    for key in crate::coordinators::forget_unwatched_remote_stuck(|key| {
        // Tests of several servers share one process: a thread of another one is not unlinked.
        if cfg!(test) && !known.contains(key) {
            return true;
        }
        by_computer
            .get(&key.0)
            .is_some_and(|threads| threads.iter().any(|thread| thread.key() == *key))
    }) {
        crate::notification_feed::stuck_worker_moves(state, &db, &key);
    }
    by_computer
}

/// One pass at `now` (ms): `tick`, with the clock a test can move.
#[cfg(test)]
pub(super) fn tick_at(
    state: &AppState,
    memory: &Mutex<RemoteSupervisorMemory>,
    now: i64,
) -> Vec<PendingRemoteReport> {
    let by_computer = open_remote_threads_by_computer(state);
    if by_computer.is_empty() {
        return Vec::new();
    }
    if by_computer.len() == 1 {
        let Some((server_id, threads)) = by_computer.into_iter().next() else {
            return Vec::new();
        };
        return tick_computer(state, memory, &server_id, threads, now);
    }
    std::thread::scope(|scope| {
        let handles: Vec<_> = by_computer
            .into_iter()
            .map(|(server_id, threads)| {
                scope.spawn(move || tick_computer(state, memory, &server_id, threads, now))
            })
            .collect();
        let mut reports = Vec::new();
        for handle in handles {
            if let Ok(computer_reports) = handle.join() {
                reports.extend(computer_reports);
            }
        }
        reports
    })
}

/// Polls one remote computer's open threads without ever holding `memory` across network or DB I/O.
fn tick_computer(
    state: &AppState,
    memory: &Mutex<RemoteSupervisorMemory>,
    server_id: &str,
    threads: Vec<RemoteThreadRecord>,
    now: i64,
) -> Vec<PendingRemoteReport> {
    // A computer that is not connected (or whose Agent access is off) is skipped, not judged:
    // its threads keep their state until it is back.
    let computer =
        crate::connected_computers::find(server_id).filter(|computer| computer.agent_access);
    // Only this computer's threads (`onlySessions`, route_http/sessions.rs); an older gxserver
    // ignores `onlySessions`, `sessionsOnly`, and `ifRevision` and sends its whole snapshot, which
    // is searched the same way.
    let only_sessions: Vec<Value> = threads
        .iter()
        .map(|thread| json!({ "projectId": thread.project_id, "sessionId": thread.session_id }))
        .collect();
    let mut requested_keys: Vec<(String, String)> = threads
        .iter()
        .map(|thread| (thread.project_id.clone(), thread.session_id.clone()))
        .collect();
    requested_keys.sort_unstable();
    requested_keys.dedup();
    let cached_poll = computer.as_ref().and_then(|_| {
        memory
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remote_snapshots
            .get(server_id)
            .filter(|cached| {
                let any_working = cached.sessions.iter().any(|session| {
                    session.get("activity").and_then(Value::as_str) == Some("working")
                });
                let max_age_ms = if any_working {
                    WORKING_SNAPSHOT_CACHE_MAX_AGE_MS
                } else {
                    IDLE_SNAPSHOT_CACHE_MAX_AGE_MS
                };
                cached.keys == requested_keys
                    && now >= cached.fetched_at_ms
                    && now - cached.fetched_at_ms < max_age_ms
            })
            .cloned()
    });
    let mut snapshot_params = json!({
        "onlySessions": only_sessions,
        "sessionsOnly": true,
    });
    if let Some(cached) = cached_poll.as_ref() {
        snapshot_params["ifRevision"] = Value::String(cached.poll_revision.clone());
    }
    let snapshot = computer.as_ref().and_then(|computer| {
        remote_rpc(computer, "/api/readPresentationSnapshot", snapshot_params)
    });
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let (Some(computer), Some(snapshot)) = (computer, snapshot) else {
        memory
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remote_snapshots
            .remove(server_id);
        // With its Agent access off it isn't gone: someone closed it to agents.
        if crate::connected_computers::find(server_id).is_none_or(|computer| computer.agent_access)
        {
            crate::notification_feed::standing_still::computer_silent(
                state,
                &repository,
                server_id,
                &threads,
                now,
            );
        }
        for thread in &threads {
            let background_changed =
                crate::coordinators::note_remote_thread_background(&thread.key(), false);
            let state_changed = record_remote_thread_progress(
                &db,
                &thread.key(),
                thread.observed_working,
                "unreachable",
            )
            .unwrap_or(false);
            if state_changed || background_changed {
                let (project_id, session_id) = thread.coordinator_key();
                let _ = schedule_presentation_session_delta(
                    state,
                    &db,
                    &repository,
                    &project_id,
                    &session_id,
                );
            }
        }
        return Vec::new();
    };
    crate::notification_feed::standing_still::computer_answers(state, &computer);
    let words = crate::coordinators::words_now(&db, now);
    let sessions = if snapshot.get("unchanged").and_then(Value::as_bool) == Some(true) {
        if let Some(cached) = cached_poll {
            cached.sessions
        } else {
            // Defensive fallback: only happens if a peer answered `unchanged: true` without us
            // having a cached copy (never occurs under normal operation).
            memory
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .remote_snapshots
                .remove(server_id);
            let Some(fresh) = remote_rpc(
                &computer,
                "/api/readPresentationSnapshot",
                json!({ "onlySessions": only_sessions, "sessionsOnly": true }),
            ) else {
                return Vec::new();
            };
            fresh
                .pointer("/snapshot/sessions")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        }
    } else {
        let sessions = snapshot
            .pointer("/snapshot/sessions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let poll_revision = snapshot
            .get("pollRevision")
            .and_then(Value::as_str)
            .filter(|rev| !rev.is_empty());
        let mut guard = memory.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(poll_revision) = poll_revision {
            guard.remote_snapshots.insert(
                server_id.to_string(),
                CachedRemoteSnapshot {
                    keys: requested_keys,
                    poll_revision: poll_revision.to_string(),
                    sessions: sessions.clone(),
                    fetched_at_ms: now,
                },
            );
        } else {
            guard.remote_snapshots.remove(server_id);
        }
        sessions
    };
    let mut reports = Vec::new();
    for thread in threads {
        let key = thread.key();
        // A report about it is still on its way (a busy coordinator takes it once idle): only
        // its card is read meanwhile, so the card in the coordinator's chat stays current.
        let delivering = memory
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .in_flight
            .contains(&key);
        let session = sessions
            .iter()
            .find(|session| {
                session.get("projectId").and_then(Value::as_str) == Some(&thread.project_id)
                    && session.get("sessionId").and_then(Value::as_str) == Some(&thread.session_id)
            })
            .cloned();
        if let Some(title) = session
            .as_ref()
            .and_then(|session| session.get("title"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|title| !title.is_empty())
        {
            let _ = crate::coordinators::set_remote_thread_title(&db, &key, title);
        }
        if let Some(agent) = session
            .as_ref()
            .and_then(|session| session.get("agentIcon").or_else(|| session.get("agentId")))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|agent| !agent.is_empty())
        {
            let _ = crate::coordinators::set_remote_thread_agent(&db, &key, agent);
        }
        let mut observation = observe_remote_session(session.as_ref());
        // A row missing from the snapshot is closed only once its computer's session list
        // says so (stopped, or gone); a snapshot can leave out a running session.
        if session.is_none() {
            if delivering {
                continue;
            }
            observation = match confirm_missing_session(&computer, &thread) {
                Some(observation) => observation,
                None => continue,
            };
        }
        // A working thread's output clock reads its chat and screen there; a turn its
        // transcript ended and that was reported is finished until its rows move.
        if !delivering && observation == RemoteObservation::Working {
            let mut watch = memory
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .stalls
                .remove(&key)
                .unwrap_or_else(|| RemoteStallWatch::new(now));
            check_remote_stall(&computer, &thread, &mut watch, now);
            if crate::coordinators::note_remote_stuck(&key, watch.stuck_since(now)) {
                crate::notification_feed::stuck_worker_moves(state, &db, &key);
            }
            if watch.finished() {
                observation = RemoteObservation::Idle;
            }
            memory
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .stalls
                .insert(key.clone(), watch);
        } else if !delivering {
            if crate::coordinators::note_remote_stuck(&key, None) {
                crate::notification_feed::stuck_worker_moves(state, &db, &key);
            }
            memory
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .stalls
                .remove(&key);
        }
        // The thread's card and wait as its own computer reads them (coordinators/
        // remote_relay.rs): a thread that computer reads as waiting (a usage limit or a
        // sign-in its hooks call idle) waits here too, and its card reaches the coordinator's
        // chat. A computer that answers no read keeps today's "answer it there".
        // A working agent that asks only on its screen (and Antigravity) is read too, as the
        // coordinator's own pass probes such a thread here (coordinator_runtime/
        // `refresh_thread_screen_waits`).
        let agent = session
            .as_ref()
            .and_then(|session| session.get("agentId"))
            .and_then(Value::as_str);
        // A pass between two reads goes by the last one, or its idle cue would speak over a job.
        let mut job_runs = observation == RemoteObservation::Idle
            && crate::coordinators::remote_thread_read(&key)
                .is_some_and(|read| read["jobRuns"] == true);
        let mut script_runs = observation == RemoteObservation::Idle
            && crate::coordinators::remote_thread_read(&key)
                .is_some_and(|read| read["scriptRuns"] == true);
        let asks_on_screen = observation == RemoteObservation::Working
            && (crate::session_chat_options::session_chat_questions_only_on_screen(agent)
                || agent == Some("antigravity"));
        let mut agent_switching = false;
        let mut agent_change = None;
        if (asks_on_screen
            || matches!(
                observation,
                RemoteObservation::Waiting | RemoteObservation::Idle
            ))
            && !crate::coordinators::remote_relay_paused(&key)
            && crate::coordinators::remote_read_due(&key, observation == RemoteObservation::Idle)
        {
            let read = read_thread_wait(&computer, &thread);
            agent_switching = read
                .as_ref()
                .is_some_and(crate::coordinators::agent_is_switching);
            agent_change = read
                .as_ref()
                .and_then(|read| crate::coordinators::read_agent_change(&key, read));
            let known = read
                .clone()
                .or_else(|| crate::coordinators::remote_thread_read(&key));
            job_runs = known.as_ref().is_some_and(|read| read["jobRuns"] == true);
            script_runs = known
                .as_ref()
                .is_some_and(|read| read["scriptRuns"] == true);
            if known
                .as_ref()
                .is_some_and(|read| read["state"] == "waiting")
                && !native_asks_nothing(session.as_ref(), known.as_ref())
            {
                observation = RemoteObservation::Waiting;
            }
            match read {
                Some(read) => {
                    let works = observation == RemoteObservation::Working;
                    crate::coordinators::remote_thread_read_arrived(state, &key, Some(read), works);
                }
                // A failed read keeps the card it last showed (remote_relay.rs `HOLD_MS`); one
                // that never answered is an older computer.
                None if crate::coordinators::hold_remote_thread_read(&key) => {}
                None => crate::coordinators::pause_remote_relay(&key),
            }
        } else if !asks_on_screen
            && !matches!(
                observation,
                RemoteObservation::Waiting | RemoteObservation::Idle
            )
        {
            let works = observation == RemoteObservation::Working;
            crate::coordinators::remote_thread_read_arrived(state, &key, None, works);
        }
        if observation == RemoteObservation::Idle
            && crate::coordinators::remote_thread_read(&key)
                .is_some_and(|read| read["failedSince"].is_string())
        {
            observation = RemoteObservation::Waiting;
        }
        if delivering {
            continue;
        }
        let marker = session.as_ref().and_then(activity_marker_ms);
        // A thread linked as it was (or reported before 0053) has no time of the other
        // computer's yet: this pass sets one, from that computer's own clock.
        if let (None, Some(_), Some(marker)) = (
            thread.checked_activity_ms,
            thread.reported_at.as_ref(),
            marker,
        ) {
            let _ = crate::coordinators::record_remote_thread_checked(&db, &key, marker);
        }
        crate::coordinators::note_remote_thread_wait(
            &key,
            session
                .as_ref()
                .filter(|_| observation == RemoteObservation::Waiting)
                .and_then(remote_wait_kind),
        );
        // It is getting another agent: that it stops and starts for it is no turn that ended.
        if agent_switching {
            let mut guard = memory.lock().unwrap_or_else(|error| error.into_inner());
            guard.not_working_since.remove(&key);
            guard.remote_idles.remove(&key);
            continue;
        }
        let background_changed = crate::coordinators::note_remote_thread_background(
            &key,
            session.as_ref().is_some_and(|session| {
                session["lifecycleState"] == "running"
                    && session["backgroundWorkDetectedAt"].is_string()
            }),
        );
        // As for a thread here (joined_chat/role.rs `settle_thread`): a change after a turn its
        // coordinator already heard of is no news.
        let agent_change = agent_change.filter(|change: &RemoteAgentChange| {
            let news = change.stopped
                || thread.observed_working
                || activity_moved_since_check(&thread, marker);
            if !news {
                crate::coordinators::note_agent_change_told(&key, &change.id);
            }
            news
        });
        let mut observed_working = thread.observed_working;
        let report = if let Some(change) = agent_change {
            Some(RemoteReport::AgentChanged(change))
        } else {
            let mut guard = memory.lock().unwrap_or_else(|error| error.into_inner());
            match observation {
                RemoteObservation::Working => {
                    observed_working = true;
                    guard.not_working_since.remove(&key);
                    guard.remote_idles.remove(&key);
                    let too_much = guard
                        .long_tasks
                        .entry(key.clone())
                        .or_insert_with(|| crate::coordinators::LongTaskWatch::new(now))
                        .observe(now, || {
                            let coordinator = thread.coordinator_key();
                            if !crate::coordinators::is_coordinator_v2(&db, &coordinator) {
                                return None;
                            }
                            // The files its turn changed are only known on its own computer.
                            crate::coordinators::parts_left(
                                &db,
                                &coordinator,
                                &key.0,
                                &(key.1.clone(), key.2.clone()),
                                &thread.task,
                                0,
                            )
                        });
                    guard
                        .stalls
                        .get(&key)
                        .and_then(|watch| watch.due(now))
                        .map(|due| {
                            if due.turn_ended {
                                RemoteReport::TurnEnded { due }
                            } else {
                                RemoteReport::Stalled { due }
                            }
                        })
                        .or(too_much.map(|due| RemoteReport::LongTask { due }))
                }
                RemoteObservation::Waiting => {
                    guard.not_working_since.remove(&key);
                    guard.remote_idles.remove(&key);
                    Some(RemoteReport::Waiting)
                }
                RemoteObservation::Idle
                    if thread.observed_working || activity_moved_since_check(&thread, marker) =>
                {
                    let since = *guard.not_working_since.entry(key.clone()).or_insert(now);
                    (now - since >= FINISH_STABILITY_MS).then_some(RemoteReport::Finished)
                }
                RemoteObservation::Closed => {
                    guard.remote_idles.remove(&key);
                    guard.long_tasks.remove(&key);
                    Some(RemoteReport::Closed)
                }
                RemoteObservation::Idle => words
                    .overdue
                    .get(&crate::coordinators::remote_words_key(&key))
                    .filter(|_| !job_runs && !script_runs)
                    .map(|overdue| RemoteReport::WithoutAWord { overdue: *overdue })
                    .or_else(|| {
                        guard.remote_idles.get_mut(&key).and_then(|watch| {
                            watch.due(job_runs, script_runs, now).map(|round| {
                                RemoteReport::IdleCue {
                                    round,
                                    since: watch.since,
                                    cue: watch.cue,
                                }
                            })
                        })
                    }),
                RemoteObservation::Sleeping => None,
            }
        };
        let opencode = session
            .as_ref()
            .and_then(remote_session_agent)
            .is_some_and(crate::opencode_turn_activity::runs_opencode);
        let report = if matches!(report, Some(RemoteReport::Finished))
            && (opencode
                || memory
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .not_working_since
                    .get(&key)
                    .is_some_and(|since| now - since < crate::coordinators::idle_round_ms()))
        {
            let still_running = remote_turn_running(&computer, &thread);
            if still_running {
                observed_working = true;
                if opencode {
                    memory
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .not_working_since
                        .remove(&key);
                }
                None
            } else {
                report
            }
        } else {
            report
        };
        let should_check_queue = report.is_none() && observation == RemoteObservation::Idle && {
            let mut guard = memory.lock().unwrap_or_else(|error| error.into_inner());
            if guard
                .queue_checked_at
                .get(&key)
                .is_none_or(|checked| now - checked >= REMOTE_UNDELIVERED_CHECK_EVERY_MS)
            {
                guard.queue_checked_at.insert(key.clone(), now);
                true
            } else {
                false
            }
        };
        let report = if should_check_queue {
            let failed = remote_rpc(
                &computer,
                "/api/readSessionChatQueue",
                json!({ "projectId": thread.project_id, "sessionId": thread.session_id }),
            )
            .map(|queue| {
                let (project_id, session_id) = thread.coordinator_key();
                remote_undelivered_messages(
                    &queue,
                    &crate::ids::create_global_session_ref(
                        state.metadata.server_id.as_str(),
                        &project_id,
                        &session_id,
                    ),
                )
            })
            .unwrap_or_default();
            let guard = memory.lock().unwrap_or_else(|error| error.into_inner());
            let unreported: Vec<RemoteUndelivered> = failed
                .into_iter()
                .filter(|row| {
                    !guard
                        .undelivered_reported
                        .contains(&(key.clone(), row.row_id.clone()))
                })
                .collect();
            (!unreported.is_empty()).then_some(RemoteReport::Undelivered(unreported))
        } else {
            report
        };
        let state_changed = record_remote_thread_progress(
            &db,
            &key,
            observed_working,
            observation.as_state(observed_working),
        )
        .unwrap_or(false);
        if state_changed || background_changed {
            let (project_id, session_id) = thread.coordinator_key();
            let _ = schedule_presentation_session_delta(
                state,
                &db,
                &repository,
                &project_id,
                &session_id,
            );
        }
        if let Some(kind) = report {
            let mut guard = memory.lock().unwrap_or_else(|error| error.into_inner());
            if super::coordinator_compaction::is_holding_reports(&thread.coordinator_key()) {
                match &kind {
                    RemoteReport::Waiting => {}
                    RemoteReport::Finished | RemoteReport::TurnEnded { .. } => {
                        if guard.held_by_compaction.get(&key) == Some(&marker) {
                            continue;
                        }
                    }
                    _ => continue,
                }
            } else {
                guard.held_by_compaction.remove(&key);
            }
            guard.in_flight.insert(key.clone());
            guard.not_working_since.remove(&key);
            drop(guard);
            let mut thread = thread;
            thread.observed_working = observed_working;
            reports.push(PendingRemoteReport {
                thread,
                computer: computer.clone(),
                session,
                kind,
                marker,
            });
        }
    }
    reports
}

/// BLOCKING (one or two reads of the other computer, at most every 30 seconds): feeds a working
/// thread's output clock its chat there and, once quiet, its screen.
fn check_remote_stall(
    computer: &ConnectedComputer,
    thread: &RemoteThreadRecord,
    watch: &mut RemoteStallWatch,
    now: i64,
) {
    if crate::network_status::is_offline() {
        watch.hold(now);
        return;
    }
    if !watch.check_due(now) {
        return;
    }
    let ids = json!({ "projectId": thread.project_id, "sessionId": thread.session_id });
    let mut chat_params = ids.clone();
    chat_params["limit"] = json!(REMOTE_STALL_CHAT_ROWS);
    chat_params["omitPictures"] = json!(true);
    let chat = remote_rpc(computer, "/api/readSessionChat", chat_params);
    let reading = remote_chat_reading(chat.as_ref());
    let screen = if reading.rows.is_some() && watch.wants_screen(now) {
        remote_rpc(computer, "/api/readSessionTerminalTail", ids)
            .as_ref()
            .and_then(remote_screen_fingerprint)
    } else {
        None
    };
    watch.record(now, reading, screen);
    if crate::owner_asks::waits_in_chat(chat.as_ref()) {
        watch.hold(now);
    }
}

/// The message a quiet thread on another computer is nudged with, typed there under a send id
/// that is the same for every try in one quiet stretch, so a retried report never types it twice.
fn nudge_remote_idle_thread(
    computer: &ConnectedComputer,
    thread: &RemoteThreadRecord,
    since: i64,
    cue: &str,
) -> std::result::Result<(), String> {
    let params = json!({
        "projectId": thread.project_id,
        "sessionId": thread.session_id,
        "text": if cue == crate::coordinators::REMOTE_WAITING_CUE {
            crate::coordinators::IDLE_NUDGE_MESSAGE
        } else {
            crate::coordinators::REMOTE_CARRY_ON_MESSAGE
        },
        "sendRequestId": format!(
            "remote-idle-nudge:{}:{}:{}:{}",
            thread.server_id, thread.project_id, thread.session_id, since
        ),
    });
    remote_rpc(computer, "/api/sendSessionChatMessage", params)
        .map(|_| ())
        .ok_or_else(|| format!("{} did not take the message.", computer.name))
}

fn coordinator_auto_heal_on(state: &AppState, coord_key: &(String, String)) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return true;
    };
    if let Ok(cfg) = crate::coordinators::control::config(&db, coord_key) {
        if let Some(enabled) = cfg.auto_heal {
            return enabled;
        }
    }
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    crate::coordinators::coordinator_auto_heal_enabled(&state.paths, &repo, &coord_key.0)
}

fn nudge_remote_thread(
    computer: &ConnectedComputer,
    thread: &RemoteThreadRecord,
    due: &RemoteStallDue,
) -> std::result::Result<(), String> {
    let params = json!({
        "projectId": thread.project_id,
        "sessionId": thread.session_id,
        "text": crate::coordinators::nudge_message(),
        "sendRequestId": format!(
            "remote-nudge:{}:{}:{}:{}",
            thread.server_id, thread.project_id, thread.session_id, due.quiet_since
        ),
    });
    remote_rpc(computer, "/api/sendSessionChatMessage", params)
        .map(|_| ())
        .ok_or_else(|| format!("{} did not take the message.", computer.name))
}

/// What the end of a turn of a worker there means, when it tells its coordinator itself
/// (coordinators/worker_words.rs); `None` for every other thread and report.
async fn settle_remote_turn(
    state: &Arc<AppState>,
    report: &PendingRemoteReport,
    chat: Option<&Value>,
    page_forwarded: bool,
) -> Option<crate::coordinators::TurnEnd> {
    use crate::coordinators::{self, Overdue, TurnEnd, TurnLeft};
    let overdue = match &report.kind {
        RemoteReport::Finished | RemoteReport::TurnEnded { .. } => None,
        RemoteReport::WithoutAWord { overdue } => Some(*overdue),
        _ => return None,
    };
    let mut left = TurnLeft {
        other_word: page_forwarded
            || crate::owner_asks::waits_in_chat(chat)
            || chat.is_some_and(|chat| chat_answers(chat, coordinators::is_users_own_prompt)),
        job_runs: coordinators::remote_thread_read(&report.thread.key())
            .is_some_and(|read| read["jobRuns"] == true || read["scriptRuns"] == true),
    };
    let reply_to = chat
        .and_then(newest_prompt)
        .and_then(coordinators::prompt_reply_to);
    let (state, key, coordinator) = (
        state.clone(),
        report.thread.key(),
        report.thread.coordinator_key(),
    );
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&state.paths).ok()?;
        if !coordinators::is_coordinator_v2(&db, &coordinator)
            || !coordinators::remote_tells(&db, &key)
        {
            return None;
        }
        left.other_word = left.other_word
            || coordinators::is_past_its_work(
                &db,
                &coordinator,
                &key.0,
                &(key.1.clone(), key.2.clone()),
                reply_to.as_deref(),
            );
        Some(match overdue {
            Some(Overdue::WaitOver) => TurnEnd::Ask,
            Some(Overdue::NoAnswer) => TurnEnd::Silent,
            None => coordinators::note_turn_ended(
                &db,
                &coordinators::remote_words_key(&key),
                left,
                now_ms(),
            )
            .unwrap_or(TurnEnd::Silent),
        })
    })
    .await
    .ok()
    .flatten()
}

/// Asks a worker there for a word, when Ghostex may write to this coordinator's threads by itself.
async fn ask_remote_worker(state: &Arc<AppState>, report: &PendingRemoteReport) -> bool {
    let wait_is_over = matches!(report.kind, RemoteReport::WithoutAWord { .. });
    let (state, computer, thread) = (
        state.clone(),
        report.computer.clone(),
        report.thread.clone(),
    );
    tokio::task::spawn_blocking(move || {
        if !coordinator_auto_heal_on(&state, &thread.coordinator_key()) {
            return false;
        }
        let params = json!({
            "projectId": thread.project_id,
            "sessionId": thread.session_id,
            "text": crate::coordinators::ask_for_a_word(wait_is_over),
            "sendRequestId": format!(
                "remote-ask-word:{}:{}:{}:{}",
                thread.server_id,
                thread.project_id,
                thread.session_id,
                thread.reported_at.as_deref().unwrap_or("first")
            ),
        });
        let asked = remote_rpc(&computer, "/api/sendSessionChatMessage", params).is_some();
        if let (true, Ok(db)) = (asked, open_gxserver_database(&state.paths)) {
            crate::coordinators::note_asked(
                &db,
                &crate::coordinators::remote_words_key(&thread.key()),
                now_ms(),
            );
        }
        asked
    })
    .await
    .unwrap_or(false)
}

/// What a finished report carries: the new reply's id and text, `(None, None)` for a turn seen
/// working that left no new reply, or `None` when there is nothing to report (the row moved, but
/// its last reply is the one already reported and no work was seen: a rename or a read).
pub(super) fn finished_reply(
    last: Option<(Option<String>, String)>,
    reported_message_id: Option<&str>,
    observed_working: bool,
) -> Option<(Option<String>, Option<String>)> {
    match last {
        Some((id, text)) if id.is_none() || id.as_deref() != reported_message_id => {
            Some((id, Some(text)))
        }
        _ if observed_working => Some((None, None)),
        _ => None,
    }
}

/// Records that the turn that ended at `marker` is covered: its chat is not read again.
///
/// CDXC:Coordinators 2026-12-24 WHY:
/// This was recorded before the chat was read and the report sent, so a report that failed once (the computer dropped out, the coordinator was not taking messages) was never tried again when Ghostex had not itself seen the thread working. It is recorded only once the report went, or when there is nothing to report or nobody to report to.
async fn note_activity_checked(state: &Arc<AppState>, key: &RemoteThreadKey, marker: Option<i64>) {
    let Some(marker) = marker else {
        return;
    };
    let (state, key) = (state.clone(), key.clone());
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(db) = open_gxserver_database(&state.paths) {
            let _ = crate::coordinators::record_remote_thread_checked(&db, &key, marker);
        }
    })
    .await;
}

/// The row moved since the last finished check, judged on the other computer's own clock: its
/// activity time is newer than the one that check covered. A thread never checked or reported
/// counts as moved; one reported but not yet checked waits for the baseline `tick` sets.
///
/// CDXC:RemoteMachines 2026-11-03 WHY:
/// Comparing the other computer's activity time with `reportedAt` from this computer's clock missed a short turn whenever the other computer's clock was behind, so both sides of the comparison now come from that computer.
pub(super) fn activity_moved_since_check(thread: &RemoteThreadRecord, marker: Option<i64>) -> bool {
    let Some(marker) = marker else {
        return false;
    };
    match thread.checked_activity_ms {
        Some(checked) => marker > checked,
        None => thread.reported_at.is_none(),
    }
}

/// What a thread missing from the snapshot is: closed when its computer's session list has it
/// stopped or not at all, sleeping or idle when it is still there; `None` when the list could not
/// be read, so nothing is judged this pass.
fn confirm_missing_session(
    computer: &ConnectedComputer,
    thread: &RemoteThreadRecord,
) -> Option<RemoteObservation> {
    let listed = remote_rpc(
        computer,
        "/api/listSessions",
        json!({ "projectId": thread.project_id, "includeStopped": true, "slim": true }),
    )?;
    let row = listed
        .get("sessions")
        .and_then(Value::as_array)?
        .iter()
        .find(|row| row.get("sessionId").and_then(Value::as_str) == Some(&thread.session_id))
        .cloned();
    Some(match row {
        None => RemoteObservation::Closed,
        Some(row) => match crate::presentation::effective_lifecycle_state(&row).as_str() {
            "running" => RemoteObservation::Idle,
            "sleeping" => RemoteObservation::Sleeping,
            _ => RemoteObservation::Closed,
        },
    })
}

fn sender_for(report: &PendingRemoteReport) -> MessageSender {
    let text = |key: &str| {
        report
            .session
            .as_ref()
            .and_then(|session| session.get(key))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let title = Some(text("title"))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| report.thread.title.clone());
    MessageSender {
        agent_name: text("agentName"),
        title: format!("{title} (on {})", report.computer.name),
        session_id: report.thread.session_id.clone(),
        agent_id: text("agentId"),
        agent_session_id: text("agentSessionId"),
        global_ref: report.thread.global_ref(),
    }
}

async fn deliver(
    state: Arc<AppState>,
    memory: Arc<Mutex<RemoteSupervisorMemory>>,
    report: PendingRemoteReport,
) {
    let key = report.thread.key();
    let coord_key_for_backoff = report.thread.coordinator_key();
    let backoff_active = memory
        .lock()
        .ok()
        .and_then(|m| m.retry_after.get(&coord_key_for_backoff).copied())
        .is_some_and(|(_, retry_at)| now_ms() < retry_at);
    if backoff_active {
        if let Ok(mut memory) = memory.lock() {
            memory.in_flight.remove(&key);
        }
        return;
    }
    let holding_now = super::coordinator_compaction::is_holding_reports(&coord_key_for_backoff);
    if holding_now
        && !matches!(
            report.kind,
            RemoteReport::Waiting | RemoteReport::Finished | RemoteReport::TurnEnded { .. }
        )
    {
        if let Ok(mut memory) = memory.lock() {
            memory.in_flight.remove(&key);
        }
        return;
    }
    let thread_ref = report.thread.global_ref();
    // Waiting reports a question once per prompt; a finished one says the turn's last reply.
    let computer = report.computer.clone();
    let chat_params = json!({
        "projectId": report.thread.project_id,
        "sessionId": report.thread.session_id,
        "omitPictures": true,
        // A round of quiet is checked against the same page its watch hashed.
        "limit": match report.kind {
            RemoteReport::Stalled { .. } | RemoteReport::TurnEnded { .. } => REMOTE_STALL_CHAT_ROWS,
            _ => REPORTED_CHAT_ROWS,
        },
    });
    let chat = match report.kind {
        RemoteReport::Closed
        | RemoteReport::Undelivered(_)
        | RemoteReport::IdleCue { .. }
        | RemoteReport::LongTask { .. }
        | RemoteReport::WithoutAWord { .. } => None,
        _ => tokio::task::spawn_blocking(move || {
            remote_rpc(&computer, "/api/readSessionChat", chat_params)
        })
        .await
        .ok()
        .flatten(),
    };
    // A round of quiet is dropped when the thread wrote a row since it was judged.
    let stall_due = match &report.kind {
        RemoteReport::Stalled { due } | RemoteReport::TurnEnded { due } => Some(*due),
        _ => None,
    };
    if let Some(due) = stall_due {
        if remote_chat_reading(chat.as_ref()).rows != due.rows {
            if let Ok(mut memory) = memory.lock() {
                memory.in_flight.remove(&key);
            }
            return;
        }
    }
    let mut checked_marker = match report.kind {
        RemoteReport::Finished | RemoteReport::TurnEnded { .. } => report.marker,
        _ => None,
    };
    let mut message_id = None;
    let mut remote_stall_round1_nudged = false;
    let mut remote_page_forwarded = false;
    let mut remote_earlier_has_real = false;
    let (body, prompt_key, excerpt) = match report.kind {
        RemoteReport::LongTask { ref due } => (
            report_body(&ThreadReport::LongTask { why: &due.why }, &thread_ref),
            None,
            String::new(),
        ),
        RemoteReport::IdleCue { round, since, cue } => {
            let allow_heal = {
                let s = state.clone();
                let ck = coord_key_for_backoff.clone();
                tokio::task::spawn_blocking(move || coordinator_auto_heal_on(&s, &ck))
                    .await
                    .unwrap_or(true)
            };
            let nudge = if round == 1 && allow_heal {
                let (computer, thread) = (report.computer.clone(), report.thread.clone());
                let sent = tokio::task::spawn_blocking(move || {
                    nudge_remote_idle_thread(&computer, &thread, since, cue)
                })
                .await
                .unwrap_or_else(|error| Err(error.to_string()));
                if sent.is_ok() {
                    remote_stall_round1_nudged = true;
                }
                Some(sent)
            } else {
                None
            };
            let mins = crate::coordinators::minutes_of(
                i64::from(round) * crate::coordinators::idle_round_ms(),
            );
            let nudge_line = match &nudge {
                Some(Ok(())) => "Ghostex nudged it to carry on.",
                Some(Err(_)) => "Ghostex could not nudge it.",
                None if !allow_heal => "Auto-heal is off; wake coordinator.",
                None => "Still idle after earlier nudge.",
            };
            (
                format!(
                    "Ghostex thread report: remote thread idle for {mins} minutes ({cue}). {nudge_line}\nThread ref: {thread_ref}"
                ),
                None,
                String::new(),
            )
        }
        RemoteReport::Stalled { due } => {
            let allow_heal = {
                let s = state.clone();
                let ck = coord_key_for_backoff.clone();
                tokio::task::spawn_blocking(move || coordinator_auto_heal_on(&s, &ck))
                    .await
                    .unwrap_or(true)
            };
            let nudge = if due.round == 1 && allow_heal {
                let (computer, thread) = (report.computer.clone(), report.thread.clone());
                let sent = tokio::task::spawn_blocking(move || {
                    nudge_remote_thread(&computer, &thread, &due)
                })
                .await
                .unwrap_or_else(|error| Err(error.to_string()));
                if sent.is_ok() {
                    remote_stall_round1_nudged = true;
                    if let Ok(mut memory) = memory.lock() {
                        if let Some(watch) = memory.stalls.get_mut(&key) {
                            watch.note_nudged(now_ms());
                        }
                    }
                }
                Some(sent)
            } else {
                None
            };
            let last_row = chat.as_ref().and_then(remote_chat_last_row);
            (
                report_body(
                    &ThreadReport::Stalled {
                        // Whole rounds, so a retried report is the same text (and send).
                        quiet_minutes: crate::coordinators::minutes_of(
                            i64::from(due.round) * crate::coordinators::quiet_round_ms(),
                        ),
                        quiet_since: &crate::coordinators::iso_from_ms(due.quiet_since)
                            .unwrap_or_default(),
                        last_row: last_row.as_deref(),
                        nudge: match &nudge {
                            Some(Ok(())) => StallNudge::Sent,
                            Some(Err(error)) => StallNudge::Failed(error),
                            None => StallNudge::Earlier,
                        },
                        stuck: due.round >= crate::coordinators::THREAD_STUCK_ROUNDS,
                    },
                    &thread_ref,
                ),
                None,
                String::new(),
            )
        }
        RemoteReport::Finished | RemoteReport::TurnEnded { .. } => {
            let only_compacted = chat.as_ref().is_some_and(only_compacted_since_reply);
            let reply = finished_reply(
                chat.as_ref().and_then(last_assistant_message),
                report.thread.reported_message_id.as_deref(),
                report.thread.observed_working && !only_compacted,
            );
            // While the coordinator is compacting, let plain-text Needs you / question / Blocked
            // reports skip the compaction queue just like local threads; hold non-urgent turns
            // without marking them checked so they deliver once compaction ends.
            if let Some((_, ref text)) = reply {
                let urgent = text
                    .as_deref()
                    .is_some_and(crate::coordinators::report_needs_user_or_blocked);
                if !urgent
                    && super::coordinator_compaction::is_holding_reports(
                        &report.thread.coordinator_key(),
                    )
                {
                    if let Ok(mut memory) = memory.lock() {
                        memory.held_by_compaction.insert(key.clone(), report.marker);
                        memory.in_flight.remove(&key);
                    }
                    return;
                }
            }
            if let Ok(mut memory) = memory.lock() {
                memory.held_by_compaction.remove(&key);
            }
            // A chat the other computer did not answer for says nothing about this turn.
            if chat.is_none() && !report.thread.observed_working {
                if let Ok(mut memory) = memory.lock() {
                    memory.in_flight.remove(&key);
                }
                return;
            }
            let Some(reply) = reply else {
                if only_compacted {
                    let settled_state = state.clone();
                    let settled_key = key.clone();
                    let settled_coordinator = report.thread.coordinator_key();
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Ok(db) = open_gxserver_database(&settled_state.paths) {
                            if record_remote_thread_progress(&db, &settled_key, false, "finished")
                                .unwrap_or(false)
                            {
                                let (project_id, session_id) = settled_coordinator;
                                let _ = schedule_presentation_session_delta(
                                    &settled_state,
                                    &db,
                                    &DomainRepository::new(
                                        &db,
                                        settled_state.metadata.server_id.as_str(),
                                    ),
                                    &project_id,
                                    &session_id,
                                );
                            }
                        }
                    })
                    .await;
                }
                note_activity_checked(&state, &key, report.marker).await;
                if let Ok(mut memory) = memory.lock() {
                    memory.in_flight.remove(&key);
                }
                return;
            };
            // GitHub #1525 (CDXC in coordinators/earlier_turns.rs): turns that ended since the
            // reported reply, other than this newest one, ride along with this report.
            let earlier_turns: Vec<String> = chat
                .as_ref()
                .and_then(|chat| chat.get("messages").and_then(Value::as_array))
                .map(|messages| {
                    let rows: Vec<_> = messages
                        .iter()
                        .map(crate::coordinators::earlier_turn_row_json)
                        .collect();
                    crate::coordinators::earlier_turn_replies_after_id(
                        &rows,
                        report.thread.reported_message_id.as_deref(),
                    )
                })
                .unwrap_or_default()
                .into_iter()
                .filter(|text| reply.1.as_deref().map(str::trim) != Some(text.trim()))
                .collect();
            remote_earlier_has_real = earlier_turns
                .iter()
                .any(|text| !crate::coordinators::should_hold_finished_text(text));
            message_id = reply.0;
            let (message, page_note) = match reply.1 {
                Some(text) => {
                    let (text, note) = forward_remote_pages(&state, &report, text).await;
                    (Some(text), note)
                }
                None => (None, None),
            };
            remote_page_forwarded = page_note.is_some();
            let mut body = report_body(
                &ThreadReport::Finished {
                    message: message.as_deref(),
                },
                &thread_ref,
            );
            if let Some(note) = page_note {
                body.push_str("\n\n");
                body.push_str(&note);
            }
            let mut body = crate::coordinators::append_earlier_turns(body, &earlier_turns);
            if let Some(due) = stall_due {
                body.push_str(&format!(
                    "\n\n(Its computer still showed it working: Ghostex read the end of this turn from its transcript after {} without new output. Its hooks there may be missing; `ghostex agent-hooks status --computer {}` shows them.)",
                    ghostex_gx_protocol::plural(
                        crate::coordinators::minutes_of(
                            i64::from(due.round) * crate::coordinators::quiet_round_ms()
                        ),
                        "minute",
                        "minutes"
                    ),
                    report.computer.name
                ));
            }
            (body, None, message.unwrap_or_default())
        }
        // Waiting on no question card: an open page or form in its last reply, which is reported
        // as that reply once (by its message id), with its pages moved here
        // (CDXC:Coordinators 2026-11-29 in visual_pages/forward.rs).
        RemoteReport::Waiting
            if report.session.as_ref().is_some_and(|session| {
                remote_wait_kind(session) == Some("question") && !remote_has_card(session)
            }) && chat.as_ref().is_some_and(|chat| {
                chat.get("prompt").is_none_or(Value::is_null)
                    && last_assistant_message(chat).is_some()
            }) =>
        {
            let Some((reply_id, text)) = chat.as_ref().and_then(last_assistant_message) else {
                if let Ok(mut memory) = memory.lock() {
                    memory.in_flight.remove(&key);
                }
                return;
            };
            let prompt_key = format!(
                "reply:{}",
                reply_id.clone().unwrap_or_else(|| short_hash(&text))
            );
            let already = report.thread.reported_prompt_key.as_deref() == Some(prompt_key.as_str())
                || (reply_id.is_some()
                    && report.thread.reported_message_id.as_deref() == reply_id.as_deref());
            if already {
                if let Ok(mut memory) = memory.lock() {
                    memory.in_flight.remove(&key);
                }
                return;
            }
            let (text, page_note) = forward_remote_pages(&state, &report, text).await;
            message_id = reply_id;
            let mut body = report_body(
                &ThreadReport::Finished {
                    message: Some(&text),
                },
                &thread_ref,
            );
            if let Some(note) = page_note {
                body.push_str("\n\n");
                body.push_str(&note);
            }
            (body, Some(prompt_key), text)
        }
        RemoteReport::Waiting => {
            // A screen wait its computer read (a usage limit, a sign-in, a screen question) has no
            // chat prompt: the report names that wait, keyed by its card, as a local thread's does.
            let read = crate::coordinators::remote_thread_read(&key);
            let card_key = read
                .as_ref()
                .and_then(|read| read["card"]["key"].as_str())
                .map(str::to_string);
            let asks = chat.as_ref().and_then(waiting_prompt).or_else(|| {
                wait_without_prompt(report.session.as_ref(), chat.is_some(), read.as_ref())
            });
            let Some((prompt_key, summary)) = asks else {
                if let Ok(mut memory) = memory.lock() {
                    memory.in_flight.remove(&key);
                }
                return;
            };
            if report.thread.reported_prompt_key.as_deref() == Some(prompt_key.as_str()) {
                if let Ok(mut memory) = memory.lock() {
                    memory.in_flight.remove(&key);
                }
                return;
            }
            let mut body = report_body(&ThreadReport::Waiting { prompt: &summary }, &thread_ref);
            if card_key.is_some() {
                body.push_str("\n\n");
                body.push_str(crate::coordinators::RELAYED_REPORT_NOTE);
            }
            (body, Some(prompt_key), summary)
        }
        RemoteReport::AgentChanged(ref change) => {
            // While the chat still ends with the old agent's words, which this report carries (or
            // with a reply already reported), that turn is over and is not reported again as a
            // finished one. A reply the new agent gave since is.
            if let Some(chat) = chat.as_ref() {
                let last = last_assistant_message(chat);
                let old_words = last.as_ref().is_some_and(|(_, text)| {
                    change
                        .last_words
                        .as_deref()
                        .is_some_and(|words| words.trim() == text.trim())
                });
                let reported = last
                    .as_ref()
                    .is_none_or(|(id, _)| id.is_some() && *id == report.thread.reported_message_id);
                if old_words || reported {
                    checked_marker = report.marker;
                }
                if old_words {
                    message_id = last.and_then(|(id, _)| id);
                }
            }
            (
                change.report(&thread_ref),
                None,
                change.last_words.clone().unwrap_or_default(),
            )
        }
        RemoteReport::WithoutAWord { .. } => (
            report_body(
                &ThreadReport::Finished {
                    message: report.thread.last_report.as_deref(),
                },
                &thread_ref,
            ),
            None,
            String::new(),
        ),
        RemoteReport::Closed => (
            report_body(&ThreadReport::Closed, &thread_ref),
            None,
            String::new(),
        ),
        RemoteReport::Undelivered(ref rows) => {
            let first = &rows[0];
            let count = rows.len();
            let short_reason =
                ghostex_gx_chat_core::transcript::delivery_notice::short_delivery_reason(
                    &first.reason,
                );
            let evidence = if count > 1 {
                format!(
                    "{count} messages were marked Not delivered on {}: {short_reason}",
                    report.computer.name
                )
            } else {
                format!(
                    "marked Not delivered on {}: {short_reason}",
                    report.computer.name
                )
            };
            (
                report_body(
                    &ThreadReport::Undelivered {
                        excerpt: &first.excerpt,
                        evidence: Some(&evidence),
                    },
                    &thread_ref,
                ),
                None,
                String::new(),
            )
        }
    };
    let sender = sender_for(&report);
    // CDXC:Coordinators 2026-12-12 DECISION (`Q1095 remote-quiet-finish` & `hold-polling-turns`):
    // Mirror v2 coordinator quiet-finish and held-polling suppression for remote threads:
    // (1) round-1 stall nudges stay silent in the passive digest; (2) in-between / polling turns
    // ("still building", "waiting on CI/TestFlight", no-ops) update the passive digest without
    // waking the v2 coordinator; (3) follow-up wrap-up turns on a remote thread whose attached
    // work items are already finished stay silent unless a blocker, error, PR, or page arrived.
    // v1 coordinators and all substantive finishes on open items keep waking immediately.
    // A held mid-work reply still moves its item's In progress line, as a local thread's does.
    let mut held_progress_reply: Option<String> = None;
    let page_failed = body.contains("could not publish a page");
    let turn_end = settle_remote_turn(&state, &report, chat.as_ref(), remote_page_forwarded).await;
    let suppress_digest: Option<String> = if let Some(end) = turn_end {
        use crate::coordinators::TurnEnd;
        match end {
            // An empty line: nobody is woken and nothing is noted.
            TurnEnd::Told if !page_failed => Some(String::new()),
            TurnEnd::Ask if !page_failed && ask_remote_worker(&state, &report).await => {
                Some(String::new())
            }
            _ => None,
        }
    } else {
        let coord_key = report.thread.coordinator_key();
        let check_state = state.clone();
        let coord_is_v2 = tokio::task::spawn_blocking(move || {
            open_gxserver_database(&check_state.paths)
                .map(|db| crate::coordinators::is_coordinator_v2(&db, &coord_key))
                .unwrap_or(false)
        })
        .await
        .unwrap_or(false);
        if !coord_is_v2 {
            None
        } else {
            match &report.kind {
                RemoteReport::Stalled { .. } if remote_stall_round1_nudged => Some(format!(
                    "Nudged quiet remote thread \"{}\" ({thread_ref}); will alert if still quiet next round",
                    sender.title
                )),
                RemoteReport::IdleCue { .. } if remote_stall_round1_nudged => Some(format!(
                    "Nudged idle remote thread \"{}\" ({thread_ref}); will alert if still idle next round",
                    sender.title
                )),
                RemoteReport::Finished | RemoteReport::TurnEnded { .. } => {
                    let has_page = remote_page_forwarded
                        || body.contains("could not publish a page")
                        || crate::visual_pages::has_page_blocks(&excerpt);
                    let urgent = crate::coordinators::report_needs_user_or_blocked(&excerpt)
                        || super::coordinator_runtime::reply_needs_coordinator_attention(
                            &excerpt, false,
                        );
                    if !has_page
                        && !urgent
                        && !remote_earlier_has_real
                        && !excerpt.trim().is_empty()
                        && (crate::coordinators::should_hold_finished_text(&excerpt)
                            || crate::coordinators::still_working_text_holds(&excerpt)
                            || (chat.as_ref().is_some_and(|chat| {
                                chat_answers(chat, crate::coordinators::is_reminder_text)
                            }) && crate::coordinators::reminder_answer_has_nothing_new(
                                &excerpt,
                            )))
                    {
                        held_progress_reply = Some(excerpt.clone());
                        let headline = crate::coordinators::report_headline(&excerpt, 140);
                        Some(format!(
                            "Remote thread \"{}\" still in progress: {headline}",
                            sender.title
                        ))
                    } else if !has_page
                        && !urgent
                        && !remote_earlier_has_real
                        && !crate::coordinators::reply_has_blocker_error_or_pr(&excerpt)
                    {
                        let check_state = state.clone();
                        let coord_key = report.thread.coordinator_key();
                        let th_key = key.clone();
                        let all_attached_done = tokio::task::spawn_blocking(move || {
                            let Ok(db) = open_gxserver_database(&check_state.paths) else {
                                return None;
                            };
                            let items = crate::coordinators::list_work_items(&db, &coord_key)
                                .unwrap_or_default();
                            let attached: Vec<_> = items
                                .iter()
                                .filter(|it| {
                                    it.dropped_at.is_none()
                                        && it.threads.iter().any(|t| {
                                            t.server_id.eq_ignore_ascii_case(&th_key.0)
                                                && t.project_id == th_key.1
                                                && t.session_id == th_key.2
                                        })
                                })
                                .collect();
                            if attached.is_empty() {
                                return None;
                            }
                            let any_open = attached.iter().any(|it| {
                                it.finished_at.is_none() && it.status != "finished"
                            });
                            if any_open {
                                return None;
                            }
                            attached
                                .iter()
                                .max_by_key(|it| it.number)
                                .map(|it| it.reference())
                        })
                        .await
                        .ok()
                        .flatten();
                        all_attached_done.map(|done_ref| {
                            let headline = crate::coordinators::report_headline(&excerpt, 120);
                            if headline.is_empty() {
                                format!(
                                    "Remote thread \"{}\" wrapped up after {done_ref} finished",
                                    sender.title
                                )
                            } else {
                                format!(
                                    "Remote thread \"{}\" wrapped up after {done_ref} finished: {headline}",
                                    sender.title
                                )
                            }
                        })
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }
    };
    // Re-read current remote-thread ownership and verify coordinator liveness/handoff right
    // before delivering so a late in-flight remote report never wakes a closed/retired copy or
    // reports to the old coordinator after an import/handoff (GitHub #1604).
    let live_delivery_target = {
        let check_state = state.clone();
        let check_key = key.clone();
        let expected_coord = report.thread.coordinator_key();
        tokio::task::spawn_blocking(move || {
            let Ok(db) = open_gxserver_database(&check_state.paths) else {
                return Some(expected_coord);
            };
            let current_coord = crate::coordinators::read_remote_thread(&db, &check_key)
                .ok()
                .flatten()
                .map(|row| row.coordinator_key())?;
            super::coordinator_runtime::resolve_live_report_target_with_db(
                &check_state,
                &db,
                &current_coord,
            )
        })
        .await
        .ok()
        .flatten()
    };
    let Some(delivery_coordinator) = live_delivery_target else {
        note_activity_checked(&state, &key, checked_marker).await;
        if let Ok(mut memory) = memory.lock() {
            memory.in_flight.remove(&report.thread.key());
        }
        return;
    };
    let sent = if let Some(line) = suppress_digest {
        let d_state = state.clone();
        let d_coord = delivery_coordinator.clone();
        let d_thread = key.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(db) = open_gxserver_database(&d_state.paths) {
                if let Some(reply) = held_progress_reply {
                    let _ = crate::coordinators::note_remote_thread_progress(
                        &db, &d_coord, &d_thread, &reply,
                    );
                }
                if !line.is_empty() {
                    crate::coordinators::record_coordinator_digest(&db, &d_coord, &line);
                }
            }
        })
        .await;
        true
    } else {
        let body = match turn_end {
            Some(crate::coordinators::TurnEnd::Silent) => {
                let wrote_before = report.thread.last_report.as_deref();
                let shown = match &report.kind {
                    RemoteReport::WithoutAWord { .. } => wrote_before,
                    _ => Some(excerpt.as_str()),
                };
                let note = crate::coordinators::silent_note(wrote_before, shown);
                format!("{body}\n\n{note}")
            }
            _ => body,
        };
        let message = agent_message(&sender, &body);
        let request_id = format!(
            "remote-thread:{}:{}:{}:{}",
            key.0,
            key.1,
            key.2,
            match (&report.kind, stall_due) {
                (RemoteReport::Stalled { .. }, Some(due)) =>
                    format!("stall:{}:{}", due.quiet_since, due.round),
                (RemoteReport::IdleCue { round, since, .. }, _) => format!("idle:{since}:{round}"),
                (RemoteReport::WithoutAWord { .. }, _) => format!(
                    "no-word:{}",
                    report.thread.reported_at.as_deref().unwrap_or("first")
                ),
                (RemoteReport::Undelivered(rows), _) => format!("undelivered:{}", rows[0].row_id),
                (RemoteReport::LongTask { due }, _) => format!("long:{}", due.since),
                (RemoteReport::AgentChanged(change), _) => format!("agent:{}", change.id),
                _ => prompt_key
                    .clone()
                    .or_else(|| message_id.as_deref().map(short_message_id))
                    .or_else(|| report.thread.reported_at.clone())
                    .unwrap_or_else(|| "first".to_string()),
            }
        );
        let ok = match super::coordinator_active_sends::send_settled(
            &state,
            &delivery_coordinator,
            &message,
            &request_id,
        )
        .await
        {
            Ok(()) => true,
            Err(error) => {
                super::coordinator_active_sends::log_deferred(
                    &state,
                    &delivery_coordinator,
                    &request_id,
                    Some(&report.computer.name),
                    &error,
                );
                false
            }
        };
        if let Ok(mut memory) = memory.lock() {
            if ok {
                memory.retry_after.remove(&coord_key_for_backoff);
            } else {
                const BACKOFF_MS: [i64; 4] = [10_000, 20_000, 40_000, 60_000];
                let entry = memory
                    .retry_after
                    .entry(coord_key_for_backoff.clone())
                    .or_insert((0, 0));
                let delay = BACKOFF_MS[(entry.0 as usize).min(BACKOFF_MS.len() - 1)];
                entry.0 = entry.0.saturating_add(1);
                entry.1 = now_ms() + delay;
            }
        }
        if turn_end.is_some() {
            let (words_state, words_key) =
                (state.clone(), crate::coordinators::remote_words_key(&key));
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(db) = open_gxserver_database(&words_state.paths) {
                    crate::coordinators::note_report_sent(&db, &words_key, ok);
                }
            })
            .await;
        }
        ok
    };
    if sent {
        note_activity_checked(&state, &key, checked_marker).await;
        if let RemoteReport::AgentChanged(change) = &report.kind {
            crate::coordinators::note_agent_change_told(&key, &change.id);
        }
    }
    let closed = matches!(report.kind, RemoteReport::Closed);
    let stalled = matches!(
        report.kind,
        RemoteReport::Stalled { .. }
            | RemoteReport::IdleCue { .. }
            | RemoteReport::WithoutAWord { .. }
            | RemoteReport::LongTask { .. }
    );
    if sent {
        if let Ok(mut memory) = memory.lock() {
            match &report.kind {
                RemoteReport::LongTask { .. } => {
                    if let Some(watch) = memory.long_tasks.get_mut(&key) {
                        watch.mark_reported();
                    }
                }
                RemoteReport::IdleCue { round, .. } => {
                    if let Some(watch) = memory.remote_idles.get_mut(&key) {
                        watch.reported_rounds = (*round).max(watch.reported_rounds);
                    }
                }
                RemoteReport::Finished | RemoteReport::TurnEnded { .. } => {
                    let answered = chat.as_ref().is_some_and(|chat| {
                        chat_answers(chat, crate::coordinators::is_job_reminder_text)
                    });
                    let cue =
                        crate::coordinators::classify_remote_idle_cue(&excerpt).or_else(|| {
                            (answered
                                && crate::coordinators::reminder_answer_has_nothing_new(&excerpt))
                            .then_some(crate::coordinators::REMOTE_WAITING_CUE)
                        });
                    // Its words say nothing about a worker that tells its coordinator itself.
                    if let Some(cue) = cue.filter(|_| turn_end.is_none()) {
                        memory.remote_idles.insert(
                            key.clone(),
                            RemoteIdleWatch {
                                since: now_ms(),
                                cue,
                                reported_rounds: 0,
                                answered,
                                saw_job: false,
                            },
                        );
                    } else {
                        memory.remote_idles.remove(&key);
                    }
                }
                _ => {}
            }
        }
    }
    let undelivered_ids: Vec<String> = match &report.kind {
        RemoteReport::Undelivered(rows) => rows.iter().map(|row| row.row_id.clone()).collect(),
        _ => Vec::new(),
    };
    if let (true, Ok(mut memory)) = (sent && !undelivered_ids.is_empty(), memory.lock()) {
        for row_id in &undelivered_ids {
            memory
                .undelivered_reported
                .insert((key.clone(), row_id.clone()));
        }
    }
    if sent {
        if let (Some(due), Ok(mut memory)) = (stall_due, memory.lock()) {
            if let Some(watch) = memory.stalls.get_mut(&key) {
                watch.mark_reported(due.quiet_since, due.round);
                if !stalled {
                    watch.mark_finished(due.rows);
                }
            }
        }
    }
    let settle_state = state.clone();
    let coordinator = report.thread.coordinator_key();
    let _ = tokio::task::spawn_blocking(move || {
        if !sent {
            return;
        }
        let Ok(db) = open_gxserver_database(&settle_state.paths) else {
            return;
        };
        if closed {
            let _ = set_remote_thread_resolved(&db, &key, true);
        } else if stalled || !undelivered_ids.is_empty() {
            // A stall report clears nothing the next finished report needs, and a message that
            // was not delivered leaves the thread as it was.
        } else {
            let _ = record_remote_thread_report(
                &db,
                &key,
                prompt_key.as_deref(),
                message_id.as_deref(),
                &excerpt,
            );
        }
        let repository = DomainRepository::new(&db, settle_state.metadata.server_id.as_str());
        let _ = schedule_presentation_session_delta(
            &settle_state,
            &db,
            &repository,
            &coordinator.0,
            &coordinator.1,
        );
    })
    .await;
    if let Ok(mut memory) = memory.lock() {
        memory.in_flight.remove(&report.thread.key());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_question_card_keeps_a_remote_thread_waiting() {
        for activity in ["working", "attention", "idle"] {
            let session = json!({
                "lifecycleState": "running", "activity": activity,
                "pendingQuestionCount": 0, "awaitingAnswer": true,
            });
            assert_eq!(
                observe_remote_session(Some(&session)),
                RemoteObservation::Waiting
            );
            assert_eq!(session["pendingQuestionCount"], 0);
        }
        assert_eq!(
            observe_remote_session(Some(&json!({
                "lifecycleState": "sleeping", "awaitingAnswer": true,
            }))),
            RemoteObservation::Sleeping
        );
    }

    #[test]
    fn a_thread_on_another_computer_is_read_from_its_presentation_row() {
        assert_eq!(observe_remote_session(None), RemoteObservation::Closed);
        let row = |value: Value| observe_remote_session(Some(&value));
        assert_eq!(
            row(json!({"lifecycleState": "running", "activity": "working"})),
            RemoteObservation::Working
        );
        assert_eq!(
            row(
                json!({"lifecycleState": "running", "activity": "attention", "pendingQuestionCount": 1})
            ),
            RemoteObservation::Waiting
        );
        assert_eq!(
            row(json!({"lifecycleState": "running", "activity": "idle", "awaitingApproval": true})),
            RemoteObservation::Waiting
        );
        assert_eq!(
            row(json!({"lifecycleState": "running", "activity": "attention"})),
            RemoteObservation::Idle
        );
        assert_eq!(
            row(json!({"lifecycleState": "sleeping"})),
            RemoteObservation::Sleeping
        );
        assert_eq!(
            row(json!({"lifecycleState": "stopped"})),
            RemoteObservation::Closed
        );
        assert_eq!(RemoteObservation::Idle.as_state(true), "working");
        assert_eq!(RemoteObservation::Idle.as_state(false), "finished");
    }

    #[test]
    fn the_report_carries_the_last_reply_or_the_question() {
        let chat = json!({"messages": [
            {"role": "user", "blocks": [{"type": "text", "text": "Do it"}]},
            {"role": "assistant", "blocks": [{"type": "text", "text": "First"}]},
            {"role": "tool", "blocks": [{"type": "tool-result", "output": "x"}]},
            {"id": "m2", "role": "assistant", "blocks": [{"type": "text", "text": "Done: all green."}]},
            {"role": "assistant", "queued": true, "blocks": [{"type": "text", "text": "not yet"}]},
        ]});
        assert_eq!(
            last_assistant_message(&chat),
            Some((Some("m2".to_string()), "Done: all green.".to_string()))
        );
        // The activity marker is the later of the two times, so it only moves forward.
        assert_eq!(
            activity_marker_ms(&json!({
                "meaningfulActivityAt": "2026-11-03T10:00:00.000Z",
                "lastActiveAt": "2026-11-03T10:00:05.000Z",
            })),
            Some(1_793_700_005_000)
        );
        assert_eq!(activity_marker_ms(&json!({})), None);
    }

    #[test]
    fn a_new_reply_is_reported_once_whether_or_not_a_pass_saw_the_turn_work() {
        let reply = |id: &str| Some((Some(id.to_string()), format!("reply {id}")));
        // A short turn that ended between two passes: never seen working, a new reply.
        assert_eq!(
            finished_reply(reply("m2"), Some("m1"), false),
            Some((Some("m2".to_string()), Some("reply m2".to_string())))
        );
        // The same reply again: nothing new to say.
        assert_eq!(finished_reply(reply("m2"), Some("m2"), false), None);
        // Seen working but no new reply: a finished report without its message.
        assert_eq!(
            finished_reply(reply("m2"), Some("m2"), true),
            Some((None, None))
        );
        assert_eq!(finished_reply(None, None, false), None);
        // The first reply of a thread that never reported.
        assert_eq!(
            finished_reply(reply("m1"), None, false),
            Some((Some("m1".to_string()), Some("reply m1".to_string())))
        );
        assert_eq!(last_assistant_message(&json!({"messages": []})), None);
        let (first_key, summary) =
            waiting_prompt(&json!({"prompt": {"kind": "unknown"}})).expect("a question");
        assert!(first_key.starts_with("prompt:"));
        assert!(!summary.is_empty());
        let (second_key, _) =
            waiting_prompt(&json!({"prompt": {"kind": "other"}})).expect("a question");
        assert_ne!(first_key, second_key, "a new question is reported again");
        assert_eq!(waiting_prompt(&json!({})), None);
    }

    #[test]
    fn a_compaction_after_the_last_reply_is_no_finished_turn() {
        let row = |role: &str, text: &str| json!({"role": role, "blocks": [{"type": "text", "text": text}]});
        let mut messages = vec![
            row("assistant", "Done: all green."),
            row("system", "Conversation compacted"),
            row("user", "<command-name>/compact</command-name>\n            <command-message>compact</command-message>\n            <command-args></command-args>"),
            row("user", "<local-command-stdout>Compacted PreCompact ['/opt/ghostex/gxserver/bin/gxserver' acp-claude-session-start] completed successfully\nPostCompact [GHOSTEX_AGENT='claude' /bin/bash '/home/u/.local/share/ghostex/hooks/agent-shell-notify.sh'] completed successfully: {\"continue\":true}</local-command-stdout>"),
        ];
        assert!(only_compacted_since_reply(&json!({ "messages": messages })));
        // A turn that ran and left no reply is still reported.
        messages.push(row("user", "Carry on"));
        assert!(!only_compacted_since_reply(
            &json!({ "messages": messages })
        ));
        assert!(!only_compacted_since_reply(
            &json!({ "messages": messages[..1] })
        ));
    }

    #[test]
    fn only_a_real_question_or_approval_is_reported_as_waiting() {
        let page = json!({"lifecycleState": "running", "activity": "idle", "pendingQuestionCount": 1, "nonCliMode": true});
        // A finished thread with an old open page while its chat can't be read (its link is back
        // from a restart): nothing is said, and the next pass reads it again.
        let idle = json!({"state": "finished", "wait": null, "needsApproval": false, "card": null});
        assert_eq!(wait_without_prompt(Some(&page), false, None), None);
        assert_eq!(wait_without_prompt(Some(&page), false, Some(&idle)), None);
        let asked = json!({"state": "waiting", "wait": {"kind": "question", "summary": "Asked a question"}, "card": null});
        assert_eq!(wait_without_prompt(Some(&page), false, Some(&asked)), None);
        // A Native chat in the middle of a command whose status only left "working".
        let native = json!({"lifecycleState": "running", "activity": "attention", "pendingQuestionCount": 0, "nonCliMode": true});
        let attention = json!({"state": "waiting", "wait": {"kind": "approval", "summary": "Waiting for approval"}, "needsApproval": true, "card": null});
        assert!(native_asks_nothing(Some(&native), Some(&attention)));
        assert_eq!(
            wait_without_prompt(Some(&native), true, Some(&attention)),
            None
        );
        // The same attention of a terminal chat is a prompt on its screen.
        let terminal = json!({"lifecycleState": "running", "activity": "attention", "pendingQuestionCount": 0});
        assert_eq!(
            wait_without_prompt(Some(&terminal), true, Some(&attention)),
            Some((
                "remote-question".to_string(),
                "Waiting for approval".to_string()
            ))
        );
        // Real waits, whether or not the chat could be read.
        let approval = json!({"lifecycleState": "running", "activity": "attention", "awaitingApproval": true, "nonCliMode": true});
        assert!(!native_asks_nothing(Some(&approval), Some(&attention)));
        assert!(wait_without_prompt(Some(&approval), false, None).is_some());
        let limit = json!({"state": "waiting", "wait": {"kind": "usageLimit", "summary": "Paused on usage limit"}, "card": null});
        assert_eq!(
            wait_without_prompt(Some(&native), true, Some(&limit)).map(|wait| wait.1),
            Some("Paused on usage limit".to_string())
        );
        let card = json!({"state": "waiting", "wait": {"kind": "question", "summary": "Which one?"}, "card": {"key": "k1"}});
        assert!(!native_asks_nothing(Some(&native), Some(&card)));
        assert_eq!(
            wait_without_prompt(Some(&native), false, Some(&card)),
            Some(("relay:k1".to_string(), "Which one?".to_string()))
        );
    }
}

#[cfg(test)]
mod idle_cue_tests {
    use super::*;

    fn watch(answered: bool) -> RemoteIdleWatch {
        RemoteIdleWatch {
            since: 0,
            cue: crate::coordinators::REMOTE_WAITING_CUE,
            reported_rounds: 0,
            answered,
            saw_job: false,
        }
    }

    #[test]
    fn a_remote_thread_is_reminded_once_until_its_job_ends() {
        let round = crate::coordinators::idle_round_ms();
        assert_eq!(watch(false).due(false, false, round), Some(1));
        assert_eq!(watch(true).due(false, false, 20 * round), None);
        // Its script runs for hours, then ends: a round later it is reminded.
        let mut waits = watch(true);
        assert_eq!(waits.due(false, true, 20 * round), None);
        assert_eq!(waits.due(false, false, 20 * round + 1), None);
        assert_eq!(waits.due(false, false, 21 * round), Some(1));
        // A script left behind does not hide a thread that stopped mid-task.
        let mut stopped = RemoteIdleWatch {
            cue: "said it was about to continue and stopped",
            ..watch(true)
        };
        assert_eq!(stopped.due(false, true, round), Some(1));
    }

    #[test]
    fn the_newest_prompt_says_what_a_chat_answered() {
        let user = |text: &str| json!({"role": "user", "blocks": [{"type": "text", "text": text}]});
        let result = json!({"role": "user", "blocks": [{"type": "tool-result"}]});
        let reminder = format!(
            "{}\n\n<ghostex-system>",
            crate::coordinators::IDLE_NUDGE_MESSAGE
        );
        let chat = json!({"messages": [user("Build it"), user(&reminder), result]});
        assert!(chat_answers(
            &chat,
            crate::coordinators::is_job_reminder_text
        ));
        let chat = json!({"messages": [user(&reminder), user("Build it")]});
        assert!(!chat_answers(
            &chat,
            crate::coordinators::is_job_reminder_text
        ));
    }
}
