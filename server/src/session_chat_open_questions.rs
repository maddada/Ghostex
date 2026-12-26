//! The questions a session's agent asked that are still waiting on the user: every ```questions
//! form and question page (`ghostex show` with questions) in the whole conversation that nothing
//! has answered, withdrawn or asked again since. They are read by gx-chat-core's own parser (the
//! one behind the chat's Previous question pill), so the sidebar and the chat never disagree.
//!
//! Each session keeps a small ledger in memory, fed only the bytes its transcript grew by: the
//! replies that can ask or withdraw questions, the answers that came back, and how many messages
//! the user sent. A sweep every few seconds and every turn start and end bring it up to date, so
//! the count costs a file `stat` while nothing changes.
//!
//! CDXC:SessionStatus 2026-10-20 DECISION:
//! User: "when a session has open questions we must show an indicator in the sidebar and as notification ... i didn't know this session needed answers from me which is bad", then: "the pink dot ... should also appear when a session has open questions listed in its status text ... Please fix that so the pink dot shows whenever there are any open questions on a session, including inline HTML ones." gxserver records the session's open questions (`sessionChatOpenQuestions`) and the presentation adds them to `pendingQuestionCount`, so every client draws the pink question dot ("Answer requested") that Codex's own questions already use, also while the agent works. It never clears by looking at the session or by sending something else: only an answer (from the form, the page, or answers waiting in the session's queue), a withdrawal, or the same tags asked again clear a question. Supersedes the same day's rule that counted only the last turn and cleared on any message. Orchestrator threads are left out: their questions go to their orchestrator in its thread report.
//! CDXC:SessionStatus 2026-11-05 DECISION:
//! User (Q1285, "Yes, typed answers count"): a question the user answers in plain words in the chat ("Q12: yes", "Q13 = B", "Q14 skip"), after it was asked, on a line that is not a quote, in a message that is not a thread's report, is answered: it leaves the count, the pink dot and `answer requested (n)`, the chat's ? pill and the coordinator board's Needs you. Supersedes, in part, the 2026-10-20 rule above that only a form's, a page's or queued answers, a withdrawal or the same tags asked again clear a question; a message that only names a tag ("Q12 what does it mean?") still clears nothing. The reading is gx-chat-core's (`transcript/open_questions.rs` `said_in`, `Found::Said`), so every client agrees.
//! CDXC:Notifications 2026-10-20 DECISION:
//! Same request: one notification per turn that asked. When a turn ends with new open questions from that turn, its Finished feed row turns into Needs input, saying how many it asked; a turn that ended without attention (agents whose finished turn is idle) is raised to attention once, which sounds, shows the system notification and writes the feed row like any other wait for input. Questions from earlier turns never notify again.
//! SEE-ALSO: packages/gx-chat-core/src/transcript/open_questions.rs (what counts as asked, answered and withdrawn), server/src/presentation/session_projection.rs (`pendingQuestionCount`), server/src/voice_agent/question_forms.rs (the voice agent lists and answers these), server/src/visual_pages/questions.rs.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use ghostex_gx_chat_core::protocol::ChatMessage;
use ghostex_gx_chat_core::questions::resource_index::{self, ResourceEntry};
use ghostex_gx_chat_core::transcript::open_questions::{
    asker_entries, linkable_tags, settle_askers, share_answers, tags_answered_in_words, AskerKind,
    Found, TagState,
};
use ghostex_gx_chat_core::transcript::page_answers::answers_page_ids;
use ghostex_gx_chat_core::transcript::question_forms::{question_forms, QuestionForm};
use ghostex_gx_protocol::snooze;
use rusqlite::OptionalExtension;
use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::logging::{GxserverLogInput, LogLevel};
use crate::server::{read_runtime_text, AppState};
use crate::session_chat::{
    boundary_fingerprint, read_incremental_transcript_messages, read_transcript_file_version,
    resolve_session_chat_transcript_agent, resolve_session_chat_transcript_path,
    session_chat_line_decoder, SessionChatBlock, SessionChatIncrementalState, SessionChatMessage,
    SessionChatRole, SessionChatTranscriptAgent, TranscriptFileVersion,
};
use crate::session_chat_follower::session_chat_agent_for_session;
use crate::session_status::TURN_COMPLETE_ATTENTION_SOURCE;
use crate::storage::open_gxserver_database;

mod answers_sent;
mod tag_question;
pub(crate) use answers_sent::{
    mark as mark_answers_sent, refresh_soon, sent_ids as read_answers_sent_ids,
    take_back as take_back_answers_sent, SENT_KEY as ANSWERS_SENT_KEY,
};
pub(crate) use tag_question::chat_question;

/// Where a session's open questions are kept.
pub(crate) const RUNTIME_KEY: &str = "sessionChatOpenQuestions";
/// Where the forms and pages the user put off "For later" are kept (form or page ids). They stay
/// answerable but leave the count, so no pink dot, no `answer requested (n)` and no notification
/// (the SessionStatus 2026-10-27 DECISION in gx-chat-core's questions/later.rs).
const LATER_KEY: &str = "sessionChatQuestionsForLater";
/// Serializes the read-modify-writes of `LATER_KEY` and `LATER_UNTIL_KEY`, so a refresh that
/// started before a click never writes the click away. Taken after the database checkout, as
/// `REMOVED_WRITE_LOCK` is.
static LATER_WRITE_LOCK: Mutex<()> = Mutex::new(());

fn lock_later() -> std::sync::MutexGuard<'static, ()> {
    LATER_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
/// When each snoozed form or page comes back (epoch ms), by id; one put off For later with no end
/// is not in it.
///
/// CDXC:SessionChat 2026-11-10 DECISION:
/// User: "for any ask i should be able to click 'Snooze' and snooze it for 1h 6h 24h or cancel it".
/// Snooze is For later with an end: the form or page leaves the counts until then and comes back by
/// itself, also after a restart (the lists below leave out an end that has passed). The lengths,
/// and the end of a snooze that has none, are in gx-protocol snooze.rs.
const LATER_UNTIL_KEY: &str = "sessionChatQuestionsForLaterUntil";
/// The forms and pages back from a snooze that ended and still waiting (ids): the chat's frames
/// carry them (`remindedQuestionIds`) and every Inbox draws their rows with a clock, as a
/// reminder (CDXC:Coordinators 2026-12-07 at `session_needs_you::REMINDER_KIND`).
const REMINDED_KEY: &str = "sessionChatQuestionsReminded";

/// [`REMINDED_KEY`] read straight from the database, for the chat's frames.
pub(crate) fn read_reminded_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, REMINDED_KEY)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

/// The ids whose snooze has run out, from a `LATER_UNTIL_KEY` object.
fn expired(until: Option<&Value>) -> HashSet<String> {
    let now = now_ms();
    until
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter(|(_, at)| at.as_i64().is_some_and(|at| at <= now))
                .map(|(id, _)| id.clone())
                .collect()
        })
        .unwrap_or_default()
}
/// Where the forms and pages the user removed without answering are kept (form or page ids). They
/// no longer wait, count or notify (the SessionChat 2026-10-30 DECISION in gx-chat-core's
/// questions/later.rs).
const REMOVED_KEY: &str = "sessionChatQuestionsRemoved";
/// Epoch-ms map `{ "<lower-id>": <ms> }` for when each entry in `REMOVED_KEY` was marked seen or
/// dismissed by the reader, so Inbox `Recent` orders by Seen time instead of publish time (W172).
const REMOVED_AT_KEY: &str = "sessionChatQuestionsRemovedAt";
/// How many removals a session keeps at most; the oldest are dropped first.
const REMOVED_LIMIT: usize = 500;
/// Where the pages the user starred in this session's chat are kept (page ids). The chat lists
/// them under Resources' Starred filter and marks their cards; the star of a page follows a newer
/// `ghostex show` of the same file (gx-chat-core questions/later.rs `starred_page_ids`).
const STARRED_KEY: &str = "sessionChatPagesStarred";
/// How many starred pages a session keeps at most; the oldest stars are dropped first.
const STARRED_LIMIT: usize = 500;
/// Where the pages that wait only to be looked at (`awaitsSeen`) which the reader opened are kept
/// (page ids). They keep their dock row and Work panel card until dismissed or marked seen, but
/// leave the count, so no pink dot, bell or notification for them (gx-chat-core
/// questions/later.rs `seen_on_open`, where the decision lives).
const OPENED_KEY: &str = "sessionChatPagesOpened";
/// Epoch-ms map `{ "<lower-id>": <ms> }` for when each status page in `OPENED_KEY` was opened, so
/// Inbox `Recent` orders by Open time instead of publish time (W172).
const OPENED_AT_KEY: &str = "sessionChatPagesOpenedAt";
/// How many opened pages a session keeps at most; the oldest are dropped first.
const OPENED_LIMIT: usize = 500;
/// Where the Inbox's pings the reader marked read are kept (dock row keys, `work-ask:W7:Q12`,
/// `needs-you:T3`, `dock-questions:<id>`): they keep their row and answers but leave the count
/// (the pink dot and the Inbox's pink number) and lose their unread look (gx-chat-core
/// extras/inbox_pings.rs, where the decision lives).
const READ_PINGS_KEY: &str = "sessionChatPingsRead";
/// How many read pings a session keeps at most; the oldest are dropped first.
const READ_PINGS_LIMIT: usize = 500;
/// Where the pages opened through a link on this session's published cover page are kept (page
/// ids): they answer to this session and wait like the cover's own card until answered or marked
/// as read, though no reply holds them (`note_linked_page`).
const LINKED_KEY: &str = "sessionChatLinkedPages";
/// How many linked pages a session keeps at most; the oldest are dropped first.
const LINKED_LIMIT: usize = 200;
/// Where pages published by this session via `ghostex show` are kept (page ids), so gxserver can
/// still put one in Needs you if the agent never pasted its ```visual block, and refuse duplicate
/// question tags across same-turn publishes (work-items review Card 2).
const PUBLISHED_KEY: &str = "sessionChatPublishedPages";
/// Question tags explicitly withdrawn via CLI (`ghostex question withdraw` /
/// `ghostex coordinator withdraw`), stored as `{ "Q977": <epoch_ms> }` so transcript forms, pasted
/// pages, and unpasted/imported Live pages stay withdrawn across sweeps and restarts without
/// requiring a transcript ` ```questions ` withdrawal block.
const WITHDRAWN_TAGS_KEY: &str = "sessionChatWithdrawnTags";
/// How many CLI-withdrawn tags a session keeps at most; the oldest timestamps are dropped first.
const WITHDRAWN_TAGS_LIMIT: usize = 500;
/// Unpasted `ghostex show` page ids we have already notified the user about, persisted so a
/// gxserver restart never re-rings old pages and the 10-second sweep can notify once per page
/// even when a turn-end hook was missed (Q673).
const PUBLISHED_NOTIFIED_KEY: &str = "sessionChatPublishedPagesNotified";
/// How many published pages a session keeps at most; the oldest are dropped first.
const PUBLISHED_LIMIT: usize = 80;
/// Grace period after publishing while a session is idle before an unpasted page is auto-surfaced
/// into Needs you on the periodic sweep (turn end surfaces immediately after `SETTLE_DELAY`).
pub(crate) const UNPASTED_IDLE_GRACE_MS: i64 = 2_000;
/// Grace period while a session is still marked working before an unpasted page is auto-surfaced.
const UNPASTED_WORKING_GRACE_MS: i64 = 5 * 60 * 1_000;
/// How old an unpasted page whose questions have no tags may be and still notify.
const UNTAGGED_RING_MAX_AGE_MS: i64 = 10 * 60 * 1_000;
/// Marker stored in `ResourceEntry::linked_from` for a `ghostex show` page surfaced into Needs you
/// because no reply held its ```visual block. Existing desktop, web and phone clients already lift
/// `linked_from` entries into Needs you (`resource_index::add_linked_pages`).
const UNPASTED_LINKED_MARKER: &str = "published";
/// How many For later marks a session keeps at most; answered ones are dropped as they settle.
const LATER_LIMIT: usize = 500;
/// The agent's last words reach its transcript a moment after the turn-end hook.
const SETTLE_DELAY: Duration = Duration::from_millis(1_500);
/// How often running sessions are brought up to date.
const SWEEP_INTERVAL: Duration = Duration::from_secs(10);

/// One form or question page still waiting on the user.
#[derive(Clone, Debug)]
pub(crate) struct OpenAsker {
    /// The form's id or the page's id.
    pub(crate) id: String,
    pub(crate) kind: AskerKind,
    /// The form itself, for a ```questions block.
    pub(crate) form: Option<QuestionForm>,
    /// How many of its questions wait on the user (`Asker::waiting`).
    waiting: usize,
    /// It was asked after the user's last message.
    latest_turn: bool,
    /// The question tags it asks, uppercased.
    tags: Vec<String>,
    /// When the reply that asks it arrived (epoch ms), if the transcript says.
    at: Option<i64>,
    /// A page that asks nothing (gx-chat-core's `Asker::seen_only`): a status, which the Inbox
    /// lists apart from the asks. It is no question, so it stays out of the pink dot's count and
    /// never notifies ([`open_questions_record`], `newly` in `refresh`).
    seen_only: bool,
    /// Surfaced automatically from `sessionChatPublishedPages` because its ```visual block was
    /// not pasted into a reply (Q673).
    pub(crate) unpasted_published: bool,
}

impl OpenAsker {
    pub(crate) fn count(&self) -> usize {
        self.waiting
    }

    /// The question tags it still asks (the coordinator's open questions note, send.rs).
    pub(crate) fn waiting_tags(&self) -> Vec<String> {
        self.tags.clone()
    }

    /// When it was asked (epoch ms), if the transcript says.
    pub(crate) fn asked_at(&self) -> Option<i64> {
        self.at
    }
}

/// Cached settled output inputs for one ledger: when all of these match, `open_with` and
/// `index_with` return the previously computed results without re-settling or checking page files.
#[derive(Clone, PartialEq, Eq)]
struct SettledCacheKey {
    version: TranscriptFileVersion,
    queued: Vec<String>,
    forked_at: Option<i64>,
    cli_withdrawn: Vec<(String, i64)>,
    page_records_gen: u64,
}

/// Compact per-entry settlement overlay against `Ledger::entries`, avoiding holding a full
/// duplicate `Vec<ResourceEntry>` (titles, URLs, sources, thread refs) in memory per ledger.
#[derive(Clone)]
struct SettledEntryState {
    entry_index: usize,
    status: &'static str,
    tags_override: Option<Vec<String>>,
    answers_offset: Option<u64>,
}

/// What the transcript has said about questions so far.
#[derive(Default)]
pub(crate) struct Ledger {
    path: PathBuf,
    identity: String,
    incremental: SessionChatIncrementalState,
    /// Last transcript file version observed by `catch_up`, so unchanged files skip `File::open`.
    last_version: Option<TranscriptFileVersion>,
    /// The replies that can ask or withdraw questions, oldest first, with the user's message count
    /// when each arrived.
    asking: Vec<(ChatMessage, usize)>,
    /// The forms and pages whose answers are in the transcript.
    answered: Vec<String>,
    /// The pages whose answers the user took back (visual_pages/take_back.rs) as of the last
    /// [`read_open`]: the transcript keeps their answers for good, and they count for nothing.
    taken_back: Arc<HashSet<String>>,
    /// Where each answers message starts in the file, by form or page id: the last one, since a
    /// page can be answered again.
    answers_at: HashMap<String, u64>,
    /// How many messages the user (or anyone) sent.
    turns: usize,
    /// The forms and pages a turn end already notified about.
    notified: HashSet<String>,
    /// Every form, page and chart the transcript holds, as the resource index records them
    /// (statuses decided in [`Ledger::index`]).
    entries: Vec<ResourceEntry>,
    /// What the replies ask and withdraw, in order, kept small: the readings behind `entries`'
    /// statuses (`asking` keeps the messages themselves for the open questions).
    found: Vec<Found>,
    /// Parsed question forms indexed by form id, built incrementally as `asking` messages arrive
    /// so `open()` never re-clones or re-parses the whole conversation's markdown every sweep.
    forms: HashMap<String, QuestionForm>,
    /// Latest message timestamps (epoch ms) observed per uppercased tag in transcript `Found`
    /// items. Derived in memory during `observe` and `restore` (not persisted in `SavedLedger`)
    /// so unpasted/imported Live pages and board items honor transcript withdrawals and answers.
    tag_times: TranscriptTagTimes,
    /// Cached `tag_states(&[], |_| false)` for `asked_question_tags`, invalidated when `observe()`
    /// adds new questions or answers.
    cached_tag_states: Option<HashMap<String, bool>>,
    /// Cached `(open, settled entry states)` from the last `open_with` + `index_with` pass.
    cached_settled_key: Option<SettledCacheKey>,
    cached_open: Vec<OpenAsker>,
    cached_entry_states: Vec<SettledEntryState>,
    /// The index as last stored, loaded on first use and kept current, so a sweep that finds
    /// nothing new never reads or writes the table.
    stored: Option<Vec<ResourceEntry>>,
    /// Where the copy kept across restarts stops, and when it was written ([`Ledger::save`]).
    saved_offset: u64,
    saved_at: Option<Instant>,
    /// Last access timestamp for bounded LRU retention in `ledgers()`.
    last_accessed: Option<Instant>,
}

/// Cap on in-memory open-question ledgers; evicted ledgers restore cleanly from their saved copy
/// on disk if a session becomes active again. Large enough to hold busy machines with hundreds of
/// running sessions without Belady LRU thrashing during sweeps (stopped sessions are also pruned
/// every sweep).
const MAX_LEDGERS: usize = 1024;

/// One lock per session, so a long first read holds up only that session's own readers (a turn
/// end waits for the sweep's read instead of reading the file again).
fn ledgers() -> &'static Mutex<HashMap<String, Arc<Mutex<Ledger>>>> {
    static LEDGERS: OnceLock<Mutex<HashMap<String, Arc<Mutex<Ledger>>>>> = OnceLock::new();
    LEDGERS.get_or_init(Default::default)
}

fn get_or_insert_ledger(key: String) -> Option<Arc<Mutex<Ledger>>> {
    let mut map = ledgers().lock().ok()?;
    if let Some(existing) = map.get(&key) {
        return Some(Arc::clone(existing));
    }
    if map.len() >= MAX_LEDGERS {
        let oldest = map
            .iter()
            .filter(|(_, entry)| Arc::strong_count(entry) == 1)
            .min_by_key(|(_, entry)| {
                entry
                    .try_lock()
                    .ok()
                    .and_then(|ledger| ledger.last_accessed)
            })
            .map(|(k, _)| k.clone());
        if let Some(oldest) = oldest {
            map.remove(&oldest);
        }
    }
    Some(Arc::clone(map.entry(key).or_default()))
}

/// How many questions wait on the user in this session, as last recorded.
///
/// Any id currently put off For later (with an unexpired snooze or no end), removed, or opened is
/// excluded even if the stored `sessionChatOpenQuestions` record has not been refreshed from the
/// transcript yet, so snoozed asks never feed the pink dot until their snooze ends.
pub(crate) fn open_question_count(session: &Value) -> usize {
    recorded_count(session, "ids", "count", &read_ping_question_ids(session))
}

/// The forms and pages this session's Inbox lists as waiting, as last recorded: not the ones put
/// off For later, removed or opened.
pub(crate) fn open_question_ids(session: &Value) -> Vec<String> {
    let skipped: HashSet<String> = [
        later_ids(session),
        removed_ids(session),
        opened_ids(session),
    ]
    .concat()
    .into_iter()
    .collect();
    session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}/ids"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| !skipped.contains(*id))
        .map(str::to_string)
        .collect()
}

/// How many of [`open_question_count`] were asked after the user's latest message in the chat
/// (`OpenAsker::latest_turn`), as last recorded and filtered the same way; `None` when the record
/// predates `latestIds` (written by an older gxserver, here or on a connected computer).
///
/// CDXC:VoiceMode 2026-12-23 WHY: the voice agent announces a finished turn as waiting on a question only for the questions of that turn, the rule the notifications already follow ("Questions from earlier turns never notify again", the Notifications DECISION at the top of this file). What it lists counts every open question, as the pink dot does (`ForYou` in voice_agent/sessions.rs).
pub(crate) fn latest_open_question_count(session: &Value) -> Option<usize> {
    let Some(record) = session.pointer(&format!("/runtimeSettings/{RUNTIME_KEY}")) else {
        return Some(0);
    };
    record.get("latestIds")?;
    Some(recorded_count(session, "latestIds", "latestCount", &[]))
}

/// The record's `count_key`, less the ids of `ids_key` put off For later (with an unexpired
/// snooze or no end), removed or opened, and those in `read` (the Inbox's pings marked read).
fn recorded_count(session: &Value, ids_key: &str, count_key: &str, read: &[String]) -> usize {
    let count = session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}/{count_key}"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    if count == 0 {
        return 0;
    }
    let Some(ids) = session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}/{ids_key}"))
        .and_then(Value::as_array)
    else {
        return count;
    };
    if ids.is_empty() {
        return 0;
    }
    let later = later_ids(session);
    let removed = removed_ids(session);
    let opened = opened_ids(session);
    let remaining = ids
        .iter()
        .filter_map(Value::as_str)
        .filter(|id| {
            !later.iter().any(|skip| skip == id)
                && !removed.iter().any(|skip| skip == id)
                && !opened.iter().any(|skip| skip.eq_ignore_ascii_case(id))
                && !read.iter().any(|skip| skip.eq_ignore_ascii_case(id))
                && !crate::session_chat_resources::is_page_answered_immediately(id)
        })
        .count();
    if remaining == 0 {
        0
    } else if remaining == ids.len() {
        count
    } else {
        remaining.min(count)
    }
}

/// The forms and pages this session's user put off For later, as last recorded.
pub(crate) fn later_ids(session: &Value) -> Vec<String> {
    let expired = expired(session.pointer(&format!("/runtimeSettings/{LATER_UNTIL_KEY}")));
    session
        .pointer(&format!("/runtimeSettings/{LATER_KEY}"))
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .filter(|id| !expired.contains(*id))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Earliest future snooze expiry (`LATER_UNTIL_KEY`, epoch ms) among `LATER_KEY` ids that can
/// still change [`later_ids`] (and thus [`open_question_count`]) without a database write.
pub(crate) fn next_question_snooze_deadline_ms(session: &Value, now_ms: i64) -> Option<i64> {
    let later = session
        .pointer(&format!("/runtimeSettings/{LATER_KEY}"))
        .and_then(Value::as_array)?;
    let until = session
        .pointer(&format!("/runtimeSettings/{LATER_UNTIL_KEY}"))
        .and_then(Value::as_object)?;
    later
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|id| until.get(id).and_then(Value::as_i64))
        .filter(|&at| at > now_ms)
        .min()
}

