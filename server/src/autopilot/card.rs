//! What a chat shows about Autopilot's work on it, sent on the chat frame's `autopilot` object
//! (`insert_chat_autopilot`):
//!
//! - `card`: the line at the bottom of the card that waits on the user (an approval or a
//!   question) while Autopilot looks at it, asks its supervisor, waits out the question's wait, or
//!   after it left the card for the user. `{ state, reason?, at?, leave }`: `state` is `looking`,
//!   `supervisor`, `answersAt` (with `at`, when it answers a question) or `wontRun` (with
//!   `reason`, and `goesOnAt` when the agent goes on without that step at that time unless the user
//!   answers first, held.rs); `leave` says whether "Leave it" shows. The chat core words it.
//! - `actions`: the newest things Autopilot did in this chat, from its log, for the "Autopilot did
//!   3 things" card: `{ id, at, icon, title, asked, answer, why }`, `icon` `plane` for what it did
//!   and `block` for what it declined or left for the user.
//!
//! "Leave it" (`/api/autopilot` `op: "leaveCard"`) takes the card back: Autopilot never
//! answers that card, and its line goes.
//!
//! SEE-ALSO: server/src/server/autopilot_runtime.rs (sets the line), server/src/server/autopilot_answers.rs
//! (`taken_back`), packages/gx-chat-core/src/extras/autopilot_card.rs (the line and the run card).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, OnceLock, PoisonError};

use serde_json::{json, Value};

use super::log::{LogEntry, Outcome};
use crate::paths::GxserverPaths;

type Key = (String, String);

/// How many of a chat's newest actions its frame carries.
const ACTIONS_PER_CHAT: usize = 40;

/// The line on a waiting card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    /// Autopilot is checking it (a moment for most cards).
    Looking,
    /// Its supervisor was asked.
    Supervisor,
    /// A question in the user's wait: Autopilot answers it at this time (ms).
    AnswersAt(i64),
    /// Autopilot holds it for the user, with why, and the agent goes on without it at this time (ms).
    Held(String, i64),
    /// Autopilot left it for the user, with why (the end of "Autopilot won't run this: …").
    WontRun(String),
}

#[derive(Default)]
struct Cards {
    /// Each chat's line, with the fingerprint of the card it belongs to.
    lines: HashMap<Key, (String, Line)>,
    /// Cards the user took back with "Leave it", by fingerprint.
    taken: HashMap<Key, String>,
    /// Bumped on every change, for the chat long-poll's fingerprint.
    revisions: HashMap<Key, u64>,
}

fn cards() -> &'static Mutex<Cards> {
    static CARDS: OnceLock<Mutex<Cards>> = OnceLock::new();
    CARDS.get_or_init(Default::default)
}

fn key(project_id: &str, session_id: &str) -> Key {
    (project_id.to_string(), session_id.to_string())
}

fn bump(cards: &mut Cards, key: &Key) {
    *cards.revisions.entry(key.clone()).or_default() += 1;
}

/// Sets the line of the card with this fingerprint. Returns whether it changed.
pub fn set_line(project_id: &str, session_id: &str, fingerprint: &str, line: Line) -> bool {
    let key = key(project_id, session_id);
    let mut cards = cards().lock().unwrap_or_else(PoisonError::into_inner);
    if cards
        .taken
        .get(&key)
        .is_some_and(|taken| taken == fingerprint)
    {
        return false;
    }
    let next = (fingerprint.to_string(), line);
    if cards.lines.get(&key) == Some(&next) {
        return false;
    }
    cards.lines.insert(key.clone(), next);
    bump(&mut cards, &key);
    true
}

/// The chat's waiting card is now the one with this fingerprint (or none): a line kept for
/// another card goes. Returns whether it changed.
pub fn seen(project_id: &str, session_id: &str, fingerprint: Option<&str>) -> bool {
    let key = key(project_id, session_id);
    let mut cards = cards().lock().unwrap_or_else(PoisonError::into_inner);
    let stale = cards
        .lines
        .get(&key)
        .is_some_and(|(kept, _)| Some(kept.as_str()) != fingerprint);
    if fingerprint.is_none() {
        cards.taken.remove(&key);
    }
    if stale {
        cards.lines.remove(&key);
        bump(&mut cards, &key);
    }
    stale
}

