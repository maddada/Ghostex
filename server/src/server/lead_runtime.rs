//! The lead link watcher: every two seconds it looks at each session linked to a lead and tells
//! the lead when a turn the lead started finished, when the session waits on an answer or goes
//! quiet during that turn, and when it was closed before reporting.
//!
//! CDXC:LeadLinks 2026-11-20 WHY:
//! GitHub #678's reporter ran a watcher every 5 minutes that read every session a lead started and
//! told the lead when one stopped without reporting; it saw "stopped" only, about 10 minutes late.
//! gxserver already knows each session's state, so it watches and the lead only wakes for a report,
//! as the coordinator supervisor does for threads (coordinator_runtime/). It is kept apart from
//! that supervisor on purpose: a linked session is an ordinary session (no Mark Done, no board, no
//! relayed cards, no nudges from here; the sidebar-wide stuck watch keeps its red dot), and only a
//! turn the lead started is reported (`owedSince`, set when the lead's own send reached it), so the
//! user's own conversation with a linked session never reaches the lead. A report is settled only
//! after the send succeeded, so a restart or a busy lead delays one but never loses or repeats it.
//! SEE-ALSO: server/src/agents/lead_links/ (records, endpoint, presentation),
//! server/src/session_chat_send/send_reopen.rs (the lead's send marks the turn owed),
//! server/src/server/session_stall_runtime.rs (the quiet clock read here).

mod remote;

use super::*;

use super::coordinator_runtime::{forget_opencode_wait, opencode_file, OpenCodeFile};
use crate::agents::lead_links::{
    earlier_lead_turn_replies, lead_message_after_report, lead_turn, lead_turn_continued,
    list_lead_links, list_remote_lead_links, load_lead_held_reports, mark_lead_continuation,
    mark_lead_message_owed, read_lead_link, read_remote_lead_link, remove_lead_link,
    save_lead_held_reports_versioned, set_link_observed_working, settle_finished, settle_quiet,
    settle_waiting, starts_with_marker, update_remote_lead_link, LeadLink, RemoteLeadKey,
    RemoteLeadLink, TurnRow, LEAD_TURN_SLACK_MS,
};
use crate::coordinators::{
    agent_message, append_held_reports, classify_thread_session, held_report_idle_flush_ms,
    held_report_max_age_ms, idle_flush_report_body, report_body, report_needs_user_or_blocked,
    should_hold_finished_text, HeldThreadReport, SessionKey, ThreadProgress, ThreadReport,
    ThreadState,
};
use crate::presentation::effective_lifecycle_state;
use crate::session_chat::SessionChatTurnLifecycleState;

use super::coordinator_compaction::is_holding_reports;
use super::coordinator_remote_runtime::{
    activity_marker_ms, last_assistant_message, observe_remote_session, remote_rpc,
    wait_without_prompt, waiting_prompt, RemoteObservation,
};
use super::coordinator_runtime::{
    agent_names, send_to_coordinator, session_sender, waiting_report_prompt,
};

const TICK: Duration = Duration::from_secs(2);
const REMOTE_TICK: Duration = Duration::from_secs(3);
/// A linked session must stay out of work this long before its turn counts as finished: hooks can
/// dip between tool calls.
const FINISH_STABILITY_MS: i64 = 4_000;
/// How long a linked session stays closed before an owed report says so.
const CLOSED_GRACE_MS: i64 = 60_000;
/// After a failed send to a lead, its reports wait this long before the next try.
const RETRY_AFTER_MS: i64 = 30_000;
/// A session's activity stamp may lead the lead's `owedSince` by the send's own time.
const ACTIVITY_SLACK_MS: i64 = 30_000;

/// A led session's own wait for its OpenCode file, apart from the one its coordinator keeps.
fn lead_wait_key(key: &SessionKey) -> SessionKey {
    (format!("lead:{}", key.0), key.1.clone())
}

/// Transcript rows read per page, and the most pages read back for the lead's message.
const TURN_PAGE_ROWS: usize = 200;
const TURN_MAX_PAGES: usize = 25;

/// A linked session's transcript rows from the lead's turn on, kept while the file is unchanged.
#[derive(Default)]
struct TurnCache {
    path: crate::coordinators::ThreadTranscriptPath,
    /// The file's length and modification time, and the `owedSince` the rows were read for.
    read_for: Option<((u64, Option<std::time::SystemTime>), i64)>,
    rows: Vec<TurnRow>,
    /// From the same tail page as the newest words, never from an older page.
    lifecycle: Option<SessionChatTurnLifecycleState>,
}

/// BLOCKING (transcript reads, only when the file changed). The transcript's rows back to the
/// lead's message: page by page from the end until a row older than `owed_ms` minus the slack, or
/// `TURN_MAX_PAGES` pages.
///
/// CDXC:LeadLinks 2026-11-20 FIX:
/// Opus re-review of #678 (the blocker): the lead's message was looked for in the newest 60 rows
/// only, and every tool call and result is a row, so a real turn (hundreds of rows) never found it
/// and was never reported. The rows are now read back in pages (`before_offset`, as
/// session_chat_history.rs reads them) until they reach the time of the lead's message.
fn lead_turn_rows(cache: &mut TurnCache, session: &Value, owed_ms: i64) -> Vec<TurnRow> {
    use crate::session_chat_tail::{read_session_chat_tail_page_local, SessionChatTailPage};
    let Some(agent) =
        crate::coordinators::resolve_thread_transcript_local(session, &mut cache.path)
    else {
        return Vec::new();
    };
    let Some(path) = cache.path.file().map(std::path::Path::to_path_buf) else {
        return Vec::new();
    };
    let Some(stamp) = std::fs::metadata(&path)
        .ok()
        .map(|metadata| (metadata.len(), metadata.modified().ok()))
    else {
        return Vec::new();
    };
    if cache.read_for == Some((stamp, owed_ms)) {
        return cache.rows.clone();
    }
    let floor = owed_ms - LEAD_TURN_SLACK_MS;
    let mut messages = Vec::new();
    let mut before = None;
    for _ in 0..TURN_MAX_PAGES {
        let Ok(page_arc) = read_session_chat_tail_page_local(agent, &path, TURN_PAGE_ROWS, before)
        else {
            break;
        };
        let SessionChatTailPage::Page {
            messages: page,
            lifecycle,
            has_more,
            before_offset,
            ..
        } = &*page_arc
        else {
            break;
        };
        if before.is_none() {
            cache.lifecycle = lifecycle.as_ref().map(|turn| turn.state);
        }
        let reached = page
            .iter()
            .find_map(|message| message.timestamp)
            .is_some_and(|at| at < floor);
        let mut older = page.clone();
        older.append(&mut messages);
        messages = older;
        if reached || !*has_more {
            break;
        }
        before = Some(*before_offset);
    }
    cache.rows = turn_rows(&messages);
    cache.read_for = Some((stamp, owed_ms));
    cache.rows.clone()
}