/// The forms and pages this session's user removed without answering, as last recorded.
pub(crate) fn removed_ids(session: &Value) -> Vec<String> {
    session
        .pointer(&format!("/runtimeSettings/{REMOVED_KEY}"))
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Load the question and page lists for one queue frame together, using
/// the same read transaction and expiry instant for both snooze fields.
pub(crate) struct FrameLists {
    pub later: Vec<String>,
    pub until: Value,
    pub reminded: Vec<String>,
    pub removed: Vec<String>,
    pub starred: Vec<String>,
    pub opened: Vec<String>,
    pub pings: Vec<String>,
}
pub(crate) fn frame_lists(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> FrameLists {
    let runtime: Value = db
        .prepare_cached(
            "SELECT runtimeSettingsJson FROM sessions WHERE projectId=?1 AND sessionId=?2",
        )
        .ok()
        .and_then(|mut q| {
            q.query_row([project_id, session_id], |r| r.get::<_, String>(0))
                .ok()
        })
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let list =
        |key: &str| serde_json::from_value::<Vec<String>>(runtime[key].clone()).unwrap_or_default();
    let mut later = list(LATER_KEY);
    let expired = expired(Some(&runtime[LATER_UNTIL_KEY]));
    later.retain(|id| !expired.contains(id));
    let now = now_ms();
    let until = Value::Object(
        runtime[LATER_UNTIL_KEY]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(id, at)| later.contains(id) && at.as_i64().is_some_and(|at| at > now))
            .map(|(id, at)| (id.clone(), at.clone()))
            .collect(),
    );
    FrameLists {
        later,
        until,
        reminded: list(REMINDED_KEY),
        removed: list(REMOVED_KEY),
        starred: list(STARRED_KEY),
        opened: list(OPENED_KEY),
        pings: list(READ_PINGS_KEY),
    }
}

/// [`later_ids`] read straight from the database, for the chat's frames (`laterQuestionIds`).
pub(crate) fn read_later_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    let expired = expired(Some(&read_until(db, project_id, session_id)));
    read_id_list(db, project_id, session_id, LATER_KEY)
        .into_iter()
        .filter(|id| !expired.contains(id))
        .collect()
}

/// The snoozes still running, by id: when each comes back (epoch ms), for the chat's frames
/// (`laterQuestionUntil`, the dock's Snoozed row). An id no longer put off is left out.
pub(crate) fn read_later_until(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Value {
    let later: HashSet<String> = read_later_ids(db, project_id, session_id)
        .into_iter()
        .collect();
    let now = now_ms();
    let until = read_until(db, project_id, session_id);
    Value::Object(
        until
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(id, at)| later.contains(*id) && at.as_i64().is_some_and(|at| at > now))
            .map(|(id, at)| (id.clone(), at.clone()))
            .collect(),
    )
}

/// The snoozes' ends (`LATER_UNTIL_KEY`), an object.
fn read_until(db: &rusqlite::Connection, project_id: &str, session_id: &str) -> Value {
    let value: Option<String> = db
        .query_row(
            &format!(
                "SELECT json_extract(runtimeSettingsJson, '$.{LATER_UNTIL_KEY}') FROM sessions WHERE projectId = ?1 AND sessionId = ?2"
            ),
            rusqlite::params![project_id, session_id],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten()
        .flatten();
    value
        .and_then(|text| serde_json::from_str(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn write_until(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    until: &Value,
) -> anyhow::Result<()> {
    db.execute(
        &format!(
            r#"UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{LATER_UNTIL_KEY}', json(?3))
            WHERE projectId = ?1 AND sessionId = ?2"#
        ),
        rusqlite::params![project_id, session_id, serde_json::to_string(until)?],
    )?;
    Ok(())
}

/// [`removed_ids`] read straight from the database, for the chat's frames (`removedQuestionIds`).
pub(crate) fn read_removed_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, REMOVED_KEY)
}

fn read_id_list(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
) -> Vec<String> {
    let sql = format!(
        "SELECT json_extract(runtimeSettingsJson, '$.{key}') FROM sessions WHERE projectId = ?1 AND sessionId = ?2"
    );
    let value: Option<String> = db
        .prepare_cached(&sql)
        .ok()
        .and_then(|mut stmt| {
            stmt.query_row(rusqlite::params![project_id, session_id], |row| row.get(0))
                .optional()
                .ok()
        })
        .flatten()
        .flatten();
    value
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Writes the session's For later list (`None` or empty clears it) and tells every client: the
/// chat's frame carries the list, the sidebar's presentation the count.
fn write_later(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    ids: &[String],
) -> anyhow::Result<()> {
    write_id_list(state, db, project_id, session_id, LATER_KEY, ids)
}

pub(crate) fn emit_id_list_changed(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) {
    crate::session_chat_queue::bump_inbox_version(project_id, session_id);
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    if let Ok(Some(session)) = repository.get_session(project_id, session_id) {
        crate::session_chat_interactive::emit_session_chat_prompt_state_frame(state, &session);
    }
}

fn write_id_list(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
    ids: &[String],
) -> anyhow::Result<()> {
    let _ = write_id_list_changed(state, db, project_id, session_id, key, ids)?;
    Ok(())
}

fn write_id_list_changed(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
    ids: &[String],
) -> anyhow::Result<bool> {
    let changed = if ids.is_empty() {
        db.execute(
            &format!(
                r#"UPDATE sessions SET runtimeSettingsJson = json_remove(runtimeSettingsJson, '$.{key}')
                WHERE projectId = ?1 AND sessionId = ?2
                AND json_extract(runtimeSettingsJson, '$.{key}') IS NOT NULL"#
            ),
            rusqlite::params![project_id, session_id],
        )?
    } else {
        db.execute(
            &format!(
                r#"UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{key}', json(?3))
                WHERE projectId = ?1 AND sessionId = ?2"#
            ),
            rusqlite::params![project_id, session_id, serde_json::to_string(ids)?],
        )?
    };
    if changed > 0 && db.is_autocommit() {
        emit_id_list_changed(state, db, project_id, session_id);
    }
    Ok(changed > 0)
}

/// `answerSessionChatPrompt` with `kind: "questionForLater"`: puts a form or page off For later
/// (`later`), or back to unanswered, then brings the session's count up to date. Blocking.
pub(crate) fn set_later(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    id: &str,
    later: bool,
    snooze_end: Option<i64>,
) -> anyhow::Result<()> {
    let db = open_gxserver_database(&state.paths)?;
    if later {
        // A mark on one that is over would be forgotten by the next refresh: say why instead.
        if let Some(why) = over_already(state, &db, project_id, session_id, id) {
            anyhow::bail!(why);
        }
    }
    let guard = lock_later();
    // A snooze's end, or none for For later with no end; back to unanswered forgets it.
    let mut until = read_until(&db, project_id, session_id);
    let ends_at = snooze_end.filter(|_| later);
    if let Some(map) = until.as_object_mut() {
        map.retain(|_, at| at.as_i64().is_some_and(|at| at > now_ms()));
        match ends_at {
            Some(at) => {
                map.insert(id.to_string(), json!(at));
            }
            None => {
                map.remove(id);
            }
        }
    }
    write_until(&db, project_id, session_id, &until)?;
    crate::session_chat_queue::bump_inbox_version(project_id, session_id);
    if let Some(at) = ends_at.filter(|at| !snooze::is_indefinite(*at)) {
        // It comes back by itself: the count and every client's list are brought up to date at
        // its end (after a restart, the lists leave out an end that has passed).
        let (state, project_id, session_id) = (
            state.clone(),
            project_id.to_string(),
            session_id.to_string(),
        );
        let mut shutdown = state.shutdown_tx.subscribe();
        let wait_ms = (at - now_ms()).max(0) as u64 + 500;
        let run_wake = move || {
            crate::session_chat_queue::bump_inbox_version(&project_id, &session_id);
            if let Ok(db) = open_gxserver_database(&state.paths) {
                let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
                if let Ok(Some(session)) = repository.get_session(&project_id, &session_id) {
                    crate::session_chat_interactive::emit_session_chat_prompt_state_frame(
                        &state, &session,
                    );
                }
                let _ = crate::server::schedule_presentation_session_delta(
                    &state,
                    &db,
                    &repository,
                    &project_id,
                    &session_id,
                );
            }
            refresh(&state, &project_id, &session_id, None);
        };
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                tokio::select! {
                    _ = shutdown.recv() => return,
                    _ = tokio::time::sleep(Duration::from_millis(wait_ms)) => {}
                }
                let _ = tokio::task::spawn_blocking(run_wake).await;
            });
        } else {
            drop(shutdown);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(wait_ms));
                run_wake();
            });
        }
    }
    let mut ids = read_id_list(&db, project_id, session_id, LATER_KEY);
    let known = ids.iter().any(|known| known == id);
    if known == later {
        drop(guard);
        // A snooze again on one already put off still updates its end above; tell the clients.
        if ends_at.is_some() {
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            let _ = crate::server::schedule_presentation_session_delta(
                state,
                &db,
                &repository,
                project_id,
                session_id,
            );
            refresh(state, project_id, session_id, None);
        }
        return Ok(());
    }
    if later {
        ids.push(id.to_string());
        if ids.len() > LATER_LIMIT {
            ids.drain(..ids.len() - LATER_LIMIT);
        }
    } else {
        ids.retain(|known| known != id);
    }
    write_later(state, &db, project_id, session_id, &ids)?;
    drop(guard);
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let _ = crate::server::schedule_presentation_session_delta(
        state,
        &db,
        &repository,
        project_id,
        session_id,
    );
    refresh(state, project_id, session_id, None);
    Ok(())
}

/// Why form or page `id` can no longer be put off, or `None` while it can.
fn over_already(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    id: &str,
) -> Option<&'static str> {
    let root = &state.paths.root_dir;
    if crate::visual_pages::page_id_of(id).is_some() {
        if crate::visual_pages::is_page_retired(root, id) {
            return Some("The agent replaced or withdrew this page.");
        }
        if crate::visual_pages::page_answered(root, id) {
            return Some("This page is already done.");
        }
    }
    read_removed_ids(db, project_id, session_id)
        .iter()
        .any(|known| known == id)
        .then_some("This was already dismissed.")
}

/// Takes `dropped` off the session's For later list as it is now, not as the caller read it.
fn forget_later(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    dropped: &HashSet<String>,
) -> anyhow::Result<()> {
    let _guard = lock_later();
    let mut ids = read_id_list(db, project_id, session_id, LATER_KEY);
    ids.retain(|id| !dropped.contains(id));
    write_later(state, db, project_id, session_id, &ids)
}

