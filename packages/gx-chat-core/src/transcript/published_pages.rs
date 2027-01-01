//! Direct worker-published Live page cards placed inside a v2 coordinator's chat transcript by
//! time (`session/composition.rs`), without waiting on or waking the coordinator.
//!
//! CDXC:Coordinators 2026-12-09 DECISION (W151, Q1058 A):
//! In Coordinators v2, a worker thread's `ghostex show` publishes straight to its coordinator's
//! Inbox (`linkedFrom: "published"`, `fromThread: { ... }`) so the coordinator stays asleep. Both
//! question pages and status (`awaitsSeen`) pages now get a normal ` ```visual ` page card row
//! placed inside the coordinator's chat by publish time, without waking the coordinator, and
//! republishing the same file replaces the earlier card cleanly (never duplicates, never none).
//! Status pages keep `"awaitsSeen": true` with NO `"questions"` key so `open_questions.rs` keeps
//! `seen_only = true` (never turning a report into a Ping). Once the coordinator pastes that page
//! id in its own reply, the synthetic row steps aside so only the pasted card renders, and
//! retiring or republishing the same `source` removes the superseded synthetic card.
//!
//! CDXC:Coordinators 2026-12-26 DECISION:
//! User: "if i answer any live page let's please show it's answered state appear in the chat
//! transcript with on the coordinator with the time it was answered to the left of the word
//! "Answered" (even if it's going to a worker thread not the coordinator)". Once answered, a
//! worker's page has its row where it was answered ([`AnsweredPageMark`]) instead of where it was
//! published, so the user finds it at the time they answered. A page the coordinator pasted in its
//! own reply keeps that card (reading Answered with the same time) and gets the row only when other
//! messages came in between. The row stays when the thread publishes the file again. It is drawn
//! from gxserver's index alone: nothing is written to the transcript and no agent is woken.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole, ChatSource, CustomMessage};
use serde_json::json;

use crate::state::{ChatRow, ChatState};

/// The `id` prefix of a synthetic direct worker-published Live page row.
pub const PUBLISHED_PAGE_ID_PREFIX: &str = "published-page:";

/// The row's `customMessage.customType`, which says who sent the page.
const PUBLISHED_PAGE_CUSTOM_TYPE: &str = "ghostex-published-page";

/// The `id` prefix of an answered worker page's row, placed when it was answered.
const ANSWERED_ROW_PREFIX: &str = "published-page:answered:";

/// The `id` prefix of the hidden row that holds the publish place of a page whose row moved to its
/// answer. The question rules read order (a tag asked again later is a new question), so the page
/// keeps asking where it asked.
const ASKED_ROW_PREFIX: &str = "published-page:asked:";

/// The `id` prefix of the hidden row of a page that still waits for the user. It asks from where it
/// was published, but only the Inbox shows it (CDXC:Coordinators 2027-01-01 in
/// `inbox_deliveries.rs`).
const WAITING_ROW_PREFIX: &str = "published-page:waiting:";

/// Whether the row `id` is a page the chat doesn't draw yet, so nothing can jump to it.
pub(crate) fn waits_in_the_inbox(id: &str) -> bool {
    id.starts_with(WAITING_ROW_PREFIX)
}

/// The page an answered worker page's row draws.
pub(crate) fn answered_row_page_id(message: &ChatMessage) -> Option<&str> {
    message.id.strip_prefix(ANSWERED_ROW_PREFIX)
}

/// Whether `message` only holds an answered or waiting page's publish place and is never drawn.
pub(crate) fn is_asked_place(message: &ChatMessage) -> bool {
    message.role == ChatRole::Assistant
        && (message.id.starts_with(ASKED_ROW_PREFIX) || waits_in_the_inbox(&message.id))
}