/// The openings of user rows nobody typed: Ghostex's notes, a slash command's echo and output, a
/// background job's notice. Anything else is a message, even one that starts with a tag
/// (`<task>…`).
///
/// CDXC:LeadLinks 2026-11-20 FIX: Opus re-review of #678: every user row starting with `<` was
/// skipped, so a lead message that opened with a tag was never matched and its turn never
/// reported.
const WRAPPER_OPENINGS: &[&str] = &[
    "<ghostex-system>",
    "<command-name>",
    "<command-message>",
    "<command-args>",
    "<local-command",
    "<task-notification>",
    "<system-reminder>",
    "<scheduled-wakeup>",
];

/// A background job or sub-agent the agent started handed its result back to it
/// (`lead_turn_continued`).
///
/// CDXC:LeadLinks 2026-12-10 FIX:
/// GitHub #1529: Claude Code injects a background sub-agent's result as a user row
/// `<agent-message from="…">` while the agent keeps working in the same turn. That row read as
/// someone typing, so the lead's turn stopped at the first one and its report quoted the progress
/// line written before it instead of the turn's real final message (10 lost hand-ins in 630
/// reports). It is the agent's own work, like `<task-notification>`, never a turn boundary.
const HAND_BACK_OPENINGS: &[&str] = &["<task-notification>", "<agent-message", "<teammate-message"];

fn is_hand_back(text: &str) -> bool {
    HAND_BACK_OPENINGS
        .iter()
        .any(|opening| text.starts_with(opening))
}

fn is_wrapper(text: &str) -> bool {
    WRAPPER_OPENINGS
        .iter()
        .any(|opening| text.starts_with(opening))
}

/// A transcript's rows as `lead_turn_reply` reads them: what someone typed (a tool result, a
/// background job's notice or a Ghostex note is nobody's message) and the agent's words.
///
/// CDXC:LeadLinks 2026-11-25 WHY:
/// GitHub #755: Claude Code gets `agents send --with-next` notes inside the releasing message's
/// `<ghostex-system>` block, after the sender block (session_chat_send/with_next.rs). The lead's
/// message is found by its sender block ending the row, so that block hid it: the turn was
/// reported with the previous turn's words when the lead's last message was under 30 seconds
/// older, and otherwise never, with `reportOwed` left on. A user row is read as what was sent,
/// without Ghostex's blocks, the way every chat shows it.
fn turn_rows(messages: &[crate::session_chat::SessionChatMessage]) -> Vec<TurnRow> {
    use crate::session_chat::{SessionChatBlock, SessionChatRole};
    messages
        .iter()
        .filter(|message| !message.queued)
        .filter_map(|message| {
            let text = message
                .blocks
                .iter()
                .filter_map(|block| match block {
                    SessionChatBlock::Text { text } => Some(text.trim()),
                    _ => None,
                })
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
            // A tool call or result is the agent's own work inside a turn: a message folded into a
            // running turn follows one, while a turn that ended has words last
            // (`earlier_lead_turn_replies`).
            let work = message.blocks.iter().any(|block| {
                matches!(
                    block,
                    SessionChatBlock::ToolCall { .. } | SessionChatBlock::ToolResult { .. }
                )
            });
            match message.role {
                SessionChatRole::User if work && text.is_empty() => Some(TurnRow {
                    user: false,
                    text: String::new(),
                    at: message.timestamp,
                    hand_back: false,
                    wake_up: false,
                    work: true,
                }),
                SessionChatRole::User if is_hand_back(&text) => Some(TurnRow {
                    user: false,
                    text: String::new(),
                    at: message.timestamp,
                    hand_back: true,
                    wake_up: false,
                    work: false,
                }),
                // Another row nobody typed: it starts a turn that is not the lead's
                // (`lead_turn_continued`). A reminder row starts nothing.
                SessionChatRole::User if is_wrapper(&text) => {
                    (!text.starts_with("<system-reminder>")).then_some(TurnRow {
                        user: false,
                        text: String::new(),
                        at: message.timestamp,
                        hand_back: false,
                        wake_up: true,
                        work: false,
                    })
                }
                SessionChatRole::User if !text.is_empty() => Some(TurnRow {
                    user: true,
                    text: ghostex_gx_chat_core::session::appended_notes::without_notes(&text),
                    at: message.timestamp,
                    hand_back: false,
                    wake_up: false,
                    work: false,
                }),
                SessionChatRole::Assistant if !text.is_empty() || work => Some(TurnRow {
                    user: false,
                    text,
                    at: message.timestamp,
                    hand_back: false,
                    wake_up: false,
                    work,
                }),
                _ => None,
            }
        })
        .collect()
}