/// Every session that put page `id` off For later (page ids are 32 random hex characters).
pub(crate) fn sessions_putting_off(db: &rusqlite::Connection, id: &str) -> Vec<(String, String)> {
    db.prepare(&format!(
        "SELECT projectId, sessionId FROM sessions
        WHERE instr(COALESCE(json_extract(runtimeSettingsJson, '$.{LATER_KEY}'), ''), ?1) > 0"
    ))
    .and_then(|mut statement| {
        statement
            .query_map(rusqlite::params![id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    })
    .unwrap_or_default()
}

/// Before page `old` is retired because `newest` replaces it: a session that put `old` off For
/// later keeps `newest` put off too, with the same end when it was snoozed.
///
/// CDXC:SessionChat 2026-12-27 DECISION:
/// User, of a Live page whose For later went away by itself: "i clickd for later here it switched
/// to this then switched right back pleas fix". For later stays until the reader takes it back or
/// answers, also when the agent publishes a new version of the page.
pub(crate) fn carry_later(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    old: &str,
    newest: &str,
) -> anyhow::Result<()> {
    let _guard = lock_later();
    let mut ids = read_later_ids(db, project_id, session_id);
    if !ids.iter().any(|id| id == old) || ids.iter().any(|id| id == newest) {
        return Ok(());
    }
    let mut until = read_until(db, project_id, session_id);
    if let Some(map) = until.as_object_mut() {
        if let Some(end) = map.remove(old) {
            map.insert(newest.to_string(), end);
            write_until(db, project_id, session_id, &until)?;
        }
    }
    ids.retain(|id| id != old);
    ids.push(newest.to_string());
    write_later(state, db, project_id, session_id, &ids)
}

/// `answerSessionChatPrompt` with `kind: "questionRemove"`: removes a form or page without
/// answering it (it leaves the For later list too), then brings the session's count up to date.
/// Nothing reaches the agent. Blocking.
/// Serializes concurrent `set_removed` / `unset_removed` calls (e.g. Mark all read / Undo / bundle
/// Read all firing multiple page requests at once) so read-modify-write of `REMOVED_KEY` never drops
/// sibling page IDs.
static REMOVED_WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn set_removed(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    id: &str,
) -> anyhow::Result<()> {
    set_removed_when(state, project_id, session_id, id, || true)
}

/// [`set_removed`], unless `still` says no once the page is on the list: then it is taken off again
/// before anyone reads it. `still` runs under the list's lock.
pub(crate) fn set_removed_when(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    id: &str,
    still: impl FnOnce() -> bool,
) -> anyhow::Result<()> {
    // Acquire the DB checkout BEFORE `REMOVED_WRITE_LOCK` so this matches callers that already
    // hold a checkout (such as `visual_pages/retire.rs`) and cannot invert lock order against the
    // pool's active-checkout gate.
    let changed = {
        let db = open_gxserver_database(&state.paths)?;
        let changed = {
            let _guard = REMOVED_WRITE_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let changed = remove_without_refresh(state, &db, project_id, session_id, id)?;
            if changed && !still() {
                take_off_removed(state, &db, project_id, session_id, id)?;
                false
            } else {
                changed
            }
        };
        if changed {
            let repository =
                crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
            let _ = crate::session_needs_you::settle_done_statuses_for_page(
                state,
                &db,
                &repository,
                project_id,
                session_id,
                id,
            );
            crate::coordinators::forget_unlinked_coordinator_pages(
                &db,
                &(project_id.to_string(), session_id.to_string()),
                &[id.to_string()],
            );
        }
        changed
    };
    if changed {
        refresh(state, project_id, session_id, None);
    }
    Ok(())
}

/// `answerSessionChatPrompt` with `kind: "questionRestore"`: undoes a removal (`set_removed`) so
/// Mark all read Undo (Q4685 A) brings the page back cleanly across clients and restarts. Blocking.
pub(crate) fn unset_removed(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    id: &str,
) -> anyhow::Result<()> {
    let changed = {
        let db = open_gxserver_database(&state.paths)?;
        let _guard = REMOVED_WRITE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Its reason goes with it: dismissed later by the reader, it says Dismissed.
        crate::visual_pages::forget_over_reason(&state.paths.root_dir, id);
        take_off_removed(state, &db, project_id, session_id, id)?
    };
    if changed {
        refresh(state, project_id, session_id, None);
    }
    Ok(())
}

/// Takes `id` off the removed list, without a refresh. `false` when it was not on it.
fn take_off_removed(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    id: &str,
) -> anyhow::Result<bool> {
    let mut removed = read_removed_ids(db, project_id, session_id);
    let before = removed.len();
    removed.retain(|known| known != id);
    if removed.len() == before {
        return Ok(false);
    }
    remove_timestamp_entry(db, project_id, session_id, REMOVED_AT_KEY, id);
    crate::session_chat_resources::forget_page_answered_immediately(id);
    crate::session_chat_resources::invalidate_session(project_id, session_id);
    write_id_list(state, db, project_id, session_id, REMOVED_KEY, &removed)?;
    Ok(true)
}

/// Serializes concurrent `record_withdrawn_tags` updates so parallel CLI calls never drop sibling
/// withdrawn tags.
static WITHDRAWN_TAGS_WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Per-tag latest transcript timestamps (`TAG -> Option<epoch_ms>`), kept in memory on [`Ledger`].
#[derive(Clone, Debug, Default)]
struct TranscriptTagTimes {
    withdrawn: HashMap<String, Option<i64>>,
    asked: HashMap<String, Option<i64>>,
    said: HashMap<String, Option<i64>>,
}

impl TranscriptTagTimes {
    fn note(&mut self, found: &[Found], at: Option<i64>) {
        for item in found {
            match item {
                Found::Withdraw(tags) => {
                    for tag in tags {
                        record_tag_time(&mut self.withdrawn, tag, at);
                    }
                }
                Found::Asker(asker) => {
                    let asker_at = asker.at.or(at);
                    for tag in &asker.tags {
                        record_tag_time(&mut self.asked, tag, asker_at);
                    }
                }
                Found::Said(tags) => {
                    for tag in tags {
                        record_tag_time(&mut self.said, tag, at);
                    }
                }
                Found::Answers(..) | Found::OutsideAnswers { .. } => {}
            }
        }
    }
}

fn record_tag_time(map: &mut HashMap<String, Option<i64>>, tag: &str, at: Option<i64>) {
    let key = tag.trim().to_ascii_uppercase();
    if key.is_empty() {
        return;
    }
    map.entry(key)
        .and_modify(|prev| match (*prev, at) {
            (Some(old), Some(new)) if new > old => *prev = Some(new),
            (None, Some(new)) => *prev = Some(new),
            _ => {}
        })
        .or_insert(at);
}

fn time_at_or_after(event: Option<i64>, anchor: Option<i64>) -> bool {
    match (event, anchor) {
        (Some(ev), Some(an)) => ev >= an,
        (None, _) | (_, None) => true,
    }
}

fn strict_time_at_or_after(event: Option<i64>, anchor: Option<i64>) -> bool {
    match (event, anchor) {
        (Some(ev), Some(an)) => ev >= an,
        (None, None) => true,
        _ => false,
    }
}

/// CLI-withdrawn question tags for `(project_id, session_id)` (`UPPER_TAG -> epoch_ms`).
pub(crate) fn read_withdrawn_tags(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> HashMap<String, i64> {
    let value: Option<String> = db
        .query_row(
            &format!(
                "SELECT json_extract(runtimeSettingsJson, '$.{WITHDRAWN_TAGS_KEY}') FROM sessions WHERE projectId = ?1 AND sessionId = ?2"
            ),
            rusqlite::params![project_id, session_id],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten()
        .flatten();
    value
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|val| val.as_object().cloned())
        .map(|map| {
            map.into_iter()
                .filter_map(|(tag, ts)| {
                    let upper = tag.trim().to_ascii_uppercase();
                    (!upper.is_empty()).then_some(ts.as_i64().map(|ms| (upper, ms)))?
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Records `tags` as explicitly withdrawn at `at_ms` on `(project_id, session_id)`.
pub(crate) fn record_withdrawn_tags(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    tags: &[String],
    at_ms: i64,
) -> anyhow::Result<bool> {
    if tags.is_empty() {
        return Ok(false);
    }
    let _guard = WITHDRAWN_TAGS_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut map = read_withdrawn_tags(db, project_id, session_id);
    let mut changed = false;
    for raw in tags {
        let upper = raw.trim().to_ascii_uppercase();
        if upper.is_empty() {
            continue;
        }
        let slot = map.entry(upper).or_insert(i64::MIN);
        if at_ms > *slot {
            *slot = at_ms;
            changed = true;
        }
    }
    if !changed {
        return Ok(false);
    }
    if map.len() > WITHDRAWN_TAGS_LIMIT {
        let mut pairs: Vec<(String, i64)> = map.into_iter().collect();
        pairs.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        let drop_count = pairs.len() - WITHDRAWN_TAGS_LIMIT;
        map = pairs.into_iter().skip(drop_count).collect();
    }
    let encoded = serde_json::to_string(&map)?;
    db.execute(
        &format!(
            r#"UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{WITHDRAWN_TAGS_KEY}', json(?3))
            WHERE projectId = ?1 AND sessionId = ?2"#
        ),
        rusqlite::params![project_id, session_id, encoded],
    )?;
    Ok(true)
}

/// Persisted CLI withdrawals merged with the session's in-memory transcript `Found::Withdraw`
/// timestamps (`UPPER_TAG -> Option<epoch_ms>`). Never blocks waiting on transcript file I/O.
pub(crate) fn effective_withdrawn_tags(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> HashMap<String, Option<i64>> {
    let mut merged: HashMap<String, Option<i64>> = read_withdrawn_tags(db, project_id, session_id)
        .into_iter()
        .map(|(tag, ts)| (tag, Some(ts)))
        .collect();
    let ledger_key = crate::server::session_observer_key(project_id, session_id);
    let entry = ledgers()
        .lock()
        .ok()
        .and_then(|map| map.get(&ledger_key).cloned());
    if let Some(entry) = entry {
        if let Ok(ledger) = entry.lock() {
            for (tag, ts) in &ledger.tag_times.withdrawn {
                record_tag_time(&mut merged, tag, *ts);
            }
        }
    }
    merged
}

/// Applies explicit CLI tag withdrawals (`sessionChatWithdrawnTags`) onto settled askers so
/// transcript forms and pasted pages drop withdrawn tags in `open`, `index`, and `tag_outcomes`.
fn apply_cli_withdrawals(
    askers: &mut [ghostex_gx_chat_core::transcript::open_questions::Asker],
    cli_withdrawn: &HashMap<String, i64>,
) {
    if cli_withdrawn.is_empty() {
        return;
    }
    for asker in askers.iter_mut() {
        if asker.answered || asker.tags.is_empty() {
            continue;
        }
        let mut added = false;
        for tag in &asker.tags {
            let upper = tag.to_ascii_uppercase();
            let withdrawn = cli_withdrawn
                .get(&upper)
                .is_some_and(|&w| asker.at.is_none_or(|a| w >= a));
            if !withdrawn {
                continue;
            }
            if !asker
                .withdrawn
                .iter()
                .any(|known| known.eq_ignore_ascii_case(tag))
            {
                asker.withdrawn.push(tag.clone());
                added = true;
            }
            if !asker
                .superseded
                .iter()
                .any(|known| known.eq_ignore_ascii_case(tag))
            {
                asker.superseded.push(tag.clone());
                added = true;
            }
        }
        if added && asker.superseded.len() >= asker.tags.len() {
            asker.obsolete = true;
        }
    }
}

/// Whether `tag` on a published page with anchor time `anchor_ms` is withdrawn, superseded by a
/// later chat ask, or answered in plain user words.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PublishedTagStatus {
    Open,
    Withdrawn,
    Superseded,
    AnsweredInWords,
}

fn published_tag_status(
    tag: &str,
    anchor_ms: Option<i64>,
    tag_times: &TranscriptTagTimes,
    cli_withdrawn: &HashMap<String, i64>,
) -> PublishedTagStatus {
    let upper = tag.trim().to_ascii_uppercase();
    if let Some(&w) = cli_withdrawn.get(&upper) {
        if anchor_ms.is_none_or(|a| w >= a) {
            return PublishedTagStatus::Withdrawn;
        }
    }
    if let Some(&w) = tag_times.withdrawn.get(&upper) {
        if time_at_or_after(w, anchor_ms) {
            return PublishedTagStatus::Withdrawn;
        }
    }
    if let Some(&asked) = tag_times.asked.get(&upper) {
        if matches!((asked, anchor_ms), (Some(a), Some(an)) if a > an) {
            return PublishedTagStatus::Superseded;
        }
    }
    if let Some(&said) = tag_times.said.get(&upper) {
        if strict_time_at_or_after(said, anchor_ms) {
            return PublishedTagStatus::AnsweredInWords;
        }
    }
    PublishedTagStatus::Open
}

/// [`set_removed`]'s lists alone, for a caller that brings the count up to date itself (`refresh`
/// taking back a page its agent retired elsewhere). `false` when it was already removed.
pub(crate) fn remove_without_refresh(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    id: &str,
) -> anyhow::Result<bool> {
    let mut removed = read_removed_ids(db, project_id, session_id);
    if removed.iter().any(|known| known == id) {
        return Ok(false);
    }
    removed.push(id.to_string());
    if removed.len() > REMOVED_LIMIT {
        removed.drain(..removed.len() - REMOVED_LIMIT);
    }
    if read_later_ids(db, project_id, session_id)
        .iter()
        .any(|known| known == id)
    {
        let dropped = HashSet::from([id.to_string()]);
        forget_later(state, db, project_id, session_id, &dropped)?;
    }
    // A removed page is no longer opened either (`set_opened`).
    let mut opened = read_opened_page_ids(db, project_id, session_id);
    if opened.iter().any(|known| known.eq_ignore_ascii_case(id)) {
        opened.retain(|known| !known.eq_ignore_ascii_case(id));
        remove_timestamp_entry(db, project_id, session_id, OPENED_AT_KEY, id);
        write_id_list(state, db, project_id, session_id, OPENED_KEY, &opened)?;
    }
    if !crate::visual_pages::is_page_retired(&state.paths.root_dir, id) {
        record_timestamp_entry(
            db,
            project_id,
            session_id,
            REMOVED_AT_KEY,
            id,
            chrono::Utc::now().timestamp_millis(),
            &removed,
        );
    }
    crate::session_chat_resources::invalidate_session(project_id, session_id);
    write_id_list(state, db, project_id, session_id, REMOVED_KEY, &removed)?;
    Ok(true)
}

fn read_timestamp_map(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
) -> HashMap<String, i64> {
    let value: Option<String> = db
        .query_row(
            &format!(
                "SELECT json_extract(runtimeSettingsJson, '$.{key}') FROM sessions WHERE projectId = ?1 AND sessionId = ?2"
            ),
            rusqlite::params![project_id, session_id],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten()
        .flatten();
    value
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|val| val.as_object().cloned())
        .map(|map| {
            map.into_iter()
                .filter_map(|(id, ts)| {
                    let lower = id.trim().to_ascii_lowercase();
                    (!lower.is_empty()).then_some(ts.as_i64().map(|ms| (lower, ms)))?
                })
                .collect()
        })
        .unwrap_or_default()
}

fn write_timestamp_map(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
    map: &HashMap<String, i64>,
) {
    let _ = if map.is_empty() {
        db.execute(
            &format!(
                "UPDATE sessions SET runtimeSettingsJson = json_remove(runtimeSettingsJson, '$.{key}') WHERE projectId = ?1 AND sessionId = ?2"
            ),
            rusqlite::params![project_id, session_id],
        )
    } else if let Ok(encoded) = serde_json::to_string(map) {
        db.execute(
            &format!(
                "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{key}', json(?3)) WHERE projectId = ?1 AND sessionId = ?2"
            ),
            rusqlite::params![project_id, session_id, encoded],
        )
    } else {
        return;
    };
}

fn record_timestamp_entry(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
    id: &str,
    at_ms: i64,
    keep_ids: &[String],
) {
    let lower = id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return;
    }
    let keep: HashSet<String> = keep_ids.iter().map(|s| s.to_ascii_lowercase()).collect();
    let mut map = read_timestamp_map(db, project_id, session_id, key);
    map.retain(|known, _| keep.contains(known));
    map.insert(lower, at_ms);
    write_timestamp_map(db, project_id, session_id, key, &map);
}

fn remove_timestamp_entry(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
    id: &str,
) {
    let lower = id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return;
    }
    let mut map = read_timestamp_map(db, project_id, session_id, key);
    if map.remove(&lower).is_some() {
        write_timestamp_map(db, project_id, session_id, key, &map);
    }
}

/// Per-id latest seen/dismissed/opened epoch ms for `(project_id, session_id)` (`lower_id -> ms`),
/// used by `session_chat_resources` to populate `ResourceEntry.settled_at_ms` (W172).
pub(crate) fn read_settled_timestamps(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> HashMap<String, i64> {
    let mut out = read_timestamp_map(db, project_id, session_id, OPENED_AT_KEY);
    for (id, at_ms) in read_timestamp_map(db, project_id, session_id, REMOVED_AT_KEY) {
        out.entry(id)
            .and_modify(|existing| *existing = (*existing).max(at_ms))
            .or_insert(at_ms);
    }
    out
}

/// The pages starred in this session's chat (`STARRED_KEY`), for the chat's frames
/// (`starredPageIds`).
pub(crate) fn read_starred_page_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, STARRED_KEY)
}

/// Every chat's starred pages, and every chat's pages (and forms) removed without an answer, in
/// lower case.
pub(crate) fn starred_and_removed_pages(
    db: &rusqlite::Connection,
) -> rusqlite::Result<(HashSet<String>, HashSet<String>)> {
    let mut statement = db.prepare(&format!(
        "SELECT json_extract(runtimeSettingsJson, '$.{STARRED_KEY}'), json_extract(runtimeSettingsJson, '$.{REMOVED_KEY}') FROM sessions"
    ))?;
    let mut rows = statement.query([])?;
    let (mut starred, mut removed) = (HashSet::new(), HashSet::new());
    while let Some(row) = rows.next()? {
        for (column, ids) in [&mut starred, &mut removed].into_iter().enumerate() {
            let list: Vec<String> = row
                .get::<_, Option<String>>(column)?
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default();
            ids.extend(list.into_iter().map(|id| id.to_ascii_lowercase()));
        }
    }
    Ok((starred, removed))
}

const STARRED_CACHE_LIMIT: usize = 512;

fn starred_cache() -> &'static Mutex<HashMap<(std::path::PathBuf, String, String), Vec<String>>> {
    static CACHE: OnceLock<Mutex<HashMap<(std::path::PathBuf, String, String), Vec<String>>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached_starred_page_ids(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Option<Vec<String>> {
    let key = (
        state.paths.state_db_file.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    if let Ok(cache) = starred_cache().lock() {
        if let Some(ids) = cache.get(&key) {
            return Some(ids.clone());
        }
    }
    let db = open_gxserver_database(&state.paths).ok()?;
    let ids = read_starred_page_ids(&db, project_id, session_id);
    if let Ok(mut cache) = starred_cache().lock() {
        if cache.len() >= STARRED_CACHE_LIMIT && !cache.contains_key(&key) {
            cache.clear();
        }
        cache.insert(key, ids.clone());
    }
    Some(ids)
}

/// Whether `page_id` is a starred page or a version of a starred page's file (`sourcePath` on the
/// page records), for the page window's ⋯ menu (`readVisualPageSource`'s `starred`). Uses the
/// cached starred list and the caller's already-read `known_source_path` so 2-second Live page
/// source polls avoid touching SQLite or re-reading the page's JSON record.
pub(crate) fn page_starred_for_source(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    page_id: &str,
    known_source_path: Option<&str>,
) -> Option<bool> {
    let starred = cached_starred_page_ids(state, project_id, session_id)?;
    if starred.is_empty() {
        return Some(false);
    }
    if starred.iter().any(|known| known == page_id) {
        return Some(true);
    }
    let root = &state.paths.root_dir;
    let file = match known_source_path.filter(|path| !path.is_empty()) {
        Some(path) => path.to_string(),
        None => crate::visual_pages::page_source_path(root, page_id)?,
    };
    Some(
        starred.iter().any(|known| {
            crate::visual_pages::page_source_path(root, known).as_deref() == Some(&file)
        }),
    )
}

/// `answerSessionChatPrompt` with `kind: "pageStar"`: stars a page in this session's chat, or
/// takes its star off. Taking it off also takes off the star of every other version of the same
/// file (the same `sourcePath`), since the chat shows that star on the newest version. Nothing
/// reaches the agent. Blocking.
///
/// CDXC:SessionChat 2026-11-16 DECISION:
/// BANOZZ asked on Discord ("star resources", 2026-11-13) to star pages in a chat and find them in
/// Resources; the user promised it and picked on the star-resources page: pages only (Q3540), a
/// Starred entry in the Resources filter and no group of its own, starred rows staying in their
/// groups (Q3541, Q3542), newest first (Q3543), stars per session (Q3548) that agents cannot read
/// (Q3549), and a star that follows a newer version of the same file (Q3547).
pub(crate) fn set_starred(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    page_id: &str,
    starred: bool,
) -> anyhow::Result<()> {
    let db = open_gxserver_database(&state.paths)?;
    let mut ids = read_starred_page_ids(&db, project_id, session_id);
    let before = ids.len();
    if starred {
        if ids.iter().any(|known| known == page_id) {
            return Ok(());
        }
        ids.push(page_id.to_string());
        if ids.len() > STARRED_LIMIT {
            ids.drain(..ids.len() - STARRED_LIMIT);
        }
    } else {
        let root = &state.paths.root_dir;
        let file = crate::visual_pages::page_source_path(root, page_id);
        ids.retain(|known| {
            known != page_id
                && (file.is_none() || crate::visual_pages::page_source_path(root, known) != file)
        });
        if ids.len() == before {
            return Ok(());
        }
    }
    write_id_list(state, &db, project_id, session_id, STARRED_KEY, &ids)?;
    if let Ok(mut cache) = starred_cache().lock() {
        let key = (
            state.paths.state_db_file.clone(),
            project_id.to_string(),
            session_id.to_string(),
        );
        if cache.len() >= STARRED_CACHE_LIMIT && !cache.contains_key(&key) {
            cache.clear();
        }
        cache.insert(key, ids);
    }
    Ok(())
}

/// The pages that wait only to be seen which the reader opened (`OPENED_KEY`), for the chat's
/// frames (`openedPageIds`).
pub(crate) fn read_opened_page_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, OPENED_KEY)
}

/// The Inbox's pings marked read (`READ_PINGS_KEY`), for the chat's frames (`readPingKeys`).
pub(crate) fn read_read_ping_keys(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, READ_PINGS_KEY)
}

/// The Inbox's pings marked read, as last recorded on the session (dock row keys).
pub(crate) fn read_ping_keys(session: &Value) -> Vec<String> {
    session
        .pointer(&format!("/runtimeSettings/{READ_PINGS_KEY}"))
        .and_then(Value::as_array)
        .map(|keys| {
            keys.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The forms and pages whose Inbox ping was marked read (`dock-questions:<id>` keys): they leave
/// the pink dot's count ([`open_question_count`]).
fn read_ping_question_ids(session: &Value) -> Vec<String> {
    read_ping_keys(session)
        .iter()
        .filter_map(|key| key.strip_prefix("dock-questions:"))
        .map(str::to_string)
        .collect()
}

/// `answerSessionChatPrompt` with `kind: "pingsRead"`: the Inbox's Mark all read on its Pings.
/// The pings stay listed but leave the count (the pink dot and the Inbox's pink number), as an
/// opened page does; nothing reaches the agent (gx-chat-core extras/inbox_pings.rs, where the
/// decision lives). With `unread`, `kind: "pingsUnread"`: the Undo of that Mark all read takes the
/// keys off the list again, so they count and stand out once more. Once no card waits, the alert
/// of a thread's question is read too, as when it is snoozed; Undo leaves the alerts alone. Blocking.
pub(crate) fn set_pings_read(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    keys: &[String],
    unread: bool,
) -> anyhow::Result<()> {
    let db = open_gxserver_database(&state.paths)?;
    let mut read = read_read_ping_keys(&db, project_id, session_id);
    let before = read.clone();
    if unread {
        read.retain(|known| !keys.contains(known));
    } else {
        for key in keys {
            if !read.iter().any(|known| known == key) {
                read.push(key.clone());
            }
        }
    }
    if read == before {
        return Ok(());
    }
    if read.len() > READ_PINGS_LIMIT {
        read.drain(..read.len() - READ_PINGS_LIMIT);
    }
    // The write's own frame carries the list to the chats; the sidebar's pink dot
    // (`pendingQuestionCount`) is counted again from the session.
    write_id_list(state, &db, project_id, session_id, READ_PINGS_KEY, &read)?;
    if !unread {
        let key = (project_id.to_string(), session_id.to_string());
        crate::notification_feed::clear_coordinator_worker_ask_if_none_open(state, &db, &key);
    }
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    crate::server::schedule_presentation_session_delta(
        state,
        &db,
        &repository,
        project_id,
        session_id,
    )?;
    Ok(())
}

/// The opened pages as last recorded on the session.
fn opened_ids(session: &Value) -> Vec<String> {
    session
        .pointer(&format!("/runtimeSettings/{OPENED_KEY}"))
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// `answerSessionChatPrompt` with `kind: "pageOpened"`: the reader opened a page that waits only
/// to be looked at. It stays listed but leaves the count. Nothing reaches the agent. Blocking.
pub(crate) fn set_opened(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    page_id: &str,
) -> anyhow::Result<()> {
    let db = open_gxserver_database(&state.paths)?;
    let mut ids = read_opened_page_ids(&db, project_id, session_id);
    if ids.iter().any(|known| known.eq_ignore_ascii_case(page_id)) {
        return Ok(());
    }
    ids.push(page_id.to_string());
    if ids.len() > OPENED_LIMIT {
        ids.drain(..ids.len() - OPENED_LIMIT);
    }
    record_timestamp_entry(
        &db,
        project_id,
        session_id,
        OPENED_AT_KEY,
        page_id,
        chrono::Utc::now().timestamp_millis(),
        &ids,
    );
    crate::session_chat_resources::invalidate_session(project_id, session_id);
    write_id_list(state, &db, project_id, session_id, OPENED_KEY, &ids)?;
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    let _ = crate::session_needs_you::settle_done_statuses_for_page(
        state,
        &db,
        &repository,
        project_id,
        session_id,
        page_id,
    );
    crate::session_needs_you::note_review_opened(
        state,
        &db,
        &repository,
        project_id,
        session_id,
        page_id,
        true,
    );
    crate::coordinators::forget_unlinked_coordinator_pages(
        &db,
        &(project_id.to_string(), session_id.to_string()),
        &[page_id.to_string()],
    );
    refresh(state, project_id, session_id, None);
    Ok(())
}

/// `answerSessionChatPrompt` with `kind: "pageUnopened"`: the Inbox's Recent Mark as unread on a
/// page that waits only to be seen, which the reader had opened: it counts as unseen again and is
/// back under Statuses on every client (gx-chat-core extras/recent_answers.rs, CDXC:Coordinators
/// 2026-12-08). Nothing reaches the agent. Blocking.
pub(crate) fn unset_opened(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    page_id: &str,
) -> anyhow::Result<()> {
    let db = open_gxserver_database(&state.paths)?;
    let mut ids = read_opened_page_ids(&db, project_id, session_id);
    let before = ids.len();
    ids.retain(|known| !known.eq_ignore_ascii_case(page_id));
    if ids.len() == before {
        return Ok(());
    }
    remove_timestamp_entry(&db, project_id, session_id, OPENED_AT_KEY, page_id);
    crate::session_chat_resources::invalidate_session(project_id, session_id);
    write_id_list(state, &db, project_id, session_id, OPENED_KEY, &ids)?;
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    crate::session_needs_you::note_review_opened(
        state,
        &db,
        &repository,
        project_id,
        session_id,
        page_id,
        false,
    );
    refresh(state, project_id, session_id, None);
    Ok(())
}

/// Updates the session's `LINKED_KEY` (and `OPENED_KEY` when `awaits_seen`) on an existing SQLite
/// connection without opening a second connection or calling `refresh`. Safe to call inside an
/// active transaction (skips pre-commit prompt-state emission when `!db.is_autocommit()`).
pub(crate) fn note_linked_page_on_db(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    page_id: &str,
    awaits_seen: bool,
) -> bool {
    let mut changed = false;
    let mut linked = read_id_list(db, project_id, session_id, LINKED_KEY);
    if !linked
        .iter()
        .any(|known| known.eq_ignore_ascii_case(page_id))
    {
        linked.push(page_id.to_string());
        if linked.len() > LINKED_LIMIT {
            linked.drain(..linked.len() - LINKED_LIMIT);
        }
        if write_id_list(state, db, project_id, session_id, LINKED_KEY, &linked).is_err() {
            return false;
        }
        changed = true;
    }
    if awaits_seen {
        let mut opened = read_opened_page_ids(db, project_id, session_id);
        if !opened
            .iter()
            .any(|known| known.eq_ignore_ascii_case(page_id))
        {
            opened.push(page_id.to_string());
            if opened.len() > OPENED_LIMIT {
                opened.drain(..opened.len() - OPENED_LIMIT);
            }
            let _ = write_id_list(state, db, project_id, session_id, OPENED_KEY, &opened);
            changed = true;
        }
    }
    changed
}

/// A reader opened `page_id` through a link on a cover page `session_ref` published, and the page
/// answers to that session (visual_pages/file_page.rs `page_for_cover_link`, where the decision
/// lives): the session lists it from now on, as opened (a page that asks nothing leaves the count
/// once opened, as any page does), until its answers or its Mark as read come back. Nothing reaches
/// the agent. Blocking.
pub(crate) fn note_linked_page(
    state: &AppState,
    session_ref: &str,
    page_id: &str,
    awaits_seen: bool,
) {
    let (Some(project_id), Some(session_id)) =
        crate::agent_hooks::probing::parse_global_session_ref(session_ref)
    else {
        return;
    };
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    if note_linked_page_on_db(state, &db, &project_id, &session_id, page_id, awaits_seen) {
        refresh(state, &project_id, &session_id, None);
    }
}

/// Compensates in SQLite when `visual_pages::repoint_page_session` fails post-commit during
/// coordinator import/handoff, restoring the page onto `source` (matching its unchanged
/// `<id>.json` `sessionRef` on disk) instead of stranding it off both Inboxes.
pub(crate) fn restore_failed_page_move_on_db(
    state: &AppState,
    db: &rusqlite::Connection,
    source: &(String, String),
    dest: &(String, String),
    page_id: &str,
    linked_awaits_seen: Option<bool>,
) {
    let _ = crate::coordinators::in_write_transaction(db, |db| {
        let dest_key = if linked_awaits_seen.is_some() {
            LINKED_KEY
        } else {
            PUBLISHED_KEY
        };
        let mut dest_ids = read_id_list(db, &dest.0, &dest.1, dest_key);
        let dest_before = dest_ids.len();
        dest_ids.retain(|known| !known.eq_ignore_ascii_case(page_id));
        if dest_ids.len() != dest_before {
            let _ = write_id_list_changed(state, db, &dest.0, &dest.1, dest_key, &dest_ids);
        }
        if linked_awaits_seen == Some(true) {
            let mut opened = read_opened_page_ids(db, &dest.0, &dest.1);
            let before = opened.len();
            opened.retain(|known| !known.eq_ignore_ascii_case(page_id));
            if opened.len() != before {
                remove_timestamp_entry(db, &dest.0, &dest.1, OPENED_AT_KEY, page_id);
                let _ = write_id_list_changed(state, db, &dest.0, &dest.1, OPENED_KEY, &opened);
            }
        }
        let mut removed = read_removed_ids(db, &source.0, &source.1);
        let removed_before = removed.len();
        removed.retain(|known| !known.eq_ignore_ascii_case(page_id));
        if removed.len() != removed_before {
            remove_timestamp_entry(db, &source.0, &source.1, REMOVED_AT_KEY, page_id);
            let _ = write_id_list_changed(state, db, &source.0, &source.1, REMOVED_KEY, &removed);
        }
        if let Some(awaits_seen) = linked_awaits_seen {
            note_linked_page_on_db(state, db, &source.0, &source.1, page_id, awaits_seen);
        } else {
            let mut src_pub = read_id_list(db, &source.0, &source.1, PUBLISHED_KEY);
            if !src_pub
                .iter()
                .any(|known| known.eq_ignore_ascii_case(page_id))
            {
                src_pub.push(page_id.to_string());
                let _ =
                    write_id_list_changed(state, db, &source.0, &source.1, PUBLISHED_KEY, &src_pub);
            }
        }
        crate::session_chat_resources::restore_withdrawn_page(db, &source.0, &source.1, page_id);
        crate::session_chat_resources::invalidate_session(&source.0, &source.1);
        crate::session_chat_resources::invalidate_session(&dest.0, &dest.1);
        Ok(())
    });
}

fn published_tags_cache() -> &'static Mutex<HashMap<(String, String), HashMap<String, bool>>> {
    static CACHE: OnceLock<Mutex<HashMap<(String, String), HashMap<String, bool>>>> =
        OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Cached tag states (`tag -> settled`) for pages published by `(project_id, session_id)` via
/// `ghostex show`, read without DB access inside `WorkContext::wait`.
pub(crate) fn cached_published_page_tags(
    project_id: &str,
    session_id: &str,
) -> HashMap<String, bool> {
    published_tags_cache()
        .lock()
        .ok()
        .and_then(|cache| {
            cache
                .get(&(project_id.to_string(), session_id.to_string()))
                .cloned()
        })
        .unwrap_or_default()
}

/// Page ids opened through cover-page links on `(project_id, session_id)`.
pub(crate) fn read_linked_page_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, LINKED_KEY)
}

/// Page/form ids removed (marked seen/dismissed/moved) on `(project_id, session_id)`.
pub(crate) fn read_removed_page_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, REMOVED_KEY)
}

/// Drops `ids` from `key`'s `sessionChatPublishedPages` (used when moving or retiring superseded
/// pages off a source coordinator during `coordinator import`) without touching disk records.
pub(crate) fn forget_published_pages(
    state: &AppState,
    db: &rusqlite::Connection,
    key: &(String, String),
    ids: &[String],
) {
    if ids.is_empty() {
        return;
    }
    let mut published = read_id_list(db, &key.0, &key.1, PUBLISHED_KEY);
    let before = published.len();
    published.retain(|known| {
        !ids.iter()
            .any(|drop_id| known.eq_ignore_ascii_case(drop_id))
    });
    if published.len() != before {
        let _ = write_id_list(state, db, &key.0, &key.1, PUBLISHED_KEY, &published);
        if db.is_autocommit() {
            let _ = published_page_tags(&state.paths.root_dir, db, key);
        }
    }
}

/// Page ids published by `(project_id, session_id)` via `ghostex show`.
pub(crate) fn read_published_page_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, PUBLISHED_KEY)
}

/// A page that came with its chat from another computer (joined_chat/open_asks.rs). Its person was
/// told about it there, so it is listed here without another notification.
pub(crate) fn note_moved_in_page(
    state: &AppState,
    db: &rusqlite::Connection,
    key: &(String, String),
    page_id: &str,
) {
    note_published_page(state, db, key, page_id);
    let changed = crate::coordinators::in_write_transaction(db, |db| {
        let mut notified = read_id_list(db, &key.0, &key.1, PUBLISHED_NOTIFIED_KEY);
        notified.push(page_id.to_string());
        Ok(
            write_id_list_changed(state, db, &key.0, &key.1, PUBLISHED_NOTIFIED_KEY, &notified)
                .unwrap_or(false),
        )
    })
    .unwrap_or(false);
    if changed && db.is_autocommit() {
        emit_id_list_changed(state, db, &key.0, &key.1);
    }
}

/// Records `page_id` as published by `key` via `ghostex show` and updates the cached tag map.
pub(crate) fn note_published_page(
    state: &AppState,
    db: &rusqlite::Connection,
    key: &(String, String),
    page_id: &str,
) {
    // One write transaction for the read, append and write: Lead workers publish into their
    // Lead's list at the same time, and a plain read-then-write let one drop the other's page.
    let changed = crate::coordinators::in_write_transaction(db, |db| {
        let mut published = read_id_list(db, &key.0, &key.1, PUBLISHED_KEY);
        let mut wrote = false;
        if !published
            .iter()
            .any(|known| known.eq_ignore_ascii_case(page_id))
        {
            published.push(page_id.to_string());
            if published.len() > PUBLISHED_LIMIT {
                // Drop already-settled, removed, retired, or repointed pages before trimming active
                // ones so importing/publishing several active pages never evicts a live page.
                let removed: HashSet<String> = read_id_list(db, &key.0, &key.1, REMOVED_KEY)
                    .into_iter()
                    .map(|id| id.to_ascii_lowercase())
                    .collect();
                let retired: HashSet<String> =
                    crate::visual_pages::read_retired_page_ids(db, &key.0, &key.1)
                        .into_iter()
                        .map(|id| id.to_ascii_lowercase())
                        .collect();
                let root = &state.paths.root_dir;
                let mut excess = published.len() - PUBLISHED_LIMIT;
                published.retain(|known| {
                    if excess == 0 || known.eq_ignore_ascii_case(page_id) {
                        return true;
                    }
                    let lower = known.to_ascii_lowercase();
                    let inactive = removed.contains(&lower)
                        || retired.contains(&lower)
                        || match crate::visual_pages::read_published_page_summary(
                            root, known, &key.0, &key.1,
                        ) {
                            crate::visual_pages::PublishedPageSummaryRead::Found(summary) => {
                                summary.answered
                            }
                            crate::visual_pages::PublishedPageSummaryRead::NotApplicable => true,
                            // Retain candidates whose record or HTML read transiently failed so we
                            // never evict an active page ahead of later settled candidates.
                            crate::visual_pages::PublishedPageSummaryRead::ReadFailed => false,
                        };
                    if inactive {
                        excess -= 1;
                        false
                    } else {
                        true
                    }
                });
                if published.len() > PUBLISHED_LIMIT {
                    published.drain(..published.len() - PUBLISHED_LIMIT);
                }
            }
            wrote = write_id_list_changed(state, db, &key.0, &key.1, PUBLISHED_KEY, &published)
                .unwrap_or(false);
        }
        Ok(wrote)
    })
    .unwrap_or(false);
    if changed && db.is_autocommit() {
        emit_id_list_changed(state, db, &key.0, &key.1);
    }
    if db.is_autocommit() {
        let _ = published_page_tags(&state.paths.root_dir, db, key);
    }
}

/// Question tags on unretired pages published by `key` via `ghostex show`, and on the sections
/// opened through their links:
/// `TAG -> (answered, page_id, page_title)`. Refreshes the in-memory `published_tags_cache`.
pub(crate) fn published_page_tags(
    root_dir: &Path,
    db: &rusqlite::Connection,
    key: &(String, String),
) -> HashMap<String, (bool, String, String)> {
    let ids = read_published_page_ids(db, &key.0, &key.1);
    let cli_withdrawn = read_withdrawn_tags(db, &key.0, &key.1);
    let ledger_key = crate::server::session_observer_key(&key.0, &key.1);
    let tag_times = ledgers()
        .lock()
        .ok()
        .and_then(|map| map.get(&ledger_key).cloned())
        .and_then(|entry| entry.try_lock().ok().map(|ledger| ledger.tag_times.clone()))
        .unwrap_or_default();
    let mut out: HashMap<String, (bool, String, String)> = HashMap::new();
    let mut simple: HashMap<String, bool> = HashMap::new();
    for id in ids {
        let Some(summary) =
            crate::visual_pages::published_page_summary(root_dir, &id, &key.0, &key.1)
        else {
            continue;
        };
        if summary.retired && !summary.answered {
            continue;
        }
        let anchor_ms = summary.imported_ms.or(summary.created_ms);
        for tag in summary.tags {
            let upper = tag.to_ascii_uppercase();
            let settled = summary.answered
                || published_tag_status(&upper, anchor_ms, &tag_times, &cli_withdrawn)
                    != PublishedTagStatus::Open;
            simple.insert(upper.clone(), settled);
            out.insert(upper, (settled, summary.id.clone(), summary.title.clone()));
        }
    }
    // The sections opened through links on those pages ask under tags of this chat too.
    for id in read_linked_page_ids(db, &key.0, &key.1) {
        let Some(summary) = crate::visual_pages::linked_page_summary(root_dir, &id, &key.0, &key.1)
        else {
            continue;
        };
        for tag in summary.tags {
            let settled = summary.answered
                || published_tag_status(&tag, summary.created_ms, &tag_times, &cli_withdrawn)
                    != PublishedTagStatus::Open;
            simple.entry(tag.clone()).or_insert(settled);
            out.entry(tag)
                .or_insert_with(|| (settled, id.clone(), summary.title.clone()));
        }
    }
    if let Ok(mut cache) = published_tags_cache().lock() {
        if simple.is_empty() {
            cache.remove(key);
        } else {
            cache.insert(key.clone(), simple);
        }
    }
    out
}

fn unpasted_past_grace(
    created_ms: Option<i64>,
    working: bool,
    on_turn_end: bool,
    now: i64,
) -> bool {
    // A finished turn always surfaces immediately, even if a queued message already flipped
    // `working` back to true during `SETTLE_DELAY` (Q673).
    if on_turn_end {
        return true;
    }
    let Some(created) = created_ms else {
        return !working;
    };
    let age = now.saturating_sub(created);
    if working {
        age >= UNPASTED_WORKING_GRACE_MS
    } else {
        age >= UNPASTED_IDLE_GRACE_MS
    }
}

/// Whether a page is titled as an agent's own task ("Task: … (READ-ONLY)"): the first line of a
/// thread's brief, which the long-reply fallback (coordinators/report_page.rs) or an agent's stray
/// `ghostex show` takes as the title. Such a page restates what the agent was told to do.
///
/// CDXC:Coordinators 2026-12-10 DECISION:
/// Issue #1549 (the user's brief W280): "an agent's own task page shows up in Needs you; it should
/// not." A page whose ```visual block was never pasted is added to Needs you on its own; one titled
/// as an agent's task is left out of that, so it never lands in the Inbox as an item of its own.
fn is_agent_task_page(title: &str) -> bool {
    title
        .trim_start()
        .get(..5)
        .is_some_and(|start| start.eq_ignore_ascii_case("task:"))
}

#[derive(Default)]
struct ReadOpenFlags {
    deferred_by_grace: bool,
    summary_read_failed_ids: HashSet<String>,
    resource_store_failed: bool,
}

impl ReadOpenFlags {
    fn needs_retry(&self) -> bool {
        !self.summary_read_failed_ids.is_empty() || self.resource_store_failed
    }
}

/// Pages published by `(project_id, session_id)` via `ghostex show` whose ```visual block never
/// appeared in a reply, past the mid-turn grace window. Surfaced into Needs you via the existing
/// `linked_from` resource-index entry so every client (desktop, web, installed phones) shows them.
fn unpasted_published_pages(
    state: &AppState,
    db: &rusqlite::Connection,
    session: &Value,
    read: &[ResourceEntry],
    on_turn_end: bool,
    tag_times: &TranscriptTagTimes,
    cli_withdrawn: &HashMap<String, i64>,
    mut flags: Option<&mut ReadOpenFlags>,
) -> (Vec<OpenAsker>, Vec<ResourceEntry>) {
    let Some(project_id) = session.get("projectId").and_then(Value::as_str) else {
        return (Vec::new(), Vec::new());
    };
    let Some(session_id) = session.get("sessionId").and_then(Value::as_str) else {
        return (Vec::new(), Vec::new());
    };
    let ids = read_published_page_ids(db, project_id, session_id);
    if ids.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let pasted: HashSet<&str> = read
        .iter()
        .filter(|entry| entry.kind == "page" && entry.linked_from.is_none())
        .map(|entry| entry.id.as_str())
        .collect();
    let base_url = read
        .iter()
        .find_map(|entry| entry.url.as_deref())
        .and_then(|url| url.find("/visual/").map(|at| url[..at].to_string()))
        .unwrap_or_else(|| format!("http://127.0.0.1:{}", state.metadata.port));
    let working = crate::session_chat_follower::session_chat_hook_working(session);
    let now = now_ms();
    let mut summaries = Vec::with_capacity(ids.len());
    for (idx, id) in ids.into_iter().enumerate() {
        let summary = match crate::visual_pages::read_published_page_summary(
            &state.paths.root_dir,
            &id,
            project_id,
            session_id,
        ) {
            crate::visual_pages::PublishedPageSummaryRead::Found(summary) => summary,
            crate::visual_pages::PublishedPageSummaryRead::NotApplicable => continue,
            crate::visual_pages::PublishedPageSummaryRead::ReadFailed => {
                if let Some(flags) = flags.as_deref_mut() {
                    flags
                        .summary_read_failed_ids
                        .insert(id.to_ascii_lowercase());
                }
                continue;
            }
        };
        if summary.retired {
            continue;
        }
        summaries.push((idx, id, summary));
    }
    // When the same file was republished in quick succession (before async cross-chat retirement
    // finishes), keep only the newest unretired copy waiting so Pings never flashes duplicates.
    let mut newest_by_source: HashMap<String, (i64, usize)> = HashMap::new();
    for (idx, _, summary) in &summaries {
        if let Some(src) = summary.source_path.as_deref() {
            let rank = (summary.created_ms.unwrap_or(i64::MIN), *idx);
            let slot = newest_by_source.entry(src.to_string()).or_insert(rank);
            if rank > *slot {
                *slot = rank;
            }
        }
    }
    let twins = published_again(
        &state.paths.root_dir,
        db,
        project_id,
        session_id,
        &summaries,
    );
    let is_v2_coordinator = crate::coordinators::is_coordinator_v2(
        db,
        &(project_id.to_string(), session_id.to_string()),
    );
    let mut open = Vec::new();
    let mut entries = Vec::new();
    let mut simple_tags: HashMap<String, bool> = HashMap::new();
    for (idx, id, summary) in summaries {
        let rank = (summary.created_ms.unwrap_or(i64::MIN), idx);
        let superseded = summary
            .source_path
            .as_deref()
            .and_then(|src| newest_by_source.get(src))
            .is_some_and(|&best| best != rank)
            || twins.contains(&id);
        let anchor_ms = summary.imported_ms.or(summary.created_ms);
        let mut remaining_tags: Vec<String> = Vec::new();
        let mut any_answered_in_words = false;
        let mut any_withdrawn_or_superseded = false;
        if !summary.answered && !summary.tags.is_empty() {
            for tag in &summary.tags {
                match published_tag_status(tag, anchor_ms, tag_times, cli_withdrawn) {
                    PublishedTagStatus::Open => {
                        remaining_tags.push(tag.clone());
                        if !superseded {
                            simple_tags.insert(tag.to_ascii_uppercase(), false);
                        }
                    }
                    PublishedTagStatus::AnsweredInWords => {
                        any_answered_in_words = true;
                        if !superseded {
                            simple_tags.insert(tag.to_ascii_uppercase(), true);
                        }
                    }
                    PublishedTagStatus::Withdrawn | PublishedTagStatus::Superseded => {
                        any_withdrawn_or_superseded = true;
                        if !superseded {
                            simple_tags.insert(tag.to_ascii_uppercase(), true);
                        }
                    }
                }
            }
        } else if !superseded {
            for tag in &summary.tags {
                simple_tags.insert(tag.to_ascii_uppercase(), summary.answered);
            }
        }
        if pasted.contains(id.as_str()) || is_agent_task_page(&summary.title) {
            continue;
        }
        let thread_ref = summary.from_thread.as_ref().and_then(|from| {
            let title = from.get("title")?.as_str()?.trim();
            let pid = from.get("projectId")?.as_str()?.trim();
            let sid = from.get("sessionId")?.as_str()?.trim();
            (!title.is_empty() && !pid.is_empty() && !sid.is_empty()).then(|| {
                ghostex_gx_chat_core::questions::resource_index::ThreadRef {
                    title: title.to_string(),
                    project_id: pid.to_string(),
                    session_id: sid.to_string(),
                }
            })
        });
        let source = summary
            .source_path
            .as_deref()
            .map(crate::visual_pages::source_key_of);
        let url = format!("{base_url}/visual/{id}");
        if superseded {
            entries.push(ResourceEntry {
                id,
                kind: "page".to_string(),
                title: summary.title,
                tags: summary.tags,
                at_ms: summary.created_ms,
                status: "withdrawn".to_string(),
                url: Some(url),
                source,
                from_thread: thread_ref,
                linked_from: Some(UNPASTED_LINKED_MARKER.to_string()),
                awaits_seen: summary.awaits_seen,
                untagged_questions: summary.untagged_questions,
                requested: summary.requested,
                has_pictures: summary.has_pictures,
                ..ResourceEntry::default()
            });
            continue;
        }
        let all_tags_settled =
            !summary.answered && !summary.tags.is_empty() && remaining_tags.is_empty();
        if all_tags_settled {
            let status = if any_answered_in_words && !any_withdrawn_or_superseded {
                "answered"
            } else {
                "withdrawn"
            };
            entries.push(ResourceEntry {
                id,
                kind: "page".to_string(),
                title: summary.title,
                tags: summary.tags,
                at_ms: summary.created_ms,
                status: status.to_string(),
                url: Some(url),
                source,
                from_thread: thread_ref,
                linked_from: Some(UNPASTED_LINKED_MARKER.to_string()),
                awaits_seen: summary.awaits_seen,
                untagged_questions: summary.untagged_questions,
                requested: summary.requested,
                has_pictures: summary.has_pictures,
                ..ResourceEntry::default()
            });
            continue;
        }
        let direct_surface =
            summary.immediate_surface || summary.from_thread.is_some() || is_v2_coordinator;
        if !summary.answered
            && !direct_surface
            && !unpasted_past_grace(summary.created_ms, working, on_turn_end, now)
        {
            if let Some(flags) = flags.as_deref_mut() {
                flags.deferred_by_grace = true;
            }
            continue;
        }
        let active_tags = if !summary.answered && !summary.tags.is_empty() {
            remaining_tags
        } else {
            summary.tags
        };
        if !summary.answered {
            let waiting = crate::visual_pages::page_question_counts(&state.paths.root_dir, &id)
                .map(|(answered, total)| {
                    let base = total.saturating_sub(answered);
                    if !active_tags.is_empty() {
                        base.min(active_tags.len()).max(1)
                    } else {
                        base.max(1)
                    }
                })
                .unwrap_or_else(|| active_tags.len().max(1));
            open.push(OpenAsker {
                id: id.clone(),
                kind: AskerKind::Page,
                form: None,
                waiting,
                latest_turn: true,
                tags: active_tags.clone(),
                at: summary.created_ms,
                seen_only: summary.awaits_seen
                    || (active_tags.is_empty() && !summary.untagged_questions),
                unpasted_published: true,
            });
        }
        entries.push(ResourceEntry {
            id,
            kind: "page".to_string(),
            title: summary.title,
            tags: active_tags,
            at_ms: summary.created_ms,
            status: if summary.answered {
                "answered"
            } else {
                "waiting"
            }
            .to_string(),
            url: Some(url),
            source,
            from_thread: thread_ref,
            linked_from: Some(UNPASTED_LINKED_MARKER.to_string()),
            awaits_seen: summary.awaits_seen,
            untagged_questions: summary.untagged_questions,
            requested: summary.requested,
            has_pictures: summary.has_pictures,
            ..ResourceEntry::default()
        });
    }
    if let Ok(mut cache) = published_tags_cache().lock() {
        let key = (project_id.to_string(), session_id.to_string());
        if simple_tags.is_empty() {
            cache.remove(&key);
        } else {
            cache.insert(key, simple_tags);
        }
    }
    (open, entries)
}

/// Of `summaries` (a chat's published pages), the unanswered ones published again later with the
/// very same content: the newer copy is the page, answered or not.
///
/// CDXC:SessionChat 2026-12-24 WHY: a page published from standard input records no file, so the
/// `sourcePath` rule cannot tell its second copy from a new page: a coordinator's "Weekly Churn"
/// page was published twice in 14 seconds, the user answered the second, and the first went on
/// waiting for three days. Only byte for byte copies count, never the title alone, and never one that
/// holds answers not sent yet.
fn published_again(
    root_dir: &Path,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    summaries: &[(usize, String, crate::visual_pages::PublishedPageSummary)],
) -> HashSet<String> {
    let open: Vec<_> = summaries
        .iter()
        .filter(|(_, _, page)| !page.answered && page.source_path.is_none())
        .collect();
    if open.is_empty() {
        return HashSet::new();
    }
    // The index too: an answered copy leaves the published list (`note_published_page`'s trim).
    let indexed = crate::session_chat_resources::read_entries(db, project_id, session_id);
    let copies: Vec<(&str, &str, i64)> = summaries
        .iter()
        .filter_map(|(_, id, page)| Some((id.as_str(), page.title.as_str(), page.created_ms?)))
        .chain(
            indexed
                .iter()
                .filter(|entry| {
                    entry.kind == "page"
                        && matches!(entry.status.as_str(), "waiting" | "answered" | "seen")
                })
                .filter_map(|entry| Some((entry.id.as_str(), entry.title.as_str(), entry.at_ms?))),
        )
        .collect();
    open.into_iter()
        .filter(|(_, id, page)| {
            page.created_ms.is_some_and(|created| {
                copies.iter().any(|&(newer, title, at)| {
                    at > created
                        && title == page.title
                        && crate::visual_pages::same_page_content(root_dir, id, newer)
                })
            }) && !crate::visual_pages::has_unsent_edits(root_dir, id)
        })
        .map(|(_, id, _)| id.clone())
        .collect()
}

/// One unretired, unanswered `ghostex show` page whose ```visual block is not pasted in chat.
pub(crate) struct UnpastedPage {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) tags: Vec<String>,
    /// True when the page was published during the session's current working turn (still waiting
    /// for this reply to paste it), false when it was published in an earlier turn or while idle.
    pub(crate) current_turn: bool,
}

/// Start time (epoch ms) of the session's current working turn, if known from the session's
/// activity record or coordinator turn starts.
fn current_turn_start_ms(
    db: &rusqlite::Connection,
    session: Option<&Value>,
    key: &(String, String),
) -> Option<i64> {
    let from_session = session.and_then(|session| {
        session
            .pointer("/activity/workingStartedAt")
            .or_else(|| session.pointer("/runtimeSettings/workingStartedAt"))
            .and_then(Value::as_str)
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp_millis())
    });
    let from_turns = crate::coordinators::read_turn_starts(db)
        .remove(&format!("{}:{}", key.0, key.1))
        .and_then(|(_, current)| chrono::DateTime::parse_from_rfc3339(&current).ok())
        .map(|at| at.timestamp_millis());
    match (from_session, from_turns) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// Unretired, unanswered `ghostex show` pages published by `key` that have not been pasted as a
/// ```visual block in chat, split by whether each belongs to the current working turn or an
/// earlier turn (Q677: avoids hiding freshly missed pages behind the 5-minute working grace).
pub(crate) fn list_unpasted_pages(
    root_dir: &Path,
    db: &rusqlite::Connection,
    key: &(String, String),
) -> Vec<UnpastedPage> {
    if crate::coordinators::is_coordinator_v2(db, key) {
        return Vec::new();
    }
    let ids = read_published_page_ids(db, &key.0, &key.1);
    if ids.is_empty() {
        return Vec::new();
    }
    let session = DomainRepository::new(db, "")
        .get_session(&key.0, &key.1)
        .ok()
        .flatten();
    let working = session
        .as_ref()
        .is_some_and(crate::session_chat_follower::session_chat_hook_working);
    let turn_start_ms = working
        .then(|| current_turn_start_ms(db, session.as_ref(), key))
        .flatten();
    let removed = read_removed_ids(db, &key.0, &key.1);
    let pasted: HashSet<String> = crate::session_chat_resources::read_entries(db, &key.0, &key.1)
        .into_iter()
        .filter(|entry| entry.kind == "page" && entry.linked_from.is_none())
        .map(|entry| entry.id)
        .collect();
    // The user took its answer back: the agent hears about the page when it is sent again.
    let taken_back = crate::visual_pages::taken_back_pages(root_dir);
    let now = now_ms();
    let mut out = Vec::new();
    for id in ids {
        if pasted.contains(&id)
            || removed.iter().any(|r| r == &id)
            || taken_back.contains(&id.to_ascii_lowercase())
        {
            continue;
        }
        let Some(summary) =
            crate::visual_pages::published_page_summary(root_dir, &id, &key.0, &key.1)
        else {
            continue;
        };
        if summary.retired
            || summary.answered
            || summary.immediate_surface
            || summary.from_thread.is_some()
        {
            continue;
        }
        let current_turn = if working {
            match (turn_start_ms, summary.created_ms) {
                (Some(turn_start), Some(created)) => created >= turn_start,
                _ => !unpasted_past_grace(summary.created_ms, true, false, now),
            }
        } else {
            if !unpasted_past_grace(summary.created_ms, false, false, now) {
                continue;
            }
            false
        };
        out.push(UnpastedPage {
            id: summary.id,
            title: summary.title,
            tags: summary.tags,
            current_turn,
        });
    }
    out
}

/// The pages opened through links on this session's cover pages (`note_linked_page`), as the
/// open list's askers (those still waiting) and as resource index entries (all of them, so an
/// answered one reads answered). A page's address is its cover's, with its own id, or this
/// gxserver's own when no reply holds the cover.
///
/// CDXC:Coordinators 2026-12-24 WHY:
/// User, of a page's row in Pings on the phone: "When I click on it, I see this notice. It says this question is not in the chat anymore." Its cover was published straight into the coordinator's Inbox by a thread, so no reply held the cover, the section was listed with no address, and every client's tap gave up.
fn linked_pages(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    read: &[ResourceEntry],
    tag_times: &TranscriptTagTimes,
    cli_withdrawn: &HashMap<String, i64>,
) -> (Vec<OpenAsker>, Vec<ResourceEntry>) {
    let ids = read_id_list(db, project_id, session_id, LINKED_KEY);
    if ids.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mut open = Vec::new();
    let mut entries = Vec::new();
    for id in ids {
        let summary = crate::visual_pages::linked_page_summary(
            &state.paths.root_dir,
            &id,
            project_id,
            session_id,
        );
        let Some(summary) = summary else {
            continue;
        };
        let url = read
            .iter()
            .find(|entry| entry.id == summary.cover)
            .and_then(|entry| entry.url.as_deref())
            .and_then(|url| url.find("/visual/").map(|at| url[..at].to_string()))
            .unwrap_or_else(|| format!("http://127.0.0.1:{}", state.metadata.port));
        let url = Some(format!("{url}/visual/{id}"));
        // Its questions settle as a published page's do: answered in the reader's own words, or
        // withdrawn by the agent.
        let states: Vec<PublishedTagStatus> = summary
            .tags
            .iter()
            .map(|tag| published_tag_status(tag, summary.created_ms, tag_times, cli_withdrawn))
            .collect();
        let status = if summary.answered {
            "answered"
        } else if states.is_empty() || states.contains(&PublishedTagStatus::Open) {
            "waiting"
        } else if states
            .iter()
            .all(|state| *state == PublishedTagStatus::AnsweredInWords)
        {
            "answered"
        } else {
            "withdrawn"
        };
        let tags: Vec<String> = if status == "waiting" {
            summary
                .tags
                .iter()
                .zip(&states)
                .filter(|(_, state)| **state == PublishedTagStatus::Open)
                .map(|(tag, _)| tag.clone())
                .collect()
        } else {
            summary.tags.clone()
        };
        if status == "waiting" {
            open.push(OpenAsker {
                id: id.clone(),
                kind: AskerKind::Page,
                form: None,
                waiting: crate::visual_pages::page_question_counts(&state.paths.root_dir, &id)
                    .map_or(1, |(answered, total)| total.saturating_sub(answered))
                    .min(if tags.is_empty() {
                        usize::MAX
                    } else {
                        tags.len()
                    })
                    .max(1),
                latest_turn: false,
                tags: tags.clone(),
                at: summary.created_ms,
                seen_only: summary.awaits_seen,
                unpasted_published: false,
            });
        }
        entries.push(ResourceEntry {
            id,
            kind: "page".to_string(),
            title: summary.title,
            untagged_questions: !summary.awaits_seen && tags.is_empty(),
            tags,
            at_ms: summary.created_ms,
            status: status.to_string(),
            url,
            linked_from: Some(summary.cover),
            awaits_seen: summary.awaits_seen,
            ..ResourceEntry::default()
        });
    }
    (open, entries)
}

/// When this session was forked from another, in epoch ms: the time Ghostex created it. The chat
/// carries it as `forkedAt`, and questions asked before it belong to the parent
/// (gx-chat-core's `mark_inherited`). `None` when the session is no fork.
pub(crate) fn read_forked_at(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Option<i64> {
    let created: Option<String> = db
        .query_row(
            r#"SELECT createdAt FROM sessions WHERE projectId = ?1 AND sessionId = ?2
            AND (json_type(runtimeSettingsJson, '$.forkedFromSessionId') = 'text'
              OR json_type(launchSettingsJson, '$.forkedFromSessionId') = 'text')"#,
            rusqlite::params![project_id, session_id],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    chrono::DateTime::parse_from_rfc3339(&created?)
        .ok()
        .map(|at| at.timestamp_millis())
}

fn text_of(message: &SessionChatMessage) -> String {
    message
        .blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

impl Ledger {
    pub(crate) fn observe(&mut self, messages: Vec<SessionChatMessage>) {
        for message in messages.into_iter().filter(|message| !message.queued) {
            match message.role {
                SessionChatRole::User => {
                    // A user message ends the turn every earlier reply still open sits in.
                    if let Some(at) = message.byte_offset {
                        for entry in self.entries.iter_mut().rev() {
                            if entry.turn_end.is_some() {
                                break;
                            }
                            if entry.offset.is_some_and(|offset| offset < at) {
                                entry.turn_end = Some(at);
                            }
                        }
                    }
                    let text = text_of(&message);
                    if text.trim().is_empty() {
                        continue;
                    }
                    self.turns += 1;
                    self.invalidate_settled_cache();
                    let answers_ids = answers_page_ids(&text);
                    for id in &answers_ids {
                        if let Some(at) = message.byte_offset {
                            self.answers_at.insert(id.clone(), at);
                        }
                        self.answered.push(id.clone());
                        self.cached_tag_states = None;
                    }
                    // Answers in the user's own words ("Q12: yes"), and the tags an answers
                    // envelope names ("Q1277": …), settle questions asked before them whatever id
                    // they have now (gx-chat-core's `said_in`, which leaves out a thread's report).
                    if !answers_ids.is_empty() || !tags_answered_in_words(&text).is_empty() {
                        let converted = crate::session_chat::to_chat_message(&message);
                        let found = asker_entries(std::slice::from_ref(&converted), &self.found);
                        if !found.is_empty() {
                            self.tag_times.note(&found, converted.timestamp);
                            self.found.extend(found);
                            self.asking.push((converted, self.turns));
                            self.cached_tag_states = None;
                            self.invalidate_settled_cache();
                        }
                    }
                }
                SessionChatRole::Assistant => {
                    let text = text_of(&message);
                    // One-click answer links ask too (gx-chat-core's transcript/inline_answers.rs).
                    let inline = text.contains("ghostex-answer:");
                    if !(inline || text.contains("```") || text.contains("~~~")) {
                        continue;
                    }
                    // Only a fenced block naming questions can ask or withdraw any, or a page that
                    // waits to be seen (`awaitsSeen`, gx-chat-core's `Asker::seen_only`); one naming
                    // a drawing or a page is a resource too (the index lists them all).
                    //
                    // CDXC:Coordinators 2026-11-14 WHY:
                    // User: "when i do snooze 1h on this guy it keeps coming back omg pls fix!!!",
                    // of a page published with `awaitsSeen` and no questions. Its reply was never
                    // kept here, so the page was not open to gxserver while every client showed it
                    // waiting, and each refresh forgot its snooze (`leave_out_later` keeps the
                    // marks of open forms and pages only): it came back at the next turn.
                    let asks = inline || text.contains("questions") || text.contains("awaitsSeen");
                    if !asks && !text.contains("visual") && !text.contains("vega") {
                        continue;
                    }
                    let converted = crate::session_chat::to_chat_message(&message);
                    resource_index::append_unique(
                        &mut self.entries,
                        resource_index::scan_message(&converted),
                    );
                    if asks {
                        let found = asker_entries(std::slice::from_ref(&converted), &self.found);
                        if !found.is_empty() {
                            self.tag_times.note(&found, converted.timestamp);
                            self.found.extend(found);
                            self.cached_tag_states = None;
                        }
                        let row = Arc::new(converted.clone());
                        for form in question_forms(std::slice::from_ref(&row)) {
                            self.forms.entry(form.id.clone()).or_insert(form);
                        }
                        self.asking.push((converted, self.turns));
                    }
                    self.invalidate_settled_cache();
                }
                _ => {}
            }
        }
    }

    fn invalidate_settled_cache(&mut self) {
        self.cached_settled_key = None;
        self.cached_open.clear();
        self.cached_entry_states.clear();
    }

    /// Every form and page asked, settled by the answers the transcript holds and `also_answered`,
    /// but for those the user took back.
    fn settled(
        &self,
        also_answered: &[String],
    ) -> Vec<ghostex_gx_chat_core::transcript::open_questions::Asker> {
        let counts = |id: &&String| {
            self.taken_back.is_empty() || !self.taken_back.contains(&id.to_ascii_lowercase())
        };
        let answered: Vec<String> = self
            .answered
            .iter()
            .chain(also_answered)
            .filter(counts)
            .cloned()
            .collect();
        let back = |entry: &Found| matches!(entry, Found::Answers(id, _) if !counts(&id));
        if self.taken_back.is_empty() || !self.found.iter().any(back) {
            return settle_askers(&self.found, &answered);
        }
        let found: Vec<Found> = (self.found.iter())
            .filter(|entry| !back(entry))
            .cloned()
            .collect();
        settle_askers(&found, &answered)
    }

    /// Takes over which pages' answers are taken back now.
    fn note_taken_back(&mut self, pages: Arc<HashSet<String>>) {
        if *self.taken_back != *pages {
            self.taken_back = pages;
            self.cached_tag_states = None;
            self.invalidate_settled_cache();
        }
    }

    /// The open forms and pages, given the answers waiting in the queue or sent from a page.
    #[allow(dead_code)]
    fn open(
        &self,
        also_answered: &[String],
        forked_at: Option<i64>,
        page_answered: impl Fn(&str) -> bool,
    ) -> Vec<OpenAsker> {
        self.open_with(also_answered, forked_at, page_answered, &HashMap::new())
    }

    fn open_with(
        &self,
        also_answered: &[String],
        forked_at: Option<i64>,
        page_answered: impl Fn(&str) -> bool,
        cli_withdrawn: &HashMap<String, i64>,
    ) -> Vec<OpenAsker> {
        let turn_of: HashMap<&str, usize> = self
            .asking
            .iter()
            .map(|(message, turn)| (message.id.as_str(), *turn))
            .collect();
        let mut found = self.settled(also_answered);
        apply_cli_withdrawals(&mut found, cli_withdrawn);
        if let Some(forked_at) = forked_at {
            for asker in &mut found {
                asker.inherited = asker.at.is_some_and(|at| at < forked_at);
            }
        }
        for asker in &mut found {
            if asker.kind == AskerKind::Page && !asker.answered && page_answered(&asker.id) {
                asker.answered = true;
            }
        }
        // A tag answered on one copy is answered on every copy (gx-chat-core's `share_answers`).
        share_answers(&mut found);
        found
            .into_iter()
            .filter(|asker| !asker.answered && !asker.obsolete && !asker.inherited)
            .map(|asker| {
                let form = self.forms.get(&asker.id).cloned();
                let waiting_tags = if asker.withdrawn.is_empty() {
                    asker.tags.clone()
                } else {
                    asker.waiting_tags()
                };
                OpenAsker {
                    waiting: asker.waiting(form.as_ref()),
                    form,
                    latest_turn: turn_of.get(asker.message_id.as_str()) == Some(&self.turns),
                    tags: waiting_tags
                        .iter()
                        .map(|tag| tag.to_ascii_uppercase())
                        .collect(),
                    at: asker.at,
                    seen_only: asker.seen_only,
                    id: asker.id,
                    kind: asker.kind,
                    unpasted_published: false,
                }
            })
            .collect()
    }
}

impl Ledger {
    /// Every tag the replies asked, uppercased, and whether its question is settled: answered (in
    /// the form, by a one-click link, from a page, by answers waiting in the queue, or in the
    /// user's own words after it was asked, gx-chat-core's `Found::Said`), skipped, withdrawn, or
    /// asked again and settled there.
    /// The board's Needs you items that name a tag read it (coordinators/board.rs
    /// `settle_answered_items`).
    pub(crate) fn tag_states(
        &self,
        also_answered: &[String],
        page_answered: impl Fn(&str) -> bool,
    ) -> HashMap<String, bool> {
        self.tag_outcomes(also_answered, page_answered)
            .into_iter()
            .map(|(tag, state)| (tag, state != TagState::Open))
            .collect()
    }

    /// [`Ledger::tag_states`] with how each settled: answered, skipped or withdrawn, so a work
    /// item's ask reads "Answered in the chat" only when the user answered it.
    pub(crate) fn tag_outcomes(
        &self,
        also_answered: &[String],
        page_answered: impl Fn(&str) -> bool,
    ) -> HashMap<String, TagState> {
        self.tag_outcomes_with(also_answered, page_answered, &HashMap::new())
    }

    pub(crate) fn tag_outcomes_with(
        &self,
        also_answered: &[String],
        page_answered: impl Fn(&str) -> bool,
        cli_withdrawn: &HashMap<String, i64>,
    ) -> HashMap<String, TagState> {
        let mut settled = self.settled(also_answered);
        apply_cli_withdrawals(&mut settled, cli_withdrawn);
        for asker in &mut settled {
            if asker.kind == AskerKind::Page && !asker.answered && page_answered(&asker.id) {
                asker.answered = true;
            }
        }
        share_answers(&mut settled);
        linkable_tags(&settled)
            .into_iter()
            .map(|tag| (tag.tag, tag.state))
            .collect()
    }
}

impl Ledger {
    /// The session's resource index as the transcript reads now: every form, page and chart, with
    /// the status the answers and withdrawals so far give each. `forked_at` leaves out what a fork
    /// inherited from its parent.
    #[allow(dead_code)]
    pub(crate) fn index(
        &self,
        also_answered: &[String],
        forked_at: Option<i64>,
        page_answered: impl Fn(&str) -> bool,
    ) -> Vec<ResourceEntry> {
        self.index_with(also_answered, forked_at, page_answered, &HashMap::new())
    }

    fn compute_settled_entry_states(
        &self,
        also_answered: &[String],
        forked_at: Option<i64>,
        page_answered: impl Fn(&str) -> bool,
        cli_withdrawn: &HashMap<String, i64>,
    ) -> Vec<SettledEntryState> {
        let mut settled = self.settled(also_answered);
        apply_cli_withdrawals(&mut settled, cli_withdrawn);
        if let Some(forked_at) = forked_at {
            for asker in &mut settled {
                asker.inherited = asker.at.is_some_and(|at| at < forked_at);
            }
        }
        let partial_tags: HashMap<&str, Vec<String>> = settled
            .iter()
            .filter(|asker| !asker.answered && !asker.obsolete && !asker.withdrawn.is_empty())
            .map(|asker| (asker.id.as_str(), asker.waiting_tags()))
            .collect();
        let mut states = Vec::with_capacity(self.entries.len());
        for (entry_index, entry) in self.entries.iter().enumerate() {
            let Some(mut status) =
                ghostex_gx_chat_core::questions::resource_index::settled_status(entry, &settled)
            else {
                continue;
            };
            if entry.kind == "page" && status == "waiting" && page_answered(&entry.id) {
                status = "answered";
            }
            let tags_override = if status == "waiting" {
                partial_tags
                    .get(entry.id.as_str())
                    .filter(|remaining| !remaining.is_empty())
                    .cloned()
            } else {
                None
            };
            let answers_offset = if status == "answered" {
                self.answers_at.get(&entry.id).copied()
            } else {
                None
            };
            states.push(SettledEntryState {
                entry_index,
                status,
                tags_override,
                answers_offset,
            });
        }
        states
    }

    fn materialize_settled_entries(&self, states: &[SettledEntryState]) -> Vec<ResourceEntry> {
        states
            .iter()
            .filter_map(|state| {
                let mut entry = self.entries.get(state.entry_index)?.clone();
                entry.status = state.status.to_string();
                if let Some(ref tags) = state.tags_override {
                    entry.tags = tags.clone();
                }
                if state.status == "answered" {
                    entry.answers_offset = state.answers_offset;
                }
                Some(entry)
            })
            .collect()
    }

    pub(crate) fn index_with(
        &self,
        also_answered: &[String],
        forked_at: Option<i64>,
        page_answered: impl Fn(&str) -> bool,
        cli_withdrawn: &HashMap<String, i64>,
    ) -> Vec<ResourceEntry> {
        let states = self.compute_settled_entry_states(
            also_answered,
            forked_at,
            page_answered,
            cli_withdrawn,
        );
        self.materialize_settled_entries(&states)
    }
}

/// The forms and pages waiting on the user in this session, reading only what its transcript
/// added since the last call. With `notify_turn`, also answers the ones the latest turn asked that
/// no turn end announced yet, and remembers them as announced. `None` when the session has no
/// transcript Ghostex reads.
fn read_open(
    state: &AppState,
    db: &rusqlite::Connection,
    session: &Value,
    notify_turn: bool,
    mut flags: Option<&mut ReadOpenFlags>,
) -> Option<(Vec<OpenAsker>, Vec<OpenAsker>)> {
    let project_id = session.get("projectId").and_then(Value::as_str)?;
    let session_id = session.get("sessionId").and_then(Value::as_str)?;
    let cli_withdrawn = read_withdrawn_tags(db, project_id, session_id);
    let published_only = |notify: bool,
                          mut flags: Option<&mut ReadOpenFlags>|
     -> Option<(Vec<OpenAsker>, Vec<OpenAsker>)> {
        let empty_times = TranscriptTagTimes::default();
        let (unpasted_open, unpasted_entries) = unpasted_published_pages(
            state,
            db,
            session,
            &[],
            notify,
            &empty_times,
            &cli_withdrawn,
            flags.as_deref_mut(),
        );
        if unpasted_open.is_empty() && unpasted_entries.is_empty() {
            return None;
        }
        let mut stored = None;
        if !crate::session_chat_resources::store(
            state,
            db,
            project_id,
            session_id,
            &mut stored,
            unpasted_entries,
        ) {
            if let Some(flags) = flags.as_deref_mut() {
                flags.resource_store_failed = true;
            }
        }
        let newly = if notify {
            unpasted_open
                .iter()
                .filter(|asker| !asker.seen_only && asker.latest_turn)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        Some((unpasted_open, newly))
    };
    let Some(agent) =
        resolve_session_chat_transcript_agent(session_chat_agent_for_session(session).as_deref())
    else {
        return published_only(notify_turn, flags);
    };
    let Some(path) = resolve_session_chat_transcript_path(
        agent,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    ) else {
        return published_only(notify_turn, flags);
    };
    if agent == SessionChatTranscriptAgent::OpenCode {
        crate::session_chat_opencode::refresh_for_path(&path);
    }
    let Ok(version) = read_transcript_file_version(&path) else {
        return published_only(notify_turn, flags);
    };
    // Read before the ledger is taken: none of it needs the ledger.
    let queued = queued_answers(db, project_id, session_id);
    let forked_at = read_forked_at(db, project_id, session_id);
    let mut cli_withdrawn_sorted: Vec<(String, i64)> =
        cli_withdrawn.iter().map(|(k, v)| (k.clone(), *v)).collect();
    cli_withdrawn_sorted.sort();
    let settled_key = SettledCacheKey {
        version: version.clone(),
        queued: queued.clone(),
        forked_at,
        cli_withdrawn: cli_withdrawn_sorted,
        page_records_gen: crate::visual_pages::page_records_generation(),
    };
    let key = crate::server::session_observer_key(project_id, session_id);
    let entry = get_or_insert_ledger(key)?;
    let mut ledger = entry.lock().ok()?;
    ledger.last_accessed = Some(Instant::now());
    catch_up(
        &mut ledger,
        &path,
        &version,
        agent,
        Some(&saved_ledgers_dir(state)),
    );
    ledger.note_taken_back(crate::visual_pages::taken_back_pages(&state.paths.root_dir));
    let (mut open, mut read) = if ledger.cached_settled_key.as_ref() == Some(&settled_key) {
        (
            ledger.cached_open.clone(),
            ledger.materialize_settled_entries(&ledger.cached_entry_states),
        )
    } else {
        let open = ledger.open_with(
            &queued,
            forked_at,
            |id| crate::visual_pages::page_answered(&state.paths.root_dir, id),
            &cli_withdrawn,
        );
        // The resource index: what the whole transcript holds, kept in its own table (survives a
        // restart, a compaction and a partly loaded chat).
        let entry_states = ledger.compute_settled_entry_states(
            &queued,
            forked_at,
            |id| crate::visual_pages::page_answered(&state.paths.root_dir, id),
            &cli_withdrawn,
        );
        let read = ledger.materialize_settled_entries(&entry_states);
        ledger.cached_settled_key = Some(settled_key);
        ledger.cached_open = open.clone();
        ledger.cached_entry_states = entry_states;
        (open, read)
    };
    let tag_times = ledger.tag_times.clone();
    // The rest reads pages, the database and the chat's stream with the ledger let go, and takes it
    // back only to note what was announced and what was stored.
    //
    // CDXC:Coordinators 2026-11-16 WHY:
    // gxserver hung right after a start, every request unanswered: this sweep held the ledger
    // while waiting for the emit order; the followers held the emit order while waiting for the
    // coordinator panels (`insert_coordinator_threads`); the coordinator runtime held the panels
    // while waiting for this ledger (`work_value` → `asked_question_tags`). No lock is held here
    // while another is taken now.
    //
    // CDXC:Coordinators 2026-12-08 WHY:
    // Reading every published page's questions (`unpasted_published_pages`, `page_question_counts`) under the ledger made `coordinatorWork` wait 4 to 5 s on it (`asked_question_tags`), so only the transcript catch-up and the ledger's own reading hold it now.
    drop(ledger);
    // A page counts the questions it still asks, as its Inbox row does ("0/3",
    // `page_question_counts`), not one for a page whose questions carry no tags: the bell said
    // "1 question is waiting" beside an Inbox row of 0/3.
    for asker in open
        .iter_mut()
        .filter(|asker| asker.kind == AskerKind::Page)
    {
        if let Some((answered, total)) =
            crate::visual_pages::page_question_counts(&state.paths.root_dir, &asker.id)
        {
            asker.waiting = total.saturating_sub(answered).max(1);
        }
    }
    // A coordinator's question that a work item asks waits on the item's card, not here: it is
    // counted once, as the ask (coordinators/work.rs `ask_tags`, gx-chat-core `card_tags`).
    let card_tags =
        crate::coordinators::ask_tags(db, &(project_id.to_string(), session_id.to_string()));
    let open: Vec<OpenAsker> = if card_tags.is_empty() {
        open
    } else {
        open.into_iter()
            .filter(|asker| {
                asker.tags.is_empty() || !asker.tags.iter().all(|tag| card_tags.contains(tag))
            })
            .collect()
    };
    // The sections opened through links on this session's cover pages, which no reply holds.
    let (linked_open, linked_entries) = linked_pages(
        state,
        db,
        project_id,
        session_id,
        &read,
        &tag_times,
        &cli_withdrawn,
    );
    let (unpasted_open, unpasted_entries) = unpasted_published_pages(
        state,
        db,
        session,
        &read,
        notify_turn,
        &tag_times,
        &cli_withdrawn,
        flags.as_deref_mut(),
    );
    let mut open = open;
    for asker in linked_open.into_iter().chain(unpasted_open) {
        if !open.iter().any(|known| known.id == asker.id) {
            open.push(asker);
        }
    }
    for resource in linked_entries.into_iter().chain(unpasted_entries) {
        if !read.iter().any(|known| known.id == resource.id) {
            read.push(resource);
        }
    }
    let (newly, mut stored) = {
        let mut ledger = entry.lock().ok()?;
        let newly: Vec<OpenAsker> = if notify_turn {
            open.iter()
                .filter(|asker| {
                    !asker.seen_only
                        && asker.latest_turn
                        && ledger.notified.insert(asker.id.clone())
                })
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        (newly, std::mem::take(&mut ledger.stored))
    };
    // Stored with the ledger let go: storing announces the resources on the chat's stream, which
    // takes its emit order (see the 2026-11-16 note above).
    if !crate::session_chat_resources::store(state, db, project_id, session_id, &mut stored, read) {
        if let Some(flags) = flags.as_deref_mut() {
            flags.resource_store_failed = true;
        }
    }
    if let Ok(mut ledger) = entry.lock() {
        ledger.stored = stored;
    }
    Some((open, newly))
}

/// Brings `ledger` up to the end of the transcript at `path`: from where it stopped, else from the
/// copy kept in `saved_dir` when that copy still describes this file, else from the start.
fn catch_up(
    ledger: &mut Ledger,
    path: &Path,
    version: &TranscriptFileVersion,
    agent: SessionChatTranscriptAgent,
    saved_dir: Option<&Path>,
) {
    if ledger.path == path && ledger.last_version.as_ref() == Some(version) {
        if let Some(dir) = saved_dir {
            ledger.save(dir);
        }
        return;
    }
    if ledger.path != path
        || ledger.identity != version.identity
        || version.size < ledger.incremental.offset
    {
        let notified = std::mem::take(&mut ledger.notified);
        *ledger = saved_dir
            .and_then(|dir| Ledger::restore(dir, path, version))
            .unwrap_or_else(|| Ledger {
                path: path.to_path_buf(),
                identity: version.identity.clone(),
                ..Default::default()
            });
        ledger.notified.extend(notified);
    }
    // Batches, so a first read of a long conversation never holds all of it in memory.
    let mut incremental = std::mem::take(&mut ledger.incremental);
    let mut on_batch = |messages| ledger.observe(messages);
    let read = read_incremental_transcript_messages(
        path,
        &mut incremental,
        session_chat_line_decoder(agent),
        Some(&mut on_batch),
        None,
        None,
        None,
    );
    if let Ok(messages) = read {
        ledger.observe(messages);
    }
    ledger.incremental = incremental;
    ledger.last_version = Some(version.clone());
    if let Some(dir) = saved_dir {
        ledger.save(dir);
    }
}

/*
CDXC:SessionStatus 2026-11-07 WHY:
The ledger lived in memory only, so every gxserver start (each rebuild, update
or crash) read every running session's transcript from its first byte again,
decoding every row: about 930 MB for the main coordinator alone, on the sweep
that runs right after start (backlog-1107). The ledger is now also kept in
gxserver's state folder, one file per transcript, and a start resumes from it
when it is the same file and has only grown since: same path and file identity,
no shorter than where the copy stops, and the same bytes just before that point
(`boundary_fingerprint`, as session_chat_async_questions.rs checks its cursor).
Anything else reads from the start, as before. The copy holds what the ledger
read (the replies that ask, the answers, the user's message count, the
resource entries, the turns already notified) and not what it derives: `found`
is replayed from the kept replies. It is written at most once a minute while a
transcript grows, so a restart re-reads at most about a minute of rows, and
dropped when unused for two weeks. A copy from another build is not used,
because what the reading keeps may have changed with it; a change to what
`Ledger::observe` keeps within one build bumps `SAVED_LEDGER_FORMAT`.
*/
// 2: `observe` keeps the answers envelopes that name tags (gx-chat-core's `said_in`), so a copy
// written before them is read again (CDXC:SessionStatus 2026-11-08 in
// packages/gx-chat-core/src/transcript/open_questions.rs `tags_answered_in_envelope`).
// 3: the resource entries list one-click questions (gx-chat-core's `resource_index::scan_message`,
// CDXC:SessionStatus 2026-11-08), so a copy whose entries lack them is read again.
// 4: `observe` keeps every answers envelope (gx-chat-core's `Found::Answers`), so a tag's answer
// settles only the copies asked before it (issue #579, `asks_alike`); a copy without them is read
// again.
// 5: a work item ask's answer ("W358 Q2783: words") answers its tag (gx-chat-core's
// `without_work_ref`), so `observe` keeps those messages; a copy without them is read again.
// 6: `observe` keeps the replies whose page waits to be seen (`awaitsSeen`), so a copy without
// them is read again (CDXC:Coordinators 2026-11-14 in `Ledger::observe`).
// 7: `observe` keeps every answers envelope when multiple envelopes share one message (2026-11-14).
const SAVED_LEDGER_FORMAT: u32 = 7;
const SAVED_LEDGERS_DIR: &str = "open-questions";
const SAVED_LEDGER_EVERY: Duration = Duration::from_secs(60);
const SAVED_LEDGER_UNUSED_FOR: Duration = Duration::from_secs(14 * 24 * 60 * 60);

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedLedger {
    format: u32,
    build: String,
    path: PathBuf,
    identity: String,
    /// Where the next unread line starts.
    offset: u64,
    /// The bytes just before `offset`, to tell an append from a rewrite.
    boundary: String,
    last_message_timestamp: Option<i64>,
    asking: Vec<(ChatMessage, usize)>,
    answered: Vec<String>,
    answers_at: HashMap<String, u64>,
    turns: usize,
    notified: Vec<String>,
    entries: Vec<ResourceEntry>,
}

fn saved_ledgers_dir(state: &AppState) -> PathBuf {
    state.paths.root_dir.join(SAVED_LEDGERS_DIR)
}

fn saved_ledger_file(dir: &Path, transcript: &Path) -> PathBuf {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(transcript.to_string_lossy().as_bytes());
    dir.join(format!("{}.json", hex::encode(&digest[..16])))
}

fn saved_ledger_build() -> &'static str {
    env!("GHOSTEX_BUILD_MARKETING_VERSION")
}

impl Ledger {
    /// Writes the copy kept across restarts when the ledger read further than the copy, at most
    /// once every [`SAVED_LEDGER_EVERY`].
    fn save(&mut self, dir: &Path) {
        let offset = self.incremental.line_start();
        if offset <= self.saved_offset
            || self
                .saved_at
                .is_some_and(|at| at.elapsed() < SAVED_LEDGER_EVERY)
        {
            return;
        }
        let Ok(boundary) = boundary_fingerprint(&self.path, offset) else {
            return;
        };
        let saved = SavedLedger {
            format: SAVED_LEDGER_FORMAT,
            build: saved_ledger_build().to_string(),
            path: self.path.clone(),
            identity: self.identity.clone(),
            offset,
            boundary,
            last_message_timestamp: self.incremental.last_message_timestamp(),
            asking: self.asking.clone(),
            answered: self.answered.clone(),
            answers_at: self.answers_at.clone(),
            turns: self.turns,
            notified: self.notified.iter().cloned().collect(),
            entries: self.entries.clone(),
        };
        let Ok(bytes) = serde_json::to_vec(&saved) else {
            return;
        };
        let file = saved_ledger_file(dir, &self.path);
        // Written beside it and renamed over it, so a crash mid-write never leaves half a copy.
        let partial = file.with_extension("json.partial");
        let written = std::fs::create_dir_all(dir)
            .and_then(|_| std::fs::write(&partial, &bytes))
            .and_then(|_| std::fs::rename(&partial, &file));
        if written.is_ok() {
            self.saved_offset = offset;
            self.saved_at = Some(Instant::now());
        }
        forget_unused_saved_ledgers(dir);
    }

    /// The ledger kept for `path`, when it was saved by this build for this same file and the
    /// file has only grown since.
    fn restore(dir: &Path, path: &Path, version: &TranscriptFileVersion) -> Option<Ledger> {
        let bytes = std::fs::read(saved_ledger_file(dir, path)).ok()?;
        let saved: SavedLedger = serde_json::from_slice(&bytes).ok()?;
        if saved.format != SAVED_LEDGER_FORMAT
            || saved.build != saved_ledger_build()
            || saved.path != path
            || saved.identity != version.identity
            || saved.offset > version.size
            || boundary_fingerprint(path, saved.offset).ok()? != saved.boundary
        {
            return None;
        }
        let mut incremental = SessionChatIncrementalState::new();
        incremental.rebase(saved.offset);
        incremental.seed_last_message_timestamp(saved.last_message_timestamp);
        // `found` and `forms` are what `observe` read off the kept replies, in order.
        let mut found = Vec::new();
        let mut forms = HashMap::new();
        let mut tag_times = TranscriptTagTimes::default();
        for (message, _) in &saved.asking {
            let more = asker_entries(std::slice::from_ref(message), &found);
            tag_times.note(&more, message.timestamp);
            found.extend(more);
            let row = Arc::new(message.clone());
            for form in question_forms(std::slice::from_ref(&row)) {
                forms.insert(form.id.clone(), form);
            }
        }
        Some(Ledger {
            path: saved.path,
            identity: saved.identity,
            incremental,
            last_version: None,
            asking: saved.asking,
            answered: saved.answered,
            answers_at: saved.answers_at,
            taken_back: Arc::default(),
            turns: saved.turns,
            notified: saved.notified.into_iter().collect(),
            entries: saved.entries,
            found,
            forms,
            tag_times,
            cached_tag_states: None,
            cached_settled_key: None,
            cached_open: Vec::new(),
            cached_entry_states: Vec::new(),
            stored: None,
            saved_offset: saved.offset,
            saved_at: Some(Instant::now()),
            last_accessed: Some(Instant::now()),
        })
    }
}

/// Drops the kept ledgers no session used for [`SAVED_LEDGER_UNUSED_FOR`], once per gxserver run.
fn forget_unused_saved_ledgers(dir: &Path) {
    static DONE: OnceLock<()> = OnceLock::new();
    if DONE.set(()).is_err() {
        return;
    }
    let Ok(files) = std::fs::read_dir(dir) else {
        return;
    };
    for file in files.flatten() {
        let unused = file
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > SAVED_LEDGER_UNUSED_FOR);
        if unused {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

/// The forms and pages whose answers are on their way to the agent: waiting in the session's queue,
/// held there as a failed message card whose Retry sends them (removing the card opens them
/// again), or taken by gxserver for a send that is being typed or was typed before the transcript
/// holds it (`answers_sent.rs`).
fn queued_answers(db: &rusqlite::Connection, project_id: &str, session_id: &str) -> Vec<String> {
    crate::session_chat_queue::read_session_chat_queue_snapshot_with(db, project_id, session_id)
        .queue
        .iter()
        .flat_map(|prompt| answers_page_ids(&prompt.text))
        .chain(answers_sent::sent_ids(db, project_id, session_id))
        .collect()
}

/// Every question tag the session's chat has asked, uppercased, and whether its latest question is
/// settled, as its ledger last read it.
pub(crate) fn asked_question_tags(project_id: &str, session_id: &str) -> HashMap<String, bool> {
    let ledger_key = crate::server::session_observer_key(project_id, session_id);
    let Some(entry) = ledgers()
        .lock()
        .ok()
        .and_then(|ledgers| ledgers.get(&ledger_key).cloned())
    else {
        return HashMap::new();
    };
    let Ok(mut ledger) = entry.lock() else {
        return HashMap::new();
    };
    if let Some(cached) = &ledger.cached_tag_states {
        return cached.clone();
    }
    let states = ledger.tag_states(&[], |_| false);
    ledger.cached_tag_states = Some(states.clone());
    states
}

/// The highest `Q` tag (`Q2101` is 2101) among `tags`.
fn highest_q_tag<'a>(tags: impl IntoIterator<Item = &'a String>) -> u64 {
    tags.into_iter()
        .filter_map(|tag| tag.strip_prefix('Q')?.parse::<u64>().ok())
        .max()
        .unwrap_or(0)
}

/// The highest question tag (`Q2101` is 2101) the session's chat has asked, as its ledger last
/// read it, so a work item's ask takes the next one (coordinators/work.rs).
pub(crate) fn highest_question_tag(project_id: &str, session_id: &str) -> u64 {
    highest_q_tag(asked_question_tags(project_id, session_id).keys())
}

/// `/api/readSessionChatQuestionTags`: the question tags the session's chat asked (read up to
/// date first), each with whether it is settled, and the next free tag: one past the highest the
/// chat or a coordinator's work items used. `ghostex visual check` warns about a tag a new form
/// reuses, and `ghostex coordinator next-tag` prints the next one.
///
/// CDXC:SessionChat 2026-11-12 WHY:
/// Issue #579: after a context compaction a coordinator lost count and reused tags it had already asked and the user had answered, and nothing told it. The chat now treats such a tag as a new question (gx-chat-core's `asks_alike`), and the agent can learn the tags already used and the next free one before it asks.
///
/// With `reserve` (`next-tag`), the tag it answers is taken for the caller (the session's to-do
/// counter, session_needs_you `reserve_tag`), so the next caller gets the one after.
///
/// CDXC:Coordinators 2026-11-25 WHY:
/// A thread took Q4846 from `next-tag` for a Live page while its coordinator's `item ask` took
/// Q4846 too: `next-tag` only read the tags in use, and the page was not in the chat yet. Its
/// answer then settled the unrelated ask. A tag `next-tag` gives out is now taken at once.
pub(crate) fn read_question_tags(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    reserve: bool,
) -> Result<Value, DomainStateError> {
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| DomainStateError::bad_request("No such session."))?;
    let _ = read_open(state, db, &session, false, None);
    let key = (project_id.to_string(), session_id.to_string());
    let queued = queued_answers(db, project_id, session_id);
    let ledger_key = crate::server::session_observer_key(project_id, session_id);
    let entry = ledgers()
        .lock()
        .ok()
        .and_then(|ledgers| ledgers.get(&ledger_key).cloned());
    let cli_withdrawn = read_withdrawn_tags(db, project_id, session_id);
    let mut states: HashMap<String, bool> = entry
        .and_then(|entry| {
            entry.lock().ok().map(|ledger| {
                ledger
                    .tag_outcomes_with(
                        &queued,
                        |id| crate::visual_pages::page_answered(&state.paths.root_dir, id),
                        &cli_withdrawn,
                    )
                    .into_iter()
                    .map(|(tag, state)| (tag, state != TagState::Open))
                    .collect()
            })
        })
        .unwrap_or_default();
    for (tag, (settled, _, _)) in published_page_tags(&state.paths.root_dir, db, &key) {
        states.entry(tag).or_insert(settled);
    }
    let items = crate::coordinators::list_work_items(db, &key).unwrap_or_default();
    let item_tags: Vec<String> = items
        .iter()
        .flat_map(|item| item.asks.iter().map(|ask| ask.tag.to_ascii_uppercase()))
        .filter(|tag| !tag.is_empty())
        .collect();
    // A Needs you to-do's tag is never given again either (session_needs_you/), nor one given out
    // before (`next-tag`, a published page's questions).
    let todo_tags = crate::session_needs_you::todo_tags(db, &key);
    let highest = highest_q_tag(states.keys())
        .max(highest_q_tag(item_tags.iter()))
        .max(crate::session_needs_you::highest_tag(db, &key));
    // An ask with its own card holds its tag even when a form or page in the chat used it too (a
    // collision from before tags were checked): it reads as the board's.
    let own_card_tags: Vec<String> = items
        .iter()
        .flat_map(|item| item.asks.iter())
        .filter(|ask| ask.chat_question == Some(false))
        .map(|ask| ask.tag.to_ascii_uppercase())
        .collect();
    let mut tags: Vec<Value> = states
        .iter()
        .filter(|(tag, _)| !own_card_tags.contains(tag))
        .map(|(tag, settled)| json!({ "tag": tag, "settled": settled, "where": "chat" }))
        .chain(
            item_tags
                .iter()
                .filter(|tag| !states.contains_key(*tag) || own_card_tags.contains(tag))
                .map(|tag| json!({ "tag": tag, "where": "board" })),
        )
        .chain(
            todo_tags
                .iter()
                .filter(|tag| !states.contains_key(*tag) && !item_tags.contains(tag))
                .map(|tag| json!({ "tag": tag, "where": "todo" })),
        )
        .collect();
    tags.sort_by(|a, b| a["tag"].as_str().cmp(&b["tag"].as_str()));
    tags.dedup_by(|a, b| a["tag"] == b["tag"]);
    let next = if reserve {
        crate::session_needs_you::reserve_tag(db, &key, highest)?
    } else {
        highest + 1
    };
    Ok(json!({ "tags": tags, "highest": highest, "next": format!("Q{next}") }))
}

/// Marks done the coordinator's Needs you items whose questions its chat has settled, from the
/// ledger `read_open` just brought up to date (coordinators/work.rs `settle_answered_items`). The
/// supervisor's next tick shows the change on the board.
fn settle_board_items(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) {
    let key = (project_id.to_string(), session_id.to_string());
    let has_chat_items = crate::coordinators::has_question_items(db, &key);
    let cli_withdrawn = read_withdrawn_tags(db, project_id, session_id);
    let ledger_key = crate::server::session_observer_key(project_id, session_id);
    let entry = ledgers()
        .lock()
        .ok()
        .and_then(|ledgers| ledgers.get(&ledger_key).cloned());
    let queued = if has_chat_items && entry.is_some() {
        queued_answers(db, project_id, session_id)
    } else {
        Vec::new()
    };
    let (states, transcript_withdrawn) = match entry.and_then(|e| {
        e.lock().ok().map(|ledger| {
            let outcomes = if has_chat_items {
                ledger.tag_outcomes_with(
                    &queued,
                    |id| crate::visual_pages::page_answered(&state.paths.root_dir, id),
                    &cli_withdrawn,
                )
            } else {
                HashMap::new()
            };
            (outcomes, ledger.tag_times.withdrawn.clone())
        })
    }) {
        Some(pair) => pair,
        None => (HashMap::new(), HashMap::new()),
    };
    let mut board_changed = false;
    if has_chat_items && !states.is_empty() {
        if let Ok(true) = crate::coordinators::settle_answered_items_with(db, &key, |tag| {
            states.get(tag).copied()
        }) {
            board_changed = true;
        }
    }
    let mut withdrawn: HashMap<String, Option<i64>> = transcript_withdrawn;
    for (tag, ts) in cli_withdrawn {
        record_tag_time(&mut withdrawn, &tag, Some(ts));
    }
    if !withdrawn.is_empty() {
        if let Ok(removed) = crate::coordinators::withdraw_asks_with(db, &key, |tag, asked_ms| {
            withdrawn
                .get(&tag.to_ascii_uppercase())
                .is_some_and(|&w| strict_time_at_or_after(w, asked_ms))
        }) {
            if !removed.is_empty() {
                board_changed = true;
            }
        }
        let _ = crate::session_needs_you::withdraw_todos_with(
            state,
            db,
            project_id,
            session_id,
            |tag, asked_ms| {
                withdrawn
                    .get(&tag.to_ascii_uppercase())
                    .is_some_and(|&w| strict_time_at_or_after(w, asked_ms))
            },
        );
    }
    if board_changed {
        let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
        for (pid, sid) in crate::coordinators::refresh_coordinator_panels(db, &repository) {
            crate::server::republish_session_chat(state, &pid, &sid);
        }
    }
}

/// Settles any open `NeedsYouItem` to-dos on a non-coordinator session whose tag was withdrawn via
/// a transcript ` ```questions {"withdraw": ...} ` block or CLI withdrawal after the to-do opened.
fn settle_withdrawn_session_todos(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) {
    let withdrawn = effective_withdrawn_tags(db, project_id, session_id);
    if withdrawn.is_empty() {
        return;
    }
    let _ = crate::session_needs_you::withdraw_todos_with(
        state,
        db,
        project_id,
        session_id,
        |tag, asked_ms| {
            withdrawn
                .get(&tag.to_ascii_uppercase())
                .is_some_and(|&w| strict_time_at_or_after(w, asked_ms))
        },
    );
}

/// Brings the session's chat ledger up to date before a question tag is given out (a work item's
/// `item ask`, a thread's `needs-you add`), so a form or page the chat just showed is counted.
/// Blocking.
pub(crate) fn read_up_to_date(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) {
    if let Ok(Some(session)) = repository.get_session(project_id, session_id) {
        let _ = read_open(state, db, &session, false, None);
    }
}

/// The forms and pages waiting on the user in this session, brought up to date first. Blocking.
pub(crate) fn open_askers(state: &AppState, project_id: &str, session_id: &str) -> Vec<OpenAsker> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return Vec::new();
    };
    read_open(state, &db, &session, false, None)
        .map(|(open, _)| open)
        .unwrap_or_default()
}

/// Reads the session's transcript once into its resource index, without counting or announcing
/// anything: the backfill of a thread that is not running. Blocking.
pub(crate) fn index_only(state: &AppState, project_id: &str, session_id: &str) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return;
    };
    // Without a transcript Ghostex can read there is nothing to index: write the empty index, so
    // the thread is not tried again every sweep.
    if read_open(state, &db, &session, false, None).is_none() {
        let mut stored = None;
        crate::session_chat_resources::store(
            state,
            &db,
            project_id,
            session_id,
            &mut stored,
            Vec::new(),
        );
    }
}

/// Brings the session's record up to date. `turn_end` is set when a turn just ended (`true` when
/// it ended idle, without attention), which may notify about the questions it asked. Blocking.
pub(crate) fn refresh(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    turn_end: Option<bool>,
) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return;
    };
    let _ = refresh_with_session(
        state,
        &db,
        &repository,
        &session,
        project_id,
        session_id,
        turn_end,
    );
}

