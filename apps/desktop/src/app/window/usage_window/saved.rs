//! Each computer's last counted Usage answer, per period, in this app's client storage
//! (`usageLastAnswer` in packages/client-storage/catalog.ts), so Usage can show it while that
//! computer is read again, the next time Usage opens or the app starts.
//!
//! CDXC:AgentProviders 2026-12-05 WHY:
//! gxserver keeps a computer's records only in memory and adds them up when asked, so nothing
//! remembered the last figures across a restart. They are kept here, on the asking side, rather
//! than in a gxserver table: the phone keeps its own copy the same way (src/usage/savedAnswers.ts),
//! and an older computer needs no change for it to work.

use serde_json::{Value, json};

use super::data::Saved;
use crate::app::gx_store::{RecordRead, RecordStore, read_record_raw, write_record};

/// The catalog row: a `cache` store (rows give way to newer ones and age out after 30 days), one
/// row per computer and period.
const STORE: RecordStore = RecordStore {
    id: "usageLastAnswer",
    version: 1,
    max_entry_bytes: 2 * 1024 * 1024,
    max_bytes: 16 * 1024 * 1024,
    max_entries: 64,
    max_age_ms: Some(30 * 24 * 60 * 60 * 1_000),
};

fn key(computer: &str, days: i64) -> String {
    format!("ghostex.usage.lastAnswer.{days}.{computer}")
}

pub(super) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Whether a saved answer is still young enough to show: the store's own 30 days, checked again
/// for an answer this run already holds.
pub(super) fn fresh(saved: &Saved) -> bool {
    STORE
        .max_age_ms
        .is_none_or(|max| now_ms() - saved.at_ms <= max)
}

/// The computer's saved answer for `days`, if there is one. It reads the app's storage file, so
/// it runs on a background thread.
pub(super) fn read(computer: &str, days: i64) -> Option<Saved> {
    let RecordRead::Payload(raw) = read_record_raw(STORE, &key(computer, days), now_ms()).ok()?
    else {
        return None;
    };
    let row: Value = serde_json::from_str(&raw).ok()?;
    let at_ms = row["at"].as_i64()?;
    let answer = row
        .get("answer")
        .filter(|answer| answer["totals"].is_object())?;
    Some(Saved {
        answer: answer.clone(),
        at_ms,
    })
}

/// Saves the computer's answer for `days`; a write that does not fit is dropped (it is a cache).
pub(super) fn write(computer: &str, days: i64, saved: &Saved) {
    let raw = json!({ "at": saved.at_ms, "answer": saved.answer }).to_string();
    let _ = write_record(STORE, &key(computer, days), &raw, now_ms());
}
