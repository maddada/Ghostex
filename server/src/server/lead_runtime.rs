//! The lead link watcher: every two seconds it looks at each session linked to a lead and tells
//! the lead when a turn the lead started finished, when the session waits on an answer or goes
//! quiet during that turn, and when it was closed before reporting.
//!
//! CDXC:LeadLinks 2026-11-20 WHY:
//! GitHub #678's reporter ran a watcher every 5 minutes that read every session a lead started and
//! told the lead when one stopped without reporting; it saw "stopped" only, about 10 minutes late.
//! gxserver already knows each session's state, so it watches and the lead only wakes for a report,
//! as the coordinator supervisor does for threads (coordinator_runtime.rs). It is kept apart from
//! that supervisor on purpose: a linked session is an ordinary session (no Mark Done, no board, no
//! relayed cards, no nudges from here; the sidebar-wide stuck watch keeps its red dot), and only a
//! turn the lead started is reported (`owedSince`, set when the lead's own send reached it), so the
//! user's own conversation with a linked session never reaches the lead. A report is settled only
//! after the send succeeded, so a restart or a busy lead delays one but never loses or repeats it.
//! SEE-ALSO: server/src/agents/lead_links/ (records, endpoint, presentation),
//! server/src/session_chat_send/send_reopen.rs (the lead's send marks the turn owed),
//! server/src/server/session_stall_runtime.rs (the quiet clock read here).

use super::*;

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

use super::coordinator_compaction::is_holding_reports;
use super::coordinator_remote_runtime::{
    activity_marker_ms, last_assistant_message, observe_remote_session, remote_rpc, waiting_prompt,
    RemoteObservation,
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
    use crate::session_chat_tail::{read_session_chat_tail_page, SessionChatTailPage};
    let Some(agent) = crate::coordinators::resolve_thread_transcript(session, &mut cache.path)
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
        let Ok(page_arc) = read_session_chat_tail_page(agent, &path, TURN_PAGE_ROWS, before) else {
            break;
        };
        let SessionChatTailPage::Page {
            messages: page,
            has_more,
            before_offset,
            ..
        } = &*page_arc
        else {
            break;
        };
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
            LeadReport::Quiet { .. } | LeadReport::HeldFlush { .. } => false,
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
    session
        .pointer("/runtimeSettings/backgroundWorkDetectedAt")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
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
    start_remote_lead_runtime(state);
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
                    let reply = kept.or_else(|| {
                        let moved = super::coordinator_remote_runtime::activity_marker_ms(&session)
                            .is_none_or(|at| at + ACTIVITY_SLACK_MS >= owed_ms);
                        let turn = moved.then(|| lead_turn_now(&mut memory)).flatten()?;
                        let message = turn.reply?;
                        // Lead turns that ended before this one without a report of their own
                        // (GitHub #1693): only replies newer than the last one reported.
                        let since = link
                            .reported_reply_at
                            .or_else(|| link.reported_at.as_deref().and_then(iso_ms));
                        let rows = lead_turn_rows(
                            memory.transcripts.entry(key.clone()).or_default(),
                            &session,
                            owed_ms,
                        );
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
                    reply.map(|reply| LeadReport::Finished {
                        message: reply.message,
                        reply_at: reply.reply_at,
                        earlier: reply.earlier,
                        held: Vec::new(),
                    })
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
                let _ = settle_finished(&db, &key, Some(*reply_at));
                memory.idle_since.remove(&key);
                memory.finished_replies.remove(&key);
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
                let _ = settle_finished(&db, &key, Some(*reply_at));
                memory.idle_since.remove(&key);
                memory.finished_replies.remove(&key);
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
            let _ = match &report {
                LeadReport::Finished { reply_at, .. } => {
                    settle_finished(&db, &key, Some(*reply_at))
                }
                LeadReport::HeldFlush { .. } => Ok(()),
                LeadReport::Closed { .. } | LeadReport::Ended { .. } => {
                    settle_finished(&db, &key, None)
                }
                LeadReport::Waiting { key: prompt, .. } => settle_waiting(&db, &key, prompt),
                LeadReport::Quiet { since, .. } => settle_quiet(&db, &key, *since),
            };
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
                if ends_turn {
                    memory.finished_replies.remove(&key);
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

/// Memory for watching remote lead workers (`leadRemoteLinks.v1`) across connected computers.
#[derive(Default)]
struct RemoteLeadMemory {
    idle_since: HashMap<RemoteLeadKey, i64>,
    closed_since: HashMap<RemoteLeadKey, i64>,
    in_flight: HashSet<RemoteLeadKey>,
    retry_at: HashMap<(SessionKey, RemoteLeadKey), i64>,
    send_ids: HashMap<(RemoteLeadKey, String), String>,
    /// Keyed by the link (lead, worker) that held them.
    held_reports: HashMap<(SessionKey, RemoteLeadKey), Vec<HeldThreadReport>>,
}

struct RemoteLeadDelivery {
    link: RemoteLeadLink,
    report: LeadReport,
    sender: crate::coordinators::MessageSender,
    message_id: Option<String>,
    activity_ms: Option<i64>,
    computer: Option<crate::connected_computers::ConnectedComputer>,
}

fn start_remote_lead_runtime(state: Arc<AppState>) {
    let memory = Arc::new(Mutex::new(RemoteLeadMemory::default()));
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut clock = crate::ticks::steady_interval(REMOTE_TICK);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = clock.tick() => {}
            }
            let (ticking, ticking_memory) = (state.clone(), memory.clone());
            let deliveries =
                tokio::task::spawn_blocking(move || tick_remote(&ticking, &ticking_memory))
                    .await
                    .unwrap_or_default();
            for delivery in deliveries {
                tokio::spawn(deliver_remote(state.clone(), memory.clone(), delivery));
            }
        }
    });
}