#[derive(Default)]
struct WatchMemory {
    /// When each owed link was first seen out of work since it last worked.
    idle_since: HashMap<SessionKey, i64>,
    /// When each owed link's session was first seen closed.
    closed_since: HashMap<SessionKey, i64>,
    /// Links with a report being sent right now.
    in_flight: HashSet<SessionKey>,
    /// Per-(lead, worker) retry backoff after a failed send, so one failing delivery never blocks
    /// another worker reporting to the same lead.
    retry_at: HashMap<(SessionKey, SessionKey), i64>,
    /// The send id of each report still on its way, so a retried report is the same send.
    send_ids: HashMap<(SessionKey, String), String>,
    /// Each owed link's transcript tail, read again only when the file changed.
    transcripts: HashMap<SessionKey, TurnCache>,
    /// Held in-between turns (no result signal) persisted under `leads.heldReports.v1`.
    held_reports: HashMap<SessionKey, Vec<HeldThreadReport>>,
    /// Monotonic save generation for `held_reports`.
    held_reports_version: u64,
    /// The lead each worker's `held_reports` were held for. A worker moved to another lead keeps
    /// its key, so its held progress is dropped then instead of reaching the new lead. Not
    /// saved: reports loaded at start count as held for the lead the worker has then.
    held_for_lead: HashMap<SessionKey, SessionKey>,
    /// The reply each owed link's turn had when it first passed the finish check, with the
    /// `owedSince` (ms) it was read for: every later try sends that same reply.
    ///
    /// CDXC:LeadLinks 2026-11-21 FIX:
    /// Opus re-review of #701: the reply was read again on every try, and a sub-lead counts its
    /// own linked sessions' reports as part of its turn (`lead_turn`), so when the report waited
    /// (its lead closed, a failed send retried) and a worker's report started a later turn of the
    /// sub-lead's own, the main lead got that later turn's last words instead. The reply found when
    /// the turn first looked finished (after `FINISH_STABILITY_MS`, also while the lead is closed)
    /// is kept until it is delivered, with the earlier turns that ride along with it
    /// (`earlier_lead_turn_replies`).
    finished_replies: HashMap<SessionKey, (i64, FinishedReply)>,
    /// Links whose lead was told that OpenCode did not give the finished turn's text, with the
    /// `owedSince` (ms) it was told for. The turn stays owed, so the text still goes out when
    /// OpenCode answers again.
    unread_told: HashMap<SessionKey, i64>,
}

/// A finished lead turn's report as first read: its reply, the reply's time, and the final
/// messages of earlier lead turns that ended unreported.
#[derive(Clone)]
struct FinishedReply {
    message: String,
    reply_at: Option<i64>,
    earlier: Vec<String>,
}

enum LeadReport {
    Finished {
        message: String,
        /// When the transcript says the reply was written (ms), when it says.
        reply_at: Option<i64>,
        /// Final messages of earlier lead turns that ended without a report of their own.
        earlier: Vec<String>,
        /// Held in-between progress turns folded into this real result.
        held: Vec<HeldThreadReport>,
    },
    /// Flush of held in-between updates after idle/max-age timeout so nothing is ever lost.
    HeldFlush {
        held: Vec<HeldThreadReport>,
    },
    Waiting {
        key: String,
        summary: String,
        /// True when Ghostex already surfaced a relayed approval card in the lead chat.
        relayed: bool,
    },
    Quiet {
        since: i64,
        minutes: i64,
    },
    /// It finished its turn, but OpenCode did not give its final message. Settles nothing.
    Unread {
        owed_ms: i64,
    },
    Closed {
        held: Vec<HeldThreadReport>,
    },
    /// It was made a coordinator or a coordinator's thread, which ended the link.
    Ended {
        held: Vec<HeldThreadReport>,
    },
}

impl LeadReport {
    fn is_urgent(&self) -> bool {
        match self {
            LeadReport::Waiting { .. } | LeadReport::Closed { .. } | LeadReport::Ended { .. } => {
                true
            }
            LeadReport::Finished { message, .. } => report_needs_user_or_blocked(message),
            LeadReport::Quiet { .. } | LeadReport::Unread { .. } | LeadReport::HeldFlush { .. } => {
                false
            }
        }
    }
}

struct Delivery {
    link: LeadLink,
    report: LeadReport,
    sender: crate::coordinators::MessageSender,
    /// The linked session's row is gone (deleted, or restored under a new id before the restore
    /// carried links): the link ends once this report is delivered.
    ends_link: bool,
}

fn persist_held_reports(paths: &crate::paths::GxserverPaths, memory: &mut WatchMemory) {
    memory.held_reports_version = memory.held_reports_version.saturating_add(1);
    if let Ok(db) = open_gxserver_database(paths) {
        let _ = save_lead_held_reports_versioned(
            &db,
            &memory.held_reports,
            memory.held_reports_version,
        );
    }
}

fn has_background_work(session: &Value) -> bool {
    crate::presentation::session_background_work_detected_at(session).is_some()
}

pub(crate) fn start_lead_runtime(state: Arc<AppState>) {
    let mut initial = WatchMemory::default();
    if let Ok(db) = open_gxserver_database(&state.paths) {
        initial.held_reports = load_lead_held_reports(&db);
    }
    let memory = Arc::new(Mutex::new(initial));
    let mut shutdown = state.shutdown_tx.subscribe();
    let local_state = state.clone();
    tokio::spawn(async move {
        let mut clock = crate::ticks::steady_interval(TICK);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = clock.tick() => {}
            }
            let (ticking, ticking_memory) = (local_state.clone(), memory.clone());
            let deliveries = tokio::task::spawn_blocking(move || tick(&ticking, &ticking_memory))
                .await
                .unwrap_or_default();
            for delivery in deliveries {
                tokio::spawn(deliver(local_state.clone(), memory.clone(), delivery));
            }
        }
    });
    remote::start_remote_lead_runtime(state);
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn iso_ms(value: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.timestamp_millis())
}

fn running_or_sleeping(session: &Value) -> bool {
    matches!(
        effective_lifecycle_state(session).as_str(),
        "running" | "sleeping"
    )
}

