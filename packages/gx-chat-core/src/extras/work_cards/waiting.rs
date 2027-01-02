use std::borrow::Cow;

use super::*;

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
pub(super) fn item_wait_targets(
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
pub(super) fn format_wait_phrase(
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
/// of Needs you (CDXC:Coordinators 2026-11-22 DECISION, Q4476-Q4478), except while the thread's card
/// here asks something ([`thread_waits`]).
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
    waiting_user_thread_but(item, |_| false)
}

/// [`waiting_user_thread`], leaving out the threads `away` takes.
fn waiting_user_thread_but(item: &Value, away: impl Fn(&Value) -> bool) -> Option<&Value> {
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
        .filter(|thread| thread_wait_needs_user(thread) && !away(thread))
        .min_by_key(|thread| priority(thread))
}

/// A thread that waits on the user, as one row of Pings: its line of work, itself and its card's
/// key here (empty when it has none that can be answered from here).
pub(super) struct ThreadWait<'a> {
    pub(super) item: Cow<'a, Value>,
    pub(super) thread: Cow<'a, Value>,
    pub(super) card: Value,
}

impl ThreadWait<'_> {
    /// Since when it waits: since its line of work does, else since its card came.
    pub(super) fn asked_at(&self, now_ms: i64) -> i64 {
        let line = Some(&*self.item).filter(|item| text(item, "status") == "needs");
        line.and_then(|item| at_ms(text(item, "at")))
            .or_else(|| at_ms(text(&self.card, "askedAt")))
            .unwrap_or(now_ms)
    }

    /// Its row's key.
    pub(super) fn key(&self) -> String {
        if text(&self.item, "kind") == "thread" {
            return text(&self.item, "key").to_string();
        }
        format!(
            "work-thread-wait:{}:{}:{}",
            text(&self.item, "ref"),
            text(&self.thread, "projectId"),
            text(&self.thread, "sessionId")
        )
    }
}

/// Every thread wait that is a row of Pings, one each.
///
/// CDXC:Inbox 2026-12-27 DECISION:
/// User, of a thread's usage limit card that filled the transcript: "why is this not showing in
/// pings? weird". Every card of a thread that waits in this chat is one row in Pings, whatever the
/// thread's line of work says. The rows went by the work items alone, which call a limit with a known
/// reset calm (Q4476-Q4478) while its card still asked what to do; the card, the Needs you pill and
/// the phone went by the cards. The calm rule stays for a limit whose card is gone, because Wait was
/// picked or it was dismissed.
pub(super) fn thread_waits<'a>(state: &ChatState, items: &[&'a Value]) -> Vec<ThreadWait<'a>> {
    use crate::extras::relayed_approvals;
    let cards = relayed_approvals::waiting_cards(state);
    let is_of = |card: &Value, thread: &Value| {
        text(card, "sessionId") == text(thread, "sessionId")
            && text(card, "projectId") == text(thread, "projectId")
    };
    let away = |thread: &Value| {
        relayed_approvals::thread_is_dismissed(
            state,
            text(thread, "projectId"),
            text(thread, "sessionId"),
        )
    };
    let mut waits: Vec<ThreadWait<'a>> = Vec::new();
    for item in items.iter().filter(|item| text(item, "status") == "needs") {
        let Some(thread) = waiting_user_thread_but(item, away) else {
            continue;
        };
        // A local worker's secret request is a ping of its own here
        // (extras/secret_requests.rs): no redundant "Open thread" row beside it.
        if text(thread, "waitKind") == "secret"
            && text(thread, "serverId").is_empty()
            && crate::extras::secret_requests::come_here_from(
                state,
                text(thread, "projectId"),
                text(thread, "sessionId"),
            )
        {
            continue;
        }
        waits.push(ThreadWait {
            item: Cow::Borrowed(item),
            thread: Cow::Borrowed(thread),
            card: (cards.iter().find(|card| is_of(card, thread)))
                .cloned()
                .unwrap_or(Value::Null),
        });
    }
    for card in cards {
        // One line of work can hold its thread twice, and two lines one thread.
        if waits.iter().any(|wait| wait.card["key"] == card["key"]) {
            continue;
        }
        let found = items
            .iter()
            .flat_map(|item| {
                let threads = item["threads"].as_array().into_iter().flatten();
                threads.map(move |thread| (*item, thread))
            })
            .filter(|(_, thread)| is_of(&card, thread))
            .min_by_key(|(item, _)| text(item, "status") == "finished");
        let wait_kind = match text(&card, "kind") {
            "account" => "usageLimit",
            "signIn" => "signIn",
            "connector" | "permission" | "trust" => "approval",
            _ => "",
        };
        let mut thread = found.map_or_else(|| card.clone(), |(_, thread)| thread.clone());
        thread["serverId"] = card["serverId"].clone();
        thread["waitKind"] = json!(wait_kind);
        let item = match found {
            Some((item, _)) => Cow::Borrowed(item),
            // On no line of work, as gxserver keys such a thread's own row.
            None => Cow::Owned(json!({
                "kind": "thread",
                "key": format!("thread:{}:{}", text(&card, "projectId"), text(&card, "sessionId")),
            })),
        };
        waits.push(ThreadWait {
            item,
            thread: Cow::Owned(thread),
            card,
        });
    }
    waits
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
pub(super) fn thread_wait_dock_row(wait: &ThreadWait, turns: &[Turn], now_ms: i64) -> Value {
    let (item, thread) = (&*wait.item, &*wait.thread);
    let (title, subtitle, wait_kind, open_label) = thread_wait_copy(Some(item), thread, now_ms);
    let reference = text(item, "ref");
    let key = wait.key();
    let open_command = json!({
        "type": "openCoordinatorThread",
        "serverId": text(thread, "serverId"),
        "projectId": text(thread, "projectId"),
        "sessionId": text(thread, "sessionId"),
    });
    let at = wait.asked_at(now_ms);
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
        "asker": thread,
        // Where its chat asked, which can be long after its line of work began to wait.
        "askedAt": at_ms(text(&wait.card, "askedAt")).unwrap_or(at),
    });
    if text(item, "kind") == "item" && !reference.is_empty() {
        row["itemRef"] = json!(reference);
    }
    row["showInChat"] = show_in_chat(turns, changed_at, &key);
    // Its card, when it can be answered from here: Catch up shows it inside
    // (`inbox_catch_up/answers.rs`), and a snooze covers only this one (`row_snooze`).
    row["card"] = json!(text(&wait.card, "key"));
    if wait.card["canDismiss"] == true {
        row["dismiss"] =
            crate::extras::relayed_approvals::dismiss_command(text(&wait.card, "key"), true);
    }
    row
}