/// A new card was stored for this chat: whatever line the last one had goes until Autopilot
/// looks at the new one. Returns whether it changed.
pub fn card_stored(project_id: &str, session_id: &str) -> bool {
    let key = key(project_id, session_id);
    let mut cards = cards().lock().unwrap_or_else(PoisonError::into_inner);
    if cards.lines.remove(&key).is_none() {
        return false;
    }
    bump(&mut cards, &key);
    true
}

/// Autopilot's supervisor left the card it was asked about for the user (or its time ran out):
/// the line on that card says so. Returns whether it changed.
pub fn supervisor_left(project_id: &str, session_id: &str, reason: &str) -> bool {
    let key = key(project_id, session_id);
    let mut cards = cards().lock().unwrap_or_else(PoisonError::into_inner);
    let Some((fingerprint, Line::Supervisor)) = cards.lines.get(&key).cloned() else {
        return false;
    };
    cards.lines.insert(
        key.clone(),
        (fingerprint, Line::WontRun(reason.to_string())),
    );
    bump(&mut cards, &key);
    true
}

/// "Leave it": the card whose line shows is the user's. Returns false when no line shows
/// (Autopilot already decided, or never looked at it).
///
/// CDXC:Autopilot 2026-12-05 DECISION:
/// User (Q511 B, Q512 A, round 1 Autopilot page): one line at the bottom of the card with "Leave it", which makes Autopilot skip this one card. It shows while Autopilot looks at the card, asks its supervisor or waits out a question's wait, and goes once Autopilot has decided. Round 3: the user renamed the button from "Leave it to me" to "Leave it", everywhere.
pub fn take_back(project_id: &str, session_id: &str) -> bool {
    let key = key(project_id, session_id);
    let mut cards = cards().lock().unwrap_or_else(PoisonError::into_inner);
    let Some((fingerprint, line)) = cards.lines.get(&key).cloned() else {
        return false;
    };
    if matches!(line, Line::WontRun(_) | Line::Held(..)) {
        return false;
    }
    cards.lines.remove(&key);
    cards.taken.insert(key.clone(), fingerprint);
    bump(&mut cards, &key);
    true
}

/// Whether the user took the card with this fingerprint back.
pub fn taken_back(project_id: &str, session_id: &str, fingerprint: &str) -> bool {
    cards()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .taken
        .get(&key(project_id, session_id))
        .is_some_and(|taken| taken == fingerprint)
}

/// What "Autopilot won't run this: …" says for a note Autopilot left the card with ("Claude's
/// safety check called this removal dangerous, so it waits for you." gives "Claude's safety check
/// called this removal dangerous").
pub fn wont_run_reason(note: &str) -> String {
    let note = note.trim().trim_end_matches('.');
    let note = note
        .strip_suffix(", so it waits for you")
        .or_else(|| note.strip_suffix(", so this one waits for you"))
        .unwrap_or(note)
        .trim();
    let proper = [
        "Claude",
        "Codex",
        "Antigravity",
        "Autopilot",
        "GitHub",
        "Copilot",
        "Grok",
        "Ghostex",
        "OMP",
    ];
    if proper.iter().any(|name| note.starts_with(name)) {
        return note.to_string();
    }
    let mut chars = note.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn line_json(line: &Line) -> Value {
    match line {
        Line::Looking => json!({ "state": "looking", "leave": true }),
        Line::Supervisor => json!({ "state": "supervisor", "leave": true }),
        Line::AnswersAt(at) => json!({
            "state": "answersAt",
            "at": crate::coordinators::iso_from_ms(*at),
            "leave": true,
        }),
        Line::WontRun(reason) => json!({ "state": "wontRun", "reason": reason, "leave": false }),
        // A chat from before held steps says only that Autopilot won't run it.
        Line::Held(reason, at) => json!({
            "state": "wontRun",
            "reason": reason,
            "goesOnAt": crate::coordinators::iso_from_ms(*at),
            "leave": false,
        }),
    }
}

/// The chat's line, as its frame's `card` carries it.
pub fn line_of(project_id: &str, session_id: &str) -> Option<Value> {
    cards()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .lines
        .get(&key(project_id, session_id))
        .map(|(_, line)| line_json(line))
}

/// Each chat's newest actions, from the log; loaded once, then kept by `note_action`.
fn actions() -> &'static Mutex<Option<HashMap<Key, Vec<LogEntry>>>> {
    static ACTIONS: OnceLock<Mutex<Option<HashMap<Key, Vec<LogEntry>>>>> = OnceLock::new();
    ACTIONS.get_or_init(Default::default)
}

