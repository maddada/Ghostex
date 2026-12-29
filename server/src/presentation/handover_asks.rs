//! Finished-turn reply inspection cached per attention event:
//! - whether a finished turn's handover waits on the user (`attention.handoverNeedsYou`), and
//! - a short plain-text excerpt of the agent's final reply (`attention.replyPreview`, GitHub #1609).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

/// Attention events remembered; one entry per finished turn, so a few hundred cover every session
/// in attention at once.
const MAX_CACHED_EVENTS: usize = 1_024;

/// How long a miss (no reply written yet) waits before the transcript is read again.
#[cfg(not(test))]
const MISS_RETRY: Duration = Duration::from_secs(3);
#[cfg(test)]
const MISS_RETRY: Duration = Duration::ZERO;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct RememberedReply {
    handover_needs_you: bool,
    reply_preview: Option<String>,
}

#[derive(Default)]
struct HandoverAsks {
    answers: HashMap<String, RememberedReply>,
    order: VecDeque<String>,
    /// When each key last missed, so a session waiting in attention doesn't read its transcript on
    /// every projection.
    misses: HashMap<String, Instant>,
}

fn cache() -> &'static Mutex<HandoverAsks> {
    static CACHE: OnceLock<Mutex<HandoverAsks>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

static HANDOVER_ASKS_GEN: AtomicU64 = AtomicU64::new(1);

pub(crate) fn generation() -> u64 {
    HANDOVER_ASKS_GEN.load(Ordering::Acquire)
}

pub(crate) fn is_cached(session_id: &str, event_id: &str) -> bool {
    let key = cache_key(session_id, event_id);
    cache()
        .lock()
        .ok()
        .is_some_and(|cache| cache.answers.contains_key(&key))
}

fn cache_key(session_id: &str, event_id: &str) -> String {
    format!("{session_id}\u{1f}{event_id}")
}

fn read_session_reply(session: &Value) -> Option<String> {
    crate::claude_cloud::notification_text(session)
        .or_else(|| crate::notification_feed::body::answer_before_ack(session))
        .or_else(|| crate::notification_feed::body::newest_reply_markdown(session))
}

/// Seeds the per-event cache from a hook payload's `lastAssistantMessage` so the presentation
/// delta built immediately after the hook does not race with transcript disk flush.
pub(crate) fn remember_hook_reply(session_id: &str, event_id: &str, message: &str) {
    let trimmed = message.trim();
    if session_id.trim().is_empty() || event_id.trim().is_empty() || trimmed.is_empty() {
        return;
    }
    let key = cache_key(session_id, event_id);
    let entry = RememberedReply {
        handover_needs_you: ghostex_gx_chat_core::transcript::marked_sections::waits_on_reader(
            trimmed,
        ),
        reply_preview: super::reply_preview::format_reply_preview(trimmed),
    };
    insert_cached(&key, entry);
}

/// Whether the finished turn behind attention event `event_id` of `session` ended with a 🛑
/// Blocked or ❓ Needs you section (gx-chat-core `waits_on_reader`), or is Chief of Staff's reply
/// carrying the daily brief or a heads-up (server/src/gbots/day_watch/deliver.rs).
///
/// CDXC:Notifications 2026-11-06 WHY:
/// The answer comes from the agent's last message, which lives in its transcript. Every snapshot
/// and delta projects the attention again, so the transcript tail is read once per attention
/// event, the way the Notifications row's body already is, and the answer kept by event id. A miss
/// (no transcript, or the reply not written yet) is not kept, so a later projection reads again,
/// at most every `MISS_RETRY`. The reply counts only while it is the transcript's newest text
/// (`newest_reply_markdown`): read before the turn's reply is written, the newest assistant text
/// is the previous turn's, and keeping its answer would leave a Blocked handover silent (review of
/// PR #457, 2026-11-07).
pub(crate) fn handover_needs_you(session: &Value, event_id: &str) -> bool {
    let session_id = session
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    remembered_entry(&cache_key(session_id, event_id), || {
        read_session_reply(session)
    })
    .is_some_and(|entry| entry.handover_needs_you)
        || crate::gbots::day_brief_turn_alerts(session, event_id)
}

/// Plain-text excerpt of the agent's final reply for the finished turn behind `event_id`
/// (`attention.replyPreview`, GitHub #1609). Shares the per-event cache with [`handover_needs_you`]
/// so the transcript tail is still read at most once per attention event.
pub(crate) fn reply_preview(session: &Value, event_id: &str) -> Option<String> {
    let session_id = session
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    remembered_entry(&cache_key(session_id, event_id), || {
        read_session_reply(session)
    })
    .and_then(|entry| entry.reply_preview)
}

fn insert_cached(key: &str, entry: RememberedReply) {
    if let Ok(mut cache) = cache().lock() {
        cache.misses.remove(key);
        let prev = cache.answers.insert(key.to_string(), entry.clone());
        if prev.is_none() {
            cache.order.push_back(key.to_string());
        }
        while cache.order.len() > MAX_CACHED_EVENTS {
            if let Some(stale) = cache.order.pop_front() {
                cache.answers.remove(&stale);
            }
        }
        if prev.as_ref() != Some(&entry) {
            HANDOVER_ASKS_GEN.fetch_add(1, Ordering::AcqRel);
        }
    }
}