struct RefreshOutcome {
    wrote_session: bool,
    deferred_unpasted_page: bool,
    retry_needed: bool,
}

fn refresh_with_session(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    session: &Value,
    project_id: &str,
    session_id: &str,
    turn_end: Option<bool>,
) -> RefreshOutcome {
    let mut wrote_session = false;
    let mut retry_needed = false;
    let mut read_flags = ReadOpenFlags::default();
    let thread = crate::coordinators::read_thread(db, project_id, session_id)
        .ok()
        .flatten();
    let is_active_thread = thread.as_ref().is_some_and(|t| !t.is_resolved());
    let resolved_cutoff_ms = thread
        .as_ref()
        .filter(|t| t.is_resolved())
        .and_then(|t| t.close_stamp())
        .and_then(crate::session_status::parse_iso_ms);
    // A coordinator's stopped threads have no sweep of their own: build the index of any that has
    // none yet, so their pages are listed (`session_chat_resources::backfill_threads`).
    let is_coordinator = crate::coordinators::read_coordinator(db, project_id, session_id)
        .ok()
        .flatten()
        .is_some();
    if is_coordinator {
        crate::session_chat_resources::backfill_threads(state, db, project_id, session_id);
    }
    if turn_end.is_some() {
        crate::visual_pages::clear_stale_change_requests_for_session(
            state,
            project_id,
            session_id,
            Some(chrono::Utc::now().timestamp_millis()),
        );
    }
    // Every form and page that still waits, before the ones that are only not counted (opened, asked
    // before the thread resolved) are left out of `open`: their For later marks are kept.
    let mut waiting_ids: HashSet<String> = HashSet::new();
    let (open, newly) = if is_active_thread {
        // A running thread's questions go to its coordinator, but its pages are indexed.
        let _ = read_open(state, db, session, false, Some(&mut read_flags));
        (Vec::new(), Vec::new())
    } else {
        let (mut open, mut newly) = match read_open(
            state,
            db,
            session,
            turn_end.is_some(),
            Some(&mut read_flags),
        ) {
            Some(found) => found,
            None => {
                // Even without a transcript file yet, surface any unpasted `ghostex show` pages.
                let cli_withdrawn = read_withdrawn_tags(db, project_id, session_id);
                let empty_times = TranscriptTagTimes::default();
                let (unpasted_open, unpasted_entries) = unpasted_published_pages(
                    state,
                    db,
                    session,
                    &[],
                    turn_end.is_some(),
                    &empty_times,
                    &cli_withdrawn,
                    Some(&mut read_flags),
                );
                if unpasted_open.is_empty() && unpasted_entries.is_empty() {
                    return RefreshOutcome {
                        wrote_session,
                        deferred_unpasted_page: read_flags.deferred_by_grace,
                        retry_needed: retry_needed || read_flags.needs_retry(),
                    };
                }
                let mut stored = None;
                if !crate::session_chat_resources::store(
                    state,
                    db,
                    project_id,
                    session_id,
                    &mut stored,
                    unpasted_entries,
                ) {
                    retry_needed = true;
                }
                let newly = if turn_end.is_some() {
                    unpasted_open.clone()
                } else {
                    Vec::new()
                };
                (unpasted_open, newly)
            }
        };
        waiting_ids.extend(open.iter().map(|asker| asker.id.to_ascii_lowercase()));
        // A resolved thread's pre-resolve asks were already handed to its coordinator and must not
        // resurrect as pink pings later, while any new questions asked after it resolved (e.g. if
        // the user continues chatting with it directly) still count and notify.
        if let Some(cutoff_ms) = resolved_cutoff_ms {
            let after_resolve =
                |asker: &OpenAsker| asker.asked_at().is_some_and(|at| at > cutoff_ms);
            open.retain(after_resolve);
            newly.retain(after_resolve);
        }
        (open, newly)
    };
    if is_coordinator {
        settle_board_items(state, db, project_id, session_id);
    } else if !is_active_thread {
        settle_withdrawn_session_todos(state, db, project_id, session_id);
    }
    // For later questions still wait, but they are not counted and never notify. A mark whose
    // question was answered, withdrawn or asked again is forgotten; a snooze still running is
    // kept until its end whatever this reading says (`leave_out_later`).
    // A page its agent retired stops waiting here too, also when this chat showed it only after
    // the retire or its index had not listed it yet (visual_pages/retire.rs).
    let mut removed = removed_ids(session);
    let retired = crate::visual_pages::take_back_retired_pages(
        state,
        db,
        project_id,
        session_id,
        open.iter()
            .filter(|asker| asker.kind == AskerKind::Page && !removed.contains(&asker.id))
            .map(|asker| asker.id.as_str()),
    );
    removed.extend(retired);
    let (open, newly) = leave_out_removed(open, newly, &removed);
    // An opened page that waits only to be seen is still listed by every client, but not counted.
    // One whose page no longer waits (answered, its own Mark as read, withdrawn) is forgotten. A
    // coordinator also keeps the opens of its threads' pages its Inbox still lists.
    let opened = opened_ids(session);
    let mut keep_opened = if is_coordinator {
        crate::session_chat_resources::waiting_thread_page_ids(db, project_id, session_id)
    } else {
        HashSet::new()
    };
    // Retain opened/For later/reminded marks for any published page whose summary read failed
    // transiently, while continuing to prune settled pages whose reads succeeded.
    keep_opened.extend(read_flags.summary_read_failed_ids.iter().cloned());
    let still_opened = opened_still_open(&opened, &open, &keep_opened);
    if !is_active_thread && still_opened.len() != opened.len() {
        if write_id_list(state, db, project_id, session_id, OPENED_KEY, &still_opened).is_ok() {
            wrote_session = true;
        } else {
            retry_needed = true;
        }
    }
    let (open, newly) = leave_out_removed(open, newly, &still_opened);
    let until_value = session.pointer(&format!("/runtimeSettings/{LATER_UNTIL_KEY}"));
    let later = later_ids(session);
    // CDXC:SessionChat 2026-12-27 WHY:
    // For later on a page the reader had opened, or on a coordinator's thread's page, switched back by itself seconds after the click: opened pages were already out of `open` here and thread pages never are in it, so the mark read as settled and was forgotten. What keeps a mark is that its page still waits (`waiting_ids`, `keep_opened`), not that it is counted. A page just published waits too, before this reading (`deferred_by_grace`) or its thread's index lists it.
    let mut keep_later = snoozes_running(until_value);
    for id in &later {
        let lower = id.to_ascii_lowercase();
        if !removed.contains(id)
            && (waiting_ids.contains(&lower)
                || keep_opened.contains(&lower)
                || (read_flags.deferred_by_grace
                    && crate::visual_pages::published_page_metadata(
                        &state.paths.root_dir,
                        id,
                        project_id,
                        session_id,
                    )
                    .is_some_and(|page| !page.retired && !page.answered))
                || (is_coordinator
                    && crate::visual_pages::another_sessions_page_waits(
                        &state.paths.root_dir,
                        id,
                        (project_id, session_id),
                    )))
        {
            keep_later.insert(id.clone());
        }
    }
    let (open, mut newly, still) = leave_out_later(open, newly, &later, &keep_later);
    // Q673: ensure unpasted published pages notify once even when surfaced by the 10-second sweep
    // (or when a turn-end hook was missed), and persist notified IDs so restarts do not re-ring.
    let mut sweep_unpasted_notify = false;
    if !is_active_thread
        && open
            .iter()
            .any(|asker| asker.unpasted_published && !asker.seen_only)
    {
        let mut notified_ids = read_id_list(db, project_id, session_id, PUBLISHED_NOTIFIED_KEY);
        let mut notified_changed = false;
        newly.retain(|asker| {
            !asker.unpasted_published
                || !notified_ids
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(&asker.id))
        });
        for asker in open
            .iter()
            .filter(|asker| asker.unpasted_published && !asker.seen_only)
        {
            if notified_ids
                .iter()
                .any(|known| known.eq_ignore_ascii_case(&asker.id))
            {
                continue;
            }
            notified_ids.push(asker.id.clone());
            notified_changed = true;
            // Pages that sat among the statuses because their questions had no tags come back to
            // Pings with an update (`untagged_questions`): none of them rings for that.
            if asker.tags.is_empty()
                && asker
                    .at
                    .is_some_and(|at| now_ms() - at > UNTAGGED_RING_MAX_AGE_MS)
            {
                newly.retain(|known| known.id != asker.id);
                continue;
            }
            if !newly.iter().any(|known| known.id == asker.id) {
                newly.push(asker.clone());
                sweep_unpasted_notify = true;
            }
        }
        if notified_changed {
            if notified_ids.len() > PUBLISHED_LIMIT {
                notified_ids.drain(..notified_ids.len() - PUBLISHED_LIMIT);
            }
            if write_id_list(
                state,
                db,
                project_id,
                session_id,
                PUBLISHED_NOTIFIED_KEY,
                &notified_ids,
            )
            .is_ok()
            {
                wrote_session = true;
            } else {
                retry_needed = true;
            }
        }
    }
    if !is_active_thread {
        // Prune expired snooze timestamps and clear their expired ids from LATER_KEY, even when
        // gxserver restarted after set_later spawned its in-memory timer, so connected clients get
        // a prompt-state frame as soon as the snooze ends.
        let ended = expired(until_value);
        // A form or page whose snooze just ended is back as a reminder (`REMINDED_KEY`); one no
        // longer waiting, or put off again, stops being one.
        let reminded = session
            .pointer(&format!("/runtimeSettings/{REMINDED_KEY}"))
            .and_then(Value::as_array)
            .map(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut next_reminded: Vec<String> = reminded
            .iter()
            .filter(|id| {
                open.iter().any(|asker| asker.id == **id)
                    || read_flags
                        .summary_read_failed_ids
                        .contains(&id.to_ascii_lowercase())
            })
            .cloned()
            .collect();
        // One the coordinator's work has waited a day on comes back as a reminder too
        // (coordinators/question_waits.rs).
        let waited_on = if is_coordinator && !open.is_empty() {
            crate::coordinators::questions_waited_a_day_on(
                db,
                &(project_id.to_string(), session_id.to_string()),
            )
        } else {
            Default::default()
        };
        for asker in &open {
            let waited = asker
                .tags
                .iter()
                .any(|tag| waited_on.contains(&tag.to_ascii_uppercase()));
            if (waited || ended.contains(&asker.id)) && !next_reminded.contains(&asker.id) {
                next_reminded.push(asker.id.clone());
            }
        }
        if next_reminded != reminded {
            if write_id_list(
                state,
                db,
                project_id,
                session_id,
                REMINDED_KEY,
                &next_reminded,
            )
            .is_ok()
            {
                wrote_session = true;
            } else {
                retry_needed = true;
            }
        }
        let expired_until = !ended.is_empty();
        if expired_until {
            let _guard = lock_later();
            let mut next_until = read_until(db, project_id, session_id);
            let now = now_ms();
            if let Some(map) = next_until.as_object_mut() {
                map.retain(|_, at| at.as_i64().is_some_and(|at| at > now));
            }
            if write_until(db, project_id, session_id, &next_until).is_ok() {
                wrote_session = true;
            } else {
                retry_needed = true;
            }
        }
        let dropped: HashSet<String> = session
            .pointer(&format!("/runtimeSettings/{LATER_KEY}"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|id| !still.iter().any(|kept| kept == id))
            .map(str::to_string)
            .collect();
        if !dropped.is_empty() {
            if forget_later(state, db, project_id, session_id, &dropped).is_ok() {
                wrote_session = true;
            } else {
                retry_needed = true;
            }
        }
    }
    let record = open_questions_record(&open);
    let recorded = session.pointer(&format!("/runtimeSettings/{RUNTIME_KEY}"));
    let next = (!open.is_empty()).then_some(record);
    if recorded != next.as_ref() {
        if write_record(state, db, project_id, session_id, next.as_ref()).is_err() {
            return RefreshOutcome {
                wrote_session,
                deferred_unpasted_page: read_flags.deferred_by_grace,
                retry_needed: true,
            };
        }
        wrote_session = true;
    }
    if !newly.is_empty() {
        notify(
            state,
            db,
            repository,
            project_id,
            session_id,
            &newly,
            turn_end == Some(true) || sweep_unpasted_notify,
        );
    }
    RefreshOutcome {
        wrote_session,
        deferred_unpasted_page: read_flags.deferred_by_grace,
        retry_needed: retry_needed || read_flags.needs_retry(),
    }
}

/// Drops the questions the user removed without answering: they are not counted and never notify.
fn leave_out_removed(
    open: Vec<OpenAsker>,
    newly: Vec<OpenAsker>,
    removed: &[String],
) -> (Vec<OpenAsker>, Vec<OpenAsker>) {
    let kept = |asker: &OpenAsker| !removed.contains(&asker.id);
    (
        open.into_iter().filter(kept).collect(),
        newly.into_iter().filter(kept).collect(),
    )
}

/// The opened pages whose page still waits to be seen (`refresh` forgets the others; a page that
/// asks stays counted however often it is opened): one of the session's own (`open`) or, for a coordinator, one of its threads' pages its Inbox lists (`thread_waiting`,
/// lower case; session_chat_resources.rs `waiting_thread_page_ids`).
fn opened_still_open(
    opened: &[String],
    open: &[OpenAsker],
    thread_waiting: &HashSet<String>,
) -> Vec<String> {
    opened
        .iter()
        .filter(|id| {
            open.iter()
                .any(|asker| asker.seen_only && asker.id.eq_ignore_ascii_case(id))
                || thread_waiting.contains(&id.to_ascii_lowercase())
        })
        .cloned()
        .collect()
}

/// The ids whose snooze has not ended yet, from a `LATER_UNTIL_KEY` object.
fn snoozes_running(until: Option<&Value>) -> HashSet<String> {
    let now = now_ms();
    until
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter(|(_, at)| at.as_i64().is_some_and(|at| at > now))
                .map(|(id, _)| id.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// Splits the For later questions off: what is counted, what may notify, and the marks still worth
/// keeping: those whose question is in `open`, and those `kept` names (it still waits though it is
/// not counted, or its snooze still runs), so a snooze holds until its end even for a form or page this reading does not hold (a reply a
/// saved ledger read past, one it never kept); the clients drop an answered one themselves.
///
/// CDXC:Coordinators 2026-11-14 DECISION:
/// User: "when i do snooze 1h on this guy it keeps coming back omg pls fix!!!". A snoozed row of
/// any kind stays hidden until its time, on the computer and the phone.
fn leave_out_later(
    open: Vec<OpenAsker>,
    newly: Vec<OpenAsker>,
    later: &[String],
    kept: &HashSet<String>,
) -> (Vec<OpenAsker>, Vec<OpenAsker>, Vec<String>) {
    let still: Vec<String> = later
        .iter()
        .filter(|id| kept.contains(*id) || open.iter().any(|asker| asker.id == **id))
        .cloned()
        .collect();
    let counted = |asker: &OpenAsker| !later.contains(&asker.id);
    (
        open.into_iter().filter(counted).collect(),
        newly.into_iter().filter(counted).collect(),
        still,
    )
}

/// Called from every place an agent's activity changes, beside the notification feed: a turn
/// that starts or ends brings the record up to date on a background thread, and a turn that ends
/// may notify about the questions it asked.
pub(crate) fn observe_activity(state: &AppState, params: &Map<String, Value>, result: &Value) {
    let Some(session) = result.get("session") else {
        return;
    };
    let previous = result
        .get("previousActivity")
        .and_then(Value::as_str)
        .unwrap_or("idle");
    let next = result
        .pointer("/activity/activity")
        .and_then(Value::as_str)
        .unwrap_or("idle");
    let id = |key: &str| {
        session
            .get(key)
            .and_then(Value::as_str)
            .or_else(|| params.get(key).and_then(Value::as_str))
            .map(str::to_string)
    };
    let (Some(project_id), Some(session_id)) = (id("projectId"), id("sessionId")) else {
        return;
    };
    let entered_turn_end_attention = result.get("enteredAttention").and_then(Value::as_bool)
        == Some(true)
        && result
            .pointer("/activity/attentionSource")
            .and_then(Value::as_str)
            == Some(TURN_COMPLETE_ATTENTION_SOURCE);
    let ended_idle = previous == "working" && next == "idle";
    // A turn start brings the answers it was started with.
    let started = next == "working" && previous != "working";
    let turn_end = if entered_turn_end_attention || ended_idle {
        Some(ended_idle)
    } else if started {
        None
    } else {
        return;
    };
    crate::chat_search::notify_dirty();
    let state = state.clone();
    let run_settle = move || {
        if turn_end.is_some() {
            crate::coordinators::maybe_auto_convert_long_reply(&state, &project_id, &session_id);
        }
        refresh(&state, &project_id, &session_id, turn_end);
        if let Some(ended_idle) = turn_end {
            crate::session_needs_you::turn_ended(&state, &project_id, &session_id, ended_idle);
            crate::session_needs_you::note_report_suggestions(&state, &project_id, &session_id);
        }
    };
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(async move {
            tokio::time::sleep(SETTLE_DELAY).await;
            let _ = tokio::task::spawn_blocking(run_settle).await;
        });
    } else {
        std::thread::spawn(move || {
            std::thread::sleep(SETTLE_DELAY);
            run_settle();
        });
    }
}

/// Brings every running session's record up to date every few seconds, without notifying.
/// Sessions whose transcript `(identity, size, mtime)`, relevant runtime settings, queued answers,
/// and page records have not changed skip re-reading and re-settling.
pub(crate) fn spawn_open_questions_task(state: &Arc<AppState>) -> tokio::task::JoinHandle<()> {
    let state = state.clone();
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        loop {
            let sweep_state = state.clone();
            let _ = tokio::task::spawn_blocking(move || sweep(&sweep_state)).await;
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(SWEEP_INTERVAL) => {}
            }
        }
    })
}

