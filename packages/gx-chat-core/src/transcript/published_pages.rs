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

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole, ChatSource};
use serde_json::json;

use crate::state::{ChatRow, ChatState};

/// The `id` prefix of a synthetic direct worker-published Live page row.
pub const PUBLISHED_PAGE_ID_PREFIX: &str = "published-page:";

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
    pub thread_title: String,
    pub at_ms: i64,
}

/// Composition memo key for synthetic direct worker-published page cards. Empty (zero allocation)
/// for every chat without unpasted direct worker Live pages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PublishedPagesKey {
    pub marks: Vec<PublishedPageMark>,
    pub has_more: bool,
    pub retired_page_ids: Vec<String>,
}

impl PublishedPagesKey {
    pub fn of(state: &ChatState) -> Self {
        let marks = published_page_marks(state);
        if marks.is_empty() {
            return Self::default();
        }
        Self {
            marks,
            has_more: state.messages.has_more,
            retired_page_ids: state.session.retired_page_ids.clone(),
        }
    }
}

/// The active unpasted direct worker-published Live pages for this chat, deduplicated by id
/// and by `source` (newest publish wins per file), ordered oldest first.
pub fn published_page_marks(state: &ChatState) -> Vec<PublishedPageMark> {
    let view = state.session.resource_index.view();
    let records = view.records();
    if records.is_empty() {
        return Vec::new();
    }
    let retired: HashSet<String> = state
        .session
        .retired_page_ids
        .iter()
        .map(|id| id.to_ascii_lowercase())
        .collect();
    let mut candidates: Vec<(usize, PublishedPageMark)> = Vec::new();
    let mut seen_ids: HashMap<String, usize> = HashMap::new();
    for (idx, entry) in records.iter().enumerate() {
        if entry.kind != "page"
            || entry.linked_from.as_deref() != Some("published")
            || entry.thread.is_some()
            || !matches!(entry.status.as_str(), "waiting" | "answered")
        {
            continue;
        }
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
        let awaits_seen = entry.awaits_seen || entry.tags.is_empty();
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
            thread_title: from_thread.title.trim().to_string(),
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

/// `transcript` with synthetic ` ```visual ` card rows for `key.marks`, placed in timestamp order.
/// Skips any page already pasted in an assistant row of `transcript`, and leaves cards older than
/// the loaded window out while `key.has_more` is true (they still wait in Pings via
/// `resource_index::add_linked_pages`).
pub fn with_published_page_rows(transcript: Vec<ChatRow>, key: &PublishedPagesKey) -> Vec<ChatRow> {
    if key.marks.is_empty() || transcript.is_empty() {
        return transcript;
    }
    let retired: HashSet<String> = key
        .retired_page_ids
        .iter()
        .map(|id| id.to_ascii_lowercase())
        .collect();
    let mut already_shown: HashSet<String> = HashSet::new();
    let mut latest_retired_source_at: HashMap<String, i64> = HashMap::new();
    for row in &transcript {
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
            already_shown.insert(lower_id.clone());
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
    let mut pending: Vec<(i64, &PublishedPageMark)> = key
        .marks
        .iter()
        .filter(|mark| !already_shown.contains(&mark.id.to_ascii_lowercase()))
        .filter_map(|mark| {
            // Never place an active replacement before a late-pasted retired copy from the same
            // file, otherwise `settle_askers` would treat the retired card as replacing it.
            let min_after_retired = mark
                .source
                .as_deref()
                .and_then(|src| latest_retired_source_at.get(src))
                .map_or(i64::MIN, |ts| ts.saturating_add(1));
            let effective_at = mark.at_ms.max(min_after_retired);
            if key.has_more && first_at.is_some_and(|first| effective_at < first) {
                return None;
            }
            Some((effective_at, mark))
        })
        .collect();
    if pending.is_empty() {
        return transcript;
    }
    pending.sort_by(|(a_at, a), (b_at, b)| a_at.cmp(b_at).then_with(|| a.id.cmp(&b.id)));
    let mut next = pending.into_iter().peekable();
    let mut out = Vec::with_capacity(transcript.len() + 1);
    for row in transcript {
        if let Some(time) = row.timestamp {
            while let Some((at, mark)) = next.next_if(|(at, _)| *at < time) {
                out.push(published_page_row(mark, at));
            }
        }
        out.push(row);
    }
    for (at, mark) in next {
        out.push(published_page_row(mark, at));
    }
    out
}

fn published_page_row(mark: &PublishedPageMark, effective_at: i64) -> ChatRow {
    let mut page = serde_json::Map::new();
    page.insert("title".to_string(), json!(mark.title));
    page.insert("url".to_string(), json!(mark.url));
    page.insert("open".to_string(), json!("popup"));
    if let Some(source) = &mark.source {
        page.insert("source".to_string(), json!(source));
    }
    if mark.awaits_seen || mark.tags.is_empty() {
        // Keep `questions` absent so `open_questions.rs` keeps `seen_only = true` (Statuses, not Pings).
        page.insert("awaitsSeen".to_string(), json!(true));
    } else {
        page.insert("questions".to_string(), json!(mark.tags));
    }
    let payload = serde_json::to_string(&json!({ "page": page })).unwrap_or_default();
    let header = if mark.thread_title.is_empty() {
        String::new()
    } else {
        format!("From **{}**:\n\n", mark.thread_title.replace('*', ""))
    };
    let text = format!("{header}```visual\n{payload}\n```");
    Arc::new(ChatMessage {
        id: format!("{PUBLISHED_PAGE_ID_PREFIX}{}", mark.id),
        role: ChatRole::Assistant,
        blocks: vec![ChatBlock::Text { text }],
        async_questions: None,
        timestamp: (effective_at > 0).then_some(effective_at),
        source: ChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        queued: false,
        deferred_work: None,
        startup_delivery: None,
        api_error: None,
        mention_paths: None,
        custom_message: None,
        message_number: None,
        message_ref: None,
        held_notes: None,
        compaction: None,
    })
}