/// The row that draws what `message_id` asks: the answered row for a hidden publish place, so
/// "Show in chat" lands on a row that is there.
pub(crate) fn drawn_row_id(message_id: &str) -> String {
    match message_id.strip_prefix(ASKED_ROW_PREFIX) {
        Some(id) => format!("{ANSWERED_ROW_PREFIX}{id}"),
        None => message_id.to_string(),
    }
}

/// Whether `message` is a synthetic direct worker-published page card row.
pub fn is_published_page_row(message: &ChatMessage) -> bool {
    message.role == ChatRole::Assistant && message.id.starts_with(PUBLISHED_PAGE_ID_PREFIX)
}

/// One active direct worker-published Live page awaiting (or answered/seen via) the Inbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishedPageMark {
    pub id: String,
    pub title: String,
    pub url: String,
    pub source: Option<String>,
    pub tags: Vec<String>,
    pub awaits_seen: bool,
    /// The user has not dealt with it yet.
    pub waits: bool,
    pub thread_title: String,
    /// The thread's `<project>:<session>`.
    pub thread_ref: String,
    /// The agent the thread runs on, for its logo once it is closed.
    pub thread_agent: String,
    pub at_ms: i64,
}

/// A worker's Live page the user answered, on its way to the worker rather than to this chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnsweredPageMark {
    pub id: String,
    pub title: String,
    pub url: String,
    pub tags: Vec<String>,
    pub thread_title: String,
    /// The thread's `<project>:<session>`.
    pub thread_ref: String,
    /// The agent the thread runs on, for its logo once it is closed.
    pub thread_agent: String,
    /// When the user answered it (`ResourceEntry::settled_at_ms`).
    pub answered_at_ms: i64,
}

/// Composition memo key for synthetic direct worker-published page cards. Empty (zero allocation)
/// for every chat without unpasted direct worker Live pages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PublishedPagesKey {
    pub marks: Vec<PublishedPageMark>,
    pub answered: Vec<AnsweredPageMark>,
    pub has_more: bool,
    pub retired_page_ids: Vec<String>,
}

impl PublishedPagesKey {
    pub fn of(state: &ChatState) -> Self {
        let marks = published_page_marks(state);
        let answered = answered_page_marks(state);
        if marks.is_empty() && answered.is_empty() {
            return Self::default();
        }
        Self {
            marks,
            answered,
            has_more: state.messages.has_more,
            retired_page_ids: state.session.retired_page_ids.clone(),
        }
    }
}