#[derive(Clone, PartialEq, Eq)]
struct SweepSkipKey {
    updated_at: String,
    runtime_hash: u64,
    transcript: Option<(PathBuf, TranscriptFileVersion)>,
    page_records_gen: u64,
    has_queued: bool,
    coordinator_revisions: Option<(i64, u64)>,
}

fn hash_json_value(value: &Value, hasher: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    match value {
        Value::Null => 0u8.hash(hasher),
        Value::Bool(flag) => {
            1u8.hash(hasher);
            flag.hash(hasher);
        }
        Value::Number(num) => {
            2u8.hash(hasher);
            if let Some(i) = num.as_i64() {
                0u8.hash(hasher);
                i.hash(hasher);
            } else if let Some(u) = num.as_u64() {
                1u8.hash(hasher);
                u.hash(hasher);
            } else if let Some(f) = num.as_f64() {
                2u8.hash(hasher);
                f.to_bits().hash(hasher);
            }
        }
        Value::String(text) => {
            3u8.hash(hasher);
            text.hash(hasher);
        }
        Value::Array(items) => {
            4u8.hash(hasher);
            items.len().hash(hasher);
            for item in items {
                hash_json_value(item, hasher);
            }
        }
        Value::Object(map) => {
            5u8.hash(hasher);
            map.len().hash(hasher);
            for (k, v) in map {
                k.hash(hasher);
                hash_json_value(v, hasher);
            }
        }
    }
}