/// A link whose lead or linked session became a coordinator or a coordinator's thread since is
/// dropped: those have threads, and one session can't report two ways.
fn became_coordinator_side(db: &rusqlite::Connection, key: &SessionKey) -> bool {
    crate::coordinators::read_coordinator(db, &key.0, &key.1)
        .ok()
        .flatten()
        .is_some()
        || crate::coordinators::read_thread(db, &key.0, &key.1)
            .ok()
            .flatten()
            .is_some()
}

fn settle_report(
    state: &AppState,
    db: &rusqlite::Connection,
    link: &LeadLink,
    finished: Option<Option<i64>>,
    reason: &'static str,
) {
    let settled = settle_finished(db, &link.key(), finished).is_ok();
    let _ = state.logger.log_routine(
        crate::logging::DiagnosticLogScenario::ServerLifecycle,
        GxserverLogInput {
            level: if settled {
                LogLevel::Info
            } else {
                LogLevel::Warn
            },
            event: "leadReportSettlement".to_string(),
            server_id: Some(state.metadata.server_id.clone()),
            request_id: None,
            client: None,
            duration_ms: None,
            error: None,
            details: Some(json!({
                "leadSessionId": link.lead_session_id,
                "linkedSessionId": link.session_id,
                "replyAt": finished.flatten(),
                "reason": reason,
                "settled": settled,
            })),
        },
    );
}

