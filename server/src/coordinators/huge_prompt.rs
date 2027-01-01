//! A request that is too big for one worker: the hint a coordinator gets with the user's message,
//! and once more on the receipt of a worker that was handed the whole of it.
//!
//! CDXC:Coordinators 2026-12-30 DECISION:
//! A coordinator that gets a huge request splits it between workers instead of handing it whole to one, which got stuck on it. The user picked on the options page: Ghostex adds a hidden hint and the coordinator's rules say what to do with it (chapter `wide`), split at once when the parts are clear and send a read-only scout first when they are not, start without asking, and have both the worker and Ghostex speak up when one worker still gets too much (long_task.rs). There is no set number of workers. What is organised is who runs the heavy parts (full builds, test suites), so the computer is not overloaded: one branch combines all the work and is tested once.
//! The hint goes by shape only (list items, headings, paragraphs), so it can be wrong, as for a long pasted log: it is worded as a guess and the coordinator decides. A few words for a huge job have no shape; the rules cover those.

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::records::SessionKey;

/// A hint older than this says nothing about the worker being started now.
const FRESH_MS: i64 = 30 * 60_000;

fn metadata_key(key: &SessionKey) -> String {
    format!("coordinatorHugePrompt:{}:{}", key.0, key.1)
}

/// The words of a list item at the left edge, `None` for any other line.
fn list_item(line: &str) -> Option<&str> {
    if line.starts_with("  ") || line.starts_with('\t') {
        return None;
    }
    let line = line.trim();
    for bullet in ["- ", "* ", "• "] {
        if let Some(rest) = line.strip_prefix(bullet) {
            return Some(rest);
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 2 {
        return None;
    }
    line[digits..]
        .strip_prefix(". ")
        .or_else(|| line[digits..].strip_prefix(") "))
}

/// About how many parts `text` has when it looks like more than one worker's job.
pub fn huge_prompt_parts(text: &str) -> Option<usize> {
    let prose = super::drift::without_code(text);
    let chars = prose.chars().count();
    let items = prose
        .lines()
        .filter_map(list_item)
        .filter(|words| words.split_whitespace().count() >= 3)
        .count();
    let headings = prose
        .lines()
        .filter(|line| line.starts_with('#') && line.trim_start_matches('#').starts_with(' '))
        .count();
    let paragraphs = prose
        .split("\n\n")
        .filter(|block| {
            let lines = block.lines().filter(|line| !line.trim().is_empty()).count();
            lines <= 3 && block.split_whitespace().count() >= 15
        })
        .count();
    let parts = items.max(headings);
    ((parts >= 6 && chars >= 600)
        || (parts >= 3 && chars >= 2_500)
        || (paragraphs >= 6 && chars >= 2_500))
        .then_some(parts.max(paragraphs))
}

/// The hint that goes with the user's message `text`, and the parts it counted; `None` for
/// anything the user did not write as a request.
pub fn huge_prompt_hint(text: &str) -> Option<(usize, String)> {
    if text.trim_start().starts_with("<ghostex-page")
        || super::is_internal_coordinator_wake_text(text)
    {
        return None;
    }
    let parts = huge_prompt_parts(text)?;
    Some((
        parts,
        format!(
            "This request looks like a huge job (about {parts} parts). Don't hand all of it to one worker: read `ghostex coordinator guide wide` first, then split it, or send a read-only scout when the parts aren't clear. Ghostex goes by its length and lists only, so ignore this when it is one small job with a lot of text."
        ),
    ))
}

/// Keeps that the hint reached the coordinator, for the receipt of the worker it starts next.
pub fn record_huge_prompt_hint(db: &Connection, key: &SessionKey, parts: usize) {
    let now = chrono::Utc::now().timestamp_millis();
    let _ = super::write_metadata(db, &metadata_key(key), &json!({"at": now, "parts": parts}));
}

/// What the receipt of a worker just started says when the user's huge request may have gone to it
/// whole. Said once per request. `linked` is the start's answer so far (its `itemRef`), `params`
/// its request. A read-only worker is the scout, so the hint waits for the next one.
pub(super) fn start_split_hint(
    db: &Connection,
    key: &SessionKey,
    linked: &Value,
    params: &Map<String, Value>,
) -> Option<String> {
    if params.get("readOnly").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let stored = super::read_metadata(db, &metadata_key(key)).ok()?;
    let told_at = stored["at"].as_i64()?;
    let parts = stored["parts"].as_u64()?;
    let _ = db.execute("DELETE FROM metadata WHERE key = ?1", [metadata_key(key)]);
    let under_parent = linked["itemRef"].as_str().is_some_and(|item_ref| {
        super::work::list_work_items(db, key).is_ok_and(|items| {
            items
                .iter()
                .any(|item| item.reference() == item_ref && item.parent_number.is_some())
        })
    });
    if under_parent || chrono::Utc::now().timestamp_millis() - told_at > FRESH_MS {
        return None;
    }
    Some(format!(
        "The user's request looked like a huge job (about {parts} parts) and this worker is not under a parent item. If it got the whole job, tell it which part it keeps and start workers for the rest under one parent item (guide chapter `wide`). If it has only one part, or the job really is small, carry on."
    ))
}