/// The entry kept for `key`, else `read`'s entry, kept when it found a message.
fn remembered_entry(key: &str, read: impl FnOnce() -> Option<String>) -> Option<RememberedReply> {
    if let Ok(cache) = cache().lock() {
        if let Some(answer) = cache.answers.get(key) {
            return Some(answer.clone());
        }
        if cache
            .misses
            .get(key)
            .is_some_and(|missed| missed.elapsed() < MISS_RETRY)
        {
            return None;
        }
    }
    let Some(message) = read() else {
        if let Ok(mut cache) = cache().lock() {
            if cache.misses.len() >= MAX_CACHED_EVENTS {
                cache.misses.clear();
            }
            cache.misses.insert(key.to_string(), Instant::now());
        }
        return None;
    };
    let entry = RememberedReply {
        handover_needs_you: ghostex_gx_chat_core::transcript::marked_sections::waits_on_reader(
            &message,
        ),
        reply_preview: super::reply_preview::format_reply_preview(&message),
    };
    insert_cached(key, entry.clone());
    Some(entry)
}

#[cfg(test)]
fn remembered(key: &str, read: impl FnOnce() -> Option<String>) -> bool {
    remembered_entry(key, read).is_some_and(|entry| entry.handover_needs_you)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use serde_json::json;

    use super::remembered;

    #[test]
    fn a_finished_attention_publishes_a_handover_that_needs_you() {
        let session = |session_id: &str, source: &str| {
            json!({
                "sessionId": session_id,
                "runtimeSettings": { "agentActivity": {
                    "activity": "attention",
                    "attentionSource": source,
                    "attentionEventId": "attn_handover",
                    "lastChangedAt": "2026-11-06T01:00:00.000Z",
                } },
            })
        };
        let at = "2026-11-06T01:00:05.000Z";
        let asks = session("handover-asks", "turnComplete");
        remembered("handover-asks\u{1f}attn_handover", || {
            Some(
                "✅ **Done:**\n- Merged.\n\n🛑 **Blocked:**\n- The deploy needs your OK."
                    .to_string(),
            )
        });
        let attention = crate::presentation::attention_state(&asks, at);
        assert_eq!(attention["kind"], json!("finished"));
        assert_eq!(attention["handoverNeedsYou"], json!(true));
        assert_eq!(
            attention["replyPreview"],
            json!("✅ Done:\n- Merged.\n🛑 Blocked:\n- The deploy needs your OK.")
        );
        // Nothing marked (and no transcript here): the field is left out, while replyPreview stays.
        let quiet = session("handover-quiet", "turnComplete");
        remembered("handover-quiet\u{1f}attn_handover", || {
            Some("✅ **Done:**\n- Merged.".to_string())
        });
        let attention = crate::presentation::attention_state(&quiet, at);
        assert_eq!(attention["kind"], json!("finished"));
        assert!(attention.get("handoverNeedsYou").is_none());
        assert_eq!(attention["replyPreview"], json!("✅ Done:\n- Merged."));
        // An attention that already waits on the user never reads the handover or reply preview.
        let bell = session("handover-asks", "bell");
        let waiting = crate::presentation::attention_state(&bell, at);
        assert_eq!(waiting["kind"], json!("needsInput"));
        assert!(waiting.get("handoverNeedsYou").is_none());
        assert!(waiting.get("replyPreview").is_none());
    }

    #[test]
    fn a_handover_is_read_once_per_event_and_a_miss_reads_again() {
        let reads = Cell::new(0);
        let read = |message: Option<&str>| {
            reads.set(reads.get() + 1);
            message.map(str::to_string)
        };
        let key = "handover-test-session\u{1f}event-1";
        // No message yet: not kept.
        assert!(!remembered(key, || read(None)));
        assert!(remembered(key, || read(Some(
            "✅ **Done:**\n- Built it.\n\n❓ **Needs you:**\n- Approve the merge."
        ))));
        assert!(remembered(key, || read(Some(
            "A later read is never made."
        ))));
        assert_eq!(reads.get(), 2);
        let other = "handover-test-session\u{1f}event-2";
        assert!(!remembered(other, || read(Some(
            "✅ **Done:**\n- Reported to the coordinator."
        ))));
        assert!(!remembered(other, || read(Some(
            "🛑 **Blocked:** never read"
        ))));
        assert_eq!(reads.get(), 3);
    }

    #[test]
    fn hook_reply_populates_reply_preview_without_transcript_read() {
        super::remember_hook_reply(
            "hook-preview-session",
            "attn_hook_1",
            "Updated **`GpuiSettingsNotifications.m`** to show the reply excerpt.",
        );
        let session = json!({
            "sessionId": "hook-preview-session",
            "runtimeSettings": { "agentActivity": {
                "activity": "attention",
                "attentionSource": "turnComplete",
                "attentionEventId": "attn_hook_1",
                "lastChangedAt": "2026-12-13T12:00:00.000Z",
            } },
        });
        let attention = crate::presentation::attention_state(&session, "2026-12-13T12:00:05.000Z");
        assert_eq!(
            attention["replyPreview"],
            json!("Updated GpuiSettingsNotifications.m to show the reply excerpt.")
        );
    }
}
