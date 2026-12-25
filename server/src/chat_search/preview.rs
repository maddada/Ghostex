//! `/api/readChatPreview`: a few messages of a chat for the search's preview, read from the index
//! instead of the transcript, so stepping through results stays instant and starts no agent.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use ghostex_gx_core::text_search::{folded_terms, highlights, Folded, Scorer};

/// Messages shown before and after the one that matched, and at the end of a chat found by name.
const AROUND: usize = 6;
const LAST: usize = 14;
/// A longer message is cut: around the match in the one that matched, else at its start.
const MESSAGE_MAX_BYTES: usize = 6_000;
const MATCH_LEAD_BYTES: usize = 600;

/// `{ projectId, sessionId, messageId?, query? }` to `{ messages: [{ id, role, atMs, text,
/// highlights, found? }], earlier, later }`: around `messageId`, or the chat's last messages
/// without one. `earlier` and `later` say whether the chat goes on that way.
pub(super) fn read(
    index: &Connection,
    params: &Map<String, Value>,
) -> rusqlite::Result<Option<Value>> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId")) else {
        return Ok(None);
    };
    let Some(transcript_id) = index
        .prepare_cached(
            "SELECT transcriptId FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
        )?
        .query_row([project_id, session_id], |row| row.get::<_, Option<i64>>(0))
        .optional()?
        .flatten()
    else {
        return Ok(None);
    };
    // The rows of one chat, in order; `messages_transcript` holds them without the texts.
    let mut rows: Vec<i64> = index
        .prepare_cached("SELECT rowid FROM messages WHERE transcriptId = ?1")?
        .query_map([transcript_id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    rows.sort_unstable();
    let found = match text("messageId") {
        Some(message_id) => index
            .prepare_cached(
                "SELECT rowid FROM messages WHERE transcriptId = ?1 AND messageId = ?2",
            )?
            .query_row(params![transcript_id, message_id], |row| {
                row.get::<_, i64>(0)
            })
            .optional()?,
        None => None,
    };
    let (from, to) = match found.and_then(|rowid| rows.binary_search(&rowid).ok()) {
        Some(at) => (at.saturating_sub(AROUND), (at + AROUND + 1).min(rows.len())),
        None => (rows.len().saturating_sub(LAST), rows.len()),
    };
    let terms = folded_terms(text("query").unwrap_or_default());
    let scorer = Scorer::new(&terms);
    let mut read = index
        .prepare_cached("SELECT messageId, role, atMs, text FROM messages WHERE rowid = ?1")?;
    let mut messages = Vec::with_capacity(to - from);
    for &rowid in &rows[from..to] {
        let is_found = found == Some(rowid);
        messages.push(read.query_row([rowid], |row| {
            let text = row.get_ref(3)?.as_str().unwrap_or_default();
            let shown = shown_text(text, &scorer, is_found && !terms.is_empty());
            let mut message = json!({
                "id": row.get::<_, String>(0)?,
                "role": if row.get::<_, i64>(1)? == 0 { "user" } else { "assistant" },
                "atMs": Some(row.get::<_, i64>(2)?).filter(|at| *at > 0),
                "highlights": highlights(&shown, &terms),
                "text": shown,
            });
            if is_found {
                message["found"] = json!(true);
            }
            Ok(message)
        })?);
    }
    Ok(Some(json!({
        "messages": messages,
        "earlier": from > 0,
        "later": to < rows.len(),
    })))
}

fn shown_text(text: &str, scorer: &Scorer<'_>, found: bool) -> String {
    if text.len() <= MESSAGE_MAX_BYTES {
        return text.to_string();
    }
    let at = if found {
        let folded = Folded::new(text);
        scorer
            .score(&folded.text)
            .map_or(0, |(_, at)| folded.origin(at))
    } else {
        0
    };
    let mut start = at.saturating_sub(MATCH_LEAD_BYTES);
    if start > 0 {
        while !text.is_char_boundary(start) {
            start -= 1;
        }
        // From a line of its own, so Markdown reads as it was written.
        start = text[start..at]
            .find('\n')
            .map_or(start, |line| start + line + 1);
    }
    let mut end = (start + MESSAGE_MAX_BYTES).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}{}{}",
        if start > 0 { "…\n" } else { "" },
        &text[start..end],
        if end < text.len() { "…" } else { "" }
    )
}
