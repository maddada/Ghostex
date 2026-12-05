//! A message Ghostex's PR watch sent the agent, drawn as one quiet line instead of a user bubble.
//!
//! CDXC:SessionLinks 2026-12-03 DECISION:
//! User picked "A. One line in the chat" for what the chat shows when a watched PR wakes the agent (Q5913): the message gxserver typed (`PULL_REQUEST_WATCH_PREFIX` in server/src/server/session_links_watch.rs) is a neutral status row with an eye, "PR watch · #1004 · checks are failing", which opens to the whole message on a click.
//! SEE-ALSO: apps/desktop/src/app/native_chat/status_rows.rs, apps/mobile/app/src/chat/native/transcript/SystemRows.tsx.

use serde_json::{json, Value};

use crate::transcript::jsstr::js_trim;

/// The first words of every PR watch message; the same as gxserver's `PULL_REQUEST_WATCH_PREFIX`.
pub const PR_WATCH_PREFIX: &str = "Ghostex PR watch:";

/// The row's one line for a PR watch message, or `None` for any other text.
pub fn pr_watch_label(text: &str) -> Option<String> {
    let text = js_trim(text);
    let header = text.strip_prefix(PR_WATCH_PREFIX)?;
    let header = js_trim(header.lines().next().unwrap_or_default());
    let pull_request = header.split_whitespace().next().unwrap_or("PR");
    let changed = text
        .lines()
        .find_map(|line| js_trim(line).strip_prefix("What changed:"))
        .map(|changed| js_trim(changed).trim_end_matches('.').to_string())
        .filter(|changed| !changed.is_empty());
    Some(match changed {
        Some(changed) => format!("PR watch \u{b7} {pull_request} \u{b7} {changed}"),
        None => format!("PR watch \u{b7} {pull_request}"),
    })
}

/// The row: the line, and the whole message when it is opened.
pub fn pr_watch_note(label: &str, text: &str) -> Value {
    json!({
        "kind": "status",
        "subject": "prWatch",
        "label": label,
        "text": js_trim(text),
        "tone": "neutral",
        "expandable": true,
    })
}