/// First `http://` or `https://` Live page URL (`/visual/<16..64 hex>`) found outside fenced code
/// blocks in `text`, if any. Used to attach an `Open Live page` footer button on legacy ask or
/// to-do cards that link a Live page when that page is not already open in Pings
/// (CDXC:Coordinators 2026-12-15 DECISION on G6vgz.Q1609).
pub(in crate::extras) fn first_live_page_url(text: &str) -> Option<String> {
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
                // The character before a link can be a wide space (U+3000, U+00A0), so its own length.
                let url_start = prefix
                    .char_indices()
                    .rfind(|(_, c)| {
                        c.is_whitespace() || matches!(c, '(' | '[' | '<' | '"' | '\'' | '`')
                    })
                    .map_or(0, |(idx, c)| idx + c.len_utf8());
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

/// The button that opens the Live page a card's text links: the words of a Markdown link that stands
/// on a line of its own ("See the pictures", which gxserver writes on the card of a page's one
/// question, server/src/visual_pages/one_question.rs), else "Open Live page".
pub(in crate::extras) fn live_page_button(detail: &str, title: &str) -> Option<(String, String)> {
    let url = first_live_page_url(detail).or_else(|| first_live_page_url(title))?;
    let label = detail
        .lines()
        .find_map(|line| link_line(line, &url))
        .unwrap_or("Open Live page");
    Some((label.to_string(), url))
}

/// A card's text without the line its button ([`live_page_button`]) already says.
pub(in crate::extras) fn without_live_page_line(detail: &str) -> String {
    let Some(url) = first_live_page_url(detail) else {
        return detail.to_string();
    };
    let mut fenced = false;
    let kept: Vec<&str> = detail
        .lines()
        .filter(|line| {
            fenced ^= line.trim_start().starts_with("```");
            fenced || link_line(line, &url).is_none()
        })
        .collect();
    kept.join("\n").trim().to_string()
}

/// The words of `line` when it is only a Markdown link to `url`.
fn link_line<'a>(line: &'a str, url: &str) -> Option<&'a str> {
    line.trim()
        .strip_prefix('[')?
        .strip_suffix(')')?
        .strip_suffix(url)?
        .strip_suffix("](")
        .filter(|label| !label.is_empty() && !label.contains(['[', ']']))
}

/// Extracts the lowercase page id from a `/visual/<id>` Live page URL, if `url` is one.
pub(super) fn visual_page_id_of(url: &str) -> Option<String> {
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
pub(super) fn item_covered_by_open_live_page(state: &ChatState, item: &Value) -> bool {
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