fn sweep_runtime_hash(session: &Value) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    let Some(runtime) = session.get("runtimeSettings").and_then(Value::as_object) else {
        return 0;
    };
    for key in [
        RUNTIME_KEY,
        LATER_KEY,
        LATER_UNTIL_KEY,
        REMINDED_KEY,
        REMOVED_KEY,
        OPENED_KEY,
        READ_PINGS_KEY,
        LINKED_KEY,
        PUBLISHED_KEY,
        WITHDRAWN_TAGS_KEY,
        "sessionChatAnswersSent",
        "agentSessionId",
        "agentSessionPath",
    ] {
        key.hash(&mut hasher);
        if let Some(val) = runtime.get(key) {
            1u8.hash(&mut hasher);
            hash_json_value(val, &mut hasher);
        } else {
            0u8.hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn sweep_skip_cache() -> &'static Mutex<HashMap<String, SweepSkipKey>> {
    static CACHE: OnceLock<Mutex<HashMap<String, SweepSkipKey>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Whether `session` has a wall-clock sweep timer that can flip its open-questions state without
/// any database or transcript write: an active snooze in `LATER_UNTIL_KEY`, or an unpasted
/// `PUBLISHED_KEY` Live page that is still inside its idle/working grace window.
fn session_has_pending_sweep_timers(
    state: &AppState,
    db: &rusqlite::Connection,
    session: &Value,
    project_id: &str,
    session_id: &str,
    is_coordinator: bool,
) -> bool {
    let has_snooze = session
        .pointer(&format!("/runtimeSettings/{LATER_UNTIL_KEY}"))
        .and_then(Value::as_object)
        .is_some_and(|map| {
            map.values()
                .any(|at| !at.as_i64().is_some_and(snooze::is_indefinite))
        });
    if has_snooze {
        return true;
    }
    let Some(published) = session
        .pointer(&format!("/runtimeSettings/{PUBLISHED_KEY}"))
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty())
    else {
        return false;
    };
    // V2 coordinators surface all published pages immediately (`direct_surface = true`), so their
    // published pages never wait on an unpasted grace timer.
    if is_coordinator
        && crate::coordinators::is_coordinator_v2(
            db,
            &(project_id.to_string(), session_id.to_string()),
        )
    {
        return false;
    }
    let working = crate::session_chat_follower::session_chat_hook_working(session);
    let now = now_ms();
    published.iter().filter_map(Value::as_str).any(|id| {
        match crate::visual_pages::read_published_page_summary(
            &state.paths.root_dir,
            id,
            project_id,
            session_id,
        ) {
            crate::visual_pages::PublishedPageSummaryRead::Found(summary) => {
                !summary.retired
                    && !summary.answered
                    && !summary.immediate_surface
                    && summary.from_thread.is_none()
                    && !is_agent_task_page(&summary.title)
                    && !unpasted_past_grace(summary.created_ms, working, false, now)
            }
            crate::visual_pages::PublishedPageSummaryRead::NotApplicable => false,
            crate::visual_pages::PublishedPageSummaryRead::ReadFailed => true,
        }
    })
}

fn transcript_version_for_session(session: &Value) -> Option<(PathBuf, TranscriptFileVersion)> {
    let agent =
        resolve_session_chat_transcript_agent(session_chat_agent_for_session(session).as_deref())?;
    let path = resolve_session_chat_transcript_path(
        agent,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    )?;
    let version = read_transcript_file_version(&path).ok()?;
    Some((path, version))
}

fn sweep(state: &AppState) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let sessions = repository.running_sessions().unwrap_or_default();
    let queued_sessions: HashSet<(String, String)> = db
        .prepare_cached("SELECT DISTINCT projectId, sessionId FROM session_chat_queued_prompts")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .ok()
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    let coordinator_keys: HashSet<(String, String)> = db
        .prepare_cached("SELECT projectId, sessionId FROM coordinators")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .ok()
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    let page_records_gen = crate::visual_pages::page_records_generation();
    let presentation_rev = if coordinator_keys.is_empty() {
        0
    } else {
        crate::presentation::read_presentation_revision(&db).unwrap_or(0)
    };
    let work_items_gen = if coordinator_keys.is_empty() {
        0
    } else {
        crate::coordinators::work_items_write_generation()
    };
    let mut active = HashSet::with_capacity(sessions.len());
    for session in sessions.iter() {
        let (Some(project_id), Some(session_id)) = (
            session.get("projectId").and_then(Value::as_str),
            session.get("sessionId").and_then(Value::as_str),
        ) else {
            continue;
        };
        let observer_key = crate::server::session_observer_key(project_id, session_id);
        active.insert(observer_key.clone());
        let pair = (project_id.to_string(), session_id.to_string());
        let is_coordinator = coordinator_keys.contains(&pair);
        let updated_at = session
            .get("updatedAt")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let transcript = transcript_version_for_session(session);
        let key = SweepSkipKey {
            updated_at,
            runtime_hash: sweep_runtime_hash(session),
            transcript,
            page_records_gen,
            has_queued: queued_sessions.contains(&pair),
            coordinator_revisions: is_coordinator.then_some((presentation_rev, work_items_gen)),
        };
        // Sessions with active snoozes or young unpasted published pages are omitted from
        // `sweep_skip_cache`, so a cache hit here proves no pending sweep timers existed and
        // avoids reading published page records from disk on steady-state sweeps.
        if sweep_skip_cache()
            .lock()
            .ok()
            .is_some_and(|cache| cache.get(&observer_key) == Some(&key))
        {
            continue;
        }
        let outcome = refresh_with_session(
            state,
            &db,
            &repository,
            session,
            project_id,
            session_id,
            None,
        );
        // Never insert into `sweep_skip_cache` when:
        // - `outcome.wrote_session`: mutating sweeps must not adopt a re-read row's runtime hash
        //   as evidence that concurrent input changes (e.g. `set_later`) were processed; the next
        //   sweep will confirm the settled steady state (`wrote_session == false`) and cache then.
        // - `outcome.retry_needed`: a session DB write (such as `write_record`) or published-page
        //   summary read failed transiently and must retry.
        // - `outcome.deferred_unpasted_page` or `session_has_pending_sweep_timers`: a grace or
        //   snooze timer must still wake a later sweep.
        if outcome.wrote_session
            || outcome.retry_needed
            || outcome.deferred_unpasted_page
            || session_has_pending_sweep_timers(
                state,
                &db,
                session,
                project_id,
                session_id,
                is_coordinator,
            )
        {
            if let Ok(mut cache) = sweep_skip_cache().lock() {
                cache.remove(&observer_key);
            }
        } else if let Ok(mut cache) = sweep_skip_cache().lock() {
            cache.insert(observer_key, key);
        }
    }
    if let Ok(mut cache) = sweep_skip_cache().lock() {
        cache.retain(|key, _| active.contains(key));
    }
    if let Ok(mut ledgers) = ledgers().lock() {
        ledgers.retain(|key, _| active.contains(key));
    }
}