fn remote_lead_sender(
    link: &RemoteLeadLink,
    row: Option<&Value>,
) -> crate::coordinators::MessageSender {
    let global_ref =
        crate::ids::create_global_session_ref(&link.server_id, &link.project_id, &link.session_id);
    let title = row
        .and_then(|r| r.get("title").and_then(Value::as_str))
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| link.title.clone());
    let agent_name = row
        .and_then(|r| {
            r.get("agentName")
                .or_else(|| r.get("agentId"))
                .and_then(Value::as_str)
        })
        .unwrap_or("Agent")
        .to_string();
    let agent_id = row
        .and_then(|r| r.get("agentId").and_then(Value::as_str))
        .unwrap_or_default()
        .to_string();
    let agent_session_id = row
        .and_then(|r| r.get("agentSessionId").and_then(Value::as_str))
        .unwrap_or_default()
        .to_string();
    crate::coordinators::MessageSender {
        agent_name,
        title,
        session_id: link.session_id.clone(),
        agent_id,
        agent_session_id,
        global_ref,
    }
}

/// Runs `work` (a request to another computer, up to 15s) with the remote watcher's memory
/// unlocked, so deliveries finishing meanwhile don't wait on it, and locks it again after.
fn without_lock<'a, T>(
    shared: &'a Mutex<RemoteLeadMemory>,
    guard: std::sync::MutexGuard<'a, RemoteLeadMemory>,
    work: impl FnOnce() -> T,
) -> (std::sync::MutexGuard<'a, RemoteLeadMemory>, T) {
    drop(guard);
    let value = work();
    (
        shared.lock().unwrap_or_else(|error| error.into_inner()),
        value,
    )
}