/// BLOCKING (database, and a transcript tail read for an owed link that went idle).
fn tick(state: &AppState, memory: &Mutex<WatchMemory>) -> Vec<Delivery> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let Ok(links) = list_lead_links(&db) else {
        return Vec::new();
    };
    let Ok(mut memory) = memory.lock() else {
        return Vec::new();
    };
    let keys = links.iter().map(LeadLink::key).collect::<HashSet<_>>();
    memory.idle_since.retain(|key, _| keys.contains(key));
    memory.closed_since.retain(|key, _| keys.contains(key));
    memory.transcripts.retain(|key, _| keys.contains(key));
    memory.finished_replies.retain(|key, _| keys.contains(key));
    memory.unread_told.retain(|key, _| keys.contains(key));
    // CDXC:LeadLinks 2026-11-20 FIX: Opus review of #678, finding 9: the send ids of reports and
    // the retry clocks of leads that went away were kept for good.
    let leads = links.iter().map(LeadLink::lead_key).collect::<HashSet<_>>();
    memory.send_ids.retain(|(key, _), _| keys.contains(key));
    memory
        .retry_at
        .retain(|(lead, worker), _| leads.contains(lead) && keys.contains(worker));
    let lead_of = links
        .iter()
        .map(|link| (link.key(), link.lead_key()))
        .collect::<HashMap<_, _>>();
    let held_before = memory.held_reports.len();
    let mut held_for_lead = std::mem::take(&mut memory.held_for_lead);
    memory.held_reports.retain(|key, _| {
        let Some(lead) = lead_of.get(key) else {
            return false;
        };
        held_for_lead
            .entry(key.clone())
            .or_insert_with(|| lead.clone())
            == lead
    });
    held_for_lead.retain(|key, _| memory.held_reports.contains_key(key));
    memory.held_for_lead = held_for_lead;
    if memory.held_reports.len() != held_before {
        persist_held_reports(&state.paths, &mut memory);
    }
    if links.is_empty() {
        return Vec::new();
    }
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let now = now_ms();
    let now_iso = crate::presentation::now_iso();
    let mut names: Option<HashMap<String, String>> = None;
    let mut projects: HashMap<String, Option<Value>> = HashMap::new();
    let mut deliveries = Vec::new();
    for link in links {
        let key = link.key();
        let lead_key = link.lead_key();
        let lead = repository
            .get_session(&lead_key.0, &lead_key.1)
            .ok()
            .flatten();
        let retry_key = (lead_key.clone(), key.clone());
        // The linked session was made a coordinator or a coordinator's thread: it reports another
        // way now, and its lead is told the link ended (Opus review of #678, finding 9).
        let linked_turned = became_coordinator_side(&db, &key);
        if linked_turned
            && lead.as_ref().is_some_and(running_or_sleeping)
            && !became_coordinator_side(&db, &lead_key)
        {
            if !memory.in_flight.contains(&key)
                && !memory.retry_at.get(&retry_key).is_some_and(|at| now < *at)
            {
                if let Some(session) = repository.get_session(&key.0, &key.1).ok().flatten() {
                    let sender = sender_of(
                        state,
                        &repository,
                        &mut projects,
                        &mut names,
                        &session,
                        &key,
                    );
                    let held = memory.held_reports.get(&key).cloned().unwrap_or_default();
                    memory.in_flight.insert(key.clone());
                    deliveries.push(Delivery {
                        link,
                        report: LeadReport::Ended { held },
                        sender,
                        ends_link: true,
                    });
                    continue;
                }
            } else {
                continue;
            }
        }
        // A lead that is gone for good, or either side turned coordinator: the link ends.
        if lead.is_none() || became_coordinator_side(&db, &lead_key) || linked_turned {
            let _ = remove_lead_link(&db, &key.0, &key.1);
            if memory.held_reports.remove(&key).is_some() {
                persist_held_reports(&state.paths, &mut memory);
            }
            for (project_id, session_id) in [&key, &lead_key] {
                let _ = schedule_presentation_session_delta(
                    state,
                    &db,
                    &repository,
                    project_id,
                    session_id,
                );
            }
            continue;
        }
        // A closed lead has nobody to report to; its reports wait until it is resumed. The turn is
        // still watched, so its reply is kept as it was when it finished (`finished_replies`).
        let lead_open = lead.as_ref().is_some_and(running_or_sleeping);
        // The compaction tracker's hold only (leads are tracked like coordinators): it also
        // ends at the five-minute cap, while a stuck compacting marker would hold forever.
        let lead_compacting = is_holding_reports(&lead_key);
        if memory.in_flight.contains(&key)
            || memory.retry_at.get(&retry_key).is_some_and(|at| now < *at)
        {
            continue;
        }
        let session = repository.get_session(&key.0, &key.1).ok().flatten();
        // CDXC:LeadLinks 2026-11-20 FIX: Opus review of #678, finding 7: a link whose linked
        // session's row is gone stayed for good (the lead's count, its Stop leading label, and an
        // unlink by a ref that no longer resolves). It ends now: at once when nothing is owed,
        // after its "closed" report when a turn is.
        let gone = session.is_none();
        // Only a turn the lead started is reported; the user's own turns stay with them.
        let Some(owed_ms) = link.owed_since.as_deref().and_then(iso_ms) else {
            memory.idle_since.remove(&key);
            memory.closed_since.remove(&key);
            memory.finished_replies.remove(&key);
            forget_opencode_wait(&lead_wait_key(&key));
            // Flush any held in-between reports on close, idle timeout, or max age so nothing is lost.
            if let Some(held) = memory
                .held_reports
                .get(&key)
                .filter(|list| !list.is_empty())
                .cloned()
            {
                let oldest = held.first().map(|h| h.held_at_ms).unwrap_or(now);
                let newest = held.last().map(|h| h.held_at_ms).unwrap_or(now);
                let session_stopped = gone
                    || session
                        .as_ref()
                        .is_some_and(|s| effective_lifecycle_state(s) == "stopped");
                let bg_active = session.as_ref().is_some_and(has_background_work);
                let due = session_stopped
                    || now - oldest >= held_report_max_age_ms()
                    || (!bg_active && now - newest >= held_report_idle_flush_ms());
                if due && lead_open && (!lead_compacting || session_stopped) {
                    let sender = match &session {
                        Some(session) => {
                            sender_of(state, &repository, &mut projects, &mut names, session, &key)
                        }
                        None => crate::coordinators::MessageSender {
                            session_id: key.1.clone(),
                            global_ref: crate::ids::create_global_session_ref(
                                state.metadata.server_id.as_str(),
                                &key.0,
                                &key.1,
                            ),
                            ..Default::default()
                        },
                    };
                    memory.in_flight.insert(key.clone());
                    deliveries.push(Delivery {
                        link,
                        report: LeadReport::HeldFlush { held },
                        sender,
                        ends_link: gone,
                    });
                    continue;
                }
            }
            if gone {
                let _ = remove_lead_link(&db, &key.0, &key.1);
                let _ = schedule_presentation_session_delta(
                    state,
                    &db,
                    &repository,
                    &lead_key.0,
                    &lead_key.1,
                );
            } else if let Some(owed_again) = session
                .as_ref()
                .filter(|session| running_or_sleeping(session))
                .and_then(|session| continued_after_report(state, &db, &mut memory, &link, session))
            {
                match owed_again {
                    // Owed again from the same lead message: the next ticks report it as usual.
                    OwedAgain::Continued(reported_owed) => {
                        let _ = mark_lead_continuation(&db, &key, &reported_owed);
                    }
                    OwedAgain::LeadSent {
                        reported_owed,
                        owed_since,
                    } => {
                        let _ = mark_lead_message_owed(&db, &key, &reported_owed, &owed_since);
                    }
                }
            }
            continue;
        };
        let lifecycle = session
            .as_ref()
            .map(effective_lifecycle_state)
            .unwrap_or_else(|| "stopped".to_string());
        if lifecycle == "stopped" {
            memory.idle_since.remove(&key);
            let since = *memory.closed_since.entry(key.clone()).or_insert(now);
            if lead_open && now - since >= CLOSED_GRACE_MS {
                let sender = match &session {
                    Some(session) => {
                        sender_of(state, &repository, &mut projects, &mut names, session, &key)
                    }
                    None => crate::coordinators::MessageSender {
                        session_id: key.1.clone(),
                        global_ref: crate::ids::create_global_session_ref(
                            state.metadata.server_id.as_str(),
                            &key.0,
                            &key.1,
                        ),
                        ..Default::default()
                    },
                };
                let held = memory.held_reports.get(&key).cloned().unwrap_or_default();
                memory.in_flight.insert(key.clone());
                deliveries.push(Delivery {
                    link,
                    report: LeadReport::Closed { held },
                    sender,
                    ends_link: gone,
                });
            }
            continue;
        }
        memory.closed_since.remove(&key);
        let Some(session) = session else {
            continue;
        };
        if !running_or_sleeping(&session) {
            continue;
        }
        let as_run = ThreadProgress {
            resolved: false,
            has_run: true,
        };
        let hook_state = classify_thread_session(Some(&session), as_run, &now_iso, false);
        let lead_ref = crate::ids::create_global_session_ref(
            state.metadata.server_id.as_str(),
            &lead_key.0,
            &lead_key.1,
        );
        // The lead's turn as the transcript shows it, read only where a report could go out.
        let own_linked_refs = own_linked_refs(state, &db, &key);
        let lead_turn_now = |memory: &mut WatchMemory| {
            let rows = lead_turn_rows(
                memory.transcripts.entry(key.clone()).or_default(),
                &session,
                owed_ms,
            );
            lead_turn(&rows, &lead_ref, &own_linked_refs, owed_ms)
        };
        let report = match hook_state {
            ThreadState::Working => {
                memory.idle_since.remove(&key);
                memory.unread_told.remove(&key);
                forget_opencode_wait(&lead_wait_key(&key));
                if !link.observed_working {
                    let _ = set_link_observed_working(&db, &key, true);
                }
                crate::coordinators::session_quiet(&key.0, &key.1)
                    .filter(|quiet| quiet.stalled)
                    .filter(|_| lead_open)
                    .filter(|quiet| link.reported_quiet_since != Some(quiet.quiet_since))
                    // Only while it works on the lead's turn, not on the user's own.
                    .filter(|_| lead_turn_now(&mut memory).is_some_and(|turn| !turn.user_after))
                    .map(|quiet| LeadReport::Quiet {
                        since: quiet.quiet_since,
                        minutes: crate::coordinators::minutes_of(now - quiet.quiet_since).max(1),
                    })
            }
            ThreadState::Waiting => {
                memory.idle_since.remove(&key);
                let (prompt_key, summary) = waiting_report_prompt(&session);
                let relayed = crate::coordinators::relay_card(&session).is_some();
                // Only a question of the lead's turn, never one of the user's own.
                (lead_open
                    && link.reported_prompt_key.as_deref() != Some(prompt_key.as_str())
                    && lead_turn_now(&mut memory).is_some_and(|turn| !turn.user_after))
                .then_some(LeadReport::Waiting {
                    key: prompt_key,
                    summary,
                    relayed,
                })
            }
            ThreadState::Finished | ThreadState::Sleeping => {
                let since = *memory.idle_since.entry(key.clone()).or_insert(now);
                if now - since < FINISH_STABILITY_MS {
                    None
                } else {
                    // The reply to the lead's own message (`lead_turn_reply`): a turn too short for
                    // a tick to see it working still counts, and a turn the user started after it
                    // is never the one sent.
                    // Nothing moved since the lead's message: no reply to read yet (Opus review of
                    // #678, finding 9). A row with no activity stamp is read anyway.
                    let kept = memory
                        .finished_replies
                        .get(&key)
                        .filter(|(owed, _)| *owed == owed_ms)
                        .map(|(_, reply)| reply.clone());
                    let mut unread = None;
                    let reply = kept.or_else(|| {
                        let moved = super::coordinator_remote_runtime::activity_marker_ms(&session)
                            .is_none_or(|at| at + ACTIVITY_SLACK_MS >= owed_ms);
                        if !moved {
                            return None;
                        }
                        match opencode_file(
                            &session,
                            &lead_wait_key(&key),
                            Some(owed_ms),
                            hook_state == ThreadState::Sleeping,
                        ) {
                            OpenCodeFile::Current => {}
                            OpenCodeFile::Pending => return None,
                            OpenCodeFile::GaveUp => {
                                unread = (memory.unread_told.get(&key) != Some(&owed_ms))
                                    .then_some(LeadReport::Unread { owed_ms });
                                return None;
                            }
                        }
                        let cache = memory.transcripts.entry(key.clone()).or_default();
                        let rows = lead_turn_rows(cache, &session, owed_ms);
                        // CDXC:LeadLinks 2026-12-21 WHY: #1980. Idle can outlast the stability
                        // window while the rollout still ends in commentary. Wait for Codex's
                        // terminal event in that same read before caching or filtering any reply.
                        // A Stop hook alone can arrive before the final words reach disk.
                        let turn = lead_turn(&rows, &lead_ref, &own_linked_refs, owed_ms)?;
                        if link.report_marker.is_some()
                            && crate::acp::session_acp_family(&session).as_deref() == Some("codex")
                        {
                            if !matches!(
                                cache.lifecycle,
                                Some(
                                    SessionChatTurnLifecycleState::Completed
                                        | SessionChatTurnLifecycleState::Interrupted
                                )
                            ) {
                                return None;
                            }
                            // Until a fast follow-up reaches disk the previous, already reported
                            // turn can still match the lead message clock slack.
                            if turn
                                .reply_at
                                .zip(link.reported_reply_at)
                                .is_some_and(|(at, last)| at <= last)
                            {
                                return None;
                            }
                        }
                        let message = turn.reply?;
                        // Lead turns that ended before this one without a report of their own
                        // (GitHub #1693): only replies newer than the last one reported.
                        let since = link
                            .reported_reply_at
                            .or_else(|| link.reported_at.as_deref().and_then(iso_ms));
                        let earlier = earlier_lead_turn_replies(
                            &rows,
                            &lead_ref,
                            &own_linked_refs,
                            owed_ms,
                            since,
                            link.report_marker.is_some(),
                        )
                        .into_iter()
                        .filter(|text| text.trim() != message.trim())
                        .collect();
                        let reply = FinishedReply {
                            message,
                            reply_at: turn.reply_at,
                            earlier,
                        };
                        memory
                            .finished_replies
                            .insert(key.clone(), (owed_ms, reply.clone()));
                        Some(reply)
                    });
                    reply
                        .map(|reply| LeadReport::Finished {
                            message: reply.message,
                            reply_at: reply.reply_at,
                            earlier: reply.earlier,
                            held: Vec::new(),
                        })
                        .or(unread)
                }
            }
            _ => None,
        };
        // A link with a report marker forwards only finished turns whose final message starts
        // with it (earlier unreported turns included, unmarked ones dropped); with none left the
        // report settles here as if sent, waking nobody (CDXC:LeadLinks 2026-12-16 in
        // agents/lead_links/mod.rs). Questions, quiet stretches and closes still go.
        let mut report = report;
        if let (
            Some(LeadReport::Finished {
                message,
                reply_at,
                earlier,
                ..
            }),
            Some(marker),
        ) = (&mut report, link.report_marker.as_deref())
        {
            earlier.retain(|turn| starts_with_marker(turn, marker));
            if !starts_with_marker(message, marker) {
                // The newest marked earlier turn stands in for an unmarked final message.
                if let Some(newest) = earlier.pop() {
                    *message = newest;
                }
            }
            if !starts_with_marker(message, marker) {
                settle_report(state, &db, &link, Some(*reply_at), "markerMismatch");
                memory.idle_since.remove(&key);
                memory.finished_replies.remove(&key);
                forget_opencode_wait(&lead_wait_key(&key));
                continue;
            }
        }
        // Without a report marker, hold short progress-only turns ("waiting on build...",
        // "starting...") quietly and fold them into the worker's next real result instead of
        // waking the lead early.
        if let (
            Some(LeadReport::Finished {
                message,
                reply_at,
                earlier,
                held,
            }),
            None,
        ) = (&mut report, link.report_marker.as_deref())
        {
            let is_progress_only = should_hold_finished_text(message)
                && !crate::visual_pages::has_page_blocks(message)
                && earlier.iter().all(|turn| {
                    should_hold_finished_text(turn) && !crate::visual_pages::has_page_blocks(turn)
                });
            if is_progress_only {
                memory.held_for_lead.insert(key.clone(), link.lead_key());
                let bucket = memory.held_reports.entry(key.clone()).or_default();
                for turn in earlier.iter() {
                    bucket.push(HeldThreadReport::new(turn, now));
                }
                bucket.push(HeldThreadReport::new(message, now));
                persist_held_reports(&state.paths, &mut memory);
                settle_report(state, &db, &link, Some(*reply_at), "progressHeld");
                memory.idle_since.remove(&key);
                memory.finished_replies.remove(&key);
                forget_opencode_wait(&lead_wait_key(&key));
                continue;
            }
            if let Some(existing) = memory.held_reports.get(&key) {
                *held = existing.clone();
            }
        }
        if let Some(report) = report
            .filter(|_| lead_open)
            .filter(|report| !lead_compacting || report.is_urgent())
        {
            let sender = sender_of(
                state,
                &repository,
                &mut projects,
                &mut names,
                &session,
                &key,
            );
            memory.in_flight.insert(key.clone());
            deliveries.push(Delivery {
                link,
                report,
                sender,
                ends_link: false,
            });
        }
    }
    deliveries
}