fn counts(entry: &LogEntry) -> bool {
    !entry.session_id.is_empty()
        && !matches!(
            entry.outcome,
            Outcome::Waited | Outcome::Stale | Outcome::Fine
        )
}

fn keep(map: &mut HashMap<Key, Vec<LogEntry>>, entry: &LogEntry) {
    let list = map
        .entry(key(&entry.project_id, &entry.session_id))
        .or_default();
    list.push(entry.clone());
    if list.len() > ACTIONS_PER_CHAT {
        let extra = list.len() - ACTIONS_PER_CHAT;
        list.drain(..extra);
    }
}

/// A line was added to the log (under the log's lock, log.rs `append`).
pub(super) fn note_action(_paths: &GxserverPaths, entry: &LogEntry) {
    if !counts(entry) {
        return;
    }
    let mut actions = actions().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(map) = actions.as_mut() {
        keep(map, entry);
    }
    drop(actions);
    let mut cards = cards().lock().unwrap_or_else(PoisonError::into_inner);
    bump(&mut cards, &key(&entry.project_id, &entry.session_id));
}

fn chat_actions(paths: &GxserverPaths, project_id: &str, session_id: &str) -> Vec<LogEntry> {
    let loaded = actions()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_some();
    if !loaded {
        // Read outside this lock: `append` holds the log's lock while it calls `note_action`.
        let mut entries = super::log::read_recent(paths, usize::MAX);
        entries.reverse();
        let mut map = HashMap::new();
        for entry in entries.iter().filter(|entry| counts(entry)) {
            keep(&mut map, entry);
        }
        let mut actions = actions().lock().unwrap_or_else(PoisonError::into_inner);
        if actions.is_none() {
            *actions = Some(map);
        }
    }
    actions()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|map| map.get(&key(project_id, session_id)).cloned())
        .unwrap_or_default()
}

/// What the card asked about, from the log's "saw" ("It asked to run Bash: rm -rf build/" gives
/// "rm -rf build/").
fn subject(saw: &str) -> Option<String> {
    let rest = [
        "It asked to run ",
        "It asked on screen to run: ",
        "A Connectors call waits for approval: ",
    ]
    .iter()
    .find_map(|start| saw.strip_prefix(start))?;
    let rest = if saw.starts_with("It asked to run ") {
        // The command follows on the same line, or on lines of its own.
        (rest.split_once(':')).map_or(rest, |(_, command)| command)
    } else {
        rest
    };
    let rest = rest.split_whitespace().collect::<Vec<_>>().join(" ");
    (!rest.is_empty()).then(|| {
        if rest.chars().count() > 72 {
            format!("{}…", rest.chars().take(72).collect::<String>())
        } else {
            rest
        }
    })
}

fn first_sentence(text: &str) -> String {
    let text = text.trim();
    let end = text.find(". ").map(|at| at + 1).unwrap_or(text.len());
    text[..end].trim_end_matches('.').to_string()
}

/// Whether Autopilot declined it or left it for the user (the block icon).
fn held(entry: &LogEntry) -> bool {
    entry.outcome == Outcome::Parked
        || entry.did.starts_with("Declined")
        || entry.did.starts_with("Held it")
        || entry.did.starts_with("Kept it in plan mode")
}