/// The `sessionChatOpenQuestions` record for `open`: every open form and page (`ids`, `count`),
/// and those asked after the user's latest message (`latestIds`, `latestCount`, read by
/// [`latest_open_question_count`]).
///
/// CDXC:Coordinators 2026-12-06 WHY:
/// A status (a page that asks nothing) is left out: the user picked "a small gray number for
/// statuses next to the pink pings. No sound, no notification", the pink count staying asks only
/// (Q648; the decision is in gx-chat-core's extras/inbox_statuses.rs).
fn open_questions_record(open: &[OpenAsker]) -> Value {
    let asks = || open.iter().filter(|asker| !asker.seen_only);
    let latest = || asks().filter(|asker| asker.latest_turn);
    json!({
        "ids": asks().map(|asker| asker.id.as_str()).collect::<Vec<_>>(),
        "count": asks().map(OpenAsker::count).sum::<usize>(),
        "latestIds": latest().map(|asker| asker.id.as_str()).collect::<Vec<_>>(),
        "latestCount": latest().map(OpenAsker::count).sum::<usize>(),
    })
}

/// Records (or, with `None`, clears) the session's open questions and tells every client.
fn write_record(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    record: Option<&Value>,
) -> anyhow::Result<()> {
    let changed = match record {
        Some(record) => db.execute(
            r#"UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.sessionChatOpenQuestions', json(?3))
            WHERE projectId = ?1 AND sessionId = ?2"#,
            rusqlite::params![project_id, session_id, record.to_string()],
        )?,
        None => db.execute(
            r#"UPDATE sessions SET runtimeSettingsJson = json_remove(runtimeSettingsJson, '$.sessionChatOpenQuestions')
            WHERE projectId = ?1 AND sessionId = ?2
            AND json_extract(runtimeSettingsJson, '$.sessionChatOpenQuestions') IS NOT NULL"#,
            rusqlite::params![project_id, session_id],
        )?,
    };
    if changed > 0 {
        let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
        crate::server::schedule_presentation_session_delta(
            state,
            db,
            &repository,
            project_id,
            session_id,
        )?;
    }
    Ok(())
}

fn notification_body(newly: &[OpenAsker]) -> String {
    let count: usize = newly.iter().map(OpenAsker::count).sum();
    let waiting = match count {
        1 => "1 question is waiting for your answer".to_string(),
        count => format!("{count} questions are waiting for your answers"),
    };
    let first_title = newly
        .iter()
        .find_map(|asker| asker.form.as_ref()?.questions.first())
        .map(|question| {
            ghostex_gx_chat_core::transcript::reference_words::reference_words(
                question.title.trim(),
            )
            .into_owned()
        })
        .filter(|title| !title.is_empty());
    match first_title {
        Some(title) => format!("{waiting}: {title}"),
        None => waiting,
    }
}

fn notify(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    newly: &[OpenAsker],
    raise_attention: bool,
) {
    notify_waiting(
        state,
        db,
        repository,
        project_id,
        session_id,
        &notification_body(newly),
        raise_attention,
    );
}