/// The Global Refs of the sessions linked to `key` (it is a sub-lead): their reports typed into it
/// belong to its turn (`lead_turn`).
fn own_linked_refs(state: &AppState, db: &rusqlite::Connection, key: &SessionKey) -> Vec<String> {
    crate::agents::lead_links::links_of_lead(db, &key.0, &key.1)
        .unwrap_or_default()
        .iter()
        .map(|own| {
            crate::ids::create_global_session_ref(
                state.metadata.server_id.as_str(),
                &own.project_id,
                &own.session_id,
            )
        })
        .collect()
}

/// Why a link whose turn was reported is owed again.
enum OwedAgain {
    /// The agent's own background work started a later turn of the reported task: owed from the
    /// reported turn's `owedSince` (`lead_turn_continued`).
    Continued(String),
    /// The lead sent again after the reported reply (`lead_message_after_report`): owed from that
    /// message.
    LeadSent {
        reported_owed: String,
        owed_since: String,
    },
}

/// BLOCKING (a transcript tail read, only when the session moved since the report). Whether a
/// turn after the reported one is owed: one the agent's own background work started on the same
/// task (`lead_turn_continued`), or one the lead's next message started before the report settled
/// (`lead_message_after_report`).
fn continued_after_report(
    state: &AppState,
    db: &rusqlite::Connection,
    memory: &mut WatchMemory,
    link: &LeadLink,
    session: &Value,
) -> Option<OwedAgain> {
    let reported_owed = link.reported_owed_since.as_deref()?;
    let reported_owed_ms = iso_ms(reported_owed)?;
    // The reported reply's own time: a fast job can hand back before the report went out.
    let reported_ms = link
        .reported_reply_at
        .or_else(|| link.reported_at.as_deref().and_then(iso_ms))?;
    // Nothing happened in the session since the reported reply.
    if super::coordinator_remote_runtime::activity_marker_ms(session)
        .is_some_and(|at| at <= reported_ms)
    {
        return None;
    }
    let key = link.key();
    let lead_key = link.lead_key();
    let lead_ref = crate::ids::create_global_session_ref(
        state.metadata.server_id.as_str(),
        &lead_key.0,
        &lead_key.1,
    );
    let rows = lead_turn_rows(
        memory.transcripts.entry(key.clone()).or_default(),
        session,
        reported_owed_ms,
    );
    if let Some(sent_ms) = lead_message_after_report(&rows, &lead_ref, reported_ms) {
        let owed_since = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(sent_ms)?
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        return Some(OwedAgain::LeadSent {
            reported_owed: reported_owed.to_string(),
            owed_since,
        });
    }
    lead_turn_continued(
        &rows,
        &lead_ref,
        &own_linked_refs(state, db, &key),
        reported_owed_ms,
        reported_ms,
    )
    .then(|| OwedAgain::Continued(reported_owed.to_string()))
}

