//! A coordinator's work item cards in its chat: under each reply, one card for each item the
//! coordinator changed in that turn (`ghostex coordinator item …`), and one for each thing it asked
//! of the user. gxserver keeps the items (server/src/coordinators/work.rs) and sends them inside
//! `coordinatorThreads` (`work`), each with its recent history; this ties every change to the turn
//! it happened in, by time, and words each card once for every renderer.
//!
//! CDXC:Coordinators 2026-11-10 DECISION:
//! User, on the work items design page (Q2092 "B. Work items, with live cards under the reply"):
//! the reply is a few sentences of news, and under it a card per item that changed in that turn:
//! its status, where it stands, who has the ball, what it waits on and how long ago; an ask is a
//! card of its own with its answer buttons (or Mark done). Unchanged items get no card. Q2095
//! "fold": when the same item changes again in a later turn, its earlier card folds to one quiet
//! line saying what that turn did; only the newest card shows the item as it is now, and nothing
//! jumps back to an earlier message. Q2094 "hidden": chores never make a card. An ask's card stays
//! open until it is answered, done or withdrawn, then folds to one line too. Open asks count in
//! the chat's ? pill, which steps to their cards like any question.
//! SEE-ALSO: apps/desktop/src/app/native_chat/work_cards.rs (desktop and web),
//! apps/mobile/app/src/chat/native/cards/WorkCards.tsx (the phone).

use std::collections::BTreeMap;

use ghostex_gx_protocol::ChatRole;
use serde_json::{json, Value};

use crate::state::{ChatContext, ChatState};

/// The changes that are the coordinator's own and so make a card in its turn. The user's answer
/// on a card (`answer`) and the move from the board (`moved`) do not.
/// A turn that changed more items than this shows one card for them all.
const TURN_CARDS_MAX: usize = 3;

const TURN_KINDS: [&str; 12] = [
    "add", "now", "step", "ask", "wait", "done", "drop", "restore", "status", "edit", "thread",
    "settle",
];

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

pub(crate) fn at_ms(at: &str) -> Option<i64> {
    crate::jstime::parse_iso_millis_utc(at).map(|at| at as i64)
}

/// One turn of the chat: from a message of the user's (or a thread's report) to the next.
#[derive(Clone, Debug)]
pub struct Turn {
    start_ms: i64,
    /// The message starting it.
    id: String,
    /// The last reply of the agent's in it that has words, which its cards sit under.
    anchor: Option<String>,
}

/// The chat's turns, read once for everything a document builds from them: the cards, the dock
/// and every row of the Work panel.
///
/// CDXC:SessionChat 2026-11-11 DECISION:
/// User: "sending messages is the most important part of this app and it's broken", after messages
/// sent from his coordinator's chat reached the agent 7 to 18 seconds late. Every chat runs on one
/// engine thread, which a sample of his app showed busy 40% of the time, more than half of it
/// here: the Work panel was built again on nearly every event (its kept copy ran out with every
/// minute of every one of 231 items, about three times a second), and each of its rows walked the
/// whole chat for its Show in chat, copying every reply's text to ask whether it had words. One
/// walk now serves a whole document, it copies nothing (`prose::has_prose`), and the kept panel
/// stands until a label on it really changes (`coordinator_board.rs` `ages_change_at`).
/// `tests/coordinator_chat_event_cost.rs` pins both.
pub fn turns(state: &ChatState) -> Vec<Turn> {
    let mut turns: Vec<Turn> = Vec::new();
    for message in &state.messages.composed {
        if message.role == ChatRole::User {
            let start_ms = message
                .timestamp
                .or_else(|| turns.last().map(|turn| turn.start_ms))
                .unwrap_or(i64::MIN);
            turns.push(Turn {
                start_ms,
                id: message.id.clone(),
                anchor: None,
            });
        } else if message.role == ChatRole::Assistant {
            let Some(turn) = turns.last_mut() else {
                continue;
            };
            if crate::transcript::prose::has_prose(&message.blocks) {
                turn.anchor = Some(message.id.clone());
            }
        }
    }
    turns
}

/// What of `turns` a kept Show in chat depends on: how many there are, the first (older turns
/// loaded above it), and the newest with the reply its cards sit under. A turn before the newest
/// keeps its reply, so these four say whether any row's place in the chat moved.
pub fn turns_mark(turns: &[Turn]) -> (usize, String, String, Option<String>) {
    let id = |turn: Option<&Turn>| turn.map(|turn| turn.id.clone()).unwrap_or_default();
    (
        turns.len(),
        id(turns.first()),
        id(turns.last()),
        turns.last().and_then(|turn| turn.anchor.clone()),
    )
}

/// [`turns`] for a chat with work items, and none for any other: only their cards read them.
pub fn turns_for_work(state: &ChatState) -> Vec<Turn> {
    let has_work = crate::extras::work_source::work_of(state).is_some();
    if has_work {
        turns(state)
    } else {
        Vec::new()
    }
}

/// Cached [`turns_for_work`] output, reused while `state.messages.composed` has not moved.
#[derive(Clone, Debug)]
pub struct KeptTurns {
    compose_generation: u64,
    composed_len: usize,
    first_id: Option<String>,
    last_id: Option<String>,
    last_blocks: Option<usize>,
    last_timestamp: Option<i64>,
    last_has_prose: bool,
    turns: std::sync::Arc<Vec<Turn>>,
}

/// [`turns_for_work`], reusing `kept` while `state.messages.composed` holds.
pub fn turns_for_work_kept(
    state: &ChatState,
    kept: &mut Option<KeptTurns>,
) -> Option<std::sync::Arc<Vec<Turn>>> {
    if crate::extras::work_source::work_of(state).is_none() {
        *kept = None;
        return None;
    }
    let composed = &state.messages.composed;
    let compose_generation = state.messages.compose_generation;
    let composed_len = composed.len();
    let first_id = composed.first().map(|message| message.id.as_str());
    let last = composed.last();
    let last_id = last.map(|message| message.id.as_str());
    let last_blocks = last.map(|message| message.blocks.len());
    let last_timestamp = last.and_then(|message| message.timestamp);
    let last_has_prose = last.is_some_and(|message| {
        message.role == ChatRole::Assistant && crate::transcript::prose::has_prose(&message.blocks)
    });
    if let Some(entry) = kept.as_ref() {
        if entry.compose_generation == compose_generation
            && entry.composed_len == composed_len
            && entry.first_id.as_deref() == first_id
            && entry.last_id.as_deref() == last_id
            && entry.last_blocks == last_blocks
            && entry.last_timestamp == last_timestamp
            && entry.last_has_prose == last_has_prose
        {
            return Some(std::sync::Arc::clone(&entry.turns));
        }
    }
    let built = std::sync::Arc::new(turns(state));
    *kept = Some(KeptTurns {
        compose_generation,
        composed_len,
        first_id: first_id.map(str::to_string),
        last_id: last_id.map(str::to_string),
        last_blocks,
        last_timestamp,
        last_has_prose,
        turns: std::sync::Arc::clone(&built),
    });
    Some(built)
}

/// The turn a change at `at` happened in: the last one that started at or before it.
fn turn_of(turns: &[Turn], at: i64) -> Option<usize> {
    let after = turns.partition_point(|turn| turn.start_ms <= at);
    after.checked_sub(1)
}

/// The status as the cards word it, and its tone (the renderers' icon and colour).
pub fn status_label(status: &str) -> &'static str {
    match status {
        "needs" => crate::extras::work_panel::ASKS_GROUP_NAME,
        "blocked" => "Blocked",
        // In progress, never Moving (`work_panel.rs` `WORK_GROUPS` holds the user's words).
        "moving" => "In progress",
        "idle" => "Not being worked on",
        "waiting" => "Waiting",
        "later" => "Later",
        "finished" => "Finished",
        "dropped" => "Dropped",
        _ => "",
    }
}

/// Canonical plain-words label for a known wait event, handling both short event keys (`rebuild`,
/// `release`, `ota`) and older gxserver phrasing (`"the next rebuild of Ghostex on this computer"`).
fn wait_event_label(word: &str) -> Option<&'static str> {
    match word.trim().to_ascii_lowercase().as_str() {
        "release" | "next-release" | "the next release" => Some("release"),
        "ota" | "phone-update" | "next-ota" | "the next phone update" => Some("phone update"),
        "rebuild"
        | "app-rebuild"
        | "next-rebuild"
        | "the next rebuild of ghostex on this computer" => Some("rebuild"),
        _ => None,
    }
}

/// Whether `word` is a bare question tag (`Q12`, `q12`).
fn is_question_tag(word: &str) -> bool {
    let word = word.trim();
    let Some(digits) = word.strip_prefix(['Q', 'q']) else {
        return false;
    };
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

/// Whether `word` is a bare work-item reference (`W12`, `w12`, `B12`, `b12`).
fn is_bare_item_ref(word: &str) -> bool {
    let word = word.trim();
    let Some(digits) = word.strip_prefix(['W', 'w', 'B', 'b']) else {
        return false;
    };
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

/// Strips a redundant leading "waiting on "/"waits on "/"waiting for "/"waits for " from free text.
fn strip_wait_prefix(word: &str) -> &str {
    let trimmed = word.trim();
    let lower = trimmed.to_ascii_lowercase();
    for prefix in ["waiting on ", "waits on ", "waiting for ", "waits for "] {
        if lower.starts_with(prefix) {
            let rest = trimmed[prefix.len()..].trim();
            if !rest.is_empty() {
                return rest;
            }
        }
    }
    trimmed
}

/// Resolves a bare work-item reference (`W12`, `B12`) to that item's title in `all_items`.
fn resolve_item_title<'a>(reference: &str, all_items: &[&'a Value]) -> Option<&'a str> {
    let digits = reference.trim().strip_prefix(['W', 'w', 'B', 'b'])?;
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let canonical = format!("W{digits}");
    all_items.iter().find_map(|other| {
        text(other, "ref")
            .eq_ignore_ascii_case(&canonical)
            .then(|| text(other, "title").trim())
            .filter(|title| !title.is_empty())
    })
}

/// Collapses runs of whitespace into single spaces so one-line summaries and segments agree.
fn clean_inline(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Normalizes a single wait target word or phrase into plain user-facing words, never a bare W-ID
/// or Q-ID.
fn normalize_wait_target(raw: &str, all_items: &[&Value]) -> Option<String> {
    let cleaned = clean_inline(strip_wait_prefix(raw));
    if cleaned.is_empty() {
        return None;
    }
    if let Some(event) = wait_event_label(&cleaned) {
        return Some(event.to_string());
    }
    if is_question_tag(&cleaned)
        || cleaned
            .split_whitespace()
            .next()
            .is_some_and(is_question_tag)
            && cleaned.contains("(asked in the chat)")
    {
        return Some("your answer".to_string());
    }
    if is_bare_item_ref(&cleaned) {
        return Some(
            resolve_item_title(&cleaned, all_items)
                .map(clean_inline)
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| "another item".to_string()),
        );
    }
    Some(cleaned)
}

/// Plain-words target of one serialized wait entry (`item["waits"][i]`), never a bare W-ID or Q-ID.
fn wait_target(wait: &Value, all_items: &[&Value]) -> Option<String> {
    let on = text(wait, "on").trim();
    let kind = text(wait, "kind");
    let event = text(wait, "event").trim();
    let label = text(wait, "label").trim();

    if let Some(name) = wait_event_label(event).or_else(|| wait_event_label(on)) {
        return Some(name.to_string());
    }
    if kind == "ask" || is_question_tag(on) {
        return Some("your answer".to_string());
    }
    if kind == "item" || is_bare_item_ref(on) {
        if !label.is_empty() && !is_bare_item_ref(label) {
            return Some(clean_inline(label));
        }
        return Some(
            resolve_item_title(on, all_items)
                .map(clean_inline)
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| "another item".to_string()),
        );
    }
    normalize_wait_target(if label.is_empty() { on } else { label }, all_items)
}

/// Extracts normalized wait targets from a `"wait"` history event's text (`"Waiting on rebuild"`,
/// older `"Waits on the next rebuild of Ghostex on this computer"`, etc.).
fn wait_targets_from_history(raw: &str, all_items: &[&Value]) -> Vec<String> {
    let stripped = strip_wait_prefix(raw);
    if stripped.is_empty() {
        return Vec::new();
    }
    if let Some(single) = wait_event_label(stripped) {
        return vec![single.to_string()];
    }
    if is_question_tag(stripped) || is_bare_item_ref(stripped) {
        return normalize_wait_target(stripped, all_items)
            .into_iter()
            .collect();
    }
    let parts: Vec<&str> = stripped.split(", ").collect();
    let split = parts.len() > 1
        && parts.iter().any(|part| {
            wait_event_label(part).is_some() || is_question_tag(part) || is_bare_item_ref(part)
        });
    let mut out: Vec<String> = Vec::new();
    let iter: Vec<&str> = if split { parts } else { vec![stripped] };
    for part in iter {
        if let Some(target) = normalize_wait_target(part, all_items) {
            if !out.iter().any(|seen| seen.eq_ignore_ascii_case(&target)) {
                out.push(target);
            }
        }
    }
    out
}

/// Deduplicated wait targets `(target, until)` for `item`, reading structured `item["waits"]`
/// first and optionally falling back to a `"wait"` history event's text.
fn item_wait_targets(
    item: &Value,
    all_items: &[&Value],
    only_open: bool,
    history_text: Option<&str>,
) -> Vec<(String, String)> {
    let waits: Vec<&Value> = item["waits"].as_array().into_iter().flatten().collect();
    let chosen: Vec<&Value> = if only_open {
        waits
            .into_iter()
            .filter(|wait| wait["open"] == true)
            .collect()
    } else {
        let open: Vec<&Value> = waits
            .iter()
            .copied()
            .filter(|wait| wait["open"] == true)
            .collect();
        if !open.is_empty() {
            open
        } else {
            waits
        }
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for wait in chosen {
        let Some(target) = wait_target(wait, all_items) else {
            continue;
        };
        let until = text(wait, "until").trim().to_string();
        if !out
            .iter()
            .any(|(seen, seen_until)| seen.eq_ignore_ascii_case(&target) && *seen_until == until)
        {
            out.push((target, until));
        }
    }
    if out.is_empty() {
        if let Some(raw) = history_text {
            for target in wait_targets_from_history(raw, all_items) {
                out.push((target, String::new()));
            }
        }
    }
    out
}

/// Formats wait targets as `"Waiting on <target>"` / `"waiting on <target>"`, or `""` when empty.
fn format_wait_phrase(
    targets: &[(String, String)],
    capitalized: bool,
    include_until: bool,
) -> String {
    let parts: Vec<String> = targets
        .iter()
        .map(|(target, until)| {
            if include_until && !until.is_empty() {
                format!("{target} (by {until})")
            } else {
                target.clone()
            }
        })
        .collect();
    let lead = if capitalized {
        "Waiting on"
    } else {
        "waiting on"
    };
    match parts.len() {
        0 => String::new(),
        1 => format!("{lead} {}", parts[0]),
        _ => format!(
            "{lead} {} and {}",
            parts[..parts.len() - 1].join(", "),
            parts[parts.len() - 1]
        ),
    }
}

/// Who has the ball, in words: "You", "Coordinator", a thread's title, or what it waits on.
pub fn owner_words(item: &Value) -> String {
    let owner = &item["owner"];
    let label = text(owner, "label");
    match text(owner, "kind") {
        "thread" if !label.is_empty() => format!("Thread \u{b7} {label}"),
        "thread" => "Thread".to_string(),
        "item" | "outside" if !label.is_empty() => match normalize_wait_target(label, &[]) {
            Some(target) => format!("Waiting on {target}"),
            None => "Waiting".to_string(),
        },
        _ => label.to_string(),
    }
}

/// "Waiting on rebuild", "Waiting on phone update", "Waiting on iPhone voice calls and Phone
/// reconnect", from the item's open waits.
pub fn waits_line(item: &Value) -> String {
    waits_line_in(item, &[])
}

/// [`waits_line`], resolving any bare work-item reference against `all_items` so a bare W-ID
/// never leaks.
pub(crate) fn waits_line_in(item: &Value, all_items: &[&Value]) -> String {
    let targets = item_wait_targets(item, all_items, true, None);
    format_wait_phrase(&targets, true, true)
}

/// Capitalizes the first Unicode scalar of `text` without altering the rest.
fn capitalize_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().chain(chars).collect(),
    }
}

/// Strips a redundant leading "Waiting on "/"Waiting for " prefix and capitalizes the target,
/// for rows already sitting under the Work panel's "Waiting" group header (Q4784 A).
pub(crate) fn strip_waiting_prefix_cap(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("waiting") {
        return String::new();
    }
    let stripped = strip_wait_prefix(trimmed);
    if stripped.len() == trimmed.len() {
        trimmed.to_string()
    } else {
        capitalize_first(stripped)
    }
}

/// Wait targets without the "Waiting on " prefix (e.g. `"Rebuild"`, `"Phone update"`), for rows
/// under the Work panel's "Waiting" group header (Q4784 A).
pub(crate) fn waits_targets_line_in(item: &Value, all_items: &[&Value]) -> String {
    let targets = item_wait_targets(item, all_items, true, None);
    let parts: Vec<String> = targets
        .iter()
        .map(|(target, until)| {
            if !until.is_empty() {
                format!("{target} (by {until})")
            } else {
                target.clone()
            }
        })
        .collect();
    let joined = match parts.len() {
        0 => return String::new(),
        1 => parts[0].clone(),
        _ => format!(
            "{} and {}",
            parts[..parts.len() - 1].join(", "),
            parts[parts.len() - 1]
        ),
    };
    capitalize_first(&joined)
}

/// Whether a thread attached to a work item genuinely requires manual user action in Needs you
/// (approval, folder trust, sign-in, or an exhausted account pool with no auto-resume).
/// Calm / auto-recovering usage limits, exited agents, and coordinator-handled questions stay out
/// of Needs you (CDXC:Coordinators 2026-11-22 DECISION, Q4476-Q4478).
pub(crate) fn thread_wait_needs_user(thread: &Value) -> bool {
    if let Some(needs) = thread.get("waitNeedsUser").and_then(Value::as_bool) {
        return needs;
    }
    if thread["needsApproval"] == true {
        return true;
    }
    match text(thread, "waitKind") {
        "approval" | "secret" | "signIn" => true,
        "usageLimit" | "agentExited" | "question" => false,
        "" => text(thread, "state") == "waiting",
        _ => false,
    }
}