/// A turn left something new waiting on the user (`body` says what): its Finished feed row turns
/// into Needs input with `body`, and with `raise_attention` (the turn ended idle) the session is
/// raised to attention once. Open questions and Needs you to-dos (session_needs_you/) both alert
/// this way.
pub(crate) fn notify_waiting(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    body: &str,
    raise_attention: bool,
) {
    if crate::coordinators::is_v1_silenced(db, &(project_id.to_string(), session_id.to_string())) {
        return;
    }
    let body = crate::notification_feed::store::bounded_notification_body(body);
    if raise_attention {
        // The turn ended without attention, so nothing sounded yet: raise it once, the way any
        // other wait for input is raised.
        let mut params = Map::new();
        params.insert("projectId".to_string(), json!(project_id));
        params.insert("sessionId".to_string(), json!(session_id));
        params.insert("activity".to_string(), json!("attention"));
        let endpoint = "/api/updateAgentActivity";
        let Ok(output) = crate::agents::dispatch_agent_endpoint(
            repository,
            db,
            &state.paths.home_dir,
            endpoint,
            &params,
            None,
        ) else {
            return;
        };
        crate::server::log_agent_activity_transition(state, endpoint, &params, &output.result);
        crate::notification_feed::observe_agent_activity_result(
            state,
            endpoint,
            &params,
            &output.result,
        );
        let _ = crate::server::schedule_presentation_session_delta(
            state, db, repository, project_id, session_id,
        );
    }
    match crate::notification_feed::store::mark_unread_session_notification_needs_input(
        db, session_id, &body,
    ) {
        Ok(changed) if changed > 0 => {
            crate::notification_feed::broadcast_notification_feed_changed(state)
        }
        Ok(_) => {}
        Err(error) => {
            let _ = state.logger.log(GxserverLogInput {
                level: LogLevel::Warn,
                event: "notificationFeed.openQuestionsFailed".to_string(),
                server_id: Some(state.metadata.server_id.clone()),
                request_id: None,
                client: None,
                duration_ms: None,
                error: Some(error.message),
                details: Some(json!({ "sessionId": session_id })),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asker(id: &str, waiting: usize) -> OpenAsker {
        OpenAsker {
            id: id.to_string(),
            kind: AskerKind::Page,
            form: None,
            waiting,
            latest_turn: true,
            tags: Vec::new(),
            at: None,
            seen_only: false,
            unpasted_published: false,
        }
    }

    #[test]
    fn for_later_questions_are_not_counted_and_never_notify() {
        let open = vec![asker("a", 2), asker("b", 3)];
        let newly = vec![asker("b", 3)];
        let later = vec!["b".to_string(), "answered-since".to_string()];
        let (counted, notify, still) = leave_out_later(open, newly, &later, &HashSet::new());
        assert_eq!(counted.iter().map(OpenAsker::count).sum::<usize>(), 2);
        assert!(notify.is_empty());
        assert_eq!(
            still,
            vec!["b".to_string()],
            "a mark whose question settled is forgotten"
        );
    }

    /// A snooze still running holds until its end even for a page this reading does not hold, so a
    /// refresh (a new turn, the sweep) never brings it back early; one whose end passed is not kept
    /// for that alone.
    #[test]
    fn a_running_snooze_is_kept_until_its_end_whatever_the_reading() {
        let later = vec!["unread-page".to_string(), "ended".to_string()];
        let until = json!({ "unread-page": now_ms() + 3_600_000, "ended": now_ms() - 1 });
        let snoozed = snoozes_running(Some(&until));
        let (_, _, still) = leave_out_later(Vec::new(), Vec::new(), &later, &snoozed);
        assert_eq!(still, vec!["unread-page".to_string()]);
    }

    /// A snooze with no end is read as still running, also by a gxserver started later.
    #[test]
    fn an_indefinite_snooze_of_a_form_never_ends() {
        let until = json!({ "form": snooze::INDEFINITE_MS });
        assert!(snoozes_running(Some(&until)).contains("form"));
        let session = json!({ "runtimeSettings": { LATER_KEY: ["form"], LATER_UNTIL_KEY: until } });
        let in_a_century = now_ms() + 100 * 365 * 86_400_000;
        assert_eq!(
            next_question_snooze_deadline_ms(&session, in_a_century),
            Some(snooze::INDEFINITE_MS)
        );
    }

    /// A page published to be marked seen (`awaitsSeen`, no questions) waits like a page that asks,
    /// as every client shows it, so its For later mark and snooze are kept.
    #[test]
    fn a_page_that_waits_to_be_seen_is_open() {
        let page = "```visual\n{\"page\":{\"title\":\"Report\",\"url\":\"http://127.0.0.1:1/visual/0123456789abcdef0123456789abcdef\",\"awaitsSeen\":true}}\n```";
        let mut ledger = Ledger::default();
        ledger.observe(vec![message("p", "assistant", 1, page)]);
        let open = ledger.open(&[], None, |_| false);
        assert_eq!(
            open.iter()
                .map(|asker| (asker.id.as_str(), asker.count()))
                .collect::<Vec<_>>(),
            vec![("0123456789abcdef0123456789abcdef", 1)]
        );
    }

    #[test]
    fn removed_questions_are_not_counted_and_never_notify() {
        let open = vec![asker("a", 2), asker("b", 3)];
        let newly = vec![asker("b", 3)];
        let (counted, notify) = leave_out_removed(open, newly, &["b".to_string()]);
        assert_eq!(counted.iter().map(OpenAsker::count).sum::<usize>(), 2);
        assert!(notify.is_empty());
    }

    #[test]
    fn the_removed_list_reads_from_the_session_record() {
        let session = json!({"runtimeSettings": {REMOVED_KEY: ["p1", 3, "f2"], LATER_KEY: ["x"]}});
        assert_eq!(
            removed_ids(&session),
            vec!["p1".to_string(), "f2".to_string()]
        );
        assert!(removed_ids(&json!({})).is_empty());
    }

    /// An opened page that waits only to be seen stays listed by the clients but leaves the count
    /// (`set_opened`, `refresh`).
    #[test]
    fn an_opened_page_leaves_the_count() {
        let session = json!({"runtimeSettings": {OPENED_KEY: ["p1", 3]}});
        assert_eq!(opened_ids(&session), vec!["p1".to_string()]);
        let status = |id: &str| OpenAsker {
            seen_only: true,
            ..asker(id, 1)
        };
        let open = vec![status("p1"), asker("f2", 2)];
        let (counted, notify) = leave_out_removed(open, vec![status("p1")], &opened_ids(&session));
        assert_eq!(counted.iter().map(OpenAsker::count).sum::<usize>(), 2);
        assert!(notify.is_empty());
        // Answered or withdrawn, it is forgotten.
        let opened = vec!["p1".to_string(), "gone".to_string()];
        assert_eq!(
            opened_still_open(&opened, &[status("p1")], &HashSet::new()),
            vec!["p1".to_string()]
        );
    }

    /// A page that asks keeps counting once opened: its opened mark (left from when it was filed
    /// as a status, or sent by an older phone) is forgotten.
    #[test]
    fn an_opened_page_that_asks_still_counts() {
        let opened = vec!["p1".to_string()];
        let still = opened_still_open(&opened, &[asker("p1", 8)], &HashSet::new());
        assert!(still.is_empty());
        let (counted, _) = leave_out_removed(vec![asker("p1", 8)], Vec::new(), &still);
        assert_eq!(counted.iter().map(OpenAsker::count).sum::<usize>(), 8);
    }

    #[test]
    fn the_later_list_reads_from_the_session_record() {
        let session = json!({"runtimeSettings": {LATER_KEY: ["p1", 3, "f2"]}});
        assert_eq!(
            later_ids(&session),
            vec!["p1".to_string(), "f2".to_string()]
        );
        assert!(later_ids(&json!({})).is_empty());
    }

    fn message(id: &str, role: &str, at: i64, text: &str) -> SessionChatMessage {
        serde_json::from_value(json!({
            "id": id, "role": role, "source": "transcript", "timestamp": at,
            "blocks": [{"type": "text", "text": text}],
        }))
        .expect("message")
    }

    fn form(tag: &str, title: &str) -> String {
        format!(
            "```questions\n{{\"title\":\"{title}\",\"questions\":[{{\"tag\":\"{tag}\",\"title\":\"{title}?\",\"choices\":[\"A\",\"B\"]}}]}}\n```"
        )
    }

    /// The ledger reads the whole transcript once, in batches (the backfill), and the index it
    /// gives covers every form, page and chart with the status the answers so far decide, however
    /// far back they are.
    #[test]
    fn the_ledger_indexes_every_resource_in_the_transcript() {
        let page = "```visual\n{\"page\":{\"title\":\"Notes\",\"url\":\"http://127.0.0.1:1/visual/0123456789abcdef0123456789abcdef\"}}\n```";
        let chart = "```visual\n{\"title\":\"Runs\",\"rows\":[{\"stats\":[{\"label\":\"Passed\",\"value\":3}]}]}\n```";
        let mut ledger = Ledger::default();
        let mut first = Vec::new();
        for n in 0..250 {
            first.push(message(
                &format!("a{n}"),
                "assistant",
                n,
                &form(&format!("Q{n}"), &format!("Title {n}")),
            ));
        }
        ledger.observe(first);
        ledger.observe(vec![
            message("p", "assistant", 300, page),
            message("c", "assistant", 301, chart),
            message("plain", "assistant", 302, "No fences here."),
        ]);
        let index = ledger.index(&[], None, |_| false);
        assert_eq!(
            index.len(),
            252,
            "250 forms, a page and a chart; the plain reply adds none"
        );
        assert!(index
            .iter()
            .filter(|e| e.kind == "form")
            .all(|e| e.status == "waiting"));
        let page_entry = index.iter().find(|e| e.kind == "page").unwrap();
        assert_eq!(
            (page_entry.title.as_str(), page_entry.status.as_str()),
            ("Notes", "other")
        );
        assert!(page_entry
            .url
            .as_deref()
            .is_some_and(|url| url.contains("/visual/")));
        assert_eq!(
            index
                .iter()
                .find(|e| e.kind == "chart")
                .map(|e| e.title.as_str()),
            Some("Runs")
        );
        // A queued answer settles a form; a fork leaves out what it inherited from its parent.
        let first_form = index.iter().find(|e| e.tags == ["Q0"]).unwrap().id.clone();
        let settled = ledger.index(&[first_form.clone()], None, |_| false);
        assert_eq!(
            settled.iter().find(|e| e.id == first_form).unwrap().status,
            "answered"
        );
        let forked = ledger.index(&[], Some(100), |_| false);
        assert!(forked
            .iter()
            .all(|e| e.kind != "form" || e.at_ms >= Some(100)));
    }

    /// A tag reads settled once its question is answered by a one-click link, a form, a page or the
    /// user's own words after it was asked, or withdrawn; a thread's report naming it, or words
    /// sent before it was asked, settle nothing. The board's Needs you items read this.
    #[test]
    fn questions_settle_by_link_form_withdrawal_and_plain_words() {
        use ghostex_gx_chat_core::transcript::inline_answers::inline_questions;
        use ghostex_gx_chat_core::transcript::question_forms::{answers_message, parse_form};
        let inline = "- Reformat the drive? [Yes](ghostex-answer:Q1) [No](ghostex-answer:Q1)";
        let fenced = form("Q2", "Collect audios");
        let mut ledger = Ledger::default();
        ledger.observe(vec![
            message("u0", "user", 0, "Q5: yes, before it was asked"),
            message("a1", "assistant", 1, inline),
            message("a2", "assistant", 2, &fenced),
            message("a3", "assistant", 3, &form("Q3", "Export prompts")),
            message("a4", "assistant", 4, &form("Q4", "Rename")),
            message("a5", "assistant", 5, &form("Q5", "Push")),
        ]);
        let states = ledger.tag_states(&[], |_| false);
        for tag in ["Q1", "Q2", "Q3", "Q4", "Q5"] {
            assert_eq!(states.get(tag), Some(&false), "{tag} waits");
        }
        assert_eq!(states.get("Q9"), None, "never asked");
        let link_form = inline_questions(inline)[0].form();
        let body = fenced
            .trim_start_matches("```questions\n")
            .trim_end_matches("\n```");
        let fenced_form = parse_form(body);
        ledger.observe(vec![
            // One click on an inline answer link.
            message("u1", "user", 6, &answers_message(&link_form, &json!({"Q1": "Yes"}))),
            // The form's Send.
            message("u2", "user", 7, &answers_message(&fenced_form, &json!({"Q2": "A"}))),
            // The agent withdraws Q3.
            message("a6", "assistant", 8, "```questions\n{\"withdraw\":[\"Q3\"]}\n```"),
            // A thread's report quoting Q5 is not the user's answer.
            message(
                "u3",
                "user",
                9,
                "Q5: B\n\nMessage from another agent\nAgent: Claude\nSession: Thread\nSession ID: G1\nAgent ID: claude\nAgent Session ID: x\nReply to: S1:P1:G1",
            ),
        ]);
        let states = ledger.tag_states(&[], |_| false);
        assert_eq!(states.get("Q1"), Some(&true), "inline link");
        assert_eq!(states.get("Q2"), Some(&true), "form");
        assert_eq!(states.get("Q3"), Some(&true), "withdrawn");
        assert_eq!(states.get("Q4"), Some(&false));
        assert_eq!(
            states.get("Q5"),
            Some(&false),
            "words before it was asked, a report"
        );
        // Q4 and Q5 still count toward the sidebar's question dot.
        let open = |ledger: &Ledger| -> usize {
            ledger
                .open(&[], None, |_| false)
                .iter()
                .map(OpenAsker::count)
                .sum()
        };
        assert_eq!(open(&ledger), 2);
        // The user answers in plain words.
        ledger.observe(vec![message("u4", "user", 10, "Q4: B\nQ5 yes")]);
        let states = ledger.tag_states(&[], |_| false);
        assert_eq!(states.get("Q4"), Some(&true), "plain chat");
        assert_eq!(states.get("Q5"), Some(&true), "plain chat");
        assert_eq!(open(&ledger), 0, "the dot clears too");
        let index = ledger.index(&[], None, |_| false);
        assert!(
            index.iter().all(|entry| entry.status != "waiting"),
            "Resources lists them answered"
        );
    }

    /// A one-click question asked in two replies and answered on the first copy (Q1652): the
    /// sidebar's count and the board's tag state read it answered, before and after the second ask.
    #[test]
    fn a_tag_answered_on_an_earlier_copy_settles_every_copy() {
        use ghostex_gx_chat_core::transcript::inline_answers::inline_questions;
        use ghostex_gx_chat_core::transcript::question_forms::answers_message;
        let first = "- Q1652: Include an iOS build?\n  - First I'd apply the crash fix.\n  - [Yes, build iOS too](ghostex-answer:Q1652) [No, Android only](ghostex-answer:Q1652)";
        let again = "- Q1652: Include an iOS build? It brings widgets. [Yes, build iOS too](ghostex-answer:Q1652) [No, Android only](ghostex-answer:Q1652)";
        let form = inline_questions(first)[0].form();
        let answer = answers_message(&form, &json!({"Q1652": "Yes, build iOS too"}));
        let mut ledger = Ledger::default();
        ledger.observe(vec![
            message("a1", "assistant", 1, first),
            message("u1", "user", 2, &answer),
            message("a2", "assistant", 3, again),
        ]);
        assert_eq!(ledger.tag_states(&[], |_| false).get("Q1652"), Some(&true));
        let open: usize = ledger
            .open(&[], None, |_| false)
            .iter()
            .map(OpenAsker::count)
            .sum();
        assert_eq!(open, 0);
    }

    fn claude_reply(id: &str, parent: &str, text: &str) -> String {
        json!({
            "type": "assistant", "uuid": id, "parentUuid": parent,
            "timestamp": "2026-11-07T10:00:01.000Z",
            "message": { "role": "assistant", "content": [{ "type": "text", "text": text }] },
        })
        .to_string()
    }

    fn claude_prompt(id: &str, parent: &str, text: &str) -> String {
        json!({
            "type": "user", "uuid": id, "parentUuid": parent,
            "timestamp": "2026-11-07T10:00:00.000Z",
            "message": { "role": "user", "content": text },
        })
        .to_string()
    }

    fn append_lines(path: &Path, lines: &[String]) {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .unwrap()
            .write_all((lines.join("\n") + "\n").as_bytes())
            .unwrap();
    }

    /// Everything a ledger answers, for comparing two of them.
    fn readings(ledger: &Ledger) -> String {
        let mut open: Vec<_> = ledger
            .open(&[], None, |_| false)
            .into_iter()
            .map(|asker| (asker.id, asker.waiting, asker.latest_turn))
            .collect();
        open.sort();
        let mut tags: Vec<_> = ledger.tag_states(&[], |_| false).into_iter().collect();
        tags.sort();
        format!(
            "open {open:?}\ntags {tags:?}\nindex {:?}\nturns {} answered {:?} answers_at {:?} found {:?}",
            ledger.index(&[], None, |_| false),
            ledger.turns,
            ledger.answered,
            ledger.answers_at.iter().collect::<std::collections::BTreeMap<_, _>>(),
            ledger.found,
        )
    }

    fn caught_up(path: &Path, saved_dir: Option<&Path>) -> Ledger {
        let mut ledger = Ledger::default();
        let version = read_transcript_file_version(path).unwrap();
        catch_up(
            &mut ledger,
            path,
            &version,
            SessionChatTranscriptAgent::Claude,
            saved_dir,
        );
        ledger
    }

    fn restored(saved_dir: &Path, path: &Path) -> Option<Ledger> {
        Ledger::restore(
            saved_dir,
            path,
            &read_transcript_file_version(path).unwrap(),
        )
    }

    /// A gxserver start resumes a session's ledger from the copy the last run kept and reads only
    /// what the transcript grew by since, ending where a read from the start ends; a transcript
    /// rewritten, replaced or cut short since is read from the start.
    #[test]
    fn a_restart_resumes_the_ledger_from_its_kept_copy() {
        let dir = tempfile::tempdir().unwrap();
        let saved_dir = dir.path().join("saved");
        let path = dir.path().join("chat.jsonl");
        let first = [
            claude_prompt("u1", "root", "start"),
            claude_reply("a1", "u1", &form("Q1", "One")),
            claude_reply("a2", "a1", &form("Q2", "Two")),
            claude_prompt("u2", "a2", "Q1: A"),
            claude_reply(
                "a3",
                "u2",
                "```visual\n{\"title\":\"Runs\",\"rows\":[{\"stats\":[{\"label\":\"Passed\",\"value\":3}]}]}\n```",
            ),
        ];
        std::fs::write(&path, first.join("\n") + "\n").unwrap();
        let before = caught_up(&path, Some(&saved_dir));
        assert!(before.saved_at.is_some(), "the first read is kept");
        let kept = restored(&saved_dir, &path).expect("the kept copy reads back");
        assert_eq!(readings(&kept), readings(&before));

        // The chat grows while gxserver is down, with half a line at its end.
        append_lines(
            &path,
            &[
                claude_reply("a4", "a3", &form("Q3", "Three")),
                claude_prompt("u3", "a4", "Q2: B"),
            ],
        );
        let half = claude_reply("a5", "u3", &form("Q4", "Four"));
        {
            use std::io::Write;
            std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap()
                .write_all(&half.as_bytes()[..half.len() / 2])
                .unwrap();
        }
        let mut resumed = restored(&saved_dir, &path).expect("an append keeps the copy");
        let version = read_transcript_file_version(&path).unwrap();
        catch_up(
            &mut resumed,
            &path,
            &version,
            SessionChatTranscriptAgent::Claude,
            None,
        );
        assert_eq!(readings(&resumed), readings(&caught_up(&path, None)));
        assert_eq!(
            resumed.incremental.line_start(),
            caught_up(&path, None).incremental.line_start()
        );

        // Rewritten in place (same file, other bytes), replaced by another file, cut short.
        let other = [
            claude_prompt("v1", "root", "other"),
            claude_reply("b1", "v1", &form("Q9", "Nine")),
        ]
        .join("\n")
            + "\n";
        let mut rewritten = other.clone();
        while (rewritten.len() as u64) < version.size {
            rewritten.push_str(&other);
        }
        caught_up(&path, Some(&saved_dir));
        std::fs::write(&path, &rewritten).unwrap();
        assert!(restored(&saved_dir, &path).is_none(), "rewritten in place");
        caught_up(&path, Some(&saved_dir));
        let replacement = dir.path().join("replacement.jsonl");
        std::fs::write(&replacement, &rewritten).unwrap();
        std::fs::rename(&replacement, &path).unwrap();
        assert!(restored(&saved_dir, &path).is_none(), "replaced");
        let full = caught_up(&path, Some(&saved_dir));
        assert_eq!(readings(&full), readings(&caught_up(&path, None)));
        std::fs::write(&path, &other).unwrap();
        assert!(restored(&saved_dir, &path).is_none(), "cut short");
    }

    /// A copy is rewritten only once the ledger read further, and at most once a minute.
    #[test]
    fn the_kept_copy_is_written_at_most_once_a_minute() {
        let dir = tempfile::tempdir().unwrap();
        let saved_dir = dir.path().join("saved");
        let path = dir.path().join("chat.jsonl");
        std::fs::write(&path, claude_reply("a1", "u1", &form("Q1", "One")) + "\n").unwrap();
        let mut ledger = caught_up(&path, Some(&saved_dir));
        let first = ledger.saved_offset;
        append_lines(&path, &[claude_reply("a2", "a1", &form("Q2", "Two"))]);
        let version = read_transcript_file_version(&path).unwrap();
        catch_up(
            &mut ledger,
            &path,
            &version,
            SessionChatTranscriptAgent::Claude,
            Some(&saved_dir),
        );
        assert_eq!(ledger.saved_offset, first, "within the minute");
        ledger.saved_at = Some(Instant::now() - SAVED_LEDGER_EVERY);
        catch_up(
            &mut ledger,
            &path,
            &version,
            SessionChatTranscriptAgent::Claude,
            Some(&saved_dir),
        );
        assert_eq!(ledger.saved_offset, version.size, "a minute later");
    }

    /// A gxserver start on a long chat: the ledger read from the start (before) against the
    /// kept copy plus the rows appended since (after). Run on a disposable copy of a real
    /// transcript (one row is appended, then cut off again):
    /// `GX_OPEN_QUESTIONS_BENCH_TRANSCRIPT=<copy.jsonl> cargo test --release --lib
    /// a_restart_on_a_long_chat -- --ignored --nocapture`
    #[test]
    #[ignore = "benchmark: needs GX_OPEN_QUESTIONS_BENCH_TRANSCRIPT, a disposable copy of a long Claude transcript"]
    fn a_restart_on_a_long_chat() {
        let path = PathBuf::from(std::env::var("GX_OPEN_QUESTIONS_BENCH_TRANSCRIPT").unwrap());
        let original_size = std::fs::metadata(&path).unwrap().len();
        let dir = tempfile::tempdir().unwrap();
        let saved_dir = dir.path().join("saved");
        let started = Instant::now();
        let full = caught_up(&path, None);
        let full_read = started.elapsed();
        let started = Instant::now();
        caught_up(&path, Some(&saved_dir));
        let with_save = started.elapsed();
        let saved_bytes = std::fs::metadata(saved_ledger_file(&saved_dir, &path))
            .unwrap()
            .len();
        append_lines(
            &path,
            &[claude_reply("bench-a", "bench-p", &form("Q99999", "Bench"))],
        );
        let started = Instant::now();
        let resumed = caught_up(&path, Some(&saved_dir));
        let restart = started.elapsed();
        let full_after = caught_up(&path, None);
        assert_eq!(readings(&resumed), readings(&full_after));
        eprintln!(
            "{:.1} MB, {} kept replies: a start reading from the first byte {:.0} ms (and {:.0} ms with the copy written); a start from the kept copy ({:.1} MB) {:.0} ms",
            original_size as f64 / 1_048_576.0,
            full.asking.len(),
            full_read.as_secs_f64() * 1000.0,
            with_save.as_secs_f64() * 1000.0,
            saved_bytes as f64 / 1_048_576.0,
            restart.as_secs_f64() * 1000.0,
        );
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(original_size)
            .unwrap();
    }
}