fn sender_of(
    state: &AppState,
    repository: &DomainRepository<'_>,
    projects: &mut HashMap<String, Option<Value>>,
    names: &mut Option<HashMap<String, String>>,
    session: &Value,
    key: &SessionKey,
) -> crate::coordinators::MessageSender {
    let project = projects
        .entry(key.0.clone())
        .or_insert_with(|| repository.get_project(&key.0).ok().flatten())
        .clone();
    session_sender(
        state,
        project.as_ref(),
        session,
        key,
        names.get_or_insert_with(|| agent_names(repository)),
    )
}

fn report_text(report: &LeadReport, linked_ref: &str) -> String {
    match report {
        LeadReport::Finished {
            message,
            earlier,
            held,
            ..
        } => append_held_reports(
            crate::coordinators::append_earlier_turns(
                report_body(
                    &ThreadReport::Finished {
                        message: Some(message.as_str()),
                    },
                    linked_ref,
                ),
                earlier,
            ),
            held,
        ),
        LeadReport::HeldFlush { held } => idle_flush_report_body(held, linked_ref),
        LeadReport::Waiting {
            summary, relayed, ..
        } => {
            let mut body = report_body(&ThreadReport::Waiting { prompt: summary }, linked_ref);
            if *relayed {
                body.push_str(
                    "\n\nGhostex already surfaced this approval card in your chat for the user, so you do not need to ask them again.",
                );
            }
            body
        }
        LeadReport::Quiet { since, minutes } => format!(
            "Ghostex thread report: no new output for {} (quiet since {}). Ghostex did not nudge it. Read where it is with: ghostex read-session-chat {linked_ref} --last 2 --format text",
            ghostex_gx_protocol::plural(*minutes, "minute", "minutes"),
            crate::network_status::local_clock(*since),
        ),
        LeadReport::Unread { .. } => format!(
            "Ghostex thread report: it finished its turn, but OpenCode did not answer, so its final message could not be read. Ghostex sends it when OpenCode answers again. To look yourself: ghostex read-session-chat {linked_ref} --last 2 --format text"
        ),
        LeadReport::Ended { held } => append_held_reports(
            "Ghostex thread report: it was made a coordinator (or a coordinator's thread), so it no longer reports to you and its link to you ended.".to_string(),
            held,
        ),
        LeadReport::Closed { held } => append_held_reports(
            format!(
                "Ghostex thread report: its session was closed before it finished the turn you started. A message to it (ghostex agents send {linked_ref} \"...\") resumes the same conversation."
            ),
            held,
        ),
    }
}