/// The highest-priority attached thread on `item` that genuinely needs the user: approvals and
/// secret cards first, then sign-in, then exhausted usage limits, then any other user-blocking wait.
pub(crate) fn waiting_user_thread(item: &Value) -> Option<&Value> {
    let priority = |thread: &Value| -> u8 {
        if matches!(text(thread, "waitKind"), "secret" | "approval")
            || thread["needsApproval"] == true
        {
            0
        } else if text(thread, "waitKind") == "signIn" {
            1
        } else if text(thread, "waitKind") == "usageLimit" {
            2
        } else {
            3
        }
    };
    item["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|thread| thread_wait_needs_user(thread))
        .min_by_key(|thread| priority(thread))
}

/// The first attached thread on `item` currently paused on a usage limit.
pub(crate) fn usage_limit_thread(item: &Value) -> Option<&Value> {
    item["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|thread| text(thread, "waitKind") == "usageLimit")
}

/// Short human countdown to a future RFC3339 reset timestamp: `"2h 15m"`, `"45m"`, `"1d 3h"`.
pub(crate) fn format_reset_countdown(resets_at: &str, now_ms: i64) -> Option<String> {
    let target = at_ms(resets_at)?;
    let remaining = target - now_ms;
    if remaining <= 0 {
        return None;
    }
    let total_minutes = (remaining + 59_999) / 60_000;
    if total_minutes < 60 {
        Some(format!("{}m", total_minutes.max(1)))
    } else if total_minutes < 24 * 60 {
        let hours = total_minutes / 60;
        let minutes = total_minutes % 60;
        if minutes == 0 {
            Some(format!("{hours}h"))
        } else {
            Some(format!("{hours}h {minutes}m"))
        }
    } else {
        let days = total_minutes / (24 * 60);
        let hours = (total_minutes % (24 * 60)) / 60;
        if hours == 0 {
            Some(format!("{days}d"))
        } else {
            Some(format!("{days}d {hours}h"))
        }
    }
}

/// Calm status pill label, tone (`"hold"` blue-grey while auto-recovering, `"warn"` amber when
/// manual or exhausted), and hover tooltip for a thread paused on a usage limit (Q4476, Q4478).
pub(crate) fn usage_limit_pill(thread: &Value, now_ms: i64) -> (String, &'static str, String) {
    let countdown = format_reset_countdown(text(thread, "waitResetsAt"), now_ms);
    let auto_recover = thread["waitAutoRecover"] == true;
    let needs_user = thread_wait_needs_user(thread);
    if auto_recover && !needs_user {
        let label = match countdown {
            Some(cd) => format!("Waiting for reset \u{b7} {cd}"),
            None => "Waiting for reset".to_string(),
        };
        (
            label,
            "hold",
            "Paused on usage limit. Resumes automatically after reset.".to_string(),
        )
    } else if needs_user {
        let label = match countdown {
            Some(cd) => format!("All accounts full \u{b7} {cd}"),
            None => "All accounts full \u{b7} switch model".to_string(),
        };
        let tip = match text(thread, "waitSummary") {
            "" => "Every account is out of room. Open the thread to switch model or account."
                .to_string(),
            summary => summary.to_string(),
        };
        (label, "warn", tip)
    } else {
        let label = match countdown {
            Some(cd) => format!("Paused on usage limit \u{b7} {cd}"),
            None => "Paused on usage limit".to_string(),
        };
        let tip = match text(thread, "waitSummary") {
            "" => "Paused on usage limit. Open the thread to wait for reset or switch model."
                .to_string(),
            summary => summary.to_string(),
        };
        (label, "warn", tip)
    }
}

/// Plain title, subtitle/detail (never `item.now`), wait kind, and action label for a thread that
/// genuinely needs the user in Needs you (CDXC:Coordinators 2026-11-22 DECISION, Q4477).
pub(crate) fn thread_wait_copy(
    item: Option<&Value>,
    thread: &Value,
    now_ms: i64,
) -> (String, String, &'static str, &'static str) {
    let thread_title = text(thread, "title").trim();
    let wait_kind = match text(thread, "waitKind") {
        "secret" => "secret",
        "approval" => "approval",
        "signIn" => "signIn",
        "usageLimit" => "usageLimit",
        _ if thread["needsApproval"] == true => "approval",
        _ => "other",
    };
    let title = match wait_kind {
        "secret" if !thread_title.is_empty() => format!("Secret needed in {thread_title}"),
        "secret" => "Secret needed".to_string(),
        "approval" if !thread_title.is_empty() => format!("Approval needed in {thread_title}"),
        "approval" => "Approval needed".to_string(),
        "signIn" if !thread_title.is_empty() => format!("Sign in required in {thread_title}"),
        "signIn" => "Sign in required".to_string(),
        "usageLimit" if !thread_title.is_empty() => format!("Usage limit in {thread_title}"),
        "usageLimit" => "Usage limit reached".to_string(),
        _ if !thread_title.is_empty() => format!("Input needed in {thread_title}"),
        _ => "Input needed".to_string(),
    };
    let raw_summary = match text(thread, "waitSummary").trim() {
        "" => text(thread, "detail").trim(),
        summary => summary,
    };
    let detail = if !raw_summary.is_empty() {
        raw_summary.to_string()
    } else {
        match wait_kind {
            "secret" => "Waiting for a secret".to_string(),
            "approval" => "Waiting for your approval".to_string(),
            "signIn" => "Account login expired".to_string(),
            "usageLimit" => match format_reset_countdown(text(thread, "waitResetsAt"), now_ms) {
                Some(cd) => format!("All accounts full \u{b7} resets in {cd}"),
                None => "All accounts full \u{b7} switch model or account".to_string(),
            },
            _ => "Waiting for your input".to_string(),
        }
    };
    let item_ref = item
        .filter(|i| text(i, "kind") == "item")
        .map(|i| text(i, "ref"))
        .filter(|r| !r.is_empty());
    let subtitle = match item_ref {
        Some(reference) => format!("{reference} \u{b7} {detail}"),
        None => detail,
    };
    let open_label = match wait_kind {
        "secret" => "Open secret card",
        "approval" => "Open approval",
        _ => "Open thread",
    };
    (title, subtitle, wait_kind, open_label)
}

/// The next clock tick (ms) at which any live usage-limit reset countdown label changes.
pub(crate) fn reset_countdown_changes_at(state: &ChatState, now_ms: i64) -> Option<i64> {
    crate::extras::work_source::work_of(state)
        .and_then(|work| work.get("items"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| !matches!(text(item, "status"), "finished" | "dropped"))
        .flat_map(|item| item["threads"].as_array().into_iter().flatten())
        .filter(|thread| text(thread, "waitKind") == "usageLimit")
        .filter_map(|thread| at_ms(text(thread, "waitResetsAt")))
        .filter(|&target| target > now_ms)
        .map(|target| {
            let remaining = target - now_ms;
            let total_minutes = (remaining + 59_999) / 60_000;
            if remaining <= 60_000 || total_minutes <= 1 {
                target
            } else if total_minutes < 24 * 60 {
                target - (total_minutes - 1) * 60_000
            } else {
                let total_hours = total_minutes / 60;
                target - (total_hours * 60 - 1) * 60_000
            }
        })
        .min()
}

/// A Needs you dock row for a thread that genuinely needs the user (approval, folder trust,
/// sign-in, or exhausted usage-limit pool), derived from the thread's actual wait reason instead
/// of `item.now` and opening the thread directly instead of showing a bare Done button (Q4477).
fn thread_wait_dock_row(item: &Value, thread: &Value, turns: &[Turn], now_ms: i64) -> Value {
    let (title, subtitle, wait_kind, open_label) = thread_wait_copy(Some(item), thread, now_ms);
    let reference = text(item, "ref");
    let key = if text(item, "kind") == "thread" {
        text(item, "key").to_string()
    } else {
        format!(
            "work-thread-wait:{reference}:{}:{}",
            text(thread, "projectId"),
            text(thread, "sessionId")
        )
    };
    let open_command = json!({
        "type": "openCoordinatorThread",
        "serverId": text(thread, "serverId"),
        "projectId": text(thread, "projectId"),
        "sessionId": text(thread, "sessionId"),
    });
    let at = at_ms(text(item, "at")).unwrap_or(now_ms);
    let changed_at = item["history"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|event| at_ms(text(event, "at")))
        .max()
        .unwrap_or(at);
    let mut row = json!({
        "key": key,
        "kind": "threadWait",
        "waitKind": wait_kind,
        "status": "needs",
        "title": title,
        "preview": subtitle,
        "detail": [subtitle],
        "age": crate::transcript::message_time::age_label(now_ms, at),
        "open": open_command,
        "openLabel": open_label,
        "buttons": [{
            "label": open_label,
            "recommended": false,
            "picked": false,
            "command": open_command,
        }],
        "agentIcon": crate::transcript::agent_message_card::agent_icon(text(thread, "agent"), ""),
        "needsApproval": wait_kind == "approval",
        "mention": mention_of(item),
        "reference": mention_of(item),
        "needs": true,
    });
    if text(item, "kind") == "item" && !reference.is_empty() {
        row["itemRef"] = json!(reference);
    }
    row["showInChat"] = show_in_chat(turns, changed_at, &key);
    row
}

/// First `http://` or `https://` Live page URL (`/visual/<16..64 hex>`) found outside fenced code
/// blocks in `text`, if any. Used to attach an `Open Live page` footer button on legacy ask or
/// to-do cards that link a Live page when that page is not already open in Pings
/// (CDXC:Coordinators 2026-12-15 DECISION on G6vgz.Q1609).
pub(super) fn first_live_page_url(text: &str) -> Option<String> {
    let mut fenced = false;
    for raw_line in text.lines() {
        let trimmed = raw_line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let lower = raw_line.to_ascii_lowercase();
        let mut search = 0;
        while let Some(rel) = lower[search..].find("/visual/") {
            let at = search + rel;
            let id_start = at + "/visual/".len();
            let id_len = raw_line.as_bytes()[id_start..]
                .iter()
                .take_while(|b| b.is_ascii_hexdigit())
                .count();
            let id_end = id_start + id_len;
            let right_ok = raw_line
                .as_bytes()
                .get(id_end)
                .is_none_or(|b| !b.is_ascii_alphanumeric() && !matches!(b, b'_' | b'-'));
            if (16..=64).contains(&id_len) && right_ok {
                let prefix = &raw_line[..at];
                let url_start = prefix
                    .rfind(|c: char| {
                        c.is_whitespace() || matches!(c, '(' | '[' | '<' | '"' | '\'' | '`')
                    })
                    .map_or(0, |idx| idx + 1);
                let tail_end = raw_line[id_end..]
                    .find(|c: char| {
                        c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"' | '\'' | '`')
                    })
                    .map_or(raw_line.len(), |offset| id_end + offset);
                let candidate = raw_line[url_start..tail_end]
                    .trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?'));
                let lower_cand = candidate.to_ascii_lowercase();
                if (lower_cand.starts_with("http://") || lower_cand.starts_with("https://"))
                    && visual_page_id_of(candidate).is_some()
                {
                    return Some(candidate.to_string());
                }
            }
            search = id_start;
        }
    }
    None
}

/// Extracts the lowercase page id from a `/visual/<id>` Live page URL, if `url` is one.
fn visual_page_id_of(url: &str) -> Option<String> {
    let trimmed = url
        .trim()
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    let (_, id) = trimmed.rsplit_once("/visual/")?;
    let id = id.trim();
    ((16..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| id.to_ascii_lowercase())
}

/// Whether an ask-less `status == "needs"` work item is already represented by an open Live page
/// in this chat's Inbox, so emitting a bare `work-done:` Done/Reply Ping card would duplicate it
/// (CDXC:Coordinators 2026-12-15 DECISION on W464/W470).
fn item_covered_by_open_live_page(state: &ChatState, item: &Value) -> bool {
    if !text(item, "escalatedAsk").is_empty() {
        return false;
    }
    if item["openLivePage"] == true {
        return true;
    }
    let linked_ids: Vec<String> = item["links"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|link| visual_page_id_of(text(link, "url")))
        .chain(visual_page_id_of(text(item, "link")))
        .collect();
    if linked_ids.is_empty() {
        return false;
    }
    let removed = crate::questions::later::removed_ids(state);
    state.transcript_view.askers.iter().any(|asker| {
        matches!(
            asker.kind,
            crate::transcript::open_questions::AskerKind::Page
        ) && !asker.answered
            && !asker.obsolete
            && !removed.contains(&asker.id)
            && linked_ids
                .iter()
                .any(|id| id.eq_ignore_ascii_case(&asker.id))
    })
}

/// The chips under an item card: the threads on it, its steps, what it asks of the user, its
/// links. Never "You" or "Coordinator": the card's status already says whose turn it is.
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User (Q2205 "A. Quiet links with the agent's logo"): each part of the bottom line is its own
/// quiet link at the chat's text size, the thread with its agent's logo, a GitHub PR or issue with
/// its state, a file, the steps, wrapping to a second line and never cut. "make sure fonts in the
/// card are all same as font of chat, use other stuff to differentiate not font size".
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User (Q2167), of the first cards: "i don't like the tags u have shown at the bottom pls remove
/// the border and make them look better also i don't know wtf is You there, just remove it". The
/// chips are an icon and muted words with no outline or fill (the renderers), and an owner shows
/// only where it says something the card does not: which thread has the work.
pub fn item_chips(item: &Value, now_ms: i64) -> Vec<Value> {
    let mut chips = Vec::new();
    if !matches!(text(item, "status"), "finished" | "dropped") {
        if let Some(thread) = usage_limit_thread(item) {
            let (label, tone, tip) = usage_limit_pill(thread, now_ms);
            chips.push(json!({
                "kind": "usageLimit",
                "label": label,
                "tone": tone,
                "title": tip,
                "command": {
                    "type": "openCoordinatorThread",
                    "serverId": text(thread, "serverId"),
                    "projectId": text(thread, "projectId"),
                    "sessionId": text(thread, "sessionId"),
                },
            }));
        }
    }
    for thread in item["threads"].as_array().into_iter().flatten() {
        let title = text(thread, "title");
        if title.is_empty() {
            continue;
        }
        chips.push(json!({
            "kind": "thread",
            "label": title,
            // Its agent's logo (Q2205 A).
            "agentIcon": crate::transcript::agent_message_card::agent_icon(text(thread, "agent"), ""),
            "command": {
                "type": "openCoordinatorThread",
                "serverId": text(thread, "serverId"),
                "projectId": text(thread, "projectId"),
                "sessionId": text(thread, "sessionId"),
            },
        }));
    }
    let total = item["steps"]["total"].as_u64().unwrap_or(0);
    if total > 0 {
        chips.push(json!({
            "kind": "steps",
            "label": format!(
                "{} of {}",
                item["steps"]["done"].as_u64().unwrap_or(0),
                ghostex_gx_protocol::plural(total, "step", "steps")
            ),
        }));
    }
    let open = item["asks"]
        .as_array()
        .into_iter()
        .flatten()
        // A snoozed ask waits in Later until its snooze ends, so it is not "for you" meanwhile.
        .filter(|ask| {
            ask["open"] == true
                && !at_ms(text(ask, "snoozedUntil")).is_some_and(|until| until > now_ms)
        })
        .count();
    if open > 0 && !matches!(text(item, "status"), "needs" | "blocked") {
        chips.push(json!({ "kind": "question", "label": format!("{open} for you") }));
    }
    for link in item["links"].as_array().into_iter().flatten() {
        let url = text(link, "url");
        let kind = text(link, "kind");
        // A GitHub PR or issue: GitHub's mark, its number and its state in the state's colour
        // (the board chips' `link_tone`), whichever way the link came (Q2205 A).
        let mut chip = if matches!(kind, "pr" | "issue") {
            json!({
                "kind": "github",
                "label": text(link, "label"),
                "state": text(link, "state"),
                "tone": crate::extras::coordinator_board::link_tone(link),
            })
        } else {
            let raw_label = text(link, "label");
            let label = match visual_page_id_of(url) {
                Some(page_id)
                    if raw_label.trim().is_empty()
                        || raw_label.trim().eq_ignore_ascii_case(&page_id) =>
                {
                    "Live page"
                }
                _ => raw_label,
            };
            json!({ "kind": if kind == "link" { "file" } else { "link" }, "label": label })
        };
        if !url.is_empty() {
            chip["command"] = json!({ "type": "openMarkdownLink", "href": url });
        }
        chips.push(chip);
    }
    chips
}

/// A file or link an ask's steps are in, as a chip that opens it.
fn steps_chip(steps: &str) -> Value {
    let name = steps
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(steps);
    json!({
        "kind": "file",
        "label": name,
        "command": { "type": "openMarkdownLink", "href": steps },
    })
}

/// The clock time of an ISO moment, as the transcript words its stamps ("1:48 AM").
fn clock(at: i64, context: &ChatContext) -> String {
    crate::transcript::message_time::message_time(Some(at), context)["label"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// An open ask's buttons: its one-click answers, or Mark done for a task. Each records the answer
/// with gxserver once and then tells the coordinator ("W3 Q2: Now"), as a board card's answer
/// does (`coordinator_board::answer`).
///
/// A pick-several ask's (`item ask --multiple`) buttons each say `multiple`: the clients fold them
/// into one Choices menu with a box per answer and a Send that answers with every ticked one
/// (`picks` on [`coordinator_board::answer`](super::coordinator_board::answer)), and each ticked
/// one sent from here reads picked.
fn ask_buttons(item: &Value, ask: &Value, key: &str, picked: Option<&str>) -> Vec<Value> {
    let reference = text(item, "ref");
    let tag = text(ask, "tag");
    let multiple = ask["multiple"] == true;
    let sent_here = |label: &str| {
        picked == Some(label)
            || (multiple
                && picked.is_some_and(|picked| several_picks(picked).any(|one| one == label)))
    };
    let button = |label: &str, recommended: bool| {
        json!({
            "label": label,
            "recommended": recommended,
            "multiple": multiple,
            "picked": sent_here(label),
            "command": {
                "type": "coordinatorBoardAnswer",
                "key": key,
                "item": reference,
                "ask": tag,
                "label": label,
                "text": format!("{reference} {tag}: {label}"),
            },
        })
    };
    let answers = ask["answers"].as_array().cloned().unwrap_or_default();
    if answers.is_empty() {
        return vec![button("Done", false)];
    }
    answers
        .iter()
        .map(|choice| {
            let mut answer = button(text(choice, "label"), choice["recommended"] == true);
            // `item ask --answer-detail`: the answer's short description, behind an "i" on its
            // button (CDXC:Coordinators 2026-12-12 in server/src/session_needs_you/answer_details.rs).
            if let Some(description) = choice["detail"]
                .as_str()
                .filter(|description| !description.trim().is_empty())
            {
                answer["description"] = json!(description);
            }
            answer
        })
        .collect()
}

/// The key that locks a Needs you item's Done (its one answer when it asks no open question), or
/// `None` when it asks one or does not need the user. It names the item's last change, so once the
/// coordinator changes the item its Done is offered afresh.
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User, of a Needs you item with no question whose card had only Show in chat and Mention: "why
/// don't i see a button to say All good on this task???? please fix for always". Every Needs you
/// item with no open question has Done, in the answers' look, on its Work panel card, Columns card
/// and dock row; a click tells the coordinator "W7: Done", and Reply stays for anything else.
pub(crate) fn done_answer_key(item: &Value) -> Option<String> {
    let asks_open = item["asks"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|ask| ask["open"] == true);
    // A Needs you item promoted because an attached thread genuinely needs the user never gets a
    // bare Done button: it renders its thread-wait row with a direct Open action instead (Q4477).
    let thread_waiting = waiting_user_thread(item).is_some();
    // Once Done is recorded (`saidDone`), the row clears from Needs you even against an older
    // remote gxserver that kept status as `needs`.
    let already_done = item["saidDone"] == true;
    (text(item, "kind") == "item"
        && text(item, "status") == "needs"
        && !asks_open
        && !thread_waiting
        && !already_done)
        .then(|| format!("work-done:{}", text(item, "ref")))
}

/// A Needs you item's Done button (`done_answer_key`), as an ask's answer buttons are built.
fn done_button(item: &Value, key: &str) -> Value {
    let reference = text(item, "ref");
    json!({
        "label": "Done",
        "recommended": false,
        "picked": false,
        "command": {
            "type": "coordinatorBoardAnswer",
            "key": key,
            "item": reference,
            "label": "Done",
            "text": format!("{reference}: Done"),
        },
    })
}

/// The answers a pick-several ask's Send gave ("macOS, Windows"), one at a time.
fn several_picks(picked: &str) -> impl Iterator<Item = &str> {
    picked.split(", ").map(str::trim)
}

/// The words a Reply sent for an ask from here: this client's pick when it is none of the ask's
/// own answers (nor, on a pick-several ask, a list of them), "" otherwise.
fn replied_words(ask: &Value, picked: Option<&str>) -> String {
    let Some(picked) = picked else {
        return String::new();
    };
    let offered = |label: &str| {
        ask["answers"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|answer| text(answer, "label") == label)
    };
    let preset = offered(picked)
        || (ask["multiple"] == true && several_picks(picked).all(|one| offered(one)));
    if preset || (picked == "Done" && ask["answers"].as_array().is_none_or(Vec::is_empty)) {
        String::new()
    } else {
        picked.to_string()
    }
}

/// The other lines of work that wait on an ask's answer (`item wait W8 --on Q12`), as
/// `[{title, ref, command}]` where the command shows that item in the Work panel.
fn waited_by(items: &[&Value], own: &Value, tag: &str) -> Value {
    if tag.is_empty() {
        return json!([]);
    }
    Value::Array(
        items
            .iter()
            .filter(|other| text(other, "ref") != text(own, "ref"))
            .filter(|other| !matches!(text(other, "status"), "finished" | "dropped"))
            .filter(|other| {
                other["waits"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|wait| text(wait, "on").eq_ignore_ascii_case(tag) && wait["open"] != false)
            })
            .map(|other| {
                json!({
                    "title": text(other, "title"),
                    "ref": text(other, "ref"),
                    "command": { "type": "jumpToWorkCard", "key": text(other, "key") },
                })
            })
            .collect(),
    )
}

/// The work items an ask belongs to or holds up, as the small pills that lead an opened row's
/// answers: its own item in its own state, then each item that waits on its answer in the blocked
/// state (`waited_by`). Each pill shows a dot in its state's colour and a short id (the `#579` an
/// item's title starts with, else its `W7`); `tip` is what hovering (a long press on the phone)
/// reads, and `command` opens the item in the Work panel.
///
/// CDXC:Coordinators 2026-11-12 DECISION:
/// User, picking "B. At the start of the answers" for the line under an opened row's title: "has
/// to be pills looking, and small, only show id (hover to read which work item), and show dot
/// color for each one before the id in the pill. for example red dot for waiting on answer (like
/// it's blocked on it)".
pub(crate) fn item_pills(items: &[&Value], item: &Value, tag: &str) -> Value {
    let pill = |other: &Value, state: &str, tip: String| {
        json!({
            "id": short_item_id(other),
            "title": text(other, "title"),
            "state": state,
            "tip": tip,
            "command": { "type": "jumpToWorkCard", "key": text(other, "key") },
        })
    };
    let own_state = text(item, "status");
    let own_words = if own_state == "waiting" {
        let waits = waits_line_in(item, items);
        if waits.is_empty() {
            status_label(own_state).to_string()
        } else {
            waits
        }
    } else {
        status_label(own_state).to_string()
    };
    let mut pills = vec![pill(
        item,
        own_state,
        if own_words.is_empty() {
            text(item, "title").to_string()
        } else {
            format!("{} \u{b7} {own_words}", text(item, "title"))
        },
    )];
    for other in waited_by(items, item, tag).as_array().into_iter().flatten() {
        let Some(found) = items
            .iter()
            .find(|candidate| text(candidate, "ref") == text(other, "ref"))
        else {
            continue;
        };
        pills.push(pill(
            found,
            "blocked",
            format!("{} \u{b7} Waits on this answer", text(found, "title")),
        ));
    }
    Value::Array(pills)
}

/// An item's id as its pill shows it: the `#579` its title starts with, else its `W7`.
fn short_item_id(item: &Value) -> String {
    let title = text(item, "title");
    let digits: String = title
        .strip_prefix('#')
        .map(|rest| rest.chars().take_while(char::is_ascii_digit).collect())
        .unwrap_or_default();
    if digits.is_empty() {
        text(item, "ref").to_string()
    } else {
        format!("#{digits}")
    }
}

/// Looks up `(version, server_snoozed_until)` for a work ask (`work-ask:<ref>:<tag>`) or to-do
/// (`needs-you:<tag>`), so optimistic Snooze / Unsnooze entries bind to that exact ask version and
/// hold Unsnooze until the server clears or replaces `snoozedUntil`.
pub(crate) fn ask_snooze_meta(state: &ChatState, key: &str) -> (String, Option<String>) {
    if let Some(tag) = key.strip_prefix("needs-you:") {
        if let Some(item) = state
            .session
            .needs_you
            .as_ref()
            .and_then(|value| value["items"].as_array())
            .and_then(|items| items.iter().find(|item| text(item, "tag") == tag))
        {
            let until = text(item, "snoozedUntil");
            return (
                text(item, "askedAt").to_string(),
                (!until.is_empty()).then(|| until.to_string()),
            );
        }
        return (String::new(), None);
    }
    if let Some(rest) = key.strip_prefix("work-ask:") {
        if let Some((reference, tag)) = rest.split_once(':') {
            if let Some(ask) = work_of(state)
                .and_then(|work| work["items"].as_array())
                .and_then(|items| items.iter().find(|item| text(item, "ref") == reference))
                .and_then(|item| item["asks"].as_array())
                .and_then(|asks| {
                    asks.iter()
                        .find(|ask| text(ask, "tag") == tag && ask["open"] == true)
                })
            {
                let until = text(ask, "snoozedUntil");
                return (
                    text(ask, "askedAt").to_string(),
                    (!until.is_empty()).then(|| until.to_string()),
                );
            }
        }
    }
    (String::new(), None)
}

/// Delivery salt for a `work-done:<ref>` completion: combines the item's current `at` timestamp
/// with the client's monotonic completion generation so reopening an item and pressing Done again
/// produces a distinct `sendRequestId` while retries of the same completion reuse the captured id.
pub(crate) fn done_delivery_salt(state: &ChatState, key: &str, generation: u64) -> String {
    let Some(reference) = key.strip_prefix("work-done:") else {
        return String::new();
    };
    let at = work_of(state)
        .and_then(|work| work["items"].as_array())
        .and_then(|items| items.iter().find(|item| text(item, "ref") == reference))
        .map(|item| text(item, "at"))
        .unwrap_or_default();
    if at.is_empty() {
        format!("g{generation}")
    } else {
        format!("{at}-g{generation}")
    }
}

/// Looks up the current version fingerprint (`askedAt` / `sentAt` / `at`) for any board/Inbox
/// answer key so optimistic entries bind to that exact item version.
pub(crate) fn item_version_for_key(state: &ChatState, key: &str) -> String {
    if let Some(tag) = key.strip_prefix("needs-you:") {
        return state
            .session
            .needs_you
            .as_ref()
            .and_then(|value| value["items"].as_array())
            .and_then(|items| items.iter().find(|item| text(item, "tag") == tag))
            .map(|item| text(item, "askedAt").to_string())
            .unwrap_or_default();
    }
    if let Some(id) = key.strip_prefix("status-note:") {
        return state
            .session
            .needs_you
            .as_ref()
            .and_then(|value| value["statuses"].as_array())
            .and_then(|rows| {
                rows.iter()
                    .find(|note| text(note, "id").eq_ignore_ascii_case(id))
            })
            .map(|note| text(note, "sentAt").to_string())
            .unwrap_or_default();
    }
    if let Some(rest) = key.strip_prefix("work-ask:") {
        if let Some((reference, tag)) = rest.split_once(':') {
            return work_of(state)
                .and_then(|work| work["items"].as_array())
                .and_then(|items| items.iter().find(|item| text(item, "ref") == reference))
                .and_then(|item| item["asks"].as_array())
                .and_then(|asks| {
                    asks.iter()
                        .find(|ask| text(ask, "tag") == tag && ask["open"] == true)
                })
                .map(|ask| text(ask, "askedAt").to_string())
                .unwrap_or_default();
        }
    }
    String::new()
}

/// Whether an open ask or to-do is snoozed now: gxserver's `snoozedUntil`, or a snooze/unsnooze
/// sent from here (version-bound, held until server confirms — no fixed-duration timer).
pub(crate) fn snoozed(ask: &Value, key: &str, state: &ChatState, now_ms: i64) -> bool {
    let ask_version = text(ask, "askedAt");
    let server_until = text(ask, "snoozedUntil");
    if let Some(entry) = state.extras.panels.work_snoozed.get(key) {
        let same_version =
            entry.version.is_empty() || ask_version.is_empty() || entry.version == ask_version;
        if same_version {
            match entry.until_ms {
                Some(until) => return until > now_ms,
                None => {
                    // Optimistic Unsnooze: hold while RPC is in flight or while the server still
                    // reports the exact `snoozedUntil` we unsnoozed (or any value if we had none).
                    if entry.in_flight
                        || entry.replaced_server_until.is_none()
                        || entry.replaced_server_until.as_deref() == Some(server_until)
                    {
                        return false;
                    }
                }
            }
        }
    }
    at_ms(server_until).is_some_and(|until| until > now_ms)
}

/// Whether an open work ask or to-do is only a reminder: gxserver marked it `reminder: true`
/// (Ghostex re-filed it, or its snooze ended), or a snooze on it ended by the clock before
/// gxserver's next frame. Its row carries `reminder: true` and every Inbox draws a clock in place
/// of its question or page mark (desktop work_cards.rs `row_mark`, phone WorkCards.tsx).
/// An Unsnooze sent from here brings a row back as it was, not as a reminder.
///
/// CDXC:Coordinators 2026-12-07 DECISION:
/// User: "please in the inbox if a ping comes in that's just a reminder give it a clock icon not a
/// page/question icon please". The reminder is decided from what gxserver sends
/// (server/src/session_needs_you/store.rs `REMINDER_KIND`); no client guesses from the words.
pub(crate) fn reminder_of(ask: &Value, key: &str, state: &ChatState, now_ms: i64) -> bool {
    if ask["reminder"] == true {
        return true;
    }
    if snoozed(ask, key, state, now_ms) {
        return false;
    }
    let ask_version = text(ask, "askedAt");
    if let Some(entry) = state.extras.panels.work_snoozed.get(key) {
        let same_version =
            entry.version.is_empty() || ask_version.is_empty() || entry.version == ask_version;
        if same_version {
            return match entry.until_ms {
                None => false,
                Some(until) => until > 0 && until <= now_ms,
            };
        }
    }
    at_ms(text(ask, "snoozedUntil")).is_some_and(|until| until <= now_ms)
}

/// Whether a waiting form or page is back from a snooze that ended (gxserver's
/// `remindedQuestionIds`, or its `laterQuestionUntil` end passing before the next frame): a
/// reminder, as [`reminder_of`] says of an ask.
pub(crate) fn question_reminded(state: &ChatState, id: &str, now_ms: i64) -> bool {
    state
        .session
        .reminded_question_ids
        .iter()
        .any(|known| known == id)
        || crate::questions::later::later_until(state, id).is_some_and(|until| until <= now_ms)
}

/// When a snoozed ask, to-do, form or page comes back, as its dock row says it: "back in 40m",
/// "back in 5h", "back in 2d".
pub(crate) fn back_in(until: i64, now_ms: i64) -> String {
    let minutes = ((until - now_ms).max(0) + 59_999) / 60_000;
    if minutes < 60 {
        format!("back in {}m", minutes.max(1))
    } else if minutes < 48 * 60 {
        format!("back in {}h", (minutes + 30) / 60)
    } else {
        format!("back in {}d", (minutes + 720) / 1440)
    }
}

/// When a snoozed work ask or to-do comes back: a snooze sent from here, else gxserver's `snoozedUntil`.
pub(crate) fn snooze_end(ask: &Value, key: &str, state: &ChatState) -> i64 {
    state
        .extras
        .panels
        .work_snoozed
        .get(key)
        .and_then(|entry| entry.until_ms)
        .filter(|until| *until > 0)
        .into_iter()
        .chain(at_ms(text(ask, "snoozedUntil")))
        .max()
        .unwrap_or(0)
}

/// Snooze for 1 hour, 6 hours, 24 hours or 1 week, as the dock's cards offer it (`command` per hours).
pub(crate) fn snooze_choices(snooze: impl Fn(u64) -> Value) -> Value {
    Value::Array(
        [
            (1, "1 hour"),
            (6, "6 hours"),
            (24, "24 hours"),
            (168, "1 week"),
        ]
        .into_iter()
        .map(|(hours, label)| json!({ "label": label, "command": snooze(hours) }))
        .collect(),
    )
}

/// An ask's card: its question, what waits on it, the work it belongs to, and its buttons while
/// open; folded once settled (its answer whole in `foldOutcome`).
fn ask_card(
    item: &Value,
    ask: &Value,
    picked: Option<&str>,
    at: i64,
    now_ms: i64,
    context: &ChatContext,
) -> Value {
    let reference = text(item, "ref");
    let tag = text(ask, "tag");
    let key = format!("work-ask:{reference}:{tag}");
    let open = ask["open"] == true && picked.is_none();
    let answered: String = text(ask, "answered").chars().take(200).collect();
    let line = if ask["holds"] == true {
        format!("{} waits on this", text(item, "title"))
    } else {
        "Nothing waits on it".to_string()
    };
    let mut ask_chips = vec![json!({ "kind": "item", "label": text(item, "title") })];
    if !text(ask, "steps").is_empty() {
        ask_chips.push(steps_chip(text(ask, "steps")));
    }
    let ask_status = if ask["holds"] == true {
        "blocked"
    } else {
        "needs"
    };
    let buttons = if open || (picked.is_some() && ask["open"] == true) {
        ask_buttons(item, ask, &key, picked)
    } else {
        Vec::new()
    };
    let snooze = snooze_choices(
        |hours| json!({ "type": "snoozeWorkAsk", "key": key, "item": reference, "ask": tag, "hours": hours }),
    );
    // Dismiss, one word for taking it off for good (the user's "Dismiss is the same thing as
    // Cancel"). It sends the coordinator nothing: gxserver tells it with its next message
    // (server/src/session_chat_dismissed.rs, where the decision lives).
    let cancel = json!({
        "type": "coordinatorBoardAnswer",
        "op": "cancel",
        "key": key,
        "item": reference,
        "ask": tag,
        "label": "Dismissed",
    });
    // Mark answered in its ⋯ menu: answered in the chat box already, so it closes as a Reply
    // does, with words that say where (the CDXC:Coordinators 2026-11-16 DECISION on
    // `questions::later::mark_answered`).
    let mark_answered = json!({
        "type": "coordinatorBoardAnswer",
        "op": "reply",
        "key": key,
        "item": reference,
        "ask": tag,
        "label": "Answered in chat",
        "text": format!("{reference} {tag}: I answered this in the chat."),
    });
    json!({
        "snooze": if open { snooze } else { Value::Null },
        "cancel": if open { cancel } else { Value::Null },
        "markAnswered": if open { mark_answered } else { Value::Null },
        "key": key,
        "kind": "ask",
        "folded": ask["open"] != true,
        "ref": reference,
        "title": text(ask, "text"),
        // Its longer explanation under the short title (`item ask --detail`), "" for none.
        "body": crate::transcript::native_markdown::ask_markdown(text(ask, "detail")),
        "status": ask_status,
        "statusLabel": status_label(ask_status),
        "tag": tag,
        "holds": ask["holds"] == true,
        "line": line,
        "chips": ask_chips,
        "buttons": buttons,
        "multiple": ask["multiple"] == true,
        "busy": picked.is_some() && ask["open"] == true,
        // A settled ask's line: a check once answered or done.
        "foldStatus": if ask["open"] == true { ask_status } else { "finished" },
        "answered": answered,
        "foldText": format!("{tag} \u{b7} {}", text(ask, "text")),
        "foldOutcome": if answered.is_empty() { "Answered".to_string() } else { answered.clone() },
        "age": crate::transcript::message_time::age_label(now_ms, at),
        "time": clock(at, context),
    })
}

/// The dock above a coordinator's chat box: `{cards, line}`. `cards` is every open ask, newest
/// first, as its full card with its buttons; `line` is the one status line under them
/// (`{parts: [{text, tone, group}]}`, "1 needs you · 5 in progress · 1 waiting"), counted from the
/// Work panel's own groups (`work_panel::work_board`), so the line and the panel never disagree.
/// `null` when the chat is not a coordinator's or it has no work.
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User (placement page, "C. Asks docked, the rest one line", with "Asks, blocked, done card,
/// should be shown there. also please let's show those inline htmls from the agent replies there
/// docked above while not answered. also for any ask i should be able to click 'Snooze' and snooze
/// it for 1h 6h 24h or cancel it"): what needs him docks above the chat box as its full card, and
/// everything else is one status line under it that opens the Work panel. An open ask is drawn
/// only there, never also under its reply; it leaves the dock once settled.
pub fn dock(state: &ChatState, context: &ChatContext) -> Value {
    dock_with(state, context, &turns_for_work(state))
}

/// The dock's overflow line for the rows past its limit, described by what they are: "3 more
/// done", "1 more needs you", "2 more need you \u{b7} 1 more done".
///
/// CDXC:Coordinators 2026-11-21 DECISION:
/// User, of a dock showing four Done rows then "3 more need you" that opened to three more Done
/// rows: "says 3 more needs me but they're all done not needs you wtf?". The line counts each kind
/// among the hidden rows and never says "need you" of a row that does not (`needs` is false for
/// finished work). The phone's copy is `dockMoreLabel` in WorkCards.tsx.
pub fn dock_more_label(hidden_rows: &[Value]) -> String {
    let needs = hidden_rows
        .iter()
        .filter(|row| row["needs"] == true)
        .count();
    let blocked = hidden_rows
        .iter()
        .filter(|row| row["needs"] != true && text(row, "kind") == "blocked")
        .count();
    let done = hidden_rows.len() - needs - blocked;
    let mut parts: Vec<String> = Vec::new();
    if needs > 0 {
        parts.push(crate::extras::work_panel::asks_more_label(needs));
    }
    if blocked > 0 {
        parts.push(format!("{blocked} more blocked"));
    }
    if done > 0 {
        parts.push(format!("{done} more done"));
    }
    parts.join(" \u{b7} ")
}

/// [`dock`], over turns the caller already read (`turns_for_work`).
pub fn dock_with(state: &ChatState, context: &ChatContext, turns: &[Turn]) -> Value {
    let now_ms = context.now_millis();
    // (sinks, at, row): a row that needs him is newest first, but one older than a day sinks below
    // the newer ones, so long-lived tasks do not squat in the first rows (they stay reachable under
    // the "N more" line and in the Work panel).
    let q_rows = question_rows(state, context, now_ms);
    // Q4683 A + CDXC:Coordinators 2026-12-15 DECISION (G6vgz.Q1609): collect tags of open
    // multi-question Live pages, and page ids of ALL open question Live pages (1+ questions,
    // `seenOnly != true`), so standalone asks or to-dos pointing at an open question Live page do
    // not spawn duplicate Ping rows outside it.
    let mut multi_page_tags: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut open_question_page_ids: std::collections::BTreeSet<String> =
        std::collections::BTreeSet::new();
    for (_, row) in &q_rows {
        if row["page"] == true && row["seenOnly"] != true {
            let tags: Vec<&str> = row["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if tags.len() >= 2 {
                for tag in tags {
                    multi_page_tags.insert(tag.to_ascii_uppercase());
                }
            }
            let pid = text(row, "pageId").to_ascii_lowercase();
            if !pid.is_empty() {
                open_question_page_ids.insert(pid);
            }
        }
    }
    let mut needs: Vec<(bool, i64, Value)> = q_rows
        .into_iter()
        .map(|(at, row)| (now_ms - at > DAY_MS, at, row))
        .collect();
    // (when it comes back, row): the snoozed asks, to-dos, forms and pages, folded under the
    // dock's Snoozed row (`snoozed`).
    let mut snoozed_rows: Vec<(i64, Value)> = snoozed_question_rows(state, now_ms);
    let mut answered_rows: Vec<(i64, Value)> = Vec::new();
    // The session's to-dos (`ghostex needs-you add`), in any agent chat. A chat with no work items
    // has read no turns for its Show in chat, so it reads them here, only while a to-do exists.
    let own_turns;
    let todo_turns = if turns.is_empty() && super::needs_you::has_items(state) {
        own_turns = self::turns(state);
        &own_turns
    } else {
        turns
    };
    if super::needs_you::has_items(state) {
        let (live_todos, snoozed_todos) = super::needs_you::rows_split(
            state,
            context,
            todo_turns,
            now_ms,
            show_in_chat,
            reply_name,
        );
        needs.extend(
            live_todos
                .into_iter()
                .filter(|(_, row)| {
                    open_question_page_ids.is_empty()
                        || !text_references_any_page(
                            &format!("{}\n{}", text(row, "title"), text(row, "body")),
                            &open_question_page_ids,
                        )
                })
                .map(|(at, row)| (now_ms - at > DAY_MS, at, row)),
        );
        snoozed_rows.extend(snoozed_todos);
        answered_rows.extend(super::needs_you::answered_rows(
            state,
            todo_turns,
            now_ms,
            super::recent_answers::RECENT_KEPT_MS,
            show_in_chat,
        ));
    }
    let work = crate::extras::work_source::work_of(state);
    let items: Vec<&Value> = work
        .and_then(|work| work["items"].as_array())
        .into_iter()
        .flatten()
        // Lines of work and threads on no item, as the Work panel lists them.
        .filter(|item| text(item, "status") != "dropped")
        .collect();
    let mut later: Vec<(i64, Value)> = Vec::new();
    for item in &items {
        for ask in item["asks"].as_array().into_iter().flatten() {
            if ask["open"] != true {
                // Q4684 A: recently answered asks populate the "Handled" drawer.
                if ask["withdrawn"] != true {
                    if let Some(at) = at_ms(text(ask, "settledAt")) {
                        if now_ms - at <= super::recent_answers::RECENT_KEPT_MS {
                            let key = format!(
                                "answered:work-ask:{}:{}",
                                text(item, "ref"),
                                text(ask, "tag")
                            );
                            let outcome = super::recent_answers::outcome(text(ask, "answered"));
                            let mut row = json!({
                                "key": key,
                                "kind": "answered",
                                // An item ask is drawn as a question while it waits (`row_mark`).
                                "askKind": "question",
                                "title": text(ask, "text"),
                                "titleRuns": crate::questions::form_links::word_runs(text(ask, "text")),
                                "outcome": outcome,
                                "age": crate::transcript::message_time::age_label(now_ms, at),
                                "at": at,
                                "body": crate::transcript::native_markdown::ask_markdown(text(ask, "detail")),
                                "readOnly": super::recent_answers::read_only(
                                    &super::recent_answers::labels_of(&ask["answers"]),
                                    text(ask, "answered"),
                                ),
                                "tag": text(ask, "tag"),
                            });
                            row["showInChat"] = show_in_chat(turns, at, &key);
                            answered_rows.push((at, row));
                        }
                    }
                }
                continue;
            }
            // Q4683 A + G6vgz.Q1609: suppress item asks owned by or linking an open question Live
            // page (whether it asks one question or several).
            let ask_tag = text(ask, "tag");
            if !ask_tag.is_empty() && multi_page_tags.contains(&ask_tag.to_ascii_uppercase()) {
                continue;
            }
            if !open_question_page_ids.is_empty()
                && ask_references_any_page(ask, &open_question_page_ids)
            {
                continue;
            }
            let key = format!("work-ask:{}:{ask_tag}", text(item, "ref"));
            let ask_version = text(ask, "askedAt");
            // Answered here: it leaves at once, as a to-do does (CDXC:SessionChat 2026-12-07 in
            // `needs_you::rows_split`). Bound to `askedAt` so a new ask version shows at once.
            if state
                .extras
                .panels
                .board_answer_for(&key, ask_version)
                .is_some()
            {
                continue;
            }
            // A snoozed ask waits out of the live rows until its end, under Snoozed.
            let is_snoozed = snoozed(ask, &key, state, now_ms);
            let at = at_ms(ask_version).unwrap_or(now_ms);
            let card = ask_card(
                item,
                ask,
                state.extras.panels.board_answer_for(&key, ask_version),
                at,
                now_ms,
                context,
            );
            let asked_in = item["history"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|event| {
                    text(event, "kind") == "ask"
                        && text(event, "text").split(':').next() == Some(ask_tag)
                })
                .filter_map(|event| at_ms(text(event, "at")))
                .next_back()
                .unwrap_or(at);
            let (has_details, preview) = details_fields(text(ask, "detail"));
            let can_run = super::needs_you_command::can_run_command(text(ask, "command"));
            let (mention, reference) = if ask_tag.is_empty() {
                let m = mention_of(item);
                (m.clone(), m)
            } else {
                question_links(state, text(ask, "text"), &[ask_tag.to_string()])
            };
            let mut row = json!({
                "key": key,
                "kind": "ask",
                "tag": ask_tag,
                "status": card["status"],
                "title": card["title"],
                // Its title's links (`#562`, a Markdown link) as runs the renderers draw, or null.
                "titleRuns": crate::questions::form_links::word_runs(text(ask, "text")),
                "body": card["body"],
                // An ask with a longer explanation (`item ask --detail`) shows Details on its row
                // and its answers only in the panel that opens under the detail; one without keeps
                // its answers on the row (`details_fields`).
                "details": has_details,
                "preview": preview,
                "hasDetail": has_detail(text(ask, "detail")),
                "age": card["age"],
                // The line under it names only its own item (`chips`); whether it holds that item
                // up is the row's mark. Other items that wait on its answer follow (`waitedBy`).
                //
                // CDXC:Coordinators 2026-11-10 DECISION:
                // User, picking on the dock item line page (footer-page.html) after a line read
                // "<item> · <item> waits on this": "C. Only the name", other items that wait "B.
                // Name it when it is one, count when it is more", and "A. One line: the name is
                // cut" when it does not fit.
                "detail": [],
                "waitedBy": waited_by(&items, item, ask_tag),
                "itemPills": item_pills(&items, item, ask_tag),
                "buttons": card["buttons"],
                // Its answers are ticked in one Choices menu and sent together (`ask_buttons`).
                "multiple": ask["multiple"] == true,
                "busy": card["busy"],
                // A command to run, from `ghostex needs-you add --command` or
                // `ghostex coordinator item ask --command`: rendered as the command strip with
                // Copy and "Run it" when allowlisted (`extras::needs_you_command`).
                "command": text(ask, "command"),
                "runCommand": if can_run {
                    super::needs_you_command::run_action(&key, text(item, "ref"), ask_tag)
                } else {
                    Value::Null
                },
                "stopCommand": if can_run {
                    super::needs_you_command::stop_action(&key, text(item, "ref"), ask_tag)
                } else {
                    Value::Null
                },
                "commandRun": super::needs_you_command::current_run(state, &key),
                // The words sent from here as its Reply, which its Reply button shows until gxserver
                // settles it (an answer picked from its buttons is marked on that button instead).
                "replied": replied_words(ask, state.extras.panels.board_answer_for(&key, ask_version)),
                "reply": { "item": text(item, "ref"), "key": key, "tag": ask_tag, "name": reply_name(text(ask, "text")) },
                // Its question, by its words (`item_references.rs`); its item when it has no tag.
                "mention": mention,
                "reference": reference,
                "dismiss": card["cancel"],
                "markAnswered": card["markAnswered"],
                "snooze": card["snooze"],
                "chips": card["chips"],
                "needs": true,
            });
            row["showInChat"] = show_in_chat(&turns, asked_in, &key);
            row["context"] = context_of(ask);
            // If an ask (e.g. from an older server) links a Live page that is not already open in
            // Pings, expose the floating card's native "Open Live page" button in its footer
            // (CDXC:Coordinators 2026-12-15 DECISION on G6vgz.Q1609).
            if let Some(url) = first_live_page_url(text(ask, "detail"))
                .or_else(|| first_live_page_url(text(ask, "text")))
            {
                row["statusAction"] = super::inbox_statuses::status_action("Open Live page", &url);
            }
            // Only a reminder (re-filed by Ghostex, or back from a snooze): a clock (`reminder_of`).
            if reminder_of(ask, &key, state, now_ms) {
                row["reminder"] = json!(true);
            }
            if is_snoozed {
                let back = snooze_end(ask, &key, state);
                row["snooze"] = Value::Null;
                // When it is back, in the age's place.
                row["age"] = json!(back_in(back, now_ms));
                row["unsnooze"] = json!({
                    "type": "unsnoozeWorkAsk",
                    "key": key,
                    "item": text(item, "ref"),
                    "ask": ask_tag,
                });
                snoozed_rows.push((back, row));
                continue;
            }
            needs.push((now_ms - at > DAY_MS, at, row));
        }
    }
    // Q4684 A: recently answered transcript forms, pages and one-click questions for the "Handled" drawer.
    // Status (`seen_only`) pages are emitted once by `inbox_statuses::read_rows` (W172) so they
    // never duplicate under both `answered:questions:<id>` and `answered:status:<id>`.
    for asker in state.transcript_view.askers.iter() {
        if !asker.answered || asker.obsolete || asker.seen_only {
            continue;
        }
        let Some(at) =
            crate::questions::later::page_settled_at(state, &asker.id, now_ms).or(asker.at)
        else {
            continue;
        };
        if now_ms - at > super::recent_answers::RECENT_KEPT_MS {
            continue;
        }
        let title = if asker.title.is_empty() {
            "Questions"
        } else {
            asker.title.as_str()
        };
        let key = format!("answered:questions:{}", asker.id);
        let show = if asker.message_id.is_empty() {
            Value::Null
        } else {
            json!({ "type": "showInChat", "messageId": asker.message_id, "target": asker.id })
        };
        // The icon its open row had: a page, a form, or a one-click question (`row_mark`).
        let page = matches!(
            asker.kind,
            crate::transcript::open_questions::AskerKind::Page
        );
        let ask_kind = if page {
            "page"
        } else if !asker.message_id.is_empty()
            && one_click(state, &asker.message_id, &asker.id).is_some()
        {
            "question"
        } else {
            "form"
        };
        answered_rows.push((
            at,
            json!({
                "key": key,
                "kind": "answered",
                "askKind": ask_kind,
                "title": title,
                "outcome": "",
                "age": crate::transcript::message_time::age_label(now_ms, at),
                "at": at,
                // Its read-only view is itself: a page opens locked with the reader's picks and
                // notes (server/src/visual_pages/serve.rs), a form in the Resources modal, read
                // only once answered (questions/resource_modal.rs).
                "open": open_resource(state, asker),
                "showInChat": show,
            }),
        ));
    }
    // CDXC:Coordinators 2026-12-09 DECISION: User (Q1034 "Make Dismiss undoable"): a form or
    // question page the reader dismissed waits in Recent like a Not needed to-do, with Mark as
    // unread (`markInboxUnread {pageId}`, questions/later.rs `mark_unread`), which brings it back
    // to the Inbox and tells the agent it is open again when it was already told of the Dismiss.
    let removed = crate::questions::later::removed_ids(state);
    for asker in state.transcript_view.askers.iter() {
        if asker.answered || asker.obsolete || asker.seen_only || !removed.contains(&asker.id) {
            continue;
        }
        let Some(at) =
            crate::questions::later::page_settled_at(state, &asker.id, now_ms).or(asker.at)
        else {
            continue;
        };
        if now_ms - at > super::recent_answers::RECENT_KEPT_MS {
            continue;
        }
        let page = matches!(
            asker.kind,
            crate::transcript::open_questions::AskerKind::Page
        );
        let key = format!("dismissed:questions:{}", asker.id);
        let show = if asker.message_id.is_empty() {
            Value::Null
        } else {
            json!({ "type": "showInChat", "messageId": asker.message_id, "target": asker.id })
        };
        answered_rows.push((
            at,
            json!({
                "key": key,
                "kind": "answered",
                "askKind": if page { "page" } else { "form" },
                "title": if asker.title.is_empty() { "Questions" } else { asker.title.as_str() },
                "outcome": "Dismissed",
                "age": crate::transcript::message_time::age_label(now_ms, at),
                "at": at,
                "open": open_resource(state, asker),
                "showInChat": show,
                "markUnread": { "type": "markInboxUnread", "pageId": asker.id },
            }),
        ));
    }
    // Every Needs you line of work with no open question, with its Done and Reply.
    for item in &items {
        let Some(key) = done_answer_key(item) else {
            continue;
        };
        if item_covered_by_open_live_page(state, item) {
            continue;
        }
        // Done pressed here: it leaves at once, as an answered ask does (CDXC:SessionChat
        // 2026-12-07 in `needs_you::rows_split`); a refused Done takes the pick back and it returns.
        if state.extras.panels.board_answer_for(&key, "").is_some() {
            continue;
        }
        let at = at_ms(text(item, "at")).unwrap_or(now_ms);
        let card = dock_item_card(item, now_ms, None);
        let changed_at = item["history"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|event| at_ms(text(event, "at")))
            .max()
            .unwrap_or(at);
        let escalated_tag = text(item, "escalatedAsk");
        let detail_line = if !escalated_tag.is_empty() {
            format!("Waiting on your pick on question {escalated_tag} for over 24 hours.")
        } else {
            card["line"].as_str().unwrap_or_default().to_string()
        };
        let mut row = json!({
            "key": key,
            "kind": "item",
            "status": "needs",
            "title": card["title"],
            "age": card["age"],
            "detail": [detail_line],
            "buttons": [done_button(item, &key)],
            "busy": false,
            "reply": { "item": text(item, "ref"), "key": key, "tag": "", "name": reply_name(text(item, "title")) },
            "mention": mention_of(item),
            "reference": mention_of(item),
            "chips": card["chips"],
            "needs": true,
        });
        if !escalated_tag.is_empty() {
            row["escalatedAsk"] = json!(escalated_tag);
            row["preview"] = json!(format!(
                "Waiting on your pick on question {escalated_tag} for over 24 hours."
            ));
        }
        // gxserver's 24-hour escalation of a question wait only reminds of a question the user
        // already has: a clock (`reminder_of`).
        if item["reminder"] == true {
            row["reminder"] = json!(true);
        }
        row["showInChat"] = show_in_chat(&turns, changed_at, &key);
        needs.push((now_ms - at > DAY_MS, at, row));
    }
    // Every Needs you item or loose thread whose attached thread genuinely needs the user
    // (permission approval, folder trust, sign-in, or exhausted account pool): derived from the
    // thread's actual wait reason with a direct Open action, never item.now or Done (Q4477).
    for item in &items {
        if text(item, "status") != "needs" {
            continue;
        }
        let Some(thread) = waiting_user_thread(item) else {
            continue;
        };
        // A local worker's secret card is already forwarded straight above the chat box
        // (extras/secret_requests.rs): skip adding a redundant "Open thread" row in the Inbox dock.
        if text(thread, "waitKind") == "secret"
            && text(thread, "serverId").is_empty()
            && crate::extras::secret_requests::has_open_forwarded_from(
                state,
                text(thread, "projectId"),
                text(thread, "sessionId"),
            )
        {
            continue;
        }
        let at = at_ms(text(item, "at")).unwrap_or(now_ms);
        let row = thread_wait_dock_row(item, thread, turns, now_ms);
        needs.push((now_ms - at > DAY_MS, at, row));
    }
    // Then every blocked line of work no holding ask already stands for (none from a server since
    // 2026-11-20, which derives Blocked only from a holding ask; an older server's stuck thread),
    // and what the newest turn finished: a finished row leaves after the next turn, or with its x.
    for item in items
        .iter()
        .filter(|item| text(item, "status") == "blocked")
    {
        if item["asks"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|ask| ask["open"] == true && ask["holds"] == true)
        {
            continue;
        }
        let at = at_ms(text(item, "at")).unwrap_or(0);
        later.push((at, work_row(item, &turns, now_ms, None)));
    }
    // Recently settled relayed approvals keep shield-check / shield-x in the Recent drawer.
    for card in &super::relayed_approvals::relayed_cards(state) {
        let card_key = text(card, "key");
        if card_key.is_empty() {
            continue;
        }
        let status = text(card, "status");
        if !matches!(status, "answeredHere" | "answeredInThread") {
            continue;
        }
        let Some(at) = at_ms(text(card, "settledAt")) else {
            continue;
        };
        if now_ms - at > super::recent_answers::RECENT_KEPT_MS {
            continue;
        }
        let key = format!("answered:approval:{card_key}");
        let answer = text(card, "answer").trim();
        let denied = crate::extras::relayed_approvals::tone_of(answer, false) == "deny";
        let (header, title, source, code, _, _) = crate::extras::relayed_approvals::body(card);
        // Its read-only view: what was asked (who asked, where) and the command, as plain
        // text, never Markdown (a command's own backticks would close a code block).
        let asked = [header.trim(), source.trim()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let first_code = code
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default();
        let title = match (title.trim(), first_code) {
            ("", "") => "Approval".to_string(),
            ("", code) => code.to_string(),
            (title, "") => title.to_string(),
            (title, code) => format!("{title} \u{b7} {code}"),
        };
        let outcome = super::recent_answers::outcome(answer);
        let mut row = json!({
            "key": key,
            "kind": "answered",
            "askKind": "approval",
            "status": if denied { "denied" } else { "approved" },
            "title": title,
            "outcome": outcome,
            "age": crate::transcript::message_time::age_label(now_ms, at),
            "at": at,
            "readOnly": {
                "choices": [],
                "said": "",
                "answer": answer,
                "asked": asked,
                "command": code.trim(),
            },
        });
        row["showInChat"] = show_in_chat(turns, at, &key);
        answered_rows.push((at, row));
    }
    // Finished items from the newest turn join recently handled asks/approvals/to-dos inside the
    // collapsed Recent drawer at the bottom of the Inbox (below Snoozed), newest first, with
    // "Archive all" inside.
    //
    // CDXC:Coordinators 2026-11-24 DECISION:
    // User: combine the Handled and Done drawers into one collapsed "Recent" drawer (green
    // circle-check header icon, dropped 2026-12-13: CDXC:Coordinators on native_chat dock_group_label;
    // ordered after Snoozed), sorted newest first, keeping each row's
    // distinct icon and right-side content, with "Archive all" archiving everything in Recent.
    let newest_turn = turns.len().checked_sub(1);
    let mut done_entries: Vec<(i64, Value)> = Vec::new();
    for item in items
        .iter()
        .filter(|item| text(item, "status") == "finished")
    {
        let Some(done_at) = item["history"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|event| text(event, "kind") == "done")
            .filter_map(|event| at_ms(text(event, "at")))
            .max()
        else {
            continue;
        };
        let turn = turn_of(&turns, done_at);
        if turn.is_none() || turn != newest_turn {
            continue;
        }
        let key = format!(
            "work-dock:{}:{}:done",
            text(item, "ref"),
            turns[turn.unwrap_or(0)].id
        );
        done_entries.push((done_at, work_row(item, &turns, now_ms, Some(key))));
    }
    // Q4682 C: group duplicate rows sharing a Q-tag or pageId under one expandable row.
    let needs = group_duplicate_rows(needs);
    // The pages that ask nothing leave the asks for their own Statuses section, and an opened one
    // goes to Recent (`inbox_statuses`, which holds the user's decision).
    let (mut needs, statuses, opened_statuses) =
        super::inbox_statuses::split(state, context, needs);
    let read_statuses = super::inbox_statuses::read_rows(state, context, &opened_statuses);
    answered_rows.extend(opened_statuses);
    answered_rows.extend(read_statuses);
    needs.sort_by(|left, right| left.0.cmp(&right.0).then(right.1.cmp(&left.1)));
    later.sort_by(|left, right| right.0.cmp(&left.0));
    done_entries.sort_by(|left, right| right.0.cmp(&left.0));
    // The approval the agent waits on, and the one just answered, lead (`dock_approvals`).
    let mut rows: Vec<Value> = crate::extras::dock_approvals::rows(state)
        .into_iter()
        .chain(needs.into_iter().map(|(_, _, row)| row))
        .chain(later.into_iter().map(|(_, row)| row))
        .collect();
    // Autopilot's line on the approval it is looking at (`autopilot_card::line`).
    if let Some(line) = crate::extras::autopilot_card::line(state, context) {
        for row in rows.iter_mut().filter(|row| row["kind"] == "approval") {
            row["autopilot"] = line.clone();
        }
    }
    // Q4684 A: mark unread vs opened rows consistently for every renderer.
    for row in &mut rows {
        let unread = row["needs"] == true && row["opened"] != true && row["settled"] != true;
        row["unread"] = json!(unread);
    }
    // Pings marked read keep their row and lose only their unread look (`inbox_pings`).
    super::inbox_pings::mark_read(state, &mut rows);
    // Soonest back first.
    snoozed_rows.sort_by_key(|(back, _)| *back);
    let snoozed_rows: Vec<Value> = snoozed_rows.into_iter().map(|(_, row)| row).collect();
    // Newest answered first, deduplicated: the last 24 hours (`recent_answers`).
    answered_rows.sort_by(|left, right| right.0.cmp(&left.0));
    let mut seen_answered = std::collections::BTreeSet::new();
    let answered_entries: Vec<(i64, Value)> = answered_rows
        .into_iter()
        .filter(|(_, row)| seen_answered.insert(text(row, "key").to_string()))
        .take(super::recent_answers::RECENT_MAX)
        .collect();
    // Combined Recent drawer: finished work items + recently handled asks/approvals/to-dos, newest first.
    let mut recent_entries: Vec<(i64, Value)> = done_entries
        .iter()
        .cloned()
        .chain(answered_entries.iter().cloned())
        .collect();
    recent_entries.sort_by(|left, right| right.0.cmp(&left.0));
    let recent_rows: Vec<Value> =
        super::recent_answers::trim(recent_entries.into_iter().map(|(_, row)| row).collect());
    let done_rows: Vec<Value> = done_entries.into_iter().map(|(_, row)| row).collect();
    // The last Seen, Not needed or Clear Inbox press while it can be undone: each renderer shows
    // one small toast per `id` at the bottom of the window, for the time left, with Undo.
    let undo_toast = state
        .extras
        .panels
        .last_mark_all_read
        .as_ref()
        .filter(|undo| undo.expires_at_ms > now_ms)
        .map(|undo| {
            json!({
                "id": undo.id,
                "label": undo.label,
                "undoLabel": "Undo",
                "remainingMs": undo.expires_at_ms - now_ms,
                "command": { "type": "undoMarkAllInboxRead", "id": undo.id },
            })
        })
        .unwrap_or(Value::Null);
    // The Live pages the user asked for that are not shown yet (`being_built`).
    let being_built = super::being_built::dock_value(state, context);
    let statuses: Vec<Value> = statuses.into_iter().map(|(_, row)| row).collect();
    // What Catch up goes through after the pings: everything under Finished, pages and to-do
    // style statuses alike (`inbox_catch_up::caught_up_statuses`).
    let catch_up_statuses = super::inbox_catch_up::caught_up_statuses(&statuses);
    if rows.is_empty()
        && statuses.is_empty()
        && recent_rows.is_empty()
        && snoozed_rows.is_empty()
        && undo_toast.is_null()
        && being_built.is_null()
        // A Catch up run keeps the dock to show its end card (inbox_catch_up.rs).
        && !state.extras.panels.inbox_catch_up.open
    {
        return Value::Null;
    }
    // Hidden by the reader: stays hidden until shown again or a row not present when hidden arrives.
    let hidden = state
        .extras
        .panels
        .work_dock_hidden
        .as_ref()
        .is_some_and(|keys| rows.iter().all(|row| keys.contains(text(row, "key"))))
        && !rows.iter().any(|row| text(row, "kind") == "approval");
    // Clear Inbox, in the Inbox header's ⋯ menu: every row that asks nothing in the main list
    // (pages that only wait to be seen and plain to-dos with only Done)
    // marked Seen and Not needed at once, with the same Undo toast. Rows with questions stay. The
    // Recent drawer clears itself (answered rows after `recent_answers::RECENT_KEPT_MS`, finished work after the
    // next turn) and has no archive of its own.
    //
    // CDXC:Coordinators 2026-11-25 DECISION:
    // User (Q4915, Q4932): Archive stays on Inbox rows only, the Recent drawer loses its Archive
    // all, and Archive all moves to a new ⋯ menu in the Inbox header, "named correct so people
    // understand wtf is archive and that it wont get rid of ones that are seen", with an Undo for
    // all of them. Supersedes Q4685 A's Mark all read under the list and its "Archived N · Undo" row.
    let mut clear_page_ids: Vec<String> = Vec::new();
    let mut clear_todo_tags: Vec<String> = Vec::new();
    for row in &rows {
        if row["seenOnly"] == true {
            let id = text(row, "pageId");
            if !id.is_empty() {
                clear_page_ids.push(id.to_string());
            }
        } else if row["needsYou"] == true {
            let buttons = row["buttons"].as_array().map_or(&[][..], Vec::as_slice);
            let only_done =
                buttons.is_empty() || (buttons.len() == 1 && text(&buttons[0], "label") == "Done");
            let tag = text(row, "tag");
            if only_done && !tag.is_empty() {
                clear_todo_tags.push(tag.to_string());
            }
        }
    }
    // Clear Inbox clears the statuses too: the pages and the to-do style ones.
    clear_page_ids.extend(
        statuses
            .iter()
            .map(|row| text(row, "pageId").to_string())
            .filter(|id| !id.is_empty()),
    );
    let clear_status_ids: Vec<String> = statuses
        .iter()
        .map(|row| text(row, "statusId").to_string())
        .filter(|id| !id.is_empty())
        .collect();
    // And every unread ping is marked read, as Pings' own Mark all as read does.
    //
    // CDXC:Coordinators 2026-12-12 DECISION:
    // User (Q1367, "Rename Clear Inbox and include pings"): Clear Inbox becomes Mark everything as
    // read, stays in the Inbox header's ⋯, and dims the pings too, with one toast and one Undo.
    let clear_ping_keys = super::inbox_pings::unread_keys(&rows);
    let clear_inbox = if clear_page_ids.is_empty()
        && clear_todo_tags.is_empty()
        && clear_status_ids.is_empty()
        && clear_ping_keys.is_empty()
    {
        Value::Null
    } else {
        json!({
            "label": "Mark everything as read",
            "hint": clear_inbox_hint(
                clear_page_ids.len() + clear_status_ids.len(),
                clear_todo_tags.len(),
                clear_ping_keys.len(),
            ),
            "count": clear_page_ids.len() + clear_status_ids.len() + clear_todo_tags.len() + clear_ping_keys.len(),
            "command": {
                "type": "markAllInboxRead",
                "pageIds": clear_page_ids,
                "todoTags": clear_todo_tags,
                "statusIds": clear_status_ids,
                "pingKeys": clear_ping_keys,
                // A bulk press keeps its Undo toast (extras/actions.rs, Q4931).
                "undo": true,
            },
        })
    };
    let blocked_rows: Vec<Value> = rows
        .iter()
        .filter(|row| {
            row["settled"] != true
                && (text(row, "status") == "blocked" || text(row, "kind") == "blocked")
        })
        .cloned()
        .collect();
    // The Pings header over the rows: its fold, Snooze all and Mark all read (`inbox_pings`); a
    // renderer from before it draws the rows with no header.
    let pings = super::inbox_pings::section(state, &rows);
    let ping_count = super::inbox_pings::unread_count(state, &rows);
    json!({
        "rows": rows,
        "pings": pings,
        "blocked": {
            "count": blocked_rows.len(),
            "rows": blocked_rows,
        },
        "hidden": hidden,
        "limit": 4,
        "phoneLimit": 3,
        "more": { "type": "showCoordinatorBoardGroup", "group": "needs" },
        "clearInbox": clear_inbox,
        "undoToast": undo_toast,
        "recent": recent_rows,
        // How many of `recent` the drawer shows; "See all answers" opens the rest in the history
        // window (`recent_answers`).
        "recentShown": super::recent_answers::RECENT_SHOWN,
        "done": done_rows,
        "snoozed": snoozed_rows,
        // The Statuses section under the asks, `null` with none (`inbox_statuses::section`); a
        // renderer from before it draws nothing for it.
        "statuses": super::inbox_statuses::section(state, &statuses),
        // The header's Catch up button, and the run while it is open (`inbox_catch_up`).
        "catchUpButton": super::inbox_catch_up::button(&rows, &catch_up_statuses),
        "catchUp": super::inbox_catch_up::value(state, context, &rows, &catch_up_statuses),
        // How many statuses are unread: the header's gray number beside the pings.
        "statusCount": statuses.len(),
        // The open Inbox's line where the pings were once nothing is left to answer or read
        // (`inbox_fold::caught_up`); `null` while something is. A renderer from before it draws
        // nothing for it.
        "caughtUp": super::inbox_fold::caught_up(&rows, &statuses),
        // How many pings count: the header's pink number on a chat with no board, less the
        // pings marked read (`inbox_pings::unread_count`). A renderer from before it counts the
        // rows itself.
        "pingCount": ping_count,
        // The Being built row and the list it opens, `null` when nothing is coming
        // (`being_built::dock_value`); a renderer from before it draws nothing for it.
        "beingBuilt": being_built,
        // Every renderer reads `recent` (the answered rows were its copy, read only when `recent`
        // was missing); left empty so a day of answers is not carried twice.
        "answered": [],
    })
}

/// The line under Mark everything as read: what it does to which rows, and that nothing is deleted.
fn clear_inbox_hint(pages: usize, todos: usize, pings: usize) -> String {
    let count = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    let parts: Vec<String> = [
        (pings > 0).then(|| format!("{} read", count(pings, "ping", "pings"))),
        (pages > 0).then(|| format!("{} seen", count(pages, "status", "statuses"))),
        (todos > 0).then(|| format!("{} not needed", count(todos, "to-do", "to-dos"))),
    ]
    .into_iter()
    .flatten()
    .collect();
    let what = match parts.as_slice() {
        [] => String::new(),
        [one] => format!("Marks {one}."),
        [first, second] => format!("Marks {first} and {second}."),
        [first, rest @ .., last] => format!("Marks {first}, {} and {last}.", rest.join(", ")),
    };
    let kept = if pages > 0 {
        " Questions stay. Nothing is deleted: seen pages stay in Resources."
    } else {
        " Questions stay. Nothing is deleted."
    };
    format!("{what}{kept}")
}

/// Whether `haystack` references any page id in `page_ids` (via `/visual/<id>` or `/p/<id>`).
fn text_references_any_page(haystack: &str, page_ids: &std::collections::BTreeSet<String>) -> bool {
    let lower = haystack.to_ascii_lowercase();
    page_ids
        .iter()
        .any(|id| lower.contains(&format!("/visual/{id}")) || lower.contains(&format!("/p/{id}")))
}

/// Whether `ask` references any page id in `page_ids` (via `/visual/<id>` or `/p/<id>` in steps,
/// detail or text).
fn ask_references_any_page(ask: &Value, page_ids: &std::collections::BTreeSet<String>) -> bool {
    let haystack = format!(
        "{}\n{}\n{}",
        text(ask, "steps"),
        text(ask, "detail"),
        text(ask, "text")
    );
    text_references_any_page(&haystack, page_ids)
}

/// Extracts dedupe keys (Q-tags and pageIds) for a dock row (Q4682 C).
fn row_dedupe_keys(row: &Value) -> Vec<String> {
    let mut keys = Vec::new();
    let mut push_page = |raw: &str| {
        let page_id = raw.trim().to_ascii_lowercase();
        if !page_id.is_empty() {
            let k = format!("page:{page_id}");
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
    };
    push_page(text(row, "pageId"));
    let key = text(row, "key");
    if text(row, "kind") == "item" || key.starts_with("work-done:") || key.starts_with("work-ask:")
    {
        for chip in row["chips"].as_array().into_iter().flatten() {
            if let Some(id) = visual_page_id_of(text(&chip["command"], "href")) {
                push_page(&id);
            }
        }
    }
    let mut push_tag = |raw: &str| {
        let t = raw.trim().to_ascii_uppercase();
        if t.strip_prefix('Q')
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
        {
            let k = format!("tag:{t}");
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
    };
    push_tag(text(row, "tag"));
    push_tag(text(row, "escalatedAsk"));
    for tag in row["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        push_tag(tag);
    }
    for part in text(&row["reply"], "tag").split_whitespace() {
        push_tag(part);
    }
    if let Some(tag) = key.strip_prefix("needs-you:") {
        push_tag(tag);
    } else if let Some(rest) = key.strip_prefix("work-ask:") {
        if let Some((_, tag)) = rest.rsplit_once(':') {
            push_tag(tag);
        }
    }
    keys
}

/// Richness rank for choosing the primary row of a duplicate group (Q4682 C):
/// Live page > form > one-click question > work ask > session to-do.
fn row_richness(row: &Value) -> u8 {
    if row["page"] == true {
        4
    } else if text(row, "kind") == "form" {
        3
    } else if text(row, "kind") == "question" {
        2
    } else if text(row, "key").starts_with("work-ask:") {
        1
    } else {
        0
    }
}

/// Concise source label shown when expanding a grouped duplicate row (Q4682 C).
fn duplicate_source_label(row: &Value) -> String {
    let key = text(row, "key");
    let tag = text(row, "tag");
    let title = text(row, "title");
    if key.starts_with("work-ask:") {
        let item_name = row["chips"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| text(c, "kind") == "item")
            .map(|c| text(c, "label"))
            .unwrap_or_default();
        match (item_name.is_empty(), tag.is_empty()) {
            (false, false) => format!("Work ask: {item_name} ({tag})"),
            (false, true) => format!("Work ask: {item_name}"),
            (true, false) => format!("Work ask: {title} ({tag})"),
            (true, true) => format!("Work ask: {title}"),
        }
    } else if key.starts_with("work-done:") {
        format!("Work item: {title}")
    } else if key.starts_with("needs-you:") {
        if tag.is_empty() {
            format!("To-do: {title}")
        } else {
            format!("To-do: {title} ({tag})")
        }
    } else if row["page"] == true {
        format!("Live page: {title}")
    } else if text(row, "kind") == "form" {
        format!("Form: {title}")
    } else {
        title.to_string()
    }
}

/// Q4682 C: groups duplicate rows sharing a Q-tag or pageId under one expandable row.
fn group_duplicate_rows(rows: Vec<(bool, i64, Value)>) -> Vec<(bool, i64, Value)> {
    let n = rows.len();
    if n <= 1 {
        return rows;
    }
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut first_for_key: BTreeMap<String, usize> = BTreeMap::new();
    for (idx, (_, _, row)) in rows.iter().enumerate() {
        for dk in row_dedupe_keys(row) {
            if let Some(&other) = first_for_key.get(&dk) {
                let ra = find(&mut parent, idx);
                let rb = find(&mut parent, other);
                if ra != rb {
                    parent[ra] = rb;
                }
            } else {
                first_for_key.insert(dk, idx);
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for idx in 0..n {
        let root = find(&mut parent, idx);
        groups.entry(root).or_default().push(idx);
    }
    let mut slots: Vec<Option<(bool, i64, Value)>> = rows.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(groups.len());
    for (_, indices) in groups {
        if indices.len() == 1 {
            if let Some(entry) = slots[indices[0]].take() {
                out.push(entry);
            }
            continue;
        }
        // Pick the richest row (tie-break by newest `at`).
        let best_idx = *indices
            .iter()
            .max_by_key(|&&i| {
                let entry = slots[i].as_ref().unwrap();
                (row_richness(&entry.2), entry.1)
            })
            .unwrap();
        let (mut sinks, mut newest_at, mut primary) = slots[best_idx].take().unwrap();
        let mut duplicates = Vec::new();
        for i in indices {
            if i == best_idx {
                continue;
            }
            if let Some((other_sinks, other_at, mut secondary)) = slots[i].take() {
                sinks = sinks && other_sinks;
                newest_at = newest_at.max(other_at);
                secondary["sourceLabel"] = json!(duplicate_source_label(&secondary));
                duplicates.push(secondary);
            }
        }
        if !duplicates.is_empty() {
            primary["sourcesCount"] = json!(1 + duplicates.len());
            primary["duplicates"] = Value::Array(duplicates);
        }
        out.push((sinks, newest_at, primary));
    }
    out
}

/// How long after an ask is settled its outcome stays in [`settled_asks`].
const SETTLED_KEPT_MS: i64 = 3_600_000;

/// The asks settled in the last hour, by dock row key (`work-ask:<item>:<tag>`): `"answered"`
/// (an answer, a Reply or Mark done) or `"withdrawn"` (the coordinator's `--withdraw`, or the item
/// dropped or done with the ask still open). An ask's floating panel reads it when its row leaves
/// the dock while it is open, to say how it went (native_chat/dock_ask_modal.rs). An object,
/// empty when none.
///
/// CDXC:Coordinators 2026-11-14 DECISION:
/// User, after the coordinator settled an ask open in the floating panel and the panel's empty
/// glass stayed over the chat: "when question is marked as answered give a toast at least that it
/// has been answered, and always close the bg when u close the question". The panel closes whole
/// and a toast says "Answered" or "Withdrawn".
pub fn settled_asks(state: &ChatState, context: &ChatContext) -> Value {
    let now_ms = context.now_millis();
    let mut out = serde_json::Map::new();
    let items =
        crate::extras::work_source::work_of(state).and_then(|work| work["items"].as_array());
    for item in items.into_iter().flatten() {
        for ask in item["asks"].as_array().into_iter().flatten() {
            if ask["open"] == true {
                continue;
            }
            let Some(at) = at_ms(text(ask, "settledAt")) else {
                continue;
            };
            if now_ms - at > SETTLED_KEPT_MS {
                continue;
            }
            let key = format!("work-ask:{}:{}", text(item, "ref"), text(ask, "tag"));
            let how = if ask["withdrawn"] == true {
                "withdrawn"
            } else {
                "answered"
            };
            out.insert(key, json!(how));
        }
    }
    Value::Object(out)
}

/// A Work panel row's actions for its opened card, the same as the dock's opened row: an ask's
/// Reply, Show in chat, Dismiss and Snooze; any other line of work's Show in chat. `null` for none.
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User: "WE MUST HAVE REPLY BUTTON FOR NEEDS YOU STUFF", for every needs-you item wherever it is
/// drawn: the dock, the Work panel and Columns open to the same actions.
pub fn panel_actions(state: &ChatState, context: &ChatContext, row: &Value) -> Value {
    panel_actions_with(state, context, row, &turns_for_work(state))
}

/// [`panel_actions`], over turns the caller already read: the Work panel asks this of every row
/// it builds (`coordinator_board.rs`), and a walk of the chat per row was most of its cost.
pub fn panel_actions_with(
    state: &ChatState,
    context: &ChatContext,
    row: &Value,
    turns: &[Turn],
) -> Value {
    let Some(items) = crate::extras::work_source::work_of(state)
        .and_then(|work| work.get("items"))
        .and_then(Value::as_array)
    else {
        return Value::Null;
    };
    let reference = text(row, "ref");
    let Some(item) = items.iter().find(|item| text(item, "ref") == reference) else {
        return Value::Null;
    };
    let now_ms = context.now_millis();
    if row["askRow"] == true {
        let tag = text(row, "ask");
        let Some(ask) = item["asks"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|ask| text(ask, "tag") == tag && ask["open"] == true)
        else {
            return Value::Null;
        };
        let key = format!("work-ask:{reference}:{tag}");
        let ask_version = text(ask, "askedAt");
        let at = at_ms(ask_version).unwrap_or(now_ms);
        let picked = state.extras.panels.board_answer_for(&key, ask_version);
        let card = ask_card(item, ask, picked, at, now_ms, context);
        let asked_in = item["history"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|event| {
                text(event, "kind") == "ask" && text(event, "text").split(':').next() == Some(tag)
            })
            .filter_map(|event| at_ms(text(event, "at")))
            .next_back()
            .unwrap_or(at);
        let show = show_in_chat(&turns, asked_in, &key);
        return json!({
            "reply": { "item": reference, "key": key, "tag": tag, "name": reply_name(text(ask, "text")) },
            "dismiss": card["cancel"],
            "markAnswered": card["markAnswered"],
            "snooze": card["snooze"],
            // Jump to context on its Work panel card (`context_of`).
            "context": context_of(ask),
            "showInChat": show,
        });
    }
    let changed_at = item["history"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|event| at_ms(text(event, "at")))
        .max()
        .unwrap_or(0);
    let show = show_in_chat(&turns, changed_at, text(row, "key"));
    // A Needs you item with no open question: Reply too, for anything besides its Done.
    if let Some(key) = done_answer_key(item) {
        return json!({
            "reply": { "item": reference, "key": key, "tag": "", "name": reply_name(text(item, "title")) },
            "showInChat": show,
        });
    }
    if show.is_null() {
        Value::Null
    } else {
        json!({ "showInChat": show })
    }
}

/// A form's or page's actions for its opened Work panel card, the dock's row's.
pub fn question_actions(state: &ChatState, context: &ChatContext, id: &str) -> Value {
    let key = format!("dock-questions:{id}");
    question_rows(state, context, context.now_millis())
        .into_iter()
        .map(|(_, row)| row)
        .find(|row| row["key"] == key.as_str())
        .map_or(Value::Null, |row| {
            json!({
                "reply": row["reply"],
                "open": row["open"],
                "dismiss": row["dismiss"],
                "dismissLabel": row["dismissLabel"],
                "markAnswered": row["markAnswered"],
                "snooze": row["snooze"],
                "showInChat": row["showInChat"],
            })
        })
}

/// A day, in ms: a needs-you row older than this sinks below the newer ones (`dock`).
const DAY_MS: i64 = 86_400_000;

/// The mention a work item's Mention button puts in the chat box: `[title](board:B12)`, the
/// reference a + pick inserts.
fn mention_of(item: &Value) -> String {
    if text(item, "kind") != "item" {
        return String::new();
    }
    crate::transcript::item_references::work_item_link(text(item, "title"), text(item, "ref"))
        .unwrap_or_default()
}

/// A question's two links for a row's menu (`transcript/item_references.rs`): Reference in chat's
/// (`mention`, the tags alone) and Copy reference's (`reference`, the chat's session first, so a
/// paste in another chat still names this chat's question). Empty without a tag.
pub(crate) fn question_links(state: &ChatState, title: &str, tags: &[String]) -> (String, String) {
    use crate::transcript::item_references::question_link;
    let session = state.identity.session_id.as_str();
    (
        question_link(title, None, tags).unwrap_or_default(),
        question_link(title, Some(session), tags).unwrap_or_default(),
    )
}

/// "Show in chat": the reply of the turn holding `at`, or `null` when no loaded turn does. It
/// scrolls only when pressed (`showInChat`), the one deliberate exception to "nothing scrolls".
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User: "i think we should have jump to reference to jump to the place it was asked if i want to
/// see more from the agent chat there", then "do this one for all of them so i can go to the turn
/// that gave me this q cuz maybe agent mentioned something in that turn end about it". Every row's
/// expanded card has it: an ask's goes to the reply of the turn that asked it, a form's or page's
/// to the reply that sent it, any other line of work's to the latest turn that changed it.
fn show_in_chat(turns: &[Turn], at: i64, target: &str) -> Value {
    match turn_of(turns, at).and_then(|turn| turns[turn].anchor.clone()) {
        Some(anchor) => json!({ "type": "showInChat", "messageId": anchor, "target": target }),
        None => Value::Null,
    }
}

/// A Needs you row's Jump to context: what opens the chat that asked it, when that is not the chat
/// on screen. Today only a thread's to-do (`ghostex needs-you add` in a coordinator's thread,
/// gxserver's `fromThread`) is: it opens that thread's chat, at its newest messages where it
/// asked. `null` for every other row, which keeps Show in chat in its menu (`showInChat`).
///
/// CDXC:Coordinators 2026-11-20 DECISION:
/// User, picking the clear-questions page's bundle A (Q4255) with a note: "At least when we have
/// such questions on regular threads we should have a button to jump to context." Every Needs you
/// row that came from a chat (answer links, forms, pages, item asks, a thread's questions) has a
/// Jump to context icon button beside Details and Reply, in the dock, the Work panel and the phone.
///
/// CDXC:Coordinators 2026-11-20 DECISION:
/// User, of Live page rows with Details, Reply and the jump button: "I don't want jump to context
/// shown here, should be only shown when needed", then picked A on the jump-context page (Q4263):
/// the button shows only when the asking message is in another chat than the one on screen. A
/// page or form opens its own content, and an ask's, a one-click question's or the chat's own
/// to-do's message is in the chat the dock belongs to, so those keep Show in chat in their menus.
/// Supersedes the part above that put it on every row.
pub(crate) fn context_of(ask: &Value) -> Value {
    let thread = &ask["fromThread"];
    if !text(thread, "sessionId").is_empty() {
        return json!({
            "type": "openCoordinatorThread",
            "serverId": text(thread, "serverId"),
            "projectId": text(thread, "projectId"),
            "sessionId": text(thread, "sessionId"),
        });
    }
    Value::Null
}

/// A blocked or just-finished line of work's dock row (`done_key`: the finished row's, with the x
/// that dismisses it).
fn work_row(item: &Value, turns: &[Turn], now_ms: i64, done_key: Option<String>) -> Value {
    let card = dock_item_card(item, now_ms, done_key.clone());
    let changed_at = item["history"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|event| at_ms(text(event, "at")))
        .max()
        .unwrap_or(0);
    let key = text(&card, "key").to_string();
    json!({
        "key": key,
        "kind": if done_key.is_some() { "finished" } else { "blocked" },
        "status": card["status"],
        "title": card["title"],
        "age": card["age"],
        "detail": [card["line"]],
        "buttons": [],
        "mention": mention_of(item),
        "reference": mention_of(item),
        // A finished row is never archived: the Recent drawer clears itself after the next turn.
        "dismiss": Value::Null,
        "dismissLabel": Value::Null,
        "chips": card["chips"],
        "showInChat": show_in_chat(turns, changed_at, &key),
        "needs": false,
    })
}

/// Whether a Needs you row's question has details to read before answering (`detail`, an ask's
/// `--detail` or a to-do's), and the first line of them as plain words for the Work panel card's
/// preview ("" for none). A row with details shows Details on its row instead of its answers,
/// which wait in the panel the row opens, under the details; a row without keeps its answers.
///
/// CDXC:Coordinators 2026-11-19 DECISION:
/// User: "sometimes the questions you ask in 'needs you' don't have any details under them so i
/// don't need to click on them, and in other cases i click and it just has 1 button saying 'open'
/// … somehow inform the user that there's 'Details' instead of showing them choices when they
/// can't actually make a choice without viewing details anyways", then picked "A. Details pill"
/// (Q4232): a row whose ask has a detail shows Details and Reply, its answers only in the panel;
/// a quick question keeps its answers on the row; a form's or page's row says Answer with how
/// many questions and opens them directly; a thread approval shows its command on its card. The
/// phone does the same, over the air.
/// SEE-ALSO: apps/desktop/src/app/native_chat/work_cards.rs (`dock_row_look`),
/// apps/mobile/app/src/chat/native/cards/WorkCards.tsx (`DockRow`).
///
/// CDXC:Coordinators 2026-11-20 DECISION:
/// Every question now carries a description (the clear-questions page, Q4255 "A"), so a quick
/// question would lose its one click to Details. A description of one short line
/// ([`SHORT_DESCRIPTION`] characters at most) is not Details: it shows under the title as the
/// row's second line, and the answers stay on the row. A longer one shows Details, as Q4232 chose.
///
/// CDXC:Coordinators 2026-11-25 DECISION:
/// User, of Inbox rows above the composer drawing a second, dimmer preview line under the title:
/// "sir showing 2 lines here is NOT A THING. please only show the title line for all these work
/// items in inbox!!!!" `preview` stays on the shared dock row model because Work panel Needs you
/// cards (`coordinator_board.rs` `BoardRow::dock`) read it, while Inbox renderers on desktop, web
/// and phone (`dock_row_look` with `in_dock`, phone `DockRow`) no longer draw `preview`.
///
/// CDXC:Coordinators 2026-11-25 DECISION:
/// Follows the user's "please only show the title line for all these work items in inbox" above:
/// with the second line gone, an Inbox row whose short detail (this constant or fewer characters)
/// is not Details would show that detail nowhere. So every row with any detail carries
/// `hasDetail`, and Inbox renderers (desktop and web `dock_row_look` with `in_dock`, phone
/// `DockRow`) give it the Details button beside its answers, as a long detail's row has. `details`
/// keeps its meaning, so Work panel Needs you cards, which still draw the preview line under the
/// title, do not gain a button.
pub(crate) const SHORT_DESCRIPTION: usize = 90;

/// Whether the item has any detail to read (`hasDetail` on its dock row), of any length.
pub(crate) fn has_detail(detail: &str) -> bool {
    !detail.trim().is_empty()
}

pub(crate) fn details_fields(detail: &str) -> (bool, String) {
    let detail = detail.trim();
    if detail.is_empty() {
        return (false, String::new());
    }
    let listed = ["- ", "* ", "+ ", "#", ">", "|", "```"]
        .iter()
        .any(|marker| detail.starts_with(marker));
    if !detail.contains('\n') && !listed {
        let plain = crate::questions::form_links::plain_words(detail).replace(['*', '`'], "");
        let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
        if plain.chars().count() <= SHORT_DESCRIPTION {
            return (false, plain);
        }
    }
    let line = detail
        .lines()
        .map(|line| {
            line.trim()
                .trim_start_matches(['#', '>', '-', '*', '+'])
                .trim()
        })
        .find(|line| !line.is_empty() && !line.starts_with("```"))
        .unwrap_or_default();
    let plain = crate::questions::form_links::plain_words(line).replace(['*', '`'], "");
    (true, plain.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The forms, pages and one-click questions in the chat's replies that still wait on the reader
/// (both loaded transcript rows and older entries from the session's resource index), as dock rows
/// with when they were asked. They match the Resources unanswered list (`open_questions::all_unanswered`),
/// so For later ones stay out and nothing is counted twice; one leaves the dock once every question
/// on it is answered, skipped or withdrawn.
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User: "also please let's show those inline htmls from the agent replies there docked above while
/// not answered", then, of questions asked inside a reply: "i need to scroll back to see that
/// question ... should always be shown as card ... this can be smaller just for 1 off quick
/// question". A one-click question is one compact row with its answers on it (the recommended one
/// starred) and Reply; a form of several questions, a text question or a page keeps "N questions
/// open" and Open (the answer popup, or the page). Any agent chat, not only a coordinator's.
fn question_rows(state: &ChatState, context: &ChatContext, now_ms: i64) -> Vec<(i64, Value)> {
    let _ = context;
    question_rows_of(
        state,
        crate::questions::open_questions::all_unanswered_at(state, now_ms),
        now_ms,
    )
}

/// The forms and pages snoozed until a set time (not those put off For later with no end), as
/// the dock's Snoozed rows: each with when it comes back and its Unsnooze ("Back to unanswered").
fn snoozed_question_rows(state: &ChatState, now_ms: i64) -> Vec<(i64, Value)> {
    if !crate::questions::later::has_any_later_until(state) {
        return Vec::new();
    }
    let later = crate::questions::later::later_ids_at(state, now_ms);
    let askers: Vec<crate::transcript::open_questions::Asker> =
        crate::questions::open_questions::all_waiting(state)
            .into_iter()
            .filter(|asker| later.contains(&asker.id))
            .filter(|asker| {
                crate::questions::later::later_until(state, &asker.id).is_some_and(|at| at > now_ms)
            })
            .collect();
    question_rows_of(state, askers, now_ms)
        .into_iter()
        .map(|(_, mut row)| {
            let id = text(&row, "key")
                .strip_prefix("dock-questions:")
                .unwrap_or_default()
                .to_string();
            let back = crate::questions::later::later_until(state, &id).unwrap_or(now_ms);
            row["snooze"] = Value::Null;
            // When it is back, in the age's place.
            row["age"] = json!(back_in(back, now_ms));
            row["unsnooze"] = json!({ "type": "questionForLater", "id": id, "later": false });
            (back, row)
        })
        .collect()
}

/// [`question_rows`] for these askers.
fn question_rows_of(
    state: &ChatState,
    askers: Vec<crate::transcript::open_questions::Asker>,
    now_ms: i64,
) -> Vec<(i64, Value)> {
    askers
        .into_iter()
        .map(|asker| {
            let at = asker.outside_answered_at.or(asker.at).unwrap_or(now_ms);
            let form = matches!(asker.kind, crate::transcript::open_questions::AskerKind::Form);
            let open = asker.waiting(None);
            let noun = if open == 1 { "question" } else { "questions" };
            let snooze = snooze_choices(
                |hours| json!({ "type": "snoozeQuestion", "id": asker.id, "hours": hours }),
            );
            let show_in_chat = if asker.message_id.is_empty() {
                Value::Null
            } else {
                json!({ "type": "showInChat", "messageId": asker.message_id, "target": asker.id })
            };
            let base = json!({
                "key": format!("dock-questions:{}", asker.id),
                "status": "needs",
                "title": if asker.title.is_empty() { "Questions" } else { asker.title.as_str() },
                "age": crate::transcript::message_time::age_label(now_ms, at),
                "messageId": asker.message_id,
                "tags": asker.tags,
                // A page that only waits to be seen asks no question: Seen, not Dismiss, through
                // Clear Inbox's action (`MarkAllInboxRead`) with no toast since 2026-12-08 (Recent's
                // Mark as unread brings it back); both are silent now and tell the agent with its
                // next message (server/src/session_chat_dismissed.rs).
                //
                // CDXC:Coordinators 2026-11-25 DECISION:
                // User (Q4918): the Inbox's Archive says "Seen" on a page and "Not needed" on a
                // to-do, lives only in the row's menu and the phone's swipe (Q4917). Its small
                // Undo toast went on 2026-12-08 (extras/actions.rs). Statuses (pages that
                // ask nothing) are the exception since 2026-12-06: their Seen is the row's own
                // check and they have no menu or swipe (inbox_statuses.rs, Q706).
                "dismiss": if asker.seen_only {
                    json!({ "type": "markAllInboxRead", "pageIds": [asker.id], "todoTags": [] })
                } else {
                    json!({ "type": "cancelQuestion", "id": asker.id })
                },
                "dismissLabel": if asker.seen_only { "Seen" } else { "Dismiss" },
                // A page that only waits to be seen asks nothing to answer.
                "markAnswered": if asker.seen_only { Value::Null } else { json!({ "type": "markQuestionAnswered", "id": asker.id }) },
                "snooze": snooze,
                "showInChat": show_in_chat,
                "mention": "",
                "reference": "",
                "needs": true,
            });
            let mut row = base;
            // Back from a snooze that ended: a reminder, drawn with a clock (`question_reminded`).
            // A status keeps its own gray mark.
            if !asker.seen_only && question_reminded(state, &asker.id, now_ms) {
                row["reminder"] = json!(true);
            }
            // A one-click question: its answers on the row and Reply, no Open step.
            if let Some(question) = (form && !asker.message_id.is_empty())
                .then(|| one_click(state, &asker.message_id, &asker.id))
                .flatten()
            {
                row["kind"] = json!("question");
                row["title"] = json!(question.question);
                row["buttons"] = json!(question
                    .choices
                    .iter()
                    .enumerate()
                    .map(|(index, choice)| json!({
                        "label": choice.label,
                        "recommended": choice.recommended,
                        "command": { "type": "inlineAnswer", "form": asker.id, "choice": index },
                    }))
                    .collect::<Vec<_>>());
                row["reply"] = json!({
                    "form": asker.id,
                    "tag": question.tag,
                    "name": reply_name(&question.question),
                });
                let (mention, reference) =
                    question_links(state, &question.question, &[question.tag.clone()]);
                row["mention"] = json!(mention);
                row["reference"] = json!(reference);
                row["detail"] = json!([]);
                // What it is about: the lines between it and its links, else the lines above it
                // (transcript/inline_answers.rs `context_above`), as an ask's `--detail` reads.
                let description = question.description();
                if !description.trim().is_empty() {
                    row["body"] = json!(crate::transcript::native_markdown::ask_markdown(description));
                    let (details, preview) = details_fields(description);
                    row["details"] = json!(details);
                    row["preview"] = json!(preview);
                    row["hasDetail"] = json!(true);
                }
            } else {
                row["kind"] = json!("form");
                // A Ghostex page (not a form): its mark is a page (desktop `row_mark`), a click
                // opens it, and its name carries how much it still asks (`page_count`).
                row["page"] = json!(!form);
                if !form {
                    row["pageId"] = json!(asker.id);
                    row["count"] = json!(page_count(state, &asker));
                    // The dock's Mark all read clears these (`dock_with`).
                    row["seenOnly"] = json!(asker.seen_only);
                    // Opened, it keeps its row but no longer counts as unseen: the dock's header
                    // and the Work panel leave it out of Needs you (`questions::later::seen_on_open`).
                    if asker.seen_only && crate::questions::later::page_opened(state, &asker.id) {
                        row["opened"] = json!(true);
                    }
                    // CDXC:Sharing 2026-11-24 DECISION: an outside visitor answered this shared
                    // Live page -> show it in the user's Inbox as a ping reading "Answered by <name>".
                    if !asker.outside_answerers.is_empty() {
                        let label = format!("Answered by {}", asker.outside_answerers.join(", "));
                        row["answeredBy"] = json!(label);
                        row["outsideAnswerers"] = json!(asker.outside_answerers);
                    }
                }
                // A form says how much it still asks after its name, as a page does, and both
                // open straight to their questions from the row (no panel step).
                if form && !asker.seen_only {
                    row["count"] = json!(answered_of(form_answered(state, &asker.id), open as u64));
                }
                // What the row's button says: Answer while it asks something, Open for a page
                // that only waits to be seen (`details_fields`' decision).
                row["openLabel"] = json!(if asker.seen_only { "Open" } else { "Answer" });
                row["buttons"] = json!([]);
                let unpasted = !form
                    && crate::questions::resource_index::is_unpasted_published(
                        &state.session.resource_index,
                        &asker.id,
                    );
                // A page that asks nothing waits to be marked seen (`Asker::seen_only`), unlabelled.
                let detail = if unpasted {
                    if asker.seen_only {
                        "Live page \u{b7} added automatically because the card was not pasted in chat".to_string()
                    } else {
                        format!(
                            "Live page \u{b7} {open} {noun} \u{b7} added automatically because the card was not pasted in chat"
                        )
                    }
                } else if asker.seen_only {
                    "Page".to_string()
                } else {
                    format!("{open} {noun} open \u{b7} {}", if form { "Form" } else { "Page" })
                };
                row["detail"] = json!([detail]);
                if unpasted {
                    row["preview"] = json!(detail);
                    row["unpastedPage"] = json!(true);
                }
                row["open"] = open_resource(state, &asker);
                // Reply beside Open: the reader's own words on the whole form or page, sent to the
                // agent after its name and the questions it still asks as one range ("Triage (Q12
                // to Q14): words", `questionsReply`), as a work item ask's Reply goes as "W7 Q12:
                // words". Mention puts its name (a page's as a link to it) and that range in the
                // chat box. The Reply box itself names it by its title (`name`), never its tags.
                //
                // CDXC:Coordinators 2026-11-12 DECISION:
                // User, of an opened form row with only Open and a menu of Show in chat, Dismiss
                // and Snooze: "i can't reply to this or mention it :> pls fix".
                //
                // CDXC:Coordinators 2026-11-15 DECISION:
                // User, of a page's Reply sheet titled "Answer Q3310 Q3311 … Q3323…": "Please stop
                // showing Q1, Q2, Q3, Q4 like this. Just say the main title of what you want me to
                // answer about." The box names it by its title; the agent still gets the tags, as
                // one range after that title.
                let title = text(&row, "title").to_owned();
                let mention = questions_mention(state, &asker, &title, form);
                let tags = asker.waiting_tags();
                let to = if tags.is_empty() {
                    // A page by its short `page:<id>` link, not its full address: gxserver quotes
                    // the page under the message (CDXC:Coordinators 2026-12-10 in `answer_pills`).
                    (!form)
                        .then(|| crate::transcript::item_references::page_link(&title, &asker.id))
                        .flatten()
                        .unwrap_or_else(|| mention.clone())
                } else {
                    format!(
                        "{} ({})",
                        title.replace(['[', ']'], ""),
                        crate::transcript::open_questions::tag_range(&tags)
                    )
                };
                row["reply"] = json!({
                    "key": row["key"],
                    "questions": asker.id,
                    "tag": tags.join(" "),
                    "to": to,
                    "name": reply_name(&title),
                });
                // A page's Reply in chat box pill names the page (`regarding:page:<id>`), not its
                // open tags (CDXC:Coordinators 2026-12-10 in `questions::answer_pills`).
                if !form && !tags.is_empty() {
                    row["reply"]["page"] = json!(asker.id);
                }
                // Reference in chat and Copy reference name the page itself, or a form's questions
                // (`item_references.rs`); `mention` above stays the Reply box's name for it.
                let (pointed, copied) = if form {
                    let tags = if tags.is_empty() { asker.tags.clone() } else { tags.clone() };
                    question_links(state, &title, &tags)
                } else {
                    let link = crate::transcript::item_references::page_link(&title, &asker.id)
                        .unwrap_or_default();
                    (link.clone(), link)
                };
                row["mention"] = json!(pointed);
                row["reference"] = json!(copied);
                // Its title linked to its page, with its open tags: Copy as Markdown's heading.
                row["titleLink"] = json!(mention);
            }
            (at, row)
        })
        .collect()
}

/// What opens a form or page: `openResource`, a page's with its address and name (`page`) so a
/// renderer opens it at once, as the chat's page card's Open does, instead of waiting for the
/// core's Open effect behind a busy action queue (native_chat/page_card.rs `open_page_card`). A
/// form, or a page whose address is not known here, goes to the core as before.
///
/// CDXC:Coordinators 2026-11-18 WHY:
/// User, of a page card in the Work panel's Needs you: "make this one open when i click on it".
/// The card's click and its Open go straight to the page, as a page's Q-tag pill does since
/// 0b7724240 (whose commit message has the measured queue delay).
pub(crate) fn open_resource(
    state: &ChatState,
    asker: &crate::transcript::open_questions::Asker,
) -> Value {
    let page = matches!(
        asker.kind,
        crate::transcript::open_questions::AskerKind::Page
    )
    .then(|| crate::questions::open_questions::page_url(state, &asker.id))
    .flatten();
    match page {
        Some(url) => json!({
            "type": "openResource",
            "id": asker.id,
            "page": { "url": url, "title": asker.title, "pageId": asker.id },
        }),
        None => json!({ "type": "openResource", "id": asker.id }),
    }
}

/// What a form's or page's Mention puts in the chat box: its name, a page's as a link to the
/// page, then the questions it still asks: `[Name](https://…/p/…) Q12 Q13`. A form has no address
/// of its own, so its name goes in quotes; its tags are what the agent finds it by.
fn questions_mention(
    state: &ChatState,
    asker: &crate::transcript::open_questions::Asker,
    title: &str,
    form: bool,
) -> String {
    let name = title.replace(['[', ']'], "");
    let name = if form {
        format!("\u{201c}{name}\u{201d}")
    } else {
        match crate::questions::open_questions::page_url(state, &asker.id) {
            Some(url) => format!("[{name}]({url})"),
            None => format!("\u{201c}{name}\u{201d}"),
        }
    };
    let tags = asker.waiting_tags();
    if tags.is_empty() {
        name
    } else {
        format!(
            "{name} ({})",
            crate::transcript::open_questions::tag_range(&tags)
        )
    }
}

/// What a Reply box calls the thing it answers (`reply.name`): a page's or form's title, or a
/// question's own words, as plain text (no leading tag, a Markdown link as its text), cut with …
/// past 60 characters. The user reads it; the agent gets the tags instead.
pub(crate) fn reply_name(words: &str) -> String {
    let words = crate::transcript::open_questions::strip_leading_tag(words.trim());
    let plain = crate::questions::form_links::plain_words(words).replace(['*', '`'], "");
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if plain.chars().count() <= 60 {
        return plain;
    }
    let cut: String = plain.chars().take(59).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// `{type: "loadPageQuestionCounts", pageId}`: asks the page's gxserver how many of its questions
/// the reader's draft answers (`readVisualPageSource`), unless a read is already out.
///
/// CDXC:Coordinators 2026-11-20 WHY:
/// The dock showed "0/5" on a page that asks one question (Q4262) and on the five-question page
/// published beside it. Its id came from `state.core.allocate_request_id()` while the actions
/// family (`extras::actions::handle`) holds the counter out and writes it back after, so that
/// write-back undid it and the next page's load took the same id: the second request replaced the
/// first in `page_count_requests`, and the first page's answer was kept under the second. The id
/// now comes from the family's own `next_request_id`, like every other action's.
pub fn load_page_counts(
    state: &mut ChatState,
    page_id: &str,
    next_request_id: impl FnOnce() -> u64,
) -> Vec<crate::effect::Effect> {
    let page_id = page_id.to_ascii_lowercase();
    let panels = &state.extras.panels;
    if page_id.is_empty()
        || panels
            .page_count_requests
            .values()
            .any(|asked| *asked == page_id)
    {
        return Vec::new();
    }
    let request_id = next_request_id();
    state
        .extras
        .panels
        .page_count_requests
        .insert(request_id, page_id.clone());
    vec![crate::effect::Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::ReadVisualPageSource,
        params: Box::new(json!({ "pageId": page_id })),
    }]
}

/// Takes the answer to [`load_page_counts`]: the counts, kept by page; nothing for a refused read
/// (an older gxserver), whose rows keep their count from the page's own markup.
pub fn settle_page_counts(
    state: &mut ChatState,
    request_id: u64,
    answer: Result<&Value, String>,
) -> Option<Vec<crate::effect::Effect>> {
    let page_id = state
        .extras
        .panels
        .page_count_requests
        .remove(&request_id)?;
    state.core.claim_refusal();
    if let Ok(result) = answer {
        let mut changed = false;
        if let (Some(answered), Some(total)) = (
            result["questionsAnswered"].as_u64(),
            result["questionsTotal"].as_u64(),
        ) {
            if state
                .extras
                .panels
                .page_question_counts
                .insert(page_id.clone(), (answered, total))
                != Some((answered, total))
            {
                changed = true;
            }
        }
        if result["answered"].as_bool() == Some(true)
            && state.extras.panels.answered_page_ids.insert(page_id)
        {
            changed = true;
        }
        if changed {
            state.core.request_render();
        }
    }
    Some(Vec::new())
}

/// How much a page still asks, after its name in the quieter colour: answered of total ("0/14",
/// "10/16"; a pick or words in the page's saved draft counts, sent or not), nothing for a page
/// that asks nothing and waits to be marked seen. Before its gxserver has said, the questions its
/// block lists, none answered.
///
/// CDXC:Coordinators 2026-11-11 DECISION:
/// User, of a page row in the dock: "also show (10/16 answered) or (14 questions) next to the
/// page name to know how many i need to answer".
///
/// CDXC:Coordinators 2026-11-20 DECISION:
/// User, of the dock's page rows reading "Title (1 question)": "please add 0/1 here indicating
/// how many questions answered". Page and form rows say answered/total ("0/1", "2/7") in place of
/// "(N questions)" and "(N/M answered)", following the draft as answers arrive. Supersedes the
/// 2026-11-11 wording above.
pub(crate) fn page_count(
    state: &ChatState,
    asker: &crate::transcript::open_questions::Asker,
) -> String {
    // A page that asks nothing says nothing after its name: a page it was just kept in the dock
    // for read as unread when it was not (CDXC:Coordinators 2026-11-19 DECISION in
    // questions/later.rs `seen_on_open`).
    if asker.seen_only {
        return String::new();
    }
    let (answered, total) = state
        .extras
        .panels
        .page_question_counts
        .get(&asker.id.to_ascii_lowercase())
        .copied()
        .unwrap_or((0, asker.tags.len() as u64));
    answered_of(answered, total)
}

/// A page or form row's count after its name: "answered/total", nothing when it asks nothing.
fn answered_of(answered: u64, total: u64) -> String {
    if total == 0 {
        return String::new();
    }
    format!("{}/{total}", answered.min(total))
}

/// How many of a form's questions the reader's picks or words answer so far (its draft, before
/// it is sent).
fn form_answered(state: &ChatState, form_id: &str) -> u64 {
    state.questions.forms.get(form_id).map_or(0, |entry| {
        entry
            .drafts
            .iter()
            .filter(|draft| crate::questions::forms::draft_answered(draft))
            .count() as u64
    })
}

/// The one-click question (a reply's answer links) a form id names, when the form is one.
fn one_click(
    state: &ChatState,
    message_id: &str,
    form_id: &str,
) -> Option<crate::transcript::inline_answers::InlineQuestion> {
    let message = state
        .messages
        .composed
        .iter()
        .find(|message| message.id == message_id)?;
    let prose = crate::transcript::prose::prose_markdown(&message.blocks);
    crate::transcript::inline_answers::inline_questions(&prose)
        .into_iter()
        .find(|question| question.form().id == form_id)
}

/// The Work panel row key of the open ask a question tag names (`work-ask:W3:Q12`), if a work item
/// asks it.
pub fn ask_key_of_tag(state: &ChatState, tag: &str) -> Option<String> {
    let items = crate::extras::work_source::work_of(state)?
        .get("items")?
        .as_array()?;
    items.iter().find_map(|item| {
        item["asks"]
            .as_array()?
            .iter()
            .find(|ask| text(ask, "tag").eq_ignore_ascii_case(tag))
            .map(|ask| format!("work-ask:{}:{}", text(item, "ref"), text(ask, "tag")))
    })
}

/// A line of work's card in the dock: blocked, or finished in the latest turn (`done_key`, its
/// row's key).
fn dock_item_card(item: &Value, now_ms: i64, done_key: Option<String>) -> Value {
    let status = text(item, "status");
    let at = at_ms(text(item, "at")).unwrap_or(now_ms);
    let mut line = text(item, "now").to_string();
    if status == "waiting" {
        let waits = waits_line(item);
        if !waits.is_empty() {
            line = waits;
        }
    }
    if line.is_empty() {
        if let Some(why) = item["owner"]["why"].as_str() {
            line = why.to_string();
        }
    }
    let key = done_key
        .clone()
        .unwrap_or_else(|| format!("work-dock:{}:{status}", text(item, "ref")));
    let card = json!({
        "key": key,
        "kind": "item",
        "ref": text(item, "ref"),
        "title": text(item, "title"),
        "status": status,
        "statusLabel": status_label(status),
        "line": line,
        "chips": item_chips(item, now_ms),
        "age": crate::transcript::message_time::age_label(now_ms, at),
        "at": at,
    });
    card
}

/// The turn whose line joins the "Worked for" line above the chat box: the newest, once it has
/// finished and that line shows its time.
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User (the target page): under a reply "one quiet line ... Worked for 40s · Started <item>",
/// not the turn's line and "Worked for" stacked as two.
fn merged_turn(state: &ChatState, turns: &[Turn]) -> Option<usize> {
    let shows = state.transcript_view.worked_line.is_some();
    shows.then(|| turns.len().checked_sub(1)).flatten()
}

/// What one turn changed, for its quiet line (`project`).
#[derive(Default)]
struct TurnLine {
    parts: Vec<String>,
    asks: usize,
    finished: bool,
    at: i64,
    item_key: String,
    /// What the turn did to each item it touched, in the order it touched them (`turn_change`).
    changes: Vec<TurnChange>,
}

/// One item a turn changed, said plainly for its card: "Work item updated", the item's title set
/// apart, the one line that changed, and the item's state after it as the card's pill.
#[derive(Default)]
struct TurnChange {
    /// "Work item updated", "added", "finished", "dropped", "needs you", "asked you", "now waiting".
    lead: String,
    title: String,
    /// The line that changed: its new status line, the question asked, what it waits on.
    detail: String,
    /// The state the pill names (`status_label`), empty for none.
    status: String,
    key: String,
    at: i64,
}

/// What a turn's events did to one item, for its card (`TurnChange`). The strongest change names
/// it (finished, dropped, a question still open, added, waiting, then any other change), and its
/// own event's words are the line that changed. The pill is the item's state now when this turn
/// changed it last, else the state that change left it in.
fn turn_change(item: &Value, all_items: &[&Value], events: &[&Value], latest: bool) -> TurnChange {
    let last_text = |kinds: &[&str]| {
        events
            .iter()
            .rev()
            .find(|event| kinds.contains(&text(event, "kind")))
            .map(|event| text(event, "text").to_string())
            .unwrap_or_default()
    };
    let has = |kind: &str| events.iter().any(|event| text(event, "kind") == kind);
    // A question asked in this turn that is still open.
    let open_ask = events
        .iter()
        .rev()
        .filter(|event| text(event, "kind") == "ask")
        .find(|event| {
            let tag = text(event, "text").split(':').next().unwrap_or_default();
            item["asks"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|ask| text(ask, "tag") == tag && ask["open"] == true)
        })
        .map(|event| text(event, "text").to_string());
    let wait_detail = || {
        let raw = last_text(&["wait"]);
        let targets = item_wait_targets(
            item,
            all_items,
            false,
            (!raw.is_empty()).then_some(raw.as_str()),
        );
        let phrase = format_wait_phrase(&targets, true, true);
        if phrase.is_empty() {
            raw
        } else {
            phrase
        }
    };
    let (lead, mut detail, status) = if has("done") {
        ("finished", last_text(&["done"]), "finished")
    } else if has("drop") {
        ("dropped", String::new(), "dropped")
    } else if let Some(question) = open_ask {
        ("needs you", question, "needs")
    } else if has("wait") && (text(item, "status") == "waiting" || !has("add")) {
        ("now waiting", wait_detail(), "waiting")
    } else if has("add") {
        ("added", last_text(&["now", "step", "status"]), "")
    } else if has("ask") {
        ("asked you", last_text(&["ask"]), "")
    } else {
        (
            "updated",
            last_text(&[
                "now", "step", "status", "edit", "thread", "settle", "restore",
            ]),
            "",
        )
    };
    let current = text(item, "status");
    let status = if latest && !current.is_empty() {
        current.to_string()
    } else {
        status.to_string()
    };
    if status == "waiting" && detail.is_empty() {
        detail = waits_line_in(item, all_items);
    }
    TurnChange {
        lead: format!("Work item {lead}"),
        title: text(item, "title").to_string(),
        detail,
        status,
        key: text(item, "key").to_string(),
        at: events
            .iter()
            .filter_map(|event| at_ms(text(event, "at")))
            .max()
            .unwrap_or_default(),
    }
}

/// The cards, in transcript order: `[{ key, kind ("item" | "ask"), anchorId, turnId, folded,
/// ref, title, status, statusLabel, line, chips: [{kind, label}], age, at, foldText, time, tag,
/// holds, buttons: [{label, recommended, picked, command}], answered, busy }]`, and the open asks
/// the ? pill steps through: `[{ key, anchorId, at }]`.
pub fn project(state: &ChatState, context: &ChatContext) -> (Value, Vec<OpenAsk>) {
    project_with(state, context, &turns_for_work(state))
}

/// [`project`], over turns the caller already read (`turns_for_work`).
pub fn project_with(
    state: &ChatState,
    context: &ChatContext,
    turns: &[Turn],
) -> (Value, Vec<OpenAsk>) {
    let Some(items) = crate::extras::work_source::work_of(state)
        .and_then(|work| work.get("items"))
        .and_then(Value::as_array)
    else {
        return (json!([]), Vec::new());
    };
    if turns.is_empty() {
        return (json!([]), Vec::new());
    }
    let now_ms = context.now_millis();
    // Each card with the moment it orders by.
    // Each card with where it goes: its turn, then needs-you first (`priority`), then its moment.
    let mut cards: Vec<(i64, u8, i64, Value)> = Vec::new();
    let mut open_asks = Vec::new();
    let mut lines: BTreeMap<usize, TurnLine> = BTreeMap::new();
    let all_items: Vec<&Value> = items.iter().collect();
    for item in items.iter().filter(|item| item["kind"] == "item") {
        let reference = text(item, "ref");
        // The coordinator's changes by turn, oldest first.
        let mut by_turn: BTreeMap<usize, Vec<&Value>> = BTreeMap::new();
        for event in item["history"].as_array().into_iter().flatten() {
            if !TURN_KINDS.contains(&text(event, "kind")) {
                continue;
            }
            let Some(at) = at_ms(text(event, "at")) else {
                continue;
            };
            if let Some(turn) = turn_of(&turns, at) {
                by_turn.entry(turn).or_default().push(event);
            }
        }
        for (turn_index, events) in &by_turn {
            let turn = &turns[*turn_index];
            if turn.anchor.is_none() {
                continue;
            }
            let first_at = at_ms(text(events[0], "at")).unwrap_or(turn.start_ms);
            let summary = lines.entry(*turn_index).or_default();
            // Asks made in this turn: counted on its line; an open one waits in the dock, and the
            // ? pill counts it.
            for event in events.iter().filter(|event| text(event, "kind") == "ask") {
                summary.asks += 1;
                let tag = text(event, "text").split(':').next().unwrap_or_default();
                let Some(ask) = item["asks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|ask| text(ask, "tag") == tag)
                else {
                    continue;
                };
                let key = format!("work-ask:{reference}:{tag}");
                let at = at_ms(text(event, "at")).unwrap_or(first_at);
                if ask["open"] == true && !snoozed(ask, &key, state, now_ms) {
                    open_asks.push(OpenAsk {
                        key,
                        anchor: turn.anchor.clone().unwrap_or_default(),
                        at,
                    });
                }
            }
            let last_at = events
                .iter()
                .filter_map(|event| at_ms(text(event, "at")))
                .max()
                .unwrap_or(first_at);
            summary.at = summary.at.max(last_at);
            // What the turn did to the item, for its own card (`turn_change`).
            let latest = by_turn.keys().next_back() == Some(turn_index);
            summary
                .changes
                .push(turn_change(item, &all_items, events, latest));
            // What the turn did to the item, in a word, unless it only asked.
            let kinds: Vec<&str> = events.iter().map(|event| text(event, "kind")).collect();
            if kinds.iter().all(|kind| *kind == "ask") {
                continue;
            }
            let verb = if kinds.contains(&"done") {
                summary.finished = true;
                "finished"
            } else if kinds.contains(&"drop") {
                "dropped"
            } else if kinds.contains(&"add") {
                "started"
            } else if kinds.contains(&"wait") {
                "waiting"
            } else {
                "updated"
            };
            summary
                .parts
                .push(format!("{} {verb}", text(item, "title")));
            if summary.item_key.is_empty() {
                summary.item_key = text(item, "key").to_string();
            }
        }
    }
    // One quiet line per turn under its reply: what the turn changed, its asks and when. It opens
    // the Work panel at the first line of work it names; the cards themselves live in the dock
    // (`dock`) and the Work panel.
    //
    // CDXC:Coordinators 2026-11-10 DECISION:
    // User (placement page, C): "The transcript keeps one quiet line per turn". The cards under a
    // reply and the In progress row there are gone: what needs the user docks above the chat box,
    // the In progress list opens from the status line, and the Work panel keeps the rest.
    let merged = merged_turn(state, &turns);
    for (turn_index, summary) in lines {
        let turn = &turns[turn_index];
        let Some(anchor) = turn.anchor.as_deref() else {
            continue;
        };
        // The newest finished turn's line rides on its "Worked for" line instead (`turn_summary`).
        if Some(turn_index) == merged {
            continue;
        }
        // One card per item the turn changed, said plainly: "Work item updated", the item's
        // title, the line that changed and its state now as the pill. A turn that changed more
        // than `TURN_CARDS_MAX` items is one card naming how many, its titles as the line.
        //
        // CDXC:Coordinators 2026-11-11 DECISION:
        // User, of the thin line "Usage meters: a click must not make the main window flicker
        // updated" above a "Message from" card: "make this one look like the other card please"
        // and "please make it clearer, i dont get what this card means". The title with "updated"
        // on its end read as part of the title. Each card now leads with what happened to a work
        // item, sets the item's title apart, and opens it in the Work panel (`jumpToWorkCard`).
        // Supersedes the one line per turn joining "<title> updated" parts.
        let base = |key: String, status: &str, at: i64| {
            json!({
                "key": key,
                "kind": "turnLine",
                "anchorId": anchor,
                "turnId": turn.id,
                "folded": true,
                "foldStatus": if status.is_empty() { "moving" } else { status },
                "time": clock(at, context),
            })
        };
        if summary.changes.len() > TURN_CARDS_MAX {
            let titles: Vec<&str> = summary
                .changes
                .iter()
                .map(|change| change.title.as_str())
                .collect();
            let lead = format!("{} work items changed", titles.len());
            let mut line = base(format!("work-turn:{}", turn.id), "moving", summary.at);
            line["lead"] = json!(lead);
            line["title"] = json!("");
            line["detail"] = json!(titles.join(" \u{b7} "));
            line["foldText"] = json!(format!("{lead}: {}", titles.join(" \u{b7} ")));
            line["foldOutcome"] = json!("");
            if let Some(first) = summary
                .changes
                .first()
                .filter(|change| !change.key.is_empty())
            {
                line["command"] = json!({ "type": "jumpToWorkCard", "key": first.key });
            }
            cards.push((turn.start_ms, 5, summary.at, line));
            continue;
        }
        for (index, change) in summary.changes.iter().enumerate() {
            let mut line = base(
                format!("work-turn:{}:{index}", turn.id),
                &change.status,
                change.at.max(turn.start_ms),
            );
            line["lead"] = json!(change.lead);
            line["title"] = json!(change.title);
            line["detail"] = json!(change.detail);
            line["status"] = json!(change.status);
            // Q4784 A: drop the status pill when the card lead already states the same status;
            // keep it when the item's live status moved on from the lead.
            let lead_repeats_status = matches!(
                (change.lead.as_str(), change.status.as_str()),
                ("Work item finished", "finished")
                    | ("Work item dropped", "dropped")
                    | ("Work item needs you", "needs")
                    | ("Work item now waiting", "waiting")
            );
            line["statusLabel"] = json!(if change.status.is_empty() || lead_repeats_status {
                ""
            } else {
                status_label(&change.status)
            });
            // The words the phone's line shows until it draws the card's parts.
            line["foldText"] = json!(format!("{}: {}", change.lead, change.title));
            line["foldOutcome"] = json!("");
            if !change.key.is_empty() {
                line["command"] = json!({ "type": "jumpToWorkCard", "key": change.key });
            }
            cards.push((turn.start_ms, 5, change.at, line));
        }
    }
    cards.sort_by_key(|(turn, priority, at, _)| (*turn, *priority, *at));
    open_asks.sort_by_key(|ask| ask.at);
    (
        Value::Array(cards.into_iter().map(|(_, _, _, card)| card).collect()),
        open_asks,
    )
}

/// An open ask the ? pill counts and steps to: its card's key and the reply it sits under.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenAsk {
    pub key: String,
    pub anchor: String,
    pub at: i64,
}

/// The open asks alone, for the ? pill (`questions/open_questions.rs`).
pub fn open_asks(state: &ChatState, context: &ChatContext) -> Vec<OpenAsk> {
    project(state, context).1
}

/// When the cards next read differently with nothing but the clock moving: the first age on a
/// live card to change (`age_label_changes_at`), or the first snooze to end, which brings its ask
/// back.
pub fn ages_change_at(state: &ChatState, cards: &Value, now_ms: i64) -> Option<i64> {
    let ages = cards
        .as_array()
        .into_iter()
        .flatten()
        .filter(|card| card["folded"] != true)
        .filter_map(|card| card["at"].as_i64())
        .map(|at| crate::transcript::message_time::age_label_changes_at(now_ms, at));
    ages.chain(snoozes_end_at(state, now_ms))
        .chain(reset_countdown_changes_at(state, now_ms))
        .min()
}

/// When the first snooze still running at `now_ms` ends: gxserver's `snoozedUntil` on an open ask,
/// a snoozed form/page's `later_question_until`, or a local ask snooze. Its row is back under Needs
/// you from then, in the dock and the panel.
pub fn snoozes_end_at(state: &ChatState, now_ms: i64) -> Option<i64> {
    let sent = crate::extras::work_source::work_of(state)
        .and_then(|work| work.get("items"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|item| item["asks"].as_array().into_iter().flatten())
        .filter_map(|ask| at_ms(text(ask, "snoozedUntil")));
    let todos = state
        .session
        .needs_you
        .as_ref()
        .and_then(|value| value["items"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|item| at_ms(text(item, "snoozedUntil")));
    let local = state
        .extras
        .panels
        .work_snoozed
        .values()
        .filter_map(|entry| entry.until_ms);
    let questions = state
        .session
        .later_question_until
        .values()
        .copied()
        .chain(state.questions.later.pending_until.values().copied());
    let undo = state
        .extras
        .panels
        .last_mark_all_read
        .as_ref()
        .map(|undo| undo.expires_at_ms);
    sent.chain(todos)
        .chain(local)
        .chain(questions)
        .chain(undo)
        .filter(|until| *until > now_ms)
        .min()
}

/// Everything [`project`] reads besides the clock, kept beside the cards it built
/// (`document::AssembleCache`), so an event that moves nothing here (a streamed token of a reply
/// that already has words) does not walk the transcript again.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkInputs {
    /// The stamp of the coordinator threads `work` was read from, and those threads themselves
    /// (shared, `document::SharedValue`), which hold the `work` the cards were built from.
    threads: u64,
    held_threads: Option<crate::document::SharedValue>,
    /// An ordinary session's own work (`work_source::own_work`), by its stamp.
    own_work: crate::state::Stamped<Option<Value>>,
    messages: usize,
    last_id: String,
    last_has_words: bool,
    /// The stamp of the panels `answers` was read from.
    panels: u64,
    answers: BTreeMap<String, String>,
    answer_versions: BTreeMap<String, String>,
    /// The newest turn's line rides on "Worked for" while that shows (`merged_turn`).
    worked: bool,
    /// Snoozes sent from here (`snoozed`).
    snoozed: BTreeMap<String, crate::state::WorkSnoozeEntry>,
}

/// Whether the chat's last message is a reply with words in it.
fn last_has_words(state: &ChatState) -> bool {
    state.messages.composed.last().is_some_and(|message| {
        message.role == ChatRole::Assistant && crate::transcript::prose::has_prose(&message.blocks)
    })
}

/// Whether the newest turn's line rides on "Worked for" (`merged_turn`).
fn worked(state: &ChatState) -> bool {
    state.transcript_view.worked_line.is_some()
}

use crate::extras::work_source::work_of;

impl WorkInputs {
    fn of(state: &ChatState) -> Self {
        let last = state.messages.composed.last();
        Self {
            threads: state.session.coordinator_threads.stamp(),
            held_threads: (*state.session.coordinator_threads).clone(),
            own_work: state.session.session_work.clone(),
            messages: state.messages.composed.len(),
            last_id: last.map(|message| message.id.clone()).unwrap_or_default(),
            last_has_words: last_has_words(state),
            panels: state.extras.panels.stamp(),
            answers: state.extras.panels.board_answers.clone(),
            answer_versions: state.extras.panels.board_answer_versions.clone(),
            worked: worked(state),
            snoozed: state.extras.panels.work_snoozed.clone(),
        }
    }

    /// Whether `state` holds these inputs: the threads and panels by stamp, and by value only
    /// when their stamp moved, without copies.
    fn matches(&mut self, state: &ChatState) -> bool {
        // CDXC:Coordinators 2026-11-11 WHY: every input is named (no `..`), so one added to this
        // struct fails the build here until it is compared below too: a kept part checked on fewer
        // inputs than it was built from would serve a stale value.
        let Self {
            threads,
            held_threads,
            own_work,
            messages,
            last_id,
            last_has_words: had_words,
            panels,
            answers,
            answer_versions,
            worked: was_worked,
            snoozed,
        } = self;
        if *messages != state.messages.composed.len()
            || last_id
                != state
                    .messages
                    .composed
                    .last()
                    .map_or("", |message| message.id.as_str())
            || *had_words != last_has_words(state)
            || *was_worked != worked(state)
            || !own_work.same_as(&state.session.session_work)
        {
            return false;
        }
        let threads_now = state.session.coordinator_threads.stamp();
        if *threads != threads_now {
            let held_work = held_threads
                .as_deref()
                .and_then(|threads| threads.get("work"));
            if held_work != work_of(state) {
                return false;
            }
            *threads = threads_now;
            // The threads held now, so the ones they replaced are not kept alive here.
            *held_threads = (*state.session.coordinator_threads).clone();
        }
        let panels_now = state.extras.panels.stamp();
        if *panels != panels_now {
            if *answers != state.extras.panels.board_answers
                || *answer_versions != state.extras.panels.board_answer_versions
                || *snoozed != state.extras.panels.work_snoozed
            {
                return false;
            }
            *panels = panels_now;
        }
        true
    }
}

/// Kept cards: their inputs, the clock they were built at, the moment their first age changes,
/// and the cards with the open asks.
pub type KeptWork = (
    WorkInputs,
    i64,
    Option<i64>,
    (crate::document::SharedValue, Vec<OpenAsk>),
);

/// Whether `dock_with`'s `rows` are hidden given `work_dock_hidden`.
fn dock_is_hidden(
    rows: &[Value],
    hidden_keys: Option<&std::collections::BTreeSet<String>>,
) -> bool {
    hidden_keys.is_some_and(|keys| rows.iter().all(|row| keys.contains(text(row, "key"))))
        && !rows.iter().any(|row| text(row, "kind") == "approval")
}

/// The keys of the rows currently in the dock (`HideWorkDock`), without rebuilding markdown,
/// buttons, Recent, Statuses or Being built.
pub fn dock_row_keys(
    state: &ChatState,
    context: &ChatContext,
) -> std::collections::BTreeSet<String> {
    let now_ms = context.now_millis();
    let mut keys = std::collections::BTreeSet::new();
    for row in crate::extras::dock_approvals::rows(state) {
        let key = text(&row, "key");
        if !key.is_empty() {
            keys.insert(key.to_string());
        }
    }
    let mut open_question_page_ids = std::collections::BTreeSet::new();
    for asker in crate::questions::open_questions::all_unanswered_at(state, now_ms) {
        if !asker.seen_only {
            keys.insert(format!("dock-questions:{}", asker.id));
            if matches!(
                asker.kind,
                crate::transcript::open_questions::AskerKind::Page
            ) && !asker.id.is_empty()
            {
                open_question_page_ids.insert(asker.id.to_ascii_lowercase());
            }
        }
    }
    if let Some(items) = state
        .session
        .needs_you
        .as_ref()
        .and_then(|value| value["items"].as_array())
    {
        for item in items {
            if item["open"] != true {
                continue;
            }
            let tag = text(item, "tag");
            if tag.is_empty() {
                continue;
            }
            if !open_question_page_ids.is_empty()
                && text_references_any_page(
                    &format!("{}\n{}", text(item, "title"), text(item, "detail")),
                    &open_question_page_ids,
                )
            {
                continue;
            }
            let key = format!("needs-you:{tag}");
            if state
                .extras
                .panels
                .board_answer_for(&key, text(item, "askedAt"))
                .is_some()
                || snoozed(item, &key, state, now_ms)
            {
                continue;
            }
            keys.insert(key);
        }
    }
    if let Some(items) =
        crate::extras::work_source::work_of(state).and_then(|work| work["items"].as_array())
    {
        for item in items {
            if text(item, "status") == "dropped" {
                continue;
            }
            let reference = text(item, "ref");
            for ask in item["asks"].as_array().into_iter().flatten() {
                if ask["open"] != true {
                    continue;
                }
                if !open_question_page_ids.is_empty()
                    && ask_references_any_page(ask, &open_question_page_ids)
                {
                    continue;
                }
                let key = format!("work-ask:{reference}:{}", text(ask, "tag"));
                if state
                    .extras
                    .panels
                    .board_answer_for(&key, text(ask, "askedAt"))
                    .is_some()
                    || snoozed(ask, &key, state, now_ms)
                {
                    continue;
                }
                keys.insert(key);
            }
            if let Some(key) = done_answer_key(item) {
                if !item_covered_by_open_live_page(state, item)
                    && state.extras.panels.board_answer_for(&key, "").is_none()
                {
                    keys.insert(key);
                }
            }
            if text(item, "status") == "needs" {
                if let Some(thread) = waiting_user_thread(item) {
                    let key = if text(item, "kind") == "thread" {
                        text(item, "key").to_string()
                    } else {
                        format!(
                            "work-thread-wait:{reference}:{}:{}",
                            text(thread, "projectId"),
                            text(thread, "sessionId")
                        )
                    };
                    keys.insert(key);
                }
            }
            if text(item, "status") == "blocked"
                && !item["asks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|ask| ask["open"] == true && ask["holds"] == true)
            {
                keys.insert(format!("work-dock:{reference}:blocked"));
            }
        }
    }
    keys
}

/// Everything [`dock_with`] reads besides the clock and the pure fold/hide toggles, kept beside
/// the dock it built (`document::AssembleCache`), so an event that moves nothing here (or a
/// `loadPageQuestionCounts` in-flight toggle, or toggling Inbox collapse) does not rebuild every
/// row from scratch.
#[derive(Clone, Debug, PartialEq)]
pub struct DockInputs {
    threads: u64,
    held_threads: Option<crate::document::SharedValue>,
    own_work: crate::state::Stamped<Option<Value>>,
    needs_you: Option<Value>,
    askers: crate::state::Stamped<Vec<crate::transcript::open_questions::Asker>>,
    questions: crate::questions::forms::QuestionsInputs,
    pending_approval: Option<crate::questions::pending_approval::PendingApproval>,
    prompt_key: Option<String>,
    notice_error: Option<String>,
    settled_approval: Option<Value>,
    terminal_notice: Option<Value>,
    prompt: Option<Value>,
    secret_requests: Option<Value>,
    agent: Option<String>,
    autopilot: Option<Value>,
    relayed_approvals: crate::extras::relayed_approvals::RelayedApprovalsState,
    resource_index: crate::state::Stamped<crate::questions::resource_index::ResourceIndex>,
    queue_prompts: crate::state::Stamped<Option<Vec<Value>>>,
    later_question_ids: crate::state::Stamped<Vec<String>>,
    later_question_until: BTreeMap<String, i64>,
    removed_question_ids: crate::state::Stamped<Vec<String>>,
    opened_page_ids: Vec<String>,
    read_ping_keys: Vec<String>,
    reminded_question_ids: Vec<String>,
    title: Option<String>,
    session_id: String,
    turns: (usize, String, String, Option<String>),
    /// `one_click` reads `messages.composed` for form askers; track its length & compose gen.
    composed_len: usize,
    compose_generation: u64,
    utc_offset_minutes: i32,
    clock_format: crate::state::ClockFormat,
    /// Panels stamp + only the fields `dock_with` actually reads.
    panels_stamp: u64,
    board_answers: BTreeMap<String, String>,
    board_answer_versions: BTreeMap<String, String>,
    status_note_reopening: std::collections::BTreeSet<String>,
    work_snoozed: BTreeMap<String, crate::state::WorkSnoozeEntry>,
    page_question_counts: BTreeMap<String, (u64, u64)>,
    answered_page_ids: std::collections::BTreeSet<String>,
    pending_page_submits: BTreeMap<String, crate::state::PendingPageSubmit>,
    secret_request_optimistic_closed: BTreeMap<String, String>,
    command_runs: BTreeMap<String, Value>,
    inbox_pings_read: (
        std::collections::BTreeSet<String>,
        std::collections::BTreeSet<String>,
    ),
    inbox_statuses_all: bool,
    inbox_statuses_section_all: std::collections::BTreeMap<String, bool>,
    being_built_reading: Option<String>,
    being_built_dropped: std::collections::BTreeSet<String>,
    being_built_restarted: std::collections::BTreeSet<String>,
    inbox_catch_up: crate::extras::inbox_catch_up::CatchUpState,
    last_mark_all_read: Option<crate::state::MarkAllReadUndo>,
    /// Pure UI fold/hide toggles: when ONLY these changed, the kept dock is patched in place.
    work_dock_hidden: Option<std::collections::BTreeSet<String>>,
    inbox_pings_folded: bool,
    inbox_statuses_folded: bool,
    inbox_statuses_section_folded: std::collections::BTreeMap<String, bool>,
    being_built_open: bool,
}

enum DockMatch {
    Same,
    OnlyToggles,
    Changed,
}

impl DockInputs {
    fn of(state: &ChatState, context: &ChatContext, turns: &[Turn]) -> Self {
        let p = &state.extras.panels;
        Self {
            threads: state.session.coordinator_threads.stamp(),
            held_threads: (*state.session.coordinator_threads).clone(),
            own_work: state.session.session_work.clone(),
            needs_you: state.session.needs_you.clone(),
            askers: state.transcript_view.askers.clone(),
            questions: crate::questions::forms::QuestionsInputs::of(&state.questions),
            pending_approval: state.questions.pending_approval.clone(),
            prompt_key: state.questions.prompt_key.clone(),
            notice_error: state.questions.notice_error.clone(),
            settled_approval: state.questions.settled_approval.clone(),
            terminal_notice: state.session.terminal_notice.clone(),
            prompt: state.session.prompt.clone(),
            secret_requests: state.session.secret_requests.clone(),
            agent: state.session.agent.clone(),
            autopilot: state.session.autopilot.clone(),
            relayed_approvals: state.extras.relayed_approvals.clone(),
            resource_index: state.session.resource_index.clone(),
            queue_prompts: state.session.queue_prompts.clone(),
            later_question_ids: state.session.later_question_ids.clone(),
            later_question_until: state.session.later_question_until.clone(),
            removed_question_ids: state.session.removed_question_ids.clone(),
            opened_page_ids: state.session.opened_page_ids.clone(),
            read_ping_keys: state.session.read_ping_keys.clone(),
            reminded_question_ids: state.session.reminded_question_ids.clone(),
            title: state.core.title.clone(),
            session_id: state.identity.session_id.clone(),
            turns: turns_mark(turns),
            composed_len: state.messages.composed.len(),
            compose_generation: state.messages.compose_generation,
            utc_offset_minutes: context.utc_offset_minutes,
            clock_format: context.clock_format,
            panels_stamp: p.stamp(),
            board_answers: p.board_answers.clone(),
            board_answer_versions: p.board_answer_versions.clone(),
            status_note_reopening: p.status_note_reopening.clone(),
            work_snoozed: p.work_snoozed.clone(),
            page_question_counts: p.page_question_counts.clone(),
            answered_page_ids: p.answered_page_ids.clone(),
            pending_page_submits: p.pending_page_submits.clone(),
            secret_request_optimistic_closed: p.secret_request_optimistic_closed.clone(),
            command_runs: p.command_runs.clone(),
            inbox_pings_read: (p.inbox_pings.read.clone(), p.inbox_pings.unread.clone()),
            inbox_statuses_all: p.inbox_statuses.all,
            inbox_statuses_section_all: p.inbox_statuses.all_map(),
            being_built_reading: p.being_built.reading.clone(),
            being_built_dropped: p.being_built.dropped.clone(),
            being_built_restarted: p.being_built.restarted.clone(),
            inbox_catch_up: p.inbox_catch_up.clone(),
            last_mark_all_read: p.last_mark_all_read.clone(),
            work_dock_hidden: p.work_dock_hidden.clone(),
            inbox_pings_folded: p.inbox_pings.folded,
            inbox_statuses_folded: p.inbox_statuses.folded,
            inbox_statuses_section_folded: p.inbox_statuses.folded_map(),
            being_built_open: p.being_built.open,
        }
    }

    fn compare(&mut self, state: &ChatState, context: &ChatContext, turns: &[Turn]) -> DockMatch {
        let Self {
            threads,
            held_threads,
            own_work,
            needs_you,
            askers,
            questions,
            pending_approval,
            prompt_key,
            notice_error,
            settled_approval,
            terminal_notice,
            prompt,
            secret_requests,
            agent,
            autopilot,
            relayed_approvals,
            resource_index,
            queue_prompts,
            later_question_ids,
            later_question_until,
            removed_question_ids,
            opened_page_ids,
            read_ping_keys,
            reminded_question_ids,
            title,
            session_id,
            turns: mark,
            composed_len,
            compose_generation,
            utc_offset_minutes,
            clock_format,
            panels_stamp,
            board_answers,
            board_answer_versions,
            status_note_reopening,
            work_snoozed,
            page_question_counts,
            answered_page_ids,
            pending_page_submits,
            secret_request_optimistic_closed,
            command_runs,
            inbox_pings_read,
            inbox_statuses_all,
            inbox_statuses_section_all,
            being_built_reading,
            being_built_dropped,
            being_built_restarted,
            inbox_catch_up,
            last_mark_all_read,
            work_dock_hidden,
            inbox_pings_folded,
            inbox_statuses_folded,
            inbox_statuses_section_folded,
            being_built_open,
        } = self;
        let base_same = *mark == turns_mark(turns)
            && *composed_len == state.messages.composed.len()
            && *compose_generation == state.messages.compose_generation
            && *utc_offset_minutes == context.utc_offset_minutes
            && *clock_format == context.clock_format
            && own_work.same_as(&state.session.session_work)
            && *needs_you == state.session.needs_you
            && askers.same_as(&state.transcript_view.askers)
            && questions.matches(&state.questions)
            && *pending_approval == state.questions.pending_approval
            && *prompt_key == state.questions.prompt_key
            && *notice_error == state.questions.notice_error
            && *settled_approval == state.questions.settled_approval
            && *terminal_notice == state.session.terminal_notice
            && *prompt == state.session.prompt
            && *secret_requests == state.session.secret_requests
            && *agent == state.session.agent
            && *autopilot == state.session.autopilot
            && *relayed_approvals == state.extras.relayed_approvals
            && resource_index.same_as(&state.session.resource_index)
            && queue_prompts.same_as(&state.session.queue_prompts)
            && later_question_ids.same_as(&state.session.later_question_ids)
            && *later_question_until == state.session.later_question_until
            && removed_question_ids.same_as(&state.session.removed_question_ids)
            && *opened_page_ids == state.session.opened_page_ids
            && *read_ping_keys == state.session.read_ping_keys
            && *reminded_question_ids == state.session.reminded_question_ids
            && *title == state.core.title
            && *session_id == state.identity.session_id;
        if !base_same {
            return DockMatch::Changed;
        }
        let threads_now = state.session.coordinator_threads.stamp();
        if *threads != threads_now {
            let held_work = held_threads
                .as_deref()
                .and_then(|threads| threads.get("work"));
            if held_work != work_of(state) {
                return DockMatch::Changed;
            }
            *threads = threads_now;
            *held_threads = (*state.session.coordinator_threads).clone();
        }
        let p = &state.extras.panels;
        let p_now = p.stamp();
        if *panels_stamp == p_now {
            return DockMatch::Same;
        }
        if *board_answers != p.board_answers
            || *board_answer_versions != p.board_answer_versions
            || *status_note_reopening != p.status_note_reopening
            || *work_snoozed != p.work_snoozed
            || *page_question_counts != p.page_question_counts
            || *answered_page_ids != p.answered_page_ids
            || *pending_page_submits != p.pending_page_submits
            || *secret_request_optimistic_closed != p.secret_request_optimistic_closed
            || *command_runs != p.command_runs
            || inbox_pings_read.0 != p.inbox_pings.read
            || inbox_pings_read.1 != p.inbox_pings.unread
            || *inbox_statuses_all != p.inbox_statuses.all
            || *inbox_statuses_section_all != p.inbox_statuses.all_map()
            || *being_built_reading != p.being_built.reading
            || *being_built_dropped != p.being_built.dropped
            || *being_built_restarted != p.being_built.restarted
            || *inbox_catch_up != p.inbox_catch_up
            || *last_mark_all_read != p.last_mark_all_read
        {
            return DockMatch::Changed;
        }
        let toggles_moved = *work_dock_hidden != p.work_dock_hidden
            || *inbox_pings_folded != p.inbox_pings.folded
            || *inbox_statuses_folded != p.inbox_statuses.folded
            || *inbox_statuses_section_folded != p.inbox_statuses.folded_map()
            || *being_built_open != p.being_built.open;
        *panels_stamp = p_now;
        if toggles_moved {
            *work_dock_hidden = p.work_dock_hidden.clone();
            *inbox_pings_folded = p.inbox_pings.folded;
            *inbox_statuses_folded = p.inbox_statuses.folded;
            *inbox_statuses_section_folded = p.inbox_statuses.folded_map();
            *being_built_open = p.being_built.open;
            DockMatch::OnlyToggles
        } else {
            DockMatch::Same
        }
    }
}

/// Kept dock: its inputs, the clock it was built at, the moment any age/countdown/midnight on it
/// moves, and the shared JSON value.
pub type KeptDock = (DockInputs, i64, Option<i64>, crate::document::SharedValue);

/// When `dock_with` next reads differently with nothing but the clock moving.
fn dock_changes_at(
    state: &ChatState,
    context: &ChatContext,
    dock: &Value,
    now_ms: i64,
) -> Option<i64> {
    // Live countdowns / in-flight optimistic timestamps refresh on every clock move.
    if state
        .extras
        .panels
        .last_mark_all_read
        .as_ref()
        .is_some_and(|undo| undo.expires_at_ms > now_ms)
        || !state.questions.later.removing.is_empty()
        || !state.questions.later.opening.is_empty()
        || state
            .session
            .autopilot
            .as_ref()
            .and_then(|ap| ap["card"]["state"].as_str())
            == Some("answersAt")
    {
        return Some(now_ms);
    }
    let next_age = |at: i64| crate::transcript::message_time::age_label_changes_at(now_ms, at);
    let mut earliest: Option<i64> = None;
    let mut note = |at: i64| {
        if at > now_ms {
            earliest = Some(earliest.map_or(at, |e| e.min(at)));
        }
    };
    if let Some(at) = snoozes_end_at(state, now_ms) {
        note(at);
    }
    if let Some(at) = reset_countdown_changes_at(state, now_ms) {
        note(at);
    }
    // Next local midnight (for `inbox_statuses::sent_label`: Today -> Yesterday -> Weekday -> Date).
    if dock["statuses"].is_object() {
        let offset_ms = i64::from(context.utc_offset_minutes) * 60_000;
        let local_ms = now_ms + offset_ms;
        let next_local_day = (local_ms.div_euclid(DAY_MS) + 1) * DAY_MS;
        note(next_local_day - offset_ms);
        // Finished notes can be the only ticking rows. They come from needsYou.statuses,
        // outside the asks and pages checked below.
        for row in dock["statuses"]["rows"].as_array().into_iter().flatten() {
            if row["section"] == "finished" {
                if let Some(at) = row["at"].as_i64() {
                    note(next_age(at));
                }
            }
        }
    }
    // Every `at` in `work` items, asks, `needs_you`, `askers`, `recent`, `beingBuilt`, `statuses`.
    if let Some(items) = work_of(state).and_then(|w| w["items"].as_array()) {
        for item in items {
            if let Some(at) = at_ms(text(item, "at")) {
                note(next_age(at));
                note(at + DAY_MS + 1);
            }
            for ask in item["asks"].as_array().into_iter().flatten() {
                if let Some(at) = at_ms(text(ask, "askedAt")) {
                    note(next_age(at));
                    note(at + DAY_MS + 1);
                }
                if let Some(at) = at_ms(text(ask, "settledAt")) {
                    note(next_age(at));
                    note(at + super::recent_answers::RECENT_KEPT_MS + 1);
                }
            }
        }
    }
    if let Some(pages) = work_of(state).and_then(|w| w["beingBuilt"].as_array()) {
        for page in pages {
            if let Some(at) = at_ms(text(page, "askedAt")) {
                note(next_age(at));
            }
        }
    }
    if let Some(items) = state
        .session
        .needs_you
        .as_ref()
        .and_then(|v| v["items"].as_array())
    {
        for item in items {
            if let Some(at) = at_ms(text(item, "askedAt")) {
                note(next_age(at));
                note(at + DAY_MS + 1);
            }
            if let Some(at) = at_ms(text(item, "settledAt")) {
                note(next_age(at));
                note(at + super::recent_answers::RECENT_KEPT_MS + 1);
            }
        }
    }
    for asker in state.transcript_view.askers.iter() {
        if let Some(at) = asker.outside_answered_at.or(asker.at) {
            note(next_age(at));
            note(at + DAY_MS + 1);
            note(at + super::recent_answers::RECENT_KEPT_MS + 1);
        }
    }
    for row in dock["recent"].as_array().into_iter().flatten() {
        if let Some(at) = row["at"].as_i64() {
            note(next_age(at));
            note(at + super::recent_answers::RECENT_KEPT_MS + 1);
        }
    }
    earliest
}

/// Applies only the pure fold/hide toggle flags to an already-built dock value.
fn patch_dock_toggles(dock: &Value, state: &ChatState) -> Value {
    if !dock.is_object() {
        return dock.clone();
    }
    let mut next = dock.clone();
    let p = &state.extras.panels;
    if let Some(rows) = next["rows"].as_array() {
        let hidden = dock_is_hidden(rows, p.work_dock_hidden.as_ref());
        next["hidden"] = json!(hidden);
    }
    if next["pings"].is_object() {
        let folded = p.inbox_pings.folded;
        next["pings"]["folded"] = json!(folded);
        next["pings"]["toggle"] = json!({
            "type": "inboxPings",
            "op": if folded { "unfold" } else { "fold" },
        });
    }
    if next["statuses"].is_object() {
        let folded = p.inbox_statuses.folded;
        next["statuses"]["folded"] = json!(folded);
        next["statuses"]["toggle"] = json!({
            "type": "inboxStatuses",
            "op": if folded { "unfold" } else { "fold" },
        });
        if let Some(sections) = next["statuses"]["sections"].as_array_mut() {
            for section in sections {
                let id = section["id"].as_str().unwrap_or_default().to_string();
                let folded = p
                    .inbox_statuses
                    .sections
                    .get(&id)
                    .is_some_and(|fold| fold.folded);
                section["folded"] = json!(folded);
                section["toggle"] = super::inbox_statuses::section_toggle(&id, folded);
            }
        }
    }
    if next["beingBuilt"].is_object() {
        let open = p.being_built.open;
        next["beingBuilt"]["open"] = json!(open);
        next["beingBuilt"]["toggle"] = json!({
            "type": "beingBuilt",
            "op": if open { "close" } else { "open" },
        });
    }
    next
}

/// [`dock_with`], reused while its inputs hold and no age/countdown/midnight on it moved.
pub fn dock_kept(
    state: &ChatState,
    context: &ChatContext,
    kept: &mut Option<KeptDock>,
    turns: &[Turn],
) -> crate::document::SharedValue {
    let now_ms = context.now_millis();
    if let Some((inputs, built_at, changes_at, value)) = kept.as_mut() {
        if now_ms >= *built_at && changes_at.is_none_or(|at| now_ms < at) {
            match inputs.compare(state, context, turns) {
                DockMatch::Same => return value.clone(),
                DockMatch::OnlyToggles => {
                    let patched =
                        crate::document::SharedValue::from(patch_dock_toggles(value, state));
                    *value = patched.clone();
                    return patched;
                }
                DockMatch::Changed => {}
            }
        }
    }
    let dock = dock_with(state, context, turns);
    let changes_at = dock_changes_at(state, context, &dock, now_ms);
    let shared = crate::document::SharedValue::from(dock);
    *kept = Some((
        DockInputs::of(state, context, turns),
        now_ms,
        changes_at,
        shared.clone(),
    ));
    shared
}

/// [`project`], reused while its inputs hold and no age on it moved.
pub fn project_kept(
    state: &ChatState,
    context: &ChatContext,
    kept: &mut Option<KeptWork>,
    turns: &[Turn],
) -> (crate::document::SharedValue, Vec<OpenAsk>) {
    // Not a coordinator, or a gxserver that sends no work: nothing to build or keep.
    if crate::extras::work_source::work_of(state).is_none() {
        *kept = None;
        return (json!([]).into(), Vec::new());
    }
    let now_ms = context.now_millis();
    if let Some((was, built_at, changes_at, value)) = kept.as_mut() {
        if now_ms >= *built_at && changes_at.is_none_or(|at| now_ms < at) && was.matches(state) {
            return value.clone();
        }
    }
    let (cards, asks) = project_with(state, context, turns);
    let changes_at = ages_change_at(state, &cards, now_ms);
    let value = (crate::document::SharedValue::from(cards), asks);
    *kept = Some((WorkInputs::of(state), now_ms, changes_at, value.clone()));
    value
}

/// Every question tag a work item asks (open or settled), uppercased. A form or one-click
/// question in a reply whose tags are all among them is that ask, already drawn as its card.
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User, after answering the same question twice (Q2169, Q2171): the coordinator had asked it as
/// one-click links in its reply and again with `item ask --tag`, so the pill under the reply and
/// the ask card below it both waited on him. A question is drawn once, as the ask card: a form or
/// one-click question whose tags all belong to item asks is not drawn and does not count in the
/// ? pill, and answering either settles both (gxserver settles the ask from the chat's answers;
/// the core treats the form as answered once its ask is).
pub fn card_tags(state: &ChatState) -> std::collections::BTreeSet<String> {
    crate::extras::work_source::work_of(state)
        .and_then(|work| work.get("items"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|item| item["asks"].as_array().into_iter().flatten())
        .map(|ask| text(ask, "tag").to_ascii_uppercase())
        .filter(|tag| !tag.is_empty())
        .collect()
}

/// Whether a form or question page asking `tags` is covered by item asks ([`card_tags`]).
pub fn covered_by_cards(tags: &[String], cards: &std::collections::BTreeSet<String>) -> bool {
    !tags.is_empty()
        && tags
            .iter()
            .all(|tag| cards.contains(&tag.to_ascii_uppercase()))
}