/// The active unpasted direct worker-published Live pages for this chat, deduplicated by id
/// and by `source` (newest publish wins per file), ordered oldest first.
pub fn published_page_marks(state: &ChatState) -> Vec<PublishedPageMark> {
    let view = state.session.resource_index.view();
    let indices = view.direct_published_page_indices();
    if indices.is_empty() {
        return Vec::new();
    }
    let records = view.records();
    let retired: HashSet<String> = state
        .session
        .retired_page_ids
        .iter()
        .map(|id| id.to_ascii_lowercase())
        .collect();
    // Marked Seen or dismissed in the Inbox, which its record doesn't say.
    let dealt_with: HashSet<String> = crate::questions::later::removed_ids(state)
        .into_iter()
        .map(|id| id.to_ascii_lowercase())
        .collect();
    let mut candidates: Vec<(usize, PublishedPageMark)> = Vec::new();
    let mut seen_ids: HashMap<String, usize> = HashMap::new();
    for &idx in indices {
        let entry = &records[idx];
        let Some(from_thread) = entry.from_thread.as_ref() else {
            continue;
        };
        let Some(url) = entry
            .url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        else {
            continue;
        };
        let lower_id = entry.id.to_ascii_lowercase();
        if retired.contains(&lower_id) {
            continue;
        }
        let awaits_seen = entry.seen_only();
        let mark = PublishedPageMark {
            id: entry.id.clone(),
            title: if entry.title.trim().is_empty() {
                "Live page".to_string()
            } else {
                entry.title.trim().to_string()
            },
            url: url.to_string(),
            source: entry.source.clone().filter(|s| !s.trim().is_empty()),
            tags: if awaits_seen {
                Vec::new()
            } else {
                entry.tags.clone()
            },
            awaits_seen,
            waits: entry.status == "waiting" && !dealt_with.contains(&lower_id),
            thread_title: from_thread.title.trim().to_string(),
            thread_ref: thread_ref(from_thread),
            thread_agent: from_thread.agent.clone(),
            at_ms: entry.at_ms.unwrap_or(0),
        };
        if let Some(&slot) = seen_ids.get(&lower_id) {
            candidates[slot] = (idx, mark);
        } else {
            seen_ids.insert(lower_id, candidates.len());
            candidates.push((idx, mark));
        }
    }
    if candidates.is_empty() {
        return Vec::new();
    }
    // Keep only the newest active page per `source` so a same-file republish cleanly replaces the
    // earlier card even if retirement is still settling.
    let mut newest_by_source: HashMap<String, (i64, usize)> = HashMap::new();
    for (idx, mark) in &candidates {
        if let Some(src) = mark.source.as_deref() {
            let rank = (mark.at_ms, *idx);
            let slot = newest_by_source.entry(src.to_string()).or_insert(rank);
            if rank > *slot {
                *slot = rank;
            }
        }
    }
    let mut out: Vec<PublishedPageMark> = candidates
        .into_iter()
        .filter(|(idx, mark)| {
            mark.source
                .as_deref()
                .and_then(|src| newest_by_source.get(src))
                .is_none_or(|&best| best == (mark.at_ms, *idx))
        })
        .map(|(_, mark)| mark)
        .collect();
    out.sort_by(|a, b| a.at_ms.cmp(&b.at_ms).then_with(|| a.id.cmp(&b.id)));
    out
}