async fn deliver(state: Arc<AppState>, memory: Arc<Mutex<WatchMemory>>, delivery: Delivery) {
    let key = delivery.link.key();
    let lead_key = delivery.link.lead_key();
    let retry_key = (lead_key.clone(), key.clone());
    // A finished (or closed, or ended) turn settles what is owed, and with it the kept reply.
    let ends_turn = matches!(
        delivery.report,
        LeadReport::Finished { .. } | LeadReport::Closed { .. } | LeadReport::Ended { .. }
    );
    let clears_held = matches!(
        delivery.report,
        LeadReport::Finished { .. }
            | LeadReport::HeldFlush { .. }
            | LeadReport::Closed { .. }
            | LeadReport::Ended { .. }
    );
    let body = report_text(&delivery.report, &delivery.sender.global_ref);
    let message = agent_message(&delivery.sender, &body);
    let unread_for = match &delivery.report {
        LeadReport::Unread { owed_ms } => Some(*owed_ms),
        _ => None,
    };
    let ledger_key = (key.clone(), message.clone());
    let send_id = memory
        .lock()
        .map(|mut memory| {
            memory
                .send_ids
                .entry(ledger_key.clone())
                .or_insert_with(|| Uuid::new_v4().to_string())
                .clone()
        })
        .unwrap_or_else(|_| Uuid::new_v4().to_string());
    let sent = send_to_coordinator(&state, &lead_key, &message, &send_id).await;
    if sent.is_ok() {
        let settle_state = state.clone();
        let link = delivery.link.clone();
        let report = delivery.report;
        let ends_link = delivery.ends_link;
        let _ = tokio::task::spawn_blocking(move || {
            let Ok(db) = open_gxserver_database(&settle_state.paths) else {
                return;
            };
            // The link may have ended while the report was on its way.
            if !read_lead_link(&db, &link.project_id, &link.session_id)
                .ok()
                .flatten()
                .is_some_and(|now| now.lead_key() == link.lead_key())
            {
                return;
            }
            let key = link.key();
            if ends_link {
                let _ = remove_lead_link(&db, &key.0, &key.1);
                let repository =
                    DomainRepository::new(&db, settle_state.metadata.server_id.as_str());
                let lead = link.lead_key();
                let _ = schedule_presentation_session_delta(
                    &settle_state,
                    &db,
                    &repository,
                    &lead.0,
                    &lead.1,
                );
                return;
            }
            match &report {
                LeadReport::Finished { reply_at, .. } => {
                    settle_report(&settle_state, &db, &link, Some(*reply_at), "delivered");
                }
                LeadReport::HeldFlush { .. } | LeadReport::Unread { .. } => {}
                LeadReport::Closed { .. } | LeadReport::Ended { .. } => {
                    settle_report(&settle_state, &db, &link, None, "closed");
                }
                LeadReport::Waiting { key: prompt, .. } => {
                    let _ = settle_waiting(&db, &key, prompt);
                }
                LeadReport::Quiet { since, .. } => {
                    let _ = settle_quiet(&db, &key, *since);
                }
            }
        })
        .await;
    }
    if let Ok(mut memory) = memory.lock() {
        memory.in_flight.remove(&key);
        match &sent {
            Ok(()) => {
                memory.send_ids.remove(&ledger_key);
                memory.retry_at.remove(&retry_key);
                memory.idle_since.remove(&key);
                if let Some(owed_ms) = unread_for {
                    memory.unread_told.insert(key.clone(), owed_ms);
                }
                if ends_turn {
                    memory.unread_told.remove(&key);
                    memory.finished_replies.remove(&key);
                    forget_opencode_wait(&lead_wait_key(&key));
                }
                if clears_held && memory.held_reports.remove(&key).is_some() {
                    persist_held_reports(&state.paths, &mut memory);
                }
            }
            Err(_) => {
                memory.retry_at.insert(retry_key, now_ms() + RETRY_AFTER_MS);
            }
        }
    }
    if let Err(error) = sent {
        let _ = state.logger.log_routine(
            crate::logging::DiagnosticLogScenario::ServerLifecycle,
            GxserverLogInput {
                level: LogLevel::Warn,
                event: "leadReportDeferred".to_string(),
                server_id: Some(state.metadata.server_id.clone()),
                request_id: None,
                client: None,
                duration_ms: None,
                error: Some(error.chars().take(300).collect()),
                details: Some(json!({
                    "leadProjectId": lead_key.0,
                    "leadSessionId": lead_key.1,
                    "linkedSessionId": key.1,
                })),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_background_work_reads_persisted_monitor_marker() {
        let running = json!({
            "lifecycleState": "running",
            "runtimeSettings": {
                "sessionChatMonitorDetectedAt": "2026-12-29T10:00:00.000Z"
            }
        });
        assert!(has_background_work(&running));

        let stopped = json!({
            "lifecycleState": "stopped",
            "runtimeSettings": {
                "sessionChatMonitorDetectedAt": "2026-12-29T10:00:00.000Z"
            }
        });
        assert!(!has_background_work(&stopped));

        let idle = json!({
            "lifecycleState": "running",
            "runtimeSettings": {}
        });
        assert!(!has_background_work(&idle));
    }
}