fn tick_remote(state: &AppState, shared: &Mutex<RemoteLeadMemory>) -> Vec<RemoteLeadDelivery> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let links = list_remote_lead_links(&db);
    let Ok(mut memory) = shared.lock() else {
        return Vec::new();
    };
    let keys: HashSet<RemoteLeadKey> = links.iter().map(RemoteLeadLink::remote_key).collect();
    // Held progress belongs to the link (lead and worker) that produced it: a worker moved to
    // another lead drops what it held for the first, instead of sending it to the new one.
    let pairs: HashSet<(SessionKey, RemoteLeadKey)> = links
        .iter()
        .map(|link| (link.lead_key(), link.remote_key()))
        .collect();
    memory.idle_since.retain(|k, _| keys.contains(k));
    memory.closed_since.retain(|k, _| keys.contains(k));
    memory.send_ids.retain(|(k, _), _| keys.contains(k));
    memory.held_reports.retain(|k, _| pairs.contains(k));
    memory.retry_at.retain(|k, _| pairs.contains(k));
    if links.is_empty() {
        return Vec::new();
    }
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let now = now_ms();
    let mut by_server: std::collections::BTreeMap<String, Vec<RemoteLeadLink>> =
        std::collections::BTreeMap::new();
    for link in links {
        by_server
            .entry(link.server_id.clone())
            .or_default()
            .push(link);
    }
    let mut deliveries = Vec::new();
    for (server_id, server_links) in by_server {
        let Some(computer) = crate::connected_computers::find(&server_id) else {
            continue;
        };
        if !computer.agent_access {
            continue;
        }
        // Only these workers (`onlySessions`); an older gxserver sends its whole snapshot.
        let only_sessions: Vec<Value> = server_links
            .iter()
            .map(|link| json!({ "projectId": link.project_id, "sessionId": link.session_id }))
            .collect();
        let (guard, snapshot) = without_lock(shared, memory, || {
            remote_rpc(
                &computer,
                "/api/readPresentationSnapshot",
                json!({ "onlySessions": only_sessions, "sessionsOnly": true }),
            )
        });
        memory = guard;
        let Some(snapshot) = snapshot else {
            continue;
        };
        // The peer answers `{ snapshot: { sessions: [...] } }` (as the remote coordinator
        // watcher reads it); reading `sessions` at the top found nothing, so every worker
        // looked closed.
        let rows: Vec<Value> = snapshot
            .pointer("/snapshot/sessions")
            .or_else(|| snapshot.get("sessions"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for link in server_links {
            let remote_key = link.remote_key();
            let lead_key = link.lead_key();
            let retry_key = (lead_key.clone(), remote_key.clone());
            let lead = repository
                .get_session(&lead_key.0, &lead_key.1)
                .ok()
                .flatten();
            if lead.is_none() || became_coordinator_side(&db, &lead_key) {
                let _ = crate::agents::lead_links::delete_remote_lead_link(&db, &remote_key);
                continue;
            }
            let lead_open = lead.as_ref().is_some_and(running_or_sleeping);
            let lead_compacting = is_holding_reports(&lead_key);
            let row = rows.iter().find(|r| {
                r.get("projectId").and_then(Value::as_str) == Some(link.project_id.as_str())
                    && r.get("sessionId").and_then(Value::as_str) == Some(link.session_id.as_str())
            });
            let observed = observe_remote_session(row);
            let next_state = match observed {
                RemoteObservation::Working => "working",
                RemoteObservation::Waiting => "waiting",
                RemoteObservation::Idle => "idle",
                RemoteObservation::Sleeping => "sleeping",
                RemoteObservation::Closed => "closed",
            };
            let next_title = row
                .and_then(|r| r.get("title").and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let state_changed = link.last_state != next_state
                || next_title.as_deref().is_some_and(|t| t != link.title)
                || (observed == RemoteObservation::Working && !link.observed_working);
            if state_changed {
                let _ = update_remote_lead_link(&db, &remote_key, |entry| {
                    entry.last_state = next_state.to_string();
                    if let Some(title) = &next_title {
                        entry.title = title.clone();
                    }
                    if observed == RemoteObservation::Working {
                        entry.observed_working = true;
                    }
                });
                let _ = schedule_presentation_session_delta(
                    state,
                    &db,
                    &repository,
                    &lead_key.0,
                    &lead_key.1,
                );
            }
            if memory.in_flight.contains(&remote_key)
                || memory.retry_at.get(&retry_key).is_some_and(|at| now < *at)
            {
                continue;
            }
            if link.owed_since.is_none() {
                memory.idle_since.remove(&remote_key);
                memory.closed_since.remove(&remote_key);
                if let Some(held) = memory
                    .held_reports
                    .get(&retry_key)
                    .filter(|list| !list.is_empty())
                    .cloned()
                {
                    let oldest = held.first().map(|h| h.held_at_ms).unwrap_or(now);
                    let newest = held.last().map(|h| h.held_at_ms).unwrap_or(now);
                    let closed = observed == RemoteObservation::Closed;
                    let due = closed
                        || now - oldest >= held_report_max_age_ms()
                        || now - newest >= held_report_idle_flush_ms();
                    if due && lead_open && (!lead_compacting || closed) {
                        memory.in_flight.insert(remote_key.clone());
                        deliveries.push(RemoteLeadDelivery {
                            sender: remote_lead_sender(&link, row),
                            link,
                            report: LeadReport::HeldFlush { held },
                            message_id: None,
                            activity_ms: None,
                            computer: Some(computer.clone()),
                        });
                    }
                }
                continue;
            }
            match observed {
                RemoteObservation::Working => {
                    memory.idle_since.remove(&remote_key);
                    memory.closed_since.remove(&remote_key);
                }
                RemoteObservation::Closed => {
                    memory.idle_since.remove(&remote_key);
                    let since = *memory.closed_since.entry(remote_key.clone()).or_insert(now);
                    if lead_open && now - since >= CLOSED_GRACE_MS {
                        let held = memory
                            .held_reports
                            .get(&retry_key)
                            .cloned()
                            .unwrap_or_default();
                        memory.in_flight.insert(remote_key.clone());
                        deliveries.push(RemoteLeadDelivery {
                            sender: remote_lead_sender(&link, row),
                            link,
                            report: LeadReport::Closed { held },
                            message_id: None,
                            activity_ms: None,
                            computer: Some(computer.clone()),
                        });
                    }
                }
                RemoteObservation::Waiting => {
                    memory.idle_since.remove(&remote_key);
                    memory.closed_since.remove(&remote_key);
                    if !lead_open {
                        continue;
                    }
                    let (guard, chat) = without_lock(shared, memory, || {
                        remote_rpc(
                            &computer,
                            "/api/readSessionChat",
                            json!({
                                "projectId": link.project_id,
                                "sessionId": link.session_id,
                                "limit": 6
                            }),
                        )
                    });
                    memory = guard;
                    if memory.in_flight.contains(&remote_key) {
                        continue;
                    }
                    let (prompt_key, summary) =
                        chat.as_ref().map(waiting_prompt).unwrap_or_else(|| {
                            (
                                "remote-waiting".to_string(),
                                "It is waiting on an answer in its chat.".to_string(),
                            )
                        });
                    if link.reported_prompt_key.as_deref() != Some(prompt_key.as_str()) {
                        memory.in_flight.insert(remote_key.clone());
                        deliveries.push(RemoteLeadDelivery {
                            sender: remote_lead_sender(&link, row),
                            link,
                            report: LeadReport::Waiting {
                                key: prompt_key,
                                summary,
                                relayed: false,
                            },
                            message_id: None,
                            activity_ms: None,
                            computer: Some(computer.clone()),
                        });
                    }
                }
                RemoteObservation::Idle | RemoteObservation::Sleeping => {
                    memory.closed_since.remove(&remote_key);
                    let since = *memory.idle_since.entry(remote_key.clone()).or_insert(now);
                    if now - since < FINISH_STABILITY_MS {
                        continue;
                    }
                    let act_ms = row.and_then(activity_marker_ms);
                    let moved = link.observed_working
                        || match (act_ms, link.checked_activity_ms) {
                            (Some(now_act), Some(prev)) => now_act > prev,
                            (Some(_), None) => true,
                            (None, _) => true,
                        };
                    if !moved {
                        continue;
                    }
                    let (guard, chat) = without_lock(shared, memory, || {
                        remote_rpc(
                            &computer,
                            "/api/readSessionChat",
                            json!({
                                "projectId": link.project_id,
                                "sessionId": link.session_id,
                                "limit": 12
                            }),
                        )
                    });
                    memory = guard;
                    if memory.in_flight.contains(&remote_key) {
                        continue;
                    }
                    let Some(chat) = chat else {
                        continue;
                    };
                    let Some((msg_id, mut message)) = last_assistant_message(&chat) else {
                        continue;
                    };
                    // A marked message a newer unmarked turn followed (a background job's
                    // hand-back) still goes; the newest message's id settles both.
                    if let Some(marker) = link.report_marker.as_deref() {
                        if !starts_with_marker(&message, marker) {
                            if let Some(marked) = newest_marked_unreported(
                                &chat,
                                marker,
                                link.reported_message_id.as_deref(),
                            ) {
                                message = marked;
                            }
                        }
                    }
                    if msg_id.is_some() && msg_id == link.reported_message_id {
                        continue;
                    }
                    if let Some(marker) = link.report_marker.as_deref() {
                        if !starts_with_marker(&message, marker) {
                            let _ = update_remote_lead_link(&db, &remote_key, |entry| {
                                entry.owed_since = None;
                                entry.observed_working = false;
                                entry.reported_message_id = msg_id.clone();
                                entry.checked_activity_ms = act_ms;
                                entry.reported_at = Some(crate::presentation::now_iso());
                            });
                            memory.idle_since.remove(&remote_key);
                            continue;
                        }
                    } else if should_hold_finished_text(&message)
                        && !crate::visual_pages::has_page_blocks(&message)
                    {
                        memory
                            .held_reports
                            .entry(retry_key.clone())
                            .or_default()
                            .push(HeldThreadReport::new(&message, now));
                        let _ = update_remote_lead_link(&db, &remote_key, |entry| {
                            entry.owed_since = None;
                            entry.observed_working = false;
                            entry.reported_message_id = msg_id.clone();
                            entry.checked_activity_ms = act_ms;
                            entry.reported_at = Some(crate::presentation::now_iso());
                        });
                        memory.idle_since.remove(&remote_key);
                        continue;
                    }
                    let held = memory
                        .held_reports
                        .get(&retry_key)
                        .cloned()
                        .unwrap_or_default();
                    let report = LeadReport::Finished {
                        message,
                        reply_at: act_ms,
                        earlier: Vec::new(),
                        held,
                    };
                    if lead_open && (!lead_compacting || report.is_urgent()) {
                        memory.in_flight.insert(remote_key.clone());
                        deliveries.push(RemoteLeadDelivery {
                            sender: remote_lead_sender(&link, row),
                            link,
                            report,
                            message_id: msg_id,
                            activity_ms: act_ms,
                            computer: Some(computer.clone()),
                        });
                    }
                }
            }
        }
    }
    deliveries
}

async fn deliver_remote(
    state: Arc<AppState>,
    memory: Arc<Mutex<RemoteLeadMemory>>,
    mut delivery: RemoteLeadDelivery,
) {
    let remote_key = delivery.link.remote_key();
    let lead_key = delivery.link.lead_key();
    let retry_key = (lead_key.clone(), remote_key.clone());
    // Forward any Live page blocks published on the remote computer into the lead's local chat so
    // the user can view and answer them directly without opening the remote machine.
    if let (LeadReport::Finished { message, .. }, Some(computer)) =
        (&mut delivery.report, delivery.computer.clone())
    {
        if crate::visual_pages::has_page_blocks(message) {
            let lead_ref = crate::ids::create_global_session_ref(
                state.metadata.server_id.as_str(),
                &lead_key.0,
                &lead_key.1,
            );
            let state_clone = state.clone();
            let raw = message.clone();
            if let Ok(forwarded) = tokio::task::spawn_blocking(move || {
                crate::visual_pages::forward_thread_pages(
                    &state_clone,
                    &lead_ref,
                    &raw,
                    |page_id| {
                        let answer = remote_rpc(
                            &computer,
                            crate::visual_pages::READ_VISUAL_PAGE_ENDPOINT,
                            json!({ "pageId": page_id }),
                        )?;
                        crate::visual_pages::ForwardPage::from_answer(&answer)
                    },
                )
            })
            .await
            {
                *message = forwarded.message;
                // A page that could not be copied keeps its block for the other computer: say so,
                // so the Lead can publish it from there instead of the report hiding the miss.
                if !forwarded.failures.is_empty() {
                    let computer_name = delivery
                        .computer
                        .as_ref()
                        .map(|computer| computer.name.clone())
                        .unwrap_or_default();
                    message.push_str(&format!(
                        "\n\n(Ghostex could not copy {} of its pages to this computer: {}. Publish it here with `ghostex show --computer \"{computer_name}\" <its file>`.)",
                        forwarded.failures.len(),
                        forwarded.failures.join("; "),
                    ));
                }
            }
        }
    }
    let clears_held = matches!(
        delivery.report,
        LeadReport::Finished { .. }
            | LeadReport::HeldFlush { .. }
            | LeadReport::Closed { .. }
            | LeadReport::Ended { .. }
    );
    let body = report_text(&delivery.report, &delivery.sender.global_ref);
    let message = agent_message(&delivery.sender, &body);
    let ledger_key = (remote_key.clone(), message.clone());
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
        let remote_key_settle = remote_key.clone();
        let lead_key_settle = lead_key.clone();
        let report = delivery.report;
        let msg_id = delivery.message_id;
        let act_ms = delivery.activity_ms;
        let _ = tokio::task::spawn_blocking(move || {
            let Ok(db) = open_gxserver_database(&settle_state.paths) else {
                return;
            };
            if !read_remote_lead_link(
                &db,
                &remote_key_settle.0,
                &remote_key_settle.1,
                &remote_key_settle.2,
            )
            .is_some_and(|now| now.lead_key() == lead_key_settle)
            {
                return;
            }
            let _ = update_remote_lead_link(&db, &remote_key_settle, |entry| match &report {
                LeadReport::Finished { .. } => {
                    entry.owed_since = None;
                    entry.observed_working = false;
                    entry.reported_prompt_key = None;
                    entry.reported_quiet_since = None;
                    entry.reported_message_id = msg_id.clone();
                    entry.checked_activity_ms = act_ms;
                    entry.reported_at = Some(crate::presentation::now_iso());
                }
                LeadReport::Closed { .. } | LeadReport::Ended { .. } => {
                    entry.owed_since = None;
                    entry.observed_working = false;
                    entry.reported_at = Some(crate::presentation::now_iso());
                }
                LeadReport::Waiting { key, .. } => {
                    entry.reported_prompt_key = Some(key.clone());
                }
                LeadReport::Quiet { since, .. } => {
                    entry.reported_quiet_since = Some(*since);
                }
                LeadReport::HeldFlush { .. } => {}
            });
        })
        .await;
    }
    if let Ok(mut memory) = memory.lock() {
        memory.in_flight.remove(&remote_key);
        match &sent {
            Ok(()) => {
                memory.send_ids.remove(&ledger_key);
                memory.retry_at.remove(&retry_key);
                memory.idle_since.remove(&remote_key);
                if clears_held {
                    memory.held_reports.remove(&retry_key);
                }
            }
            Err(_) => {
                memory.retry_at.insert(retry_key, now_ms() + RETRY_AFTER_MS);
            }
        }
    }
}

/// The newest assistant message of a remote chat that starts with `marker`, written in the current
/// task: after the newest message someone sent (the lead's task, or the user's) and after the last
/// reported one (`reported_id`), so a marked answer from before the link is never sent as today's.
/// A message that also called a tool was written mid-turn, never a turn's final message.
fn newest_marked_unreported(
    chat: &Value,
    marker: &str,
    reported_id: Option<&str>,
) -> Option<String> {
    let messages = chat.get("messages").and_then(Value::as_array)?;
    for message in messages.iter().rev() {
        if reported_id.is_some() && message.get("id").and_then(Value::as_str) == reported_id {
            return None;
        }
        if message.get("role").and_then(Value::as_str) == Some("user")
            && message.get("queued").and_then(Value::as_bool) != Some(true)
        {
            return None;
        }
        let called_tool = message
            .get("blocks")
            .and_then(Value::as_array)
            .is_some_and(|blocks| {
                blocks.iter().any(|block| {
                    block
                        .get("type")
                        .and_then(Value::as_str)
                        .is_some_and(|kind| kind.starts_with("tool"))
                })
            });
        if called_tool {
            continue;
        }
        let one = json!({ "messages": [message] });
        if let Some((_, text)) = last_assistant_message(&one) {
            if starts_with_marker(&text, marker) {
                return Some(text);
            }
        }
    }
    None
}