/// The worker pages the user answered, once each, oldest answer first. A page that only waited to be
/// looked at is not an answer, and one whose answers are still on their way as this chat's own
/// message gets the answers card for it (`page_answers.rs`).
pub fn answered_page_marks(state: &ChatState) -> Vec<AnsweredPageMark> {
    let view = state.session.resource_index.view();
    let indices = view.answered_worker_page_indices();
    if indices.is_empty() {
        return Vec::new();
    }
    let records = view.records();
    let on_the_way = crate::questions::open_questions::answers_on_the_way(state);
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<AnsweredPageMark> = Vec::new();
    for &idx in indices {
        let entry = &records[idx];
        let (Some(answered_at_ms), Some(url), Some(thread)) = (
            entry.settled_at_ms,
            entry.url.as_deref().map(str::trim),
            entry.from_thread.as_ref().or(entry.thread.as_ref()),
        ) else {
            continue;
        };
        if url.is_empty()
            || on_the_way
                .iter()
                .any(|sent| sent.page_id.eq_ignore_ascii_case(&entry.id))
            || !seen.insert(entry.id.to_ascii_lowercase())
        {
            continue;
        }
        let title = entry.title.trim();
        out.push(AnsweredPageMark {
            id: entry.id.clone(),
            title: if title.is_empty() { "Live page" } else { title }.to_string(),
            url: url.to_string(),
            tags: entry.tags.clone(),
            thread_title: thread.title.trim().to_string(),
            thread_ref: thread_ref(thread),
            thread_agent: thread.agent.clone(),
            answered_at_ms,
        });
    }
    out.sort_by(|a, b| {
        a.answered_at_ms
            .cmp(&b.answered_at_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

/// `transcript` with synthetic ` ```visual ` card rows for `key.marks`, placed in timestamp order.
/// Skips any page already pasted in an assistant row of `transcript`, and leaves cards older than
/// the loaded window out while `key.has_more` is true (they still wait in Pings via
/// `resource_index::add_linked_pages`). An answered worker page's row goes where it was answered.
pub fn with_published_page_rows(transcript: Vec<ChatRow>, key: &PublishedPagesKey) -> Vec<ChatRow> {
    if (key.marks.is_empty() && key.answered.is_empty()) || transcript.is_empty() {
        return transcript;
    }
    let retired: HashSet<String> = key
        .retired_page_ids
        .iter()
        .map(|id| id.to_ascii_lowercase())
        .collect();
    // Each pasted page, with the last row that shows its card.
    let mut already_shown: HashMap<String, String> = HashMap::new();
    let mut answered_here: HashSet<String> = HashSet::new();
    let mut latest_retired_source_at: HashMap<String, i64> = HashMap::new();
    for row in &transcript {
        if row.role == ChatRole::User && !key.answered.is_empty() {
            // Answers this chat received have a card of their own (`page_answers.rs`).
            answered_here.extend(
                crate::transcript::page_answers::answers_page_ids(
                    &crate::transcript::prose::prose_markdown(&row.blocks),
                )
                .into_iter()
                .map(|id| id.to_ascii_lowercase()),
            );
        }
        if row.role != ChatRole::Assistant {
            continue;
        }
        let markdown = crate::transcript::prose::prose_markdown(&row.blocks);
        if (!markdown.contains("```") && !markdown.contains("~~~"))
            || !markdown.contains("/visual/")
        {
            continue;
        }
        for (language, body) in crate::transcript::question_forms::finished_fences(&markdown) {
            if !ghostex_gx_visual::is_visual_language(&language) {
                continue;
            }
            let Some(page) = ghostex_gx_visual::page_reference(&body) else {
                continue;
            };
            let Some(id) = page.page_id() else {
                continue;
            };
            let lower_id = id.to_ascii_lowercase();
            already_shown.insert(lower_id.clone(), row.id.clone());
            if retired.contains(&lower_id) {
                if let (Some(src), Some(ts)) = (page.source.as_deref(), row.timestamp) {
                    let slot = latest_retired_source_at
                        .entry(src.to_string())
                        .or_insert(ts);
                    if ts > *slot {
                        *slot = ts;
                    }
                }
            }
        }
    }
    let first_at = transcript.iter().find_map(|row| row.timestamp);
    let before_loaded = |at: i64| key.has_more && first_at.is_some_and(|first| at < first);
    let answered: Vec<&AnsweredPageMark> = key
        .answered
        .iter()
        .filter(|mark| {
            !answered_here.contains(&mark.id.to_ascii_lowercase())
                && !before_loaded(mark.answered_at_ms)
        })
        .collect();
    let mut pending: Vec<(i64, ChatRow)> = key
        .marks
        .iter()
        .filter(|mark| !already_shown.contains_key(&mark.id.to_ascii_lowercase()))
        .filter_map(|mark| {
            // Never place an active replacement before a late-pasted retired copy from the same
            // file, otherwise `settle_askers` would treat the retired card as replacing it.
            let min_after_retired = mark
                .source
                .as_deref()
                .and_then(|src| latest_retired_source_at.get(src))
                .map_or(i64::MIN, |ts| ts.saturating_add(1));
            let effective_at = mark.at_ms.max(min_after_retired);
            if before_loaded(effective_at) {
                return None;
            }
            let moved = answered
                .iter()
                .any(|known| known.id.eq_ignore_ascii_case(&mark.id));
            Some((effective_at, published_page_row(mark, effective_at, moved)))
        })
        .chain(
            answered
                .iter()
                .map(|mark| (mark.answered_at_ms, answered_page_row(mark))),
        )
        .collect();
    if pending.is_empty() {
        return transcript;
    }
    pending.sort_by(|(a_at, a), (b_at, b)| a_at.cmp(b_at).then_with(|| a.id.cmp(&b.id)));
    // A pasted card right above already shows the answer and its time.
    let push = |out: &mut Vec<ChatRow>, row: ChatRow| {
        let card_above = answered_row_page_id(&row)
            .and_then(|id| already_shown.get(&id.to_ascii_lowercase()))
            .is_some_and(|card| {
                out.iter()
                    .rev()
                    .find(|above| !is_published_page_row(above))
                    .is_some_and(|above| above.id == *card)
            });
        if !card_above {
            out.push(row);
        }
    };
    let mut next = pending.into_iter().peekable();
    let mut out = Vec::with_capacity(transcript.len() + 1);
    for row in transcript {
        if let Some(time) = row.timestamp {
            while let Some((_, page)) = next.next_if(|(at, _)| *at < time) {
                push(&mut out, page);
            }
        }
        out.push(row);
    }
    for (_, page) in next {
        push(&mut out, page);
    }
    out
}

/// The row of a page the user answered. Its block says neither what the page asked nor the file it
/// came from, so it never counts as a newer question or a newer version of that file.
fn answered_page_row(mark: &AnsweredPageMark) -> ChatRow {
    page_row(
        format!("{ANSWERED_ROW_PREFIX}{}", mark.id),
        (&mark.thread_title, &mark.thread_ref, &mark.thread_agent),
        json!({ "title": mark.title, "url": mark.url, "open": "popup" }),
        mark.answered_at_ms,
    )
}

fn published_page_row(mark: &PublishedPageMark, effective_at: i64, moved: bool) -> ChatRow {
    let mut page = serde_json::Map::new();
    page.insert("title".to_string(), json!(mark.title));
    page.insert("url".to_string(), json!(mark.url));
    page.insert("open".to_string(), json!("popup"));
    if let Some(source) = &mark.source {
        page.insert("source".to_string(), json!(source));
    }
    if mark.awaits_seen {
        // Keep `questions` absent so `open_questions.rs` keeps `seen_only = true` (Statuses, not Pings).
        page.insert("awaitsSeen".to_string(), json!(true));
    } else {
        page.insert("questions".to_string(), json!(mark.tags));
    }
    let prefix = if moved {
        ASKED_ROW_PREFIX
    } else if mark.waits {
        WAITING_ROW_PREFIX
    } else {
        PUBLISHED_PAGE_ID_PREFIX
    };
    page_row(
        format!("{prefix}{}", mark.id),
        (&mark.thread_title, &mark.thread_ref, &mark.thread_agent),
        page.into(),
        effective_at,
    )
}

fn thread_ref(thread: &crate::questions::resource_index::ThreadRef) -> String {
    format!("{}:{}", thread.project_id, thread.session_id)
}

/// The thread a published page's row came from: its title, `<project>:<session>` and its agent.
pub(crate) fn page_sender(message: &ChatMessage) -> Option<(String, String, String)> {
    if !is_published_page_row(message) {
        return None;
    }
    let details = message.custom_message.as_ref()?.details.as_ref()?;
    let field = |key: &str| details[key].as_str().unwrap_or_default().to_string();
    Some((field("thread"), field("threadRef"), field("agent")))
}

/// The row of a thread's page. The line over it names the thread (`inbox_deliveries::delivered`).
fn page_row(
    id: String,
    (thread, thread_ref, agent): (&str, &str, &str),
    page: serde_json::Value,
    at: i64,
) -> ChatRow {
    let payload = serde_json::to_string(&json!({ "page": page })).unwrap_or_default();
    let text = format!("```visual\n{payload}\n```");
    Arc::new(ChatMessage {
        id,
        role: ChatRole::Assistant,
        blocks: vec![ChatBlock::Text { text }],
        async_questions: None,
        timestamp: (at > 0).then_some(at),
        source: ChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        queued: false,
        deferred_work: None,
        startup_delivery: None,
        api_error: None,
        mention_paths: None,
        custom_message: Some(CustomMessage {
            custom_type: PUBLISHED_PAGE_CUSTOM_TYPE.to_string(),
            details: Some(json!({ "thread": thread, "threadRef": thread_ref, "agent": agent })),
        }),
        message_number: None,
        message_ref: None,
        held_notes: None,
        user_wrote: false,
        compaction: None,
    })
}