/// The row's one line: "Approved rm -rf build/", "Declined git push origin main", "Switched to Work".
fn title(entry: &LogEntry) -> String {
    if entry.rule == "limit" {
        if let Some(account) = entry
            .did
            .strip_prefix("Moved it to ")
            .and_then(|rest| rest.split_once(" and sent"))
            .map(|(account, _)| account)
        {
            return format!("Switched to {account} at the usage limit");
        }
    }
    if let Some(answer) = entry
        .did
        .strip_prefix("Answered with its recommended choice: ")
        .or_else(|| {
            entry
                .did
                .strip_prefix("Answered with the recommended choices: ")
        })
        .or_else(|| entry.did.strip_prefix("Answered: "))
    {
        return format!("Answered: {}", answer.trim_end_matches('.'));
    }
    if !entry.step.is_empty() {
        let step = entry.step.trim_end_matches('.');
        if entry.did.starts_with("Approved") {
            return format!("Approved: {step}");
        } else if entry.did.starts_with("Declined") {
            return format!("Declined: {step}");
        } else if entry.did.starts_with("Held it") {
            return format!("Held: {step}");
        } else if entry.outcome == Outcome::Parked {
            return format!("Left for you: {step}");
        }
    }
    match subject(&entry.saw) {
        Some(subject) if entry.did.starts_with("Approved") => format!("Approved {subject}"),
        Some(subject) if entry.did.starts_with("Declined") => format!("Declined {subject}"),
        Some(subject) if entry.did.starts_with("Held it") => format!("Held {subject}"),
        Some(subject) if entry.outcome == Outcome::Parked => format!("Left {subject} for you"),
        _ if entry.did.starts_with("Left it for you") => "Left it for you".to_string(),
        _ => first_sentence(&entry.did),
    }
}

fn action_json(entry: &LogEntry) -> Value {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (&entry.at, &entry.did, &entry.saw).hash(&mut hasher);
    let why = if !entry.why.is_empty() {
        entry.why.clone()
    } else {
        entry
            .did
            .split_once("Left for you: ")
            .or_else(|| entry.did.split_once("Left it for you: "))
            .map(|(_, note)| note.to_string())
            .unwrap_or_default()
    };
    // The reason shows once, under Why: "Declined it and told the agent to carry on without it.
    // Left for you: <why>" answers "Declined it and told the agent to carry on without it.".
    let answer = match entry
        .did
        .split_once("Left for you: ")
        .or_else(|| entry.did.split_once("Left it for you: "))
    {
        Some((before, note)) if note.trim() == why.trim() => match before.trim_end() {
            "" => "Left it for you.".to_string(),
            before => before.to_string(),
        },
        _ => entry.did.clone(),
    };
    json!({
        "id": format!("{:x}", hasher.finish()),
        "at": entry.at,
        "icon": if held(entry) { "block" } else { "plane" },
        "title": title(entry),
        "asked": entry.saw,
        "answer": answer,
        "why": why,
    })
}

/// Adds `card` and `actions` to a chat frame's `autopilot` object.
pub fn insert(autopilot: &mut serde_json::Map<String, Value>, project_id: &str, session_id: &str) {
    if let Some(line) = line_of(project_id, session_id) {
        autopilot.insert("card".to_string(), line);
    }
    // Tests never read this computer's own Autopilot log.
    #[cfg(not(test))]
    let actions = chat_actions(
        &crate::paths::get_gxserver_paths(None),
        project_id,
        session_id,
    );
    #[cfg(test)]
    let actions: Vec<LogEntry> = Vec::new();
    if !actions.is_empty() {
        autopilot.insert(
            "actions".to_string(),
            Value::Array(actions.iter().map(action_json).collect()),
        );
    }
}

/// Changes with the chat's line and its actions, for the chat long-poll's fingerprint.
pub fn identity(project_id: &str, session_id: &str) -> u64 {
    cards()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .revisions
        .get(&key(project_id, session_id))
        .copied()
        .unwrap_or_default()
}
