//! A coordinator's work items: one item per line of work, named the way the user would name it,
//! with where it stands in one line, its status, who has the ball, the threads working on it, what
//! it asks of the user, what it waits on, its steps and its history. The coordinator keeps them with
//! `ghostex coordinator item …` (server/src/ghostex_cli/coordinator/item.rs) as it works; the chat
//! draws a card for each item that changed in a turn and the Work panel lists them all, both from
//! this record (`work` in `coordinatorThreads`, panel.rs).
//!
//! CDXC:Coordinators 2026-11-10 DECISION:
//! User, on the work items design page (work-items-view/page.html), wanting the replies to stop
//! "writing bunch of text at the bottom under Done / Needs you / etc which are jumbling up all the
//! tasks together" and "some sort of better view for understanding the work at high level (like
//! the board but even better)": Q2092 "B. Work items, with live cards under the reply"; Q2093 six
//! statuses: Needs you, Blocked (kept apart from Needs you: what needs the user now to unblock
//! work), Moving, Waiting, Later and Finished; Q2094 chores (rebuilds, test runs) hidden, never
//! items or steps the user sees; Q2095 an item's earlier card folds to one quiet line; Q2096 work
//! items replace the board and its open items move over once (migration 0074). A thread, a
//! question or a release step is never an item of its own: threads attach to an item, asks and
//! steps live inside it. Ghostex works out the status the user sees from the coordinator's word
//! and what it can see itself: an open ask that holds the work up is Blocked (a thread that is not
//! moving is not: the coordinator heals it, 2026-11-20), a thread waiting on the user is Needs you,
//! a working thread is Moving, and a wait on another item or an ask clears itself when that
//! finishes or is answered. Who has the ball (the owner) follows from the status.
//! SEE-ALSO: server/src/coordinators/board.rs (the old board, now drawn from these items for older
//! clients), server/src/storage/migrations/0074_coordinator_work_items.sql.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Local, NaiveDate, Utc};
use ghostex_gx_protocol::{
    answer_with_note,
    snooze::{self, SnoozeFor},
    split_note,
};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::kept::KeptItems;
use super::records::{now_iso, sql_error, SessionKey};
use super::work_prune::prune;
use super::worker_question_ping::split_picks;
use crate::domain::DomainStateError;
use crate::storage::kept_rows::kept;

/// The statuses, in the order the Work panel lists them: Needs you first. `idle` (Not being worked
/// on) is never stored: it is what an In progress item nobody is on is shown as (`derive`).
pub const WORK_STATUSES: [&str; 7] = [
    "needs", "blocked", "moving", "idle", "waiting", "later", "finished",
];

/// How many history events an item keeps.
pub(super) const HISTORY_KEEP: usize = 40;
/// How many of them the chat's copy carries.
const PANEL_HISTORY: usize = 8;
/// Finished and dropped items stay in the chat's copy this long, so a card in a recent turn can
/// still be drawn; the panel shows only today's under Finished.
const PANEL_RECENT_DAYS: i64 = 3;

/// A Waiting item the coordinator has not rechecked for this long is named in `item list` and
/// `status` until it does (`recheck_reason`).
const RECHECK_WAITING_DAYS: i64 = 2;
/// A Later item with no running thread that the coordinator has not touched for this long is
/// named in `item list --check` and `status` until it does (`parked_reason`).
const RECHECK_PARKED_DAYS: i64 = 3;
/// Where the delivery events are kept (the `metadata` table): `{projectId: {kind: Delivery}}`.
const DELIVERIES_KEY: &str = "coordinatorDeliveries";

/// The events a wait can name instead of words (`item wait W7 --on release`), with the words the
/// user reads.
///
/// CDXC:Coordinators 2026-11-15 DECISION:
/// User, of the Work panel's Waiting group: "Why do I see a lot of stuff on the work items in
/// waiting and in the other statuses that I think should be marked as done? Why does this keep
/// happening?" Every one of the 22 Waiting items waited on words ("the next release", "next phone
/// over-the-air update", "the next rebuild of your Mac app"), which never clear, so 15 delivered
/// items sat there after 11.7.1 shipped. On the options page (board-stale-options.html) the user
/// picked A (waits on known events), B (a nudge for stale Waiting and Later items) and D (done
/// when landed). A wait on one of these events closes once the event happens after the wait was
/// set, and the item comes back to the coordinator as delivered, to check and finish: Ghostex
/// still never finishes an item itself (turns.rs). What gxserver can see: a rebuild is the
/// running gxserver starting from an executable built after the wait (`cargo xtask rebuild` and
/// an app update both restart it), or `item delivered rebuild`; a release and a phone update are
/// published by GitHub Actions, which this computer cannot see, so the release flow records them
/// (`ghostex coordinator item delivered release v11.7.1`, ghostex-release skill), per project, so
/// another project's release clears nothing here.
pub const WAIT_EVENTS: [(&str, &str); 5] = [
    ("release", "release"),
    ("ota", "phone update"),
    ("rebuild", "rebuild"),
    ("cloud", "cloud run"),
    ("pr", "PR / CI"),
];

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

/// The event a wait word names (`release`, `ota`, `rebuild`, `cloud`, `pr` and a few spellings),
/// or `None` for words.
pub fn wait_event(word: &str) -> Option<&'static str> {
    match word.trim().to_ascii_lowercase().as_str() {
        "release" | "next-release" => Some("release"),
        "ota" | "phone-update" | "next-ota" => Some("ota"),
        "rebuild" | "app-rebuild" | "next-rebuild" => Some("rebuild"),
        "cloud" | "cloud-run" | "cloud-box" | "box-build" => Some("cloud"),
        "pr" | "ci" | "pr-ci" | "github-ci" => Some("pr"),
        _ => None,
    }
}

/// Parses a targeted external wait such as `cloud:<runId>` or `pr:<number>` (`pr:#2768`,
/// `ci:2768`), returning `(kind, target_id, normalized_on)` (CDXC:Coordinators 2026-12-27 WK-2).
pub fn parse_targeted_external_wait(word: &str) -> Option<(&'static str, String, String)> {
    let trimmed = word.trim();
    let (prefix, rest) = trimmed.split_once(':')?;
    let rest = rest.trim();
    if rest.is_empty() || rest.chars().any(char::is_whitespace) {
        return None;
    }
    match prefix.trim().to_ascii_lowercase().as_str() {
        "cloud" | "cloud-run" | "cloud-box" | "box-build" => {
            Some(("cloud", rest.to_string(), format!("cloud:{rest}")))
        }
        "pr" | "ci" => {
            let num = rest.trim_start_matches('#');
            if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) {
                Some(("pr", num.to_string(), format!("pr:{num}")))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn wait_event_words(kind: &str) -> &'static str {
    WAIT_EVENTS
        .iter()
        .find(|(event, _)| *event == kind)
        .map_or("", |(_, words)| words)
}

/// The latest time an event happened: when, and its name ("v11.7.1"), "" for none.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Delivery {
    pub at: String,
    pub name: String,
}

type ProjectDeliveries = HashMap<String, Delivery>;

/// The delivery events, read once from the database and kept current by `record_delivery`.
static DELIVERIES: std::sync::RwLock<Option<HashMap<String, ProjectDeliveries>>> =
    std::sync::RwLock::new(None);

/// When the executable this gxserver runs was built, read once at its start.
static RUNNING_BUILD: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

fn read_deliveries(db: &Connection) -> HashMap<String, ProjectDeliveries> {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        params![DELIVERIES_KEY],
        |row| row.get::<_, String>(0),
    )
    .ok()
    .and_then(|text| serde_json::from_str(&text).ok())
    .unwrap_or_default()
}

/// Reads the delivery events once, and notes this gxserver's build. Called where a database is at
/// hand: the panels' refresh (soon after start), `item` requests and `status`.
pub fn load_deliveries(db: &Connection) {
    note_running_build();
    if DELIVERIES.read().is_ok_and(|loaded| loaded.is_some()) {
        return;
    }
    let read = read_deliveries(db);
    if let Ok(mut loaded) = DELIVERIES.write() {
        loaded.get_or_insert(read);
    }
}

/// Notes when the running executable was built (its modification time), the first time it is
/// asked: a rebuild or an update replaces the file and restarts gxserver.
pub fn note_running_build() {
    RUNNING_BUILD.get_or_init(|| {
        let exe = std::env::current_exe().ok()?;
        let modified = std::fs::metadata(exe).ok()?.modified().ok()?;
        Some(DateTime::<Utc>::from(modified).to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
    });
}

fn project_deliveries(project_id: &str) -> ProjectDeliveries {
    DELIVERIES
        .read()
        .ok()
        .and_then(|loaded| loaded.as_ref()?.get(project_id).cloned())
        .unwrap_or_default()
}

/// The delivery events of a project as one text, for a cache that rebuilds when one happens
/// (session_work.rs).
pub(super) fn deliveries_stamp(project_id: &str) -> String {
    let sorted: std::collections::BTreeMap<String, Delivery> =
        project_deliveries(project_id).into_iter().collect();
    serde_json::to_string(&sorted).unwrap_or_default()
}

/// Records that an event happened now for the coordinator's project (`item delivered`).
fn record_delivery(
    db: &Connection,
    project_id: &str,
    kind: &str,
    name: &str,
    at: &str,
) -> Result<(), DomainStateError> {
    let all = super::playbook::in_write_transaction(db, |db| {
        let mut all = read_deliveries(db);
        let entry = all.entry(project_id.to_string()).or_default();
        let delivery = Delivery {
            at: at.to_string(),
            name: name.to_string(),
        };
        entry.insert(kind.to_string(), delivery.clone());
        // Store named `pr` / `cloud` deliveries under target-specific keys too so concurrent waits
        // like `--on pr:41 --on pr:42` stay independently satisfied instead of overwriting one slot.
        if kind.eq_ignore_ascii_case("pr") {
            let norm = name.trim().trim_start_matches('#');
            if !norm.is_empty() && norm.bytes().all(|b| b.is_ascii_digit()) {
                entry.insert(format!("pr:{norm}"), delivery);
            }
        } else if kind.eq_ignore_ascii_case("cloud") {
            let norm = name.trim();
            if !norm.is_empty() {
                entry.insert(format!("cloud:{norm}"), delivery);
            }
        }
        db.execute(
            r#"
            INSERT INTO metadata (key, value, updatedAt)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt
            "#,
            params![DELIVERIES_KEY, to_json(&all), at],
        )
        .map_err(sql_error)?;
        Ok(all)
    })?;
    if let Ok(mut loaded) = DELIVERIES.write() {
        *loaded = Some(all);
    }
    Ok(())
}

/// Persists a finished cloud run delivery under its specific `cloud:<runId>` slot in
/// `DELIVERIES_KEY` so explicit `--on cloud:<runId>` waits stay satisfied even after
/// `cloud_run_runs` prunes ended runs after 3 days. Never writes the project-wide bare `"cloud"`
/// slot (per-item bare `--on cloud` waits are settled individually via
/// [`settle_cloud_wait_on_item`]).
pub fn record_cloud_run_delivered(
    db: &Connection,
    project_id: &str,
    run_id: &str,
) -> Result<(), DomainStateError> {
    let norm = run_id.trim();
    if project_id.trim().is_empty() || norm.is_empty() {
        return Ok(());
    }
    let at = now_iso();
    let all = super::playbook::in_write_transaction(db, |db| {
        let mut all = read_deliveries(db);
        let entry = all.entry(project_id.to_string()).or_default();
        let delivery = Delivery {
            at: at.clone(),
            name: norm.to_string(),
        };
        entry.insert(format!("cloud:{norm}"), delivery);
        db.execute(
            r#"
            INSERT INTO metadata (key, value, updatedAt)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt
            "#,
            params![DELIVERIES_KEY, to_json(&all), at],
        )
        .map_err(sql_error)?;
        Ok(all)
    })?;
    if let Ok(mut loaded) = DELIVERIES.write() {
        *loaded = Some(all);
    }
    Ok(())
}

/// Marks matching open cloud wait(s) (`cloud:<run_id>` and, when `settle_bare` is true, bare
/// `cloud`) on one work item as over (`wait.over = run_id`) without affecting other items or
/// other coordinators. Returns `true` if any open wait on that item was settled.
pub fn settle_cloud_wait_on_item(
    db: &Connection,
    coord: &SessionKey,
    item_number: i64,
    run_id: &str,
    settle_bare: bool,
) -> Result<bool, DomainStateError> {
    let norm = run_id.trim();
    if norm.is_empty() {
        return Ok(false);
    }
    let settled = super::playbook::in_write_transaction(db, |db| {
        let Some(mut item) = read_item(db, coord, item_number)? else {
            return Ok(None);
        };
        if item.dropped_at.is_some() || item.finished_at.is_some() || item.status == "finished" {
            return Ok(None);
        }
        let mut changed = false;
        for wait in &mut item.waits {
            if !wait.over.is_empty() {
                continue;
            }
            let matches_explicit = parse_targeted_external_wait(&wait.on)
                .is_some_and(|(kind, tid, _)| kind == "cloud" && tid == norm);
            let matches_bare = settle_bare && wait_event(&wait.on) == Some("cloud");
            if matches_explicit || matches_bare {
                wait.over = norm.to_string();
                changed = true;
            }
        }
        if !changed {
            return Ok(None);
        }
        item.record("wait", format!("Cloud run {norm} ended"), &now_iso());
        write_work_item_row(db, coord, &item)?;
        Ok(Some(item))
    })?;
    if let Some(item) = settled {
        after_work_item_written(db, coord, &item);
        return Ok(true);
    }
    Ok(false)
}

pub(super) fn parse_time(at: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(at)
        .ok()
        .map(|at| at.with_timezone(&Utc))
}

/// A thread working on an item: its server (empty for this computer), project and session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkThread {
    pub server_id: String,
    pub project_id: String,
    pub session_id: String,
}

/// Something the item needs from the user: a question with one-click answers, or a task.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkAsk {
    /// Its question tag (`Q2101`), "" for an ask moved from the board without one.
    pub tag: String,
    /// What it asks, as its title: one short plain question or instruction.
    pub text: String,
    /// The longer explanation under the title (why, what to check, where), "" for none; asks
    /// stored before it read as "".
    ///
    /// CDXC:Coordinators 2026-11-10 DECISION:
    /// User, of dock rows showing the first words of a whole paragraph: "please we need to tell
    /// the agent to write a easy to understand title, and then the description can describe
    /// more". `item ask W7 "<title>" --detail "<the rest>"`.
    pub detail: String,
    /// One-click answers, the recommended ones ending in `*` ("Yes*,No"); "" for a task.
    pub answers: String,
    /// The user may tick several of `answers` and send them together (`item ask --multiple`): its
    /// card's Choices menu has a box per answer and a Send, and the answer reads "macOS, Windows".
    ///
    /// CDXC:Coordinators 2026-11-25 DECISION:
    /// User, picking variant C "Checkboxes in the Choices menu" for a Needs you ask with several
    /// answers (question-style-page Q4933): "has to be inside choices". The card keeps its one
    /// Choices button; nothing is sent until Send, and single-answer asks stay as they were.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub multiple: bool,
    /// The work stops until the user does it: the item is Blocked while it is open.
    pub holds: bool,
    /// A file or link with the steps to follow.
    pub steps: String,
    /// The answer the user gave ("" for none; a task's Mark done records "Done").
    pub answered: String,
    /// What the user wrote beside the answers they picked, "" for none. Words sent without a pick
    /// are `answered` itself. Additive: an older gxserver drops it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub answer_note: String,
    pub asked_at: String,
    /// Answered, done or withdrawn.
    pub settled_at: Option<String>,
    pub withdrawn: bool,
    /// Snoozed by the user until this moment (ISO): out of the dock and the Needs you count until
    /// then, still listed in the Work panel (`snooze` below).
    pub snoozed_until: Option<String>,
    /// A command the user runs for it, which its dock row shows as a chip that copies it
    /// (`ghostex needs-you add --command`), "" for none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    /// The thread whose `ghostex needs-you add` made this ask: the user's answer goes to that
    /// thread too (server/src/session_needs_you/thread.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_thread: Option<WorkThread>,
    /// Where its question lives: `Some(true)` for a question the coordinator's chat asked (a form,
    /// a one-click link or a Live page with this tag, put on the board with `item ask --tag`), which
    /// that question's answer settles; `Some(false)` for the ask's own card, which only its own
    /// answer settles; `None` for an ask stored before this was kept, which settles by its tag as it
    /// always did.
    ///
    /// CDXC:Coordinators 2026-11-25 WHY:
    /// W1026's "Post this reply on issue #746?" (Q4846) was settled as "Answered in the chat" when
    /// the user answered a Live page a thread had tagged Q4846 too ("Keep the dot"), and left Needs
    /// you unanswered: the chat's ledger settled every ask naming an answered tag, whatever asked
    /// it. An answer now settles only the question it answers (`settle_answered_items`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_question: Option<bool>,
    /// A short description per answer (`--answer-detail`), keyed by its label, shown behind an
    /// "i" on that answer's button (session_needs_you/answer_details.rs). Additive.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub answer_details: std::collections::BTreeMap<String, String>,
    /// Optional verified desktop window (`ghostex needs-you add --window <id or app>`). Additive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) screen_target: Option<crate::notification_feed::screen_target::ScreenTarget>,
}

impl WorkAsk {
    pub fn is_open(&self) -> bool {
        self.settled_at.is_none()
    }

    /// Whether the coordinator's own `item ask` rang when it was asked: one that names a question
    /// its chat or a page asked rings there, and a thread's rings from that thread.
    pub(crate) fn rings_when_asked(&self) -> bool {
        self.from_thread.is_none() && self.chat_question != Some(true)
    }

    /// The whole answer as an agent reads it: what was picked, then the note beside it.
    pub fn answer_words(&self) -> String {
        answer_with_note(&self.answered, &self.answer_note)
    }

    /// Whether the chat's answer to its tag (a form, a link, a page) answers this ask.
    fn settles_with_chat(&self) -> bool {
        self.chat_question != Some(false)
    }

    /// Whether this ask is currently snoozed until a future time.
    pub fn is_snoozed(&self, now: DateTime<Utc>) -> bool {
        self.snoozed_until
            .as_deref()
            .and_then(|until| DateTime::parse_from_rfc3339(until).ok())
            .is_some_and(|at| at.with_timezone(&Utc) > now)
    }
}

/// What the item waits on: another item (`W12`), an ask (`Q12`), an event (`release`, `ota`,
/// `rebuild`), or a due date (`date` with `until`). Older stored free-text waits still read cleanly.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkWait {
    pub on: String,
    /// When it is expected (`YYYY-MM-DD` or RFC 3339 timestamp), "" for none.
    pub until: String,
    pub since: String,
    /// Optional repeat interval for recurring chores (`7d`, `14d`, `30d`, `1d`), "" for one-off.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub every: String,
    /// A wait on a question that is over: `answered` or `gone` (question_waits.rs), "" while it
    /// holds.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub over: String,
}

/// Parses a repeat interval (`--every 7d`, `1w`, `daily`, `weekly`, `biweekly`, `monthly`) into
/// `(days, normalized_label)`.
pub fn parse_repeat_days(every: &str) -> Option<(i64, String)> {
    let raw = every.trim().to_ascii_lowercase();
    let days = match raw.as_str() {
        "daily" | "day" => 1,
        "weekly" | "week" => 7,
        "biweekly" | "fortnightly" => 14,
        "monthly" | "month" => 30,
        _ if raw.ends_with('d') => raw.strip_suffix('d')?.parse::<i64>().ok()?,
        _ if raw.ends_with('w') => raw.strip_suffix('w')?.parse::<i64>().ok()?.checked_mul(7)?,
        _ if raw.ends_with('m') => raw
            .strip_suffix('m')?
            .parse::<i64>()
            .ok()?
            .checked_mul(30)?,
        _ => return None,
    };
    (1..=365)
        .contains(&days)
        .then(|| (days, format!("{days}d")))
}

/// Whether `until` is a valid `YYYY-MM-DD` date or RFC 3339 timestamp.
fn is_valid_until(until: &str) -> bool {
    let trimmed = until.trim();
    NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").is_ok() || parse_time(trimmed).is_some()
}

/// Whether `until` is due today (`Some(0)`) or overdue by `d` days (`Some(d)`), or `None` when it
/// is still in the future or not a parseable date/time.
fn until_due_days(until: &str, now: DateTime<Utc>) -> Option<i64> {
    let trimmed = until.trim();
    if trimmed.is_empty() {
        return None;
    }
    let today = now.with_timezone(&Local).date_naive();
    if let Some(at) = parse_time(trimmed) {
        if at > now {
            return None;
        }
        let due_day = at.with_timezone(&Local).date_naive();
        return Some(today.signed_duration_since(due_day).num_days().max(0));
    }
    let day = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").ok()?;
    let diff = today.signed_duration_since(day).num_days();
    (diff >= 0).then_some(diff)
}

/// Builds a targeted refusal when `item wait --on` receives plain text instead of a real target
/// (work-items review Card 5).
fn refuse_free_text_wait(name: &str, raw: &str) -> String {
    let tokens: Vec<&str> = raw
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '.')
        .filter(|token| !token.is_empty())
        .collect();
    if let Some(q) = tokens
        .iter()
        .find_map(|token| question_tag(token.trim_matches(['.', '-'])))
    {
        return format!(
            "Do not bury {q} in plain words (\"{raw}\"): wait on the real question with `ghostex coordinator item wait {name} --on {q}` (or ask it with `item ask {name}` if it was not sent yet)."
        );
    }
    if let Some(w) = tokens.iter().find(|token| {
        let t = token.trim_matches(['.', '-']);
        is_bare_item_ref(t)
    }) {
        let w = w
            .trim_matches(['.', '-'])
            .to_ascii_uppercase()
            .replacen('B', "W", 1);
        return format!(
            "Do not bury {w} in plain words (\"{raw}\"): wait on that item directly with `ghostex coordinator item wait {name} --on {w}`."
        );
    }
    if let Some(date) = tokens
        .iter()
        .find(|token| NaiveDate::parse_from_str(token.trim_matches('.'), "%Y-%m-%d").is_ok())
    {
        let date = date.trim_matches('.');
        return format!(
            "Use a due-date wait instead of plain words (\"{raw}\"): `ghostex coordinator item wait {name} --until {date}` (add `--every 7d` for a weekly chore)."
        );
    }
    let lower = raw.to_ascii_lowercase();
    let has_semver = tokens.iter().any(|token| {
        let t = token.trim_start_matches(['v', 'V']).trim_end_matches('.');
        let parts: Vec<&str> = t.split('.').collect();
        parts.len() >= 2
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    });
    if lower.contains("rebuild") || lower.contains("rebuilt") {
        return format!(
            "Plain-text wait refused (\"{raw}\"): use the typed rebuild event `ghostex coordinator item wait {name} --on rebuild` so it clears automatically on the next rebuild."
        );
    }
    if lower.contains("ota")
        || lower.contains("phone update")
        || lower.contains("phone build")
        || lower.contains("app build")
        || lower.contains("testflight")
        || lower.contains("play store")
        || lower.contains("app store")
    {
        return format!(
            "Plain-text wait refused (\"{raw}\"): use `ghostex coordinator item wait {name} --on ota` (or `--until YYYY-MM-DD` for a specific date) so it can clear."
        );
    }
    if has_semver
        || lower.contains("release")
        || lower.contains("ships")
        || lower.contains("ship ")
        || lower.ends_with(" ship")
    {
        return format!(
            "Plain-text wait refused (\"{raw}\"): use `ghostex coordinator item wait {name} --on release` so it clears automatically when the next release ships."
        );
    }
    if lower.contains("cloud")
        || lower.contains("box-build")
        || lower.contains("build box")
        || lower.contains("agent37")
        || lower.contains("instabox")
    {
        return format!(
            "Plain-text wait refused (\"{raw}\"): use `ghostex coordinator item wait {name} --on cloud` (or `--on cloud:<runId>`) so it tracks the cloud run directly."
        );
    }
    if lower.contains("pull request")
        || lower.contains("pr #")
        || lower.contains("pr#")
        || lower.contains("github actions")
        || lower.contains(" ci")
        || lower.starts_with("ci ")
    {
        return format!(
            "Plain-text wait refused (\"{raw}\"): use `ghostex coordinator item wait {name} --on pr:<number>` (or `--on pr`). Ghostex does not poll GitHub PRs automatically; once a worker reports the PR/CI result, clear it with `ghostex coordinator item delivered pr <number>`."
        );
    }
    format!(
        "A wait must name a real target, not plain words (\"{raw}\"): use `--on Q<n>` (a question), `--on W<n>` (another item), `--on cloud[:<runId>]`, `--on pr[:<num>]`, `--on release`, `--on ota` (phone update), `--on rebuild`, or a due date (`--until YYYY-MM-DD`, with optional `--every 7d`). Put notes in the optional trailing line, or park it with `ghostex coordinator item edit {name} --status parked`."
    )
}

/// A step of the item. A chore (a rebuild, a test run) is kept but never shown (Q2094).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkStep {
    pub text: String,
    pub done: bool,
    pub at: String,
    pub chore: bool,
}

/// One change to the item, for its history and the chat's cards.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkEvent {
    pub at: String,
    /// add, now, step, ask, answer, reply, wait, done, drop, restore, status, thread, edit, moved,
    /// settle.
    pub kind: String,
    pub text: String,
    /// The coordinator's status after the change.
    pub status: String,
}

/// One row of `coordinator_work_items`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkItem {
    pub number: i64,
    pub title: String,
    /// The coordinator's word: later, needs, blocked, moving, waiting or finished.
    pub status: String,
    /// What kind of Later: next, held, parked, backlog, or "".
    pub reason: String,
    /// Where it stands, in one line; replaced, never appended.
    pub now: String,
    pub link: String,
    pub release: String,
    /// Where a finished item actually landed: `main`, `app`, `release`, `phone`, `none`, or `""`
    /// for older items and user card drags (migration 0095, work-items review Card 6).
    pub landed: String,
    pub untested: bool,
    /// The user's tag (one of the sidebar's session tags), "" for none.
    pub tag: String,
    /// Exists only to place or hide one thread (a board pin): it takes the thread's title, and
    /// putting the thread back on its own state deletes it.
    pub for_thread: bool,
    pub threads: Vec<WorkThread>,
    pub asks: Vec<WorkAsk>,
    pub waits: Vec<WorkWait>,
    pub steps: Vec<WorkStep>,
    /// User requests linked to this item as per-ask checklist rows (`requestsJson`, migration 0096).
    pub requests: Vec<super::work_requests::WorkRequestLink>,
    /// Multiple links/PRs attached to this item (`linksJson`, migration 0096); `link` keeps the
    /// first entry for older clients.
    pub links: Vec<String>,
    /// Earlier matching item notice recorded when added or restored (e.g. `"14 Nov (W24)"`).
    pub asked_before: String,
    pub history: Vec<WorkEvent>,
    pub created_at: String,
    pub updated_at: String,
    pub finished_at: Option<String>,
    pub dropped_at: Option<String>,
    /// When the user marked this finished item seen (`userSeenAt`, migration 0097); no longer read
    /// since the "Finished since you looked" feature went (2026-12-08), kept for going back.
    pub user_seen_at: Option<String>,
    /// Optional one-level parent item number (`parentNumber`, migration 0097, Q638).
    pub parent_number: Option<i64>,
}

impl WorkItem {
    pub fn reference(&self) -> String {
        format!("W{}", self.number)
    }

    pub fn has_thread(&self, project_id: &str, session_id: &str) -> bool {
        self.threads
            .iter()
            .any(|thread| thread.project_id == project_id && thread.session_id == session_id)
    }

    pub(super) fn record(&mut self, kind: &str, text: impl Into<String>, at: &str) {
        self.history.push(WorkEvent {
            at: at.to_string(),
            kind: kind.to_string(),
            text: text.into(),
            status: if self.finished_at.is_some() {
                "finished".to_string()
            } else {
                self.status.clone()
            },
        });
        if self.history.len() > HISTORY_KEEP {
            let extra = self.history.len() - HISTORY_KEEP;
            self.history.drain(..extra);
        }
        self.updated_at = at.to_string();
    }

    /// The question tags its open asks and its own words name, for the chat's ledger.
    fn question_tags(&self, ask: Option<&WorkAsk>) -> Vec<String> {
        match ask {
            Some(ask) if !ask.tag.is_empty() => vec![ask.tag.to_ascii_uppercase()],
            Some(ask) => tag_words(&format!("{}\n\n{}", ask.text, self.now)),
            None => tag_words(&format!("{}\n\n{}", self.title, self.now)),
        }
    }
}

/// Each thread's holder by (project, session): the first of `items` that has it on, the item
/// `items.iter().find(|item| item.has_thread(project, session))` finds, read in one pass instead
/// of a scan of every item for every thread (a coordinator here has ~2,000 threads, ~900 items).
pub(super) fn thread_holders(items: &[WorkItem]) -> HashMap<(&str, &str), &WorkItem> {
    let mut holders = HashMap::new();
    for item in items {
        for thread in &item.threads {
            holders
                .entry((thread.project_id.as_str(), thread.session_id.as_str()))
                .or_insert(item);
        }
    }
    holders
}

fn tag_words(text: &str) -> Vec<String> {
    ghostex_gx_chat_core::transcript::open_questions::tag_words(&text.replace('`', ""))
}

fn json_list<T: for<'de> Deserialize<'de>>(row: &Row<'_>, column: &str) -> Vec<T> {
    row.get::<_, String>(column)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub(super) fn item_from_row(row: &Row<'_>) -> rusqlite::Result<WorkItem> {
    Ok(WorkItem {
        number: row.get("itemNumber")?,
        title: row.get("title")?,
        status: row.get("status")?,
        reason: row.get("reason")?,
        now: row.get("nowLine")?,
        link: row.get("link")?,
        release: row.get("release")?,
        landed: row.get::<_, String>("landed").unwrap_or_default(),
        untested: row.get::<_, i64>("untested")? != 0,
        tag: row.get("tag")?,
        for_thread: row.get::<_, i64>("forThread")? != 0,
        threads: json_list(row, "threadsJson"),
        asks: json_list(row, "asksJson"),
        waits: json_list(row, "waitsJson"),
        steps: json_list(row, "stepsJson"),
        requests: json_list(row, "requestsJson"),
        links: json_list(row, "linksJson"),
        asked_before: row.get::<_, String>("askedBefore").unwrap_or_default(),
        history: json_list(row, "historyJson"),
        created_at: row.get("createdAt")?,
        updated_at: row.get("updatedAt")?,
        finished_at: row.get("finishedAt")?,
        dropped_at: row.get("droppedAt")?,
        user_seen_at: row.get::<_, Option<String>>("userSeenAt").unwrap_or(None),
        parent_number: row.get::<_, Option<i64>>("parentNumber").unwrap_or(None),
    })
}

/// Every item of one coordinator, oldest first.
pub fn list_work_items(
    db: &Connection,
    key: &SessionKey,
) -> Result<Vec<WorkItem>, DomainStateError> {
    if let Some(items) = kept_work_items(db, key) {
        return Ok(items.to_vec());
    }
    list_work_items_where(db, key, "SELECT * FROM coordinator_work_items WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 ORDER BY itemNumber")
}

/// `list_work_items` from memory, or `None` when this connection has to ask the database
/// (`storage::kept_rows`).
pub(super) fn kept_work_items(db: &Connection, key: &SessionKey) -> Option<Arc<Vec<WorkItem>>> {
    let kept = kept::<KeptItems>(db)?;
    Some(kept.by_coordinator.get(key).cloned().unwrap_or_default())
}

/// The items of one coordinator that `sql` (a query over `coordinator_work_items` taking the
/// coordinator's key as ?1 and ?2) selects.
fn list_work_items_where(
    db: &Connection,
    key: &SessionKey,
    sql: &str,
) -> Result<Vec<WorkItem>, DomainStateError> {
    let mut statement = db.prepare_cached(sql).map_err(sql_error)?;
    let rows = statement
        .query_map([&key.0, &key.1], item_from_row)
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows)
}

/// Monotonic counter bumped whenever any connection writes to `coordinator_work_items` (both via
/// the SQLite `update_hook` on pooled connections and explicitly post-commit).
static WORK_ITEMS_WRITE_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Number of pooled connections with an uncommitted or not-yet-dropped write to
/// `coordinator_work_items`.
static WORK_ITEMS_ACTIVE_WRITERS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

pub fn note_work_items_write_started() {
    WORK_ITEMS_ACTIVE_WRITERS.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    WORK_ITEMS_WRITE_GEN.fetch_add(1, std::sync::atomic::Ordering::Release);
}

pub fn note_work_items_write_finished() {
    WORK_ITEMS_WRITE_GEN.fetch_add(1, std::sync::atomic::Ordering::Release);
    WORK_ITEMS_ACTIVE_WRITERS.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
}

pub fn note_work_items_written() {
    WORK_ITEMS_WRITE_GEN.fetch_add(1, std::sync::atomic::Ordering::Release);
}

pub fn work_items_write_generation() -> u64 {
    WORK_ITEMS_WRITE_GEN.load(std::sync::atomic::Ordering::Acquire)
}

pub(crate) fn work_items_active_writers() -> usize {
    WORK_ITEMS_ACTIVE_WRITERS.load(std::sync::atomic::Ordering::Acquire)
}

/// Every coordinator's items, for the supervisor's tick. A database without the table (a test
/// fixture) reads as no items. While a coordinator's items are unchanged this is the very same
/// list, so the panels' "built from the same items" check is a pointer comparison.
pub fn list_all_work_items(db: &Connection) -> HashMap<SessionKey, Arc<Vec<WorkItem>>> {
    if let Some(kept) = kept::<KeptItems>(db) {
        return kept.by_coordinator.clone();
    }
    let mut items: HashMap<SessionKey, Vec<WorkItem>> = HashMap::new();
    let Ok(mut statement) =
        db.prepare_cached("SELECT * FROM coordinator_work_items ORDER BY itemNumber")
    else {
        return HashMap::new();
    };
    let Ok(rows) = statement.query_map([], |row| {
        let key = (
            row.get("coordinatorProjectId")?,
            row.get("coordinatorSessionId")?,
        );
        Ok((key, item_from_row(row)?))
    }) else {
        return HashMap::new();
    };
    for (key, item) in rows.flatten() {
        items.entry(key).or_default().push(item);
    }
    items
        .into_iter()
        .map(|(key, items)| (key, Arc::new(items)))
        .collect()
}

fn read_item(
    db: &Connection,
    key: &SessionKey,
    number: i64,
) -> Result<Option<WorkItem>, DomainStateError> {
    db.query_row(
        "SELECT * FROM coordinator_work_items WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND itemNumber = ?3",
        params![key.0, key.1, number],
        item_from_row,
    )
    .optional()
    .map_err(sql_error)
}

fn to_json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "[]".to_string())
}

/// Whether a coordinator's turn that started at `since` put something new on the user: an ask it
/// opened (an item ask, Blocked while it `holds`), or an item it moved into Needs you or Blocked
/// that is still there. A finished or dropped item never counts.
///
/// CDXC:Notifications 2026-11-13 DECISION:
/// User: "we're getting way too many notifications from the coordinator when it finishes. I
/// don't think anyone cares about when the coordinator finishes. Please disable those. Just show
/// for new needs-you, blocked or approval: those need user attention." A coordinator's handover
/// ends with a ❓ Needs you section nearly every turn, repeating what already waits, so its text no
/// longer decides; its board does (`turn_raised_for_user` in presentation.rs).
pub fn raised_for_user_since(items: &[WorkItem], since: DateTime<Utc>) -> bool {
    let after =
        |at: &str| DateTime::parse_from_rfc3339(at).is_ok_and(|at| at.with_timezone(&Utc) >= since);
    items
        .iter()
        .filter(|item| item.dropped_at.is_none())
        .any(|item| {
            if item
                .asks
                .iter()
                .any(|ask| ask.is_open() && !ask.withdrawn && after(&ask.asked_at))
            {
                return true;
            }
            if item.finished_at.is_some()
                || !matches!(item.status.as_str(), "needs" | "blocked")
                || said_done(item)
                || finished_before_asks(item)
            {
                return false;
            }
            // When it last entered its current status (the event whose status changed to it).
            let mut previous: Option<&str> = None;
            let mut entered: Option<&str> = None;
            for event in &item.history {
                if event.status == item.status && previous != Some(item.status.as_str()) {
                    entered = Some(event.at.as_str());
                }
                previous = Some(event.status.as_str());
            }
            after(entered.unwrap_or(item.created_at.as_str()))
        })
}

/// Open, non-snoozed waiting-window targets held by `key`'s non-dropped work items, as
/// `(asked_at, tag, screen_target)`.
pub(crate) fn open_window_targets(
    db: &Connection,
    key: &SessionKey,
) -> Vec<(
    String,
    String,
    crate::notification_feed::screen_target::ScreenTarget,
)> {
    let now = Utc::now();
    let Ok(mut statement) = db.prepare_cached(
        "SELECT asksJson FROM coordinator_work_items \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 \
         AND droppedAt IS NULL AND asksJson != '[]'",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = statement.query_map([&key.0, &key.1], |row| row.get::<_, String>(0)) else {
        return Vec::new();
    };
    rows.flatten()
        .flat_map(|asks_json| serde_json::from_str::<Vec<WorkAsk>>(&asks_json).unwrap_or_default())
        .filter(|ask| ask.is_open() && !ask.is_snoozed(now))
        .filter_map(|ask| {
            let target = ask
                .screen_target
                .filter(|t| t.verified && t.window_id.is_some())?;
            Some((ask.asked_at, ask.tag, target))
        })
        .collect()
}

/// Clears `screen_target` from any open work ask on `key` pointing at `window_id`.
/// Returns whether any item changed.
pub(crate) fn clear_window_target_for_coordinator(
    db: &Connection,
    key: &SessionKey,
    window_id: u32,
) -> bool {
    let Ok(items) = list_work_items_where(
        db,
        key,
        "SELECT * FROM coordinator_work_items \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 \
         AND droppedAt IS NULL AND asksJson != '[]' ORDER BY itemNumber",
    ) else {
        return false;
    };
    let mut changed = false;
    for mut item in items {
        let mut item_changed = false;
        for ask in &mut item.asks {
            if ask.is_open()
                && ask
                    .screen_target
                    .as_ref()
                    .is_some_and(|t| t.window_id == Some(window_id))
            {
                ask.screen_target = None;
                item_changed = true;
            }
        }
        if item_changed && write_work_item(db, key, &item).is_ok() {
            changed = true;
        }
    }
    changed
}

/// Whether `error` is a SQLite `PRIMARY KEY` or `UNIQUE` constraint violation.
pub(crate) fn is_unique_constraint_error(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(err, _)
            if err.code == rusqlite::ErrorCode::ConstraintViolation
                && matches!(
                    err.extended_code,
                    rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY
                        | rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
                )
    )
}

pub(crate) fn after_work_item_written(db: &Connection, key: &SessionKey, item: &WorkItem) {
    note_work_items_written();
    if item.asks.iter().any(|ask| ask.screen_target.is_some())
        || crate::notification_feed::screen_target::has_window_target_for_session(&key.1)
    {
        crate::session_needs_you::window::sync_after_work_item_write(db, &key.0, &key.1);
    }
}

/// Runs post-commit notifications/caches for one or more coordinators whose work items were
/// written inside a multi-row transaction (`transfer_items`, `run_coordinator_import`). Must only
/// be called after the enclosing SQLite transaction commits.
pub(crate) fn after_work_items_committed(db: &Connection, keys: &[&SessionKey]) {
    debug_assert!(db.is_autocommit());
    note_work_items_written();
    for key in keys {
        crate::session_needs_you::window::sync_after_work_item_write(db, &key.0, &key.1);
    }
}

pub(crate) fn write_work_item_row(
    db: &Connection,
    key: &SessionKey,
    item: &WorkItem,
) -> Result<(), DomainStateError> {
    db.execute(
        r#"
        INSERT INTO coordinator_work_items (
          coordinatorProjectId, coordinatorSessionId, itemNumber, title, status, reason, nowLine,
          link, release, landed, untested, tag, forThread, threadsJson, asksJson, waitsJson,
          stepsJson, requestsJson, linksJson, askedBefore, historyJson, createdAt, updatedAt,
          finishedAt, droppedAt, userSeenAt, parentNumber
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27)
        ON CONFLICT (coordinatorProjectId, coordinatorSessionId, itemNumber) DO UPDATE SET
          title = excluded.title, status = excluded.status, reason = excluded.reason,
          nowLine = excluded.nowLine, link = excluded.link, release = excluded.release,
          landed = excluded.landed, untested = excluded.untested, tag = excluded.tag,
          forThread = excluded.forThread, threadsJson = excluded.threadsJson,
          asksJson = excluded.asksJson, waitsJson = excluded.waitsJson,
          stepsJson = excluded.stepsJson, requestsJson = excluded.requestsJson,
          linksJson = excluded.linksJson, askedBefore = excluded.askedBefore,
          historyJson = excluded.historyJson, updatedAt = excluded.updatedAt,
          finishedAt = excluded.finishedAt, droppedAt = excluded.droppedAt,
          userSeenAt = excluded.userSeenAt, parentNumber = excluded.parentNumber
        "#,
        params![
            key.0,
            key.1,
            item.number,
            item.title,
            item.status,
            item.reason,
            item.now,
            item.link,
            item.release,
            item.landed,
            i64::from(item.untested),
            item.tag,
            i64::from(item.for_thread),
            to_json(&item.threads),
            to_json(&item.asks),
            to_json(&item.waits),
            to_json(&item.steps),
            to_json(&item.requests),
            to_json(&item.links),
            item.asked_before,
            to_json(&item.history),
            item.created_at,
            item.updated_at,
            item.finished_at,
            item.dropped_at,
            item.user_seen_at,
            item.parent_number,
        ],
    )
    .map_err(sql_error)?;
    crate::inbox_deliveries::note_asks(db, (&key.0, &key.1), item).map_err(sql_error)
}

/// Inserts a brand-new work item row (`INSERT`, never `ON CONFLICT DO UPDATE`).
/// Returns `Ok(true)` if inserted, or `Ok(false)` if `(projectId, sessionId, itemNumber)` already
/// exists so the caller can allocate the next free number instead of overwriting another item.
fn try_insert_work_item_row(
    db: &Connection,
    key: &SessionKey,
    item: &WorkItem,
) -> Result<bool, DomainStateError> {
    match db.execute(
        r#"
        INSERT INTO coordinator_work_items (
          coordinatorProjectId, coordinatorSessionId, itemNumber, title, status, reason, nowLine,
          link, release, landed, untested, tag, forThread, threadsJson, asksJson, waitsJson,
          stepsJson, requestsJson, linksJson, askedBefore, historyJson, createdAt, updatedAt,
          finishedAt, droppedAt, userSeenAt, parentNumber
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27)
        "#,
        params![
            key.0,
            key.1,
            item.number,
            item.title,
            item.status,
            item.reason,
            item.now,
            item.link,
            item.release,
            item.landed,
            i64::from(item.untested),
            item.tag,
            i64::from(item.for_thread),
            to_json(&item.threads),
            to_json(&item.asks),
            to_json(&item.waits),
            to_json(&item.steps),
            to_json(&item.requests),
            to_json(&item.links),
            item.asked_before,
            to_json(&item.history),
            item.created_at,
            item.updated_at,
            item.finished_at,
            item.dropped_at,
            item.user_seen_at,
            item.parent_number,
        ],
    ) {
        Ok(_) => {
            crate::inbox_deliveries::note_asks(db, (&key.0, &key.1), item).map_err(sql_error)?;
            Ok(true)
        }
        Err(error) if is_unique_constraint_error(&error) => Ok(false),
        Err(error) => Err(sql_error(error)),
    }
}

/// Inserts a new work item at its pre-assigned `item.number`, refusing any existing row instead of
/// upserting over another item. Pure SQLite write: callers must hold an active write transaction
/// and run [`after_work_item_written`] / [`after_work_items_committed`] strictly after commit.
pub(crate) fn insert_work_item_strict(
    db: &Connection,
    key: &SessionKey,
    item: &WorkItem,
) -> Result<(), DomainStateError> {
    if !try_insert_work_item_row(db, key, item)? {
        return Err(DomainStateError::corrupt_state(format!(
            "Work item W{} already exists for {}:{}; refusing to overwrite it.",
            item.number, key.0, key.1
        )));
    }
    Ok(())
}

/// Allocates the next free `W<number>` and inserts `item` inside an already-open SQLite write
/// transaction (never upserting over an existing row; retries with the next number on PK conflict).
/// Caller must call [`after_work_item_written`] or [`after_work_items_committed`] after commit.
pub(crate) fn insert_new_work_item_in_tx(
    db: &Connection,
    key: &SessionKey,
    item: &mut WorkItem,
) -> Result<i64, DomainStateError> {
    debug_assert!(!db.is_autocommit());
    const MAX_ALLOC_ATTEMPTS: usize = 64;
    let mut min_next = 1i64;
    for _ in 0..MAX_ALLOC_ATTEMPTS {
        let candidate = next_item_number(db, key)?.max(min_next);
        item.number = candidate;
        if try_insert_work_item_row(db, key, item)? {
            return Ok(candidate);
        }
        min_next = candidate.saturating_add(1);
    }
    Err(DomainStateError::corrupt_state(format!(
        "Could not allocate a unique work item number for {}:{} after {MAX_ALLOC_ATTEMPTS} attempts.",
        key.0, key.1
    )))
}

/// Allocates the next free `W<number>` and inserts `item` atomically inside one `BEGIN IMMEDIATE`
/// write transaction (or inside the caller's active write transaction). Uses strict `INSERT` (never
/// an upsert over another item) and retries with the next number if a number already exists.
///
/// CDXC:Coordinators 2026-12-28 WHY:
/// Starting several threads at once (`start-thread`, `item add`, remote bridge, `import`,
/// `handoff`) called `next_item_number` and `write_work_item` (an upsert) outside one write
/// transaction, so two concurrent callers took the same `W<n>` and the second overwrote the first.
#[cfg(test)]
pub(crate) fn insert_new_work_item(
    db: &Connection,
    key: &SessionKey,
    item: &mut WorkItem,
) -> Result<i64, DomainStateError> {
    let outer_autocommit = db.is_autocommit();
    let number =
        super::playbook::in_write_transaction(db, |db| insert_new_work_item_in_tx(db, key, item))?;
    if outer_autocommit {
        after_work_item_written(db, key, item);
    }
    Ok(number)
}

pub(crate) fn write_work_item(
    db: &Connection,
    key: &SessionKey,
    item: &WorkItem,
) -> Result<(), DomainStateError> {
    write_work_item_row(db, key, item)?;
    super::step_lines::note_item(db, key, item);
    if db.is_autocommit() {
        after_work_item_written(db, key, item);
    }
    Ok(())
}

pub(crate) fn delete_work_item(
    db: &Connection,
    key: &SessionKey,
    number: i64,
) -> Result<(), DomainStateError> {
    if let Some(item) = read_item(db, key, number)? {
        super::work_requests::mark_requests_tracked(db, key, &item)?;
    }
    db.execute(
        "DELETE FROM coordinator_work_items WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND itemNumber = ?3",
        params![key.0, key.1, number],
    )
    .map_err(sql_error)?;
    note_work_items_written();
    if crate::notification_feed::screen_target::has_window_target_for_session(&key.1) {
        crate::session_needs_you::window::sync_after_work_item_write(db, &key.0, &key.1);
    }
    Ok(())
}

/// The next W<number>: one past the highest ever used, the board's B numbers included, so a
/// number is never reused while its old row is still around to be confused with it.
fn work_number_floor_key(key: &SessionKey) -> String {
    format!("coordinatorWorkNumberFloor:{}:{}", key.0, key.1)
}

pub(crate) fn read_work_number_floor(db: &Connection, key: &SessionKey) -> i64 {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [work_number_floor_key(key)],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|raw| raw.trim().parse::<i64>().ok())
    .unwrap_or(0)
}

/// Raises a coordinator's work-item number floor so new items count above `floor` even when
/// finished/archived items from a predecessor stayed behind in the old chat.
pub(crate) fn raise_work_number_floor(
    db: &Connection,
    key: &SessionKey,
    floor: i64,
) -> Result<(), DomainStateError> {
    let next = read_work_number_floor(db, key).max(floor);
    if next <= 0 {
        return Ok(());
    }
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        params![work_number_floor_key(key), next.to_string(), now_iso()],
    )
    .map_err(sql_error)?;
    Ok(())
}

pub(crate) fn carry_work_number_floor(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
) -> Result<(), DomainStateError> {
    if from == to {
        return Ok(());
    }
    let from_key = work_number_floor_key(from);
    let to_key = work_number_floor_key(to);
    db.execute("DELETE FROM metadata WHERE key = ?1", [&to_key])
        .map_err(sql_error)?;
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) \
         SELECT ?2, value, ?3 FROM metadata WHERE key = ?1",
        params![&from_key, &to_key, now_iso()],
    )
    .map_err(sql_error)?;
    db.execute("DELETE FROM metadata WHERE key = ?1", [&from_key])
        .map_err(sql_error)?;
    Ok(())
}

/// Highest work-item number ever used by `key` across active items, legacy board rows, archive,
/// and any inherited number floor.
pub(crate) fn max_work_item_number(
    db: &Connection,
    key: &SessionKey,
) -> Result<i64, DomainStateError> {
    let work: i64 = db
        .query_row(
            "SELECT COALESCE(MAX(itemNumber), 0) FROM coordinator_work_items WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2",
            params![key.0, key.1],
            |row| row.get(0),
        )
        .map_err(sql_error)?;
    // The old board's table, which a database from before 0055 (a test fixture) lacks.
    let board: i64 = db
        .query_row(
            "SELECT COALESCE(MAX(itemNumber), 0) FROM coordinator_board_items WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2",
            params![key.0, key.1],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let archived = super::work_requests::max_archived_item_number(db, key);
    let floor = read_work_number_floor(db, key);
    let noted = super::active_pipeline::outcome_numbers(db, key)?
        .into_iter()
        .max()
        .unwrap_or(0);
    Ok(work.max(board).max(archived).max(floor).max(noted))
}

pub(crate) fn next_item_number(db: &Connection, key: &SessionKey) -> Result<i64, DomainStateError> {
    Ok(max_work_item_number(db, key)? + 1)
}

/// The status a word names (`needs-you`, `in-progress`, `on-hold`…) and the Later kind it implies.
/// The board's words still work, so a coordinator that learned them keeps going.
pub fn parse_status(word: &str) -> Option<(&'static str, &'static str)> {
    let word = word.trim().to_ascii_lowercase().replace(['_', ' '], "-");
    Some(match word.as_str() {
        "later" | "todo" | "to-do" => ("later", ""),
        "parked" | "park" => ("later", "parked"),
        "next" | "up-next" | "upnext" => ("later", "next"),
        "held" | "held-for-release" => ("later", "held"),
        "backlog" | "ideas" | "idea" => ("later", "backlog"),
        "reminder" | "reminders" | "remind" => ("later", "reminder"),
        "needs" | "needs-you" | "you" => ("needs", ""),
        "blocked" | "block" => ("blocked", ""),
        "waiting" | "wait" | "hold" | "on-hold" | "onhold" | "paused" => ("waiting", ""),
        "moving" | "in-progress" | "working" | "now" => ("moving", ""),
        "finished" | "done" => ("finished", ""),
        _ => return None,
    })
}

/// The heading each status is shown under.
pub fn status_heading(status: &str) -> &'static str {
    match status {
        "needs" => "Needs you",
        "blocked" => "Blocked",
        // CDXC:Coordinators 2026-11-10 DECISION:
        // User: "Please don't say Moving say In Progress. Moving isn't clear to me" (and on 2026-11-07, of
        // the board: "rename to in progress please"). Wherever the user reads it, the `moving` status is
        // "In progress"; the stored value stays `moving` and `--status` takes `moving` or `in-progress`.
        "moving" => "In progress",
        "idle" => "Not being worked on",
        "waiting" => "Waiting",
        "later" => "Later",
        "finished" => "Finished",
        "dropped" => "Dropped",
        _ => "Work",
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// What the status and owner are worked out from: the coordinator's threads as the panel reads
/// them, and its other items (for waits).
pub struct WorkContext<'a> {
    threads: HashMap<(String, String), &'a Value>,
    items: &'a [WorkItem],
    /// An In progress item with no thread on it that the coordinator last changed before this is
    /// not being worked on (turns.rs `idle_floor`); `None` keeps every such item In progress.
    idle_floor: Option<DateTime<Utc>>,
    /// The question tags the coordinator's chat asked (a page's, a form's, a one-click answer's),
    /// uppercased, with whether each is settled, so a wait on one clears when it is answered.
    chat_tags: HashMap<String, bool>,
    /// Question tags on unretired `ghostex show` pages published by this coordinator (even if the
    /// agent forgot to paste the ```visual block), uppercased, with whether each is answered.
    published_tags: HashMap<String, bool>,
    /// The events that happened for the coordinator's project (`item delivered`).
    deliveries: ProjectDeliveries,
    /// Current clock used for due-date checks and questions waited on for a day.
    now: DateTime<Utc>,
    /// gxserver state directory used to inspect stored Live pages (title, answered/retired status).
    gxserver_state_dir: Option<PathBuf>,
    /// gxserver paths (when coordinator context is attached) for cloud-run lookups (WK-2).
    gxserver_paths: Option<crate::paths::GxserverPaths>,
    /// Currently open `cloud_run_runs` rows (`ended = 0`), used so threads waiting on an in-flight
    /// cloud run stay `moving` instead of dropping to `idle` / `mine` (WK-2).
    open_cloud_runs: Vec<crate::cloud_boxes::OpenCloudRun>,
}

impl<'a> WorkContext<'a> {
    pub fn new(threads: &'a [Value], items: &'a [WorkItem]) -> Self {
        Self {
            threads: threads
                .iter()
                .map(|row| ((text(row, "projectId"), text(row, "sessionId")), row))
                .collect(),
            items,
            idle_floor: None,
            chat_tags: HashMap::new(),
            published_tags: HashMap::new(),
            deliveries: ProjectDeliveries::new(),
            now: Utc::now(),
            gxserver_state_dir: None,
            gxserver_paths: None,
            open_cloud_runs: Vec::new(),
        }
    }

    pub fn with_now(mut self, now: DateTime<Utc>) -> Self {
        self.now = now;
        self
    }

    /// The same, with what the coordinator's chat asked and its project's delivery events.
    pub fn with_coordinator(mut self, key: Option<&SessionKey>) -> Self {
        if let Some(key) = key {
            self.chat_tags =
                crate::session_chat_open_questions::asked_question_tags(&key.0, &key.1);
            self.published_tags =
                crate::session_chat_open_questions::cached_published_page_tags(&key.0, &key.1);
            self.deliveries = project_deliveries(&key.0);
            let paths = crate::paths::get_gxserver_paths(None);
            self.gxserver_state_dir = Some(paths.root_dir.clone());
            self.open_cloud_runs = crate::cloud_boxes::open_cloud_runs_from_paths(&paths);
            self.gxserver_paths = Some(paths);
        }
        self
    }

    /// Whether an attached thread's worktree/cwd matches any in-flight `cloud_run_runs` entry
    /// (WK-2).
    fn thread_has_open_cloud_run(&self, row: &Value) -> bool {
        if self.open_cloud_runs.is_empty() {
            return false;
        }
        let path = text(row, "worktreePath");
        let norm_thread = path.trim().trim_end_matches('/');
        if norm_thread.is_empty() {
            return false;
        }
        self.open_cloud_runs.iter().any(|run| {
            let norm_run = run.worktree.trim().trim_end_matches('/');
            !norm_run.is_empty() && norm_run == norm_thread
        })
    }

    fn root_dir(&self) -> Option<&Path> {
        self.gxserver_state_dir.as_deref()
    }

    fn open_question_live_page_tag(&self, item: &WorkItem) -> Option<String> {
        let dir = self.gxserver_state_dir.as_deref()?;
        open_question_live_page_tag_on_item(dir, item, None)
    }

    /// When the event a wait names happened after the wait was set: its name and time.
    fn delivered(&self, kind: &str, since: &str) -> Option<Delivery> {
        let since = parse_time(since)?;
        let mut best: Option<Delivery> = self
            .deliveries
            .get(kind)
            .filter(|event| parse_time(&event.at).is_some_and(|at| at > since))
            .cloned();
        if kind == "rebuild" && best.is_none() {
            // The running gxserver was built after the wait: Ghostex here was rebuilt or updated.
            best = RUNNING_BUILD
                .get()
                .cloned()
                .flatten()
                .filter(|at| parse_time(at).is_some_and(|at| at > since))
                .map(|at| Delivery {
                    at,
                    name: format!(
                        "{}'s Ghostex",
                        crate::connected_computers::this_computer_name()
                    ),
                });
        }
        best
    }

    /// The same, telling items nobody is on from the ones the coordinator is on (turns.rs).
    pub fn with_idle_floor(mut self, floor: Option<DateTime<Utc>>) -> Self {
        self.idle_floor = floor;
        self
    }

    /// The coordinator's own In progress for `item`, or Not being worked on when it last changed
    /// the item before the start of its last turn or the user set it down.
    fn coordinator_on(&self, item: &WorkItem) -> (&'static str, Value) {
        let idle = is_set_down(item)
            || self.idle_floor.is_some_and(|floor| {
                DateTime::parse_from_rfc3339(coordinator_changed_at(item))
                    .is_ok_and(|at| at.with_timezone(&Utc) < floor)
            });
        if idle && item.asks.iter().any(WorkAsk::is_open) {
            // Nobody is on it but it asks the user something: the ball is theirs.
            ("needs", json!({ "kind": "user", "label": "You" }))
        } else if idle {
            ("idle", json!({ "kind": "", "label": "" }))
        } else {
            (
                "moving",
                json!({ "kind": "coordinator", "label": "Coordinator" }),
            )
        }
    }

    fn thread(&self, thread: &WorkThread) -> Option<&'a Value> {
        self.threads
            .get(&(thread.project_id.clone(), thread.session_id.clone()))
            .copied()
    }

    /// Whether `thread` has moved on from finished `item` to another non-dropped item of this
    /// coordinator: either an open item (so `thread`'s active turn belongs there) or a more
    /// recently finished item (so at most the single latest finished item on a reused thread can
    /// resurface when follow-up work starts before a new item is created).
    fn thread_moved_on(&self, item: &WorkItem, thread: &WorkThread) -> bool {
        let item_finished = item.finished_at.as_deref().and_then(parse_time);
        self.items.iter().any(|other| {
            if other.number == item.number || other.dropped_at.is_some() {
                return false;
            }
            if !other.threads.iter().any(|t| same_work_thread(t, thread)) {
                return false;
            }
            let other_is_finished = other.finished_at.is_some() || other.status == "finished";
            if !other_is_finished {
                if other.for_thread {
                    return match (parse_time(&other.created_at), item_finished) {
                        (Some(created), Some(finished)) => created > finished,
                        _ => false,
                    };
                }
                return true;
            }
            match (
                other.finished_at.as_deref().and_then(parse_time),
                item_finished,
            ) {
                (Some(other_at), Some(item_at)) => {
                    other_at > item_at || (other_at == item_at && other.number > item.number)
                }
                _ => false,
            }
        })
    }

    fn ask(&self, tag: &str) -> Option<(&'a WorkItem, &'a WorkAsk)> {
        self.items.iter().find_map(|item| {
            item.asks
                .iter()
                .find(|ask| !ask.tag.is_empty() && ask.tag.eq_ignore_ascii_case(tag))
                .map(|ask| (item, ask))
        })
    }

    /// Whether a line of work has waited a day on the question `tag`.
    fn waited_a_day_on(&self, tag: &str) -> bool {
        self.items
            .iter()
            .any(|item| super::question_waits::waited_a_day_on(item, tag, self.now))
    }

    fn item(&self, reference: &str) -> Option<&'a WorkItem> {
        let number = item_number_of(reference)?;
        self.items.iter().find(|item| item.number == number)
    }

    /// A wait as shown: what it is, its words, and whether it still holds.
    fn wait(&self, wait: &WorkWait) -> Value {
        let mut out = json!({ "on": wait.on, "kind": "outside", "label": wait.on, "open": true });
        if let Some(item) = self.item(&wait.on) {
            out["kind"] = json!("item");
            out["label"] = json!(item.title);
            out["open"] = json!(item.finished_at.is_none() && item.dropped_at.is_none());
        } else if is_bare_item_ref(&wait.on) {
            out["kind"] = json!("item");
            out["label"] = json!("another item");
            // CDXC:Coordinators 2026-12-13 FIX (W181, Q1119 `unowned-pipeline-wake`):
            // Finished items are pruned after `PRUNE_FINISHED_DAYS`. When a waited-on
            // `W<n>` has a lower number than existing items (so it existed and was pruned after
            // finishing), treat it as settled (`open: false`) instead of leaving waits stuck open.
            let max_num = self.items.iter().map(|it| it.number).max().unwrap_or(0);
            if item_number_of(&wait.on).is_some_and(|n| n > 0 && n < max_num) {
                out["open"] = json!(false);
                out["label"] = json!(format!("{} (pruned)", wait.on.trim()));
            }
        } else if let Some(tag) = question_tag(&wait.on) {
            out["kind"] = json!("ask");
            out["label"] = json!("your answer");
            if !wait.over.is_empty() {
                out["open"] = json!(false);
            } else if let Some((_, ask)) = self.ask(&tag) {
                out["open"] = json!(ask.is_open());
            } else if let Some(settled) = self.chat_tags.get(&tag) {
                // A question the chat asked (a page, a form): it clears once the user answers it.
                out["open"] = json!(!settled);
            } else if let Some(answered) = self.published_tags.get(&tag) {
                // A question on a `ghostex show` page surfaced into Needs you without a pasted block.
                out["open"] = json!(!answered);
            }
        } else if let Some((kind, target_id, _)) = parse_targeted_external_wait(&wait.on) {
            out["kind"] = json!(kind);
            out["event"] = json!(kind);
            if kind == "cloud" {
                out["label"] = json!(format!("cloud run {target_id}"));
                if !wait.over.is_empty() {
                    out["open"] = json!(false);
                    out["delivered"] = json!(wait.over);
                }
                if out["open"] == true {
                    if let Some(paths) = self.gxserver_paths.as_ref() {
                        if let Some(outcome) =
                            crate::cloud_boxes::cloud_run_outcome_from_paths(paths, &target_id)
                        {
                            if outcome.ended {
                                out["open"] = json!(false);
                                let summary = if let Some(why) = outcome.why.as_deref() {
                                    format!("{target_id} ({why})")
                                } else if let Some(code) = outcome.exit_code {
                                    format!("{target_id} (exit {code})")
                                } else {
                                    format!("{target_id} (ended)")
                                };
                                out["delivered"] = json!(summary);
                            }
                        }
                    }
                }
                if out["open"] == true {
                    let target_key = format!("cloud:{target_id}");
                    let matched = self.delivered(&target_key, &wait.since).or_else(|| {
                        self.delivered(kind, &wait.since)
                            .filter(|event| event.name.trim() == target_id)
                    });
                    if let Some(event) = matched {
                        out["open"] = json!(false);
                        out["delivered"] = json!(event.name);
                        out["deliveredAt"] = json!(event.at);
                    }
                }
            } else {
                out["label"] = json!(format!("PR #{target_id}"));
                let target_key = format!("pr:{target_id}");
                let matched = self.delivered(&target_key, &wait.since).or_else(|| {
                    self.delivered(kind, &wait.since)
                        .filter(|event| event.name.trim().trim_start_matches('#') == target_id)
                });
                if let Some(event) = matched {
                    out["open"] = json!(false);
                    out["delivered"] = json!(event.name);
                    out["deliveredAt"] = json!(event.at);
                }
            }
        } else if let Some(kind) = wait_event(&wait.on) {
            out["kind"] = json!("event");
            out["event"] = json!(kind);
            out["label"] = json!(wait_event_words(kind));
            if !wait.over.is_empty() {
                out["open"] = json!(false);
                out["delivered"] = json!(wait.over);
            } else if let Some(event) = self.delivered(kind, &wait.since) {
                out["open"] = json!(false);
                out["delivered"] = json!(event.name);
                out["deliveredAt"] = json!(event.at);
            }
        } else if wait.on.eq_ignore_ascii_case("date") && !wait.until.is_empty() {
            out["kind"] = json!("date");
            out["label"] = json!(format!("due {}", wait.until));
        } else {
            let trimmed = strip_wait_prefix(&wait.on);
            if !trimmed.is_empty() {
                out["label"] = json!(trimmed);
            }
        }
        if !wait.until.is_empty() {
            out["until"] = json!(wait.until);
            if let Some(days) = until_due_days(&wait.until, self.now) {
                out["overdueDays"] = json!(days);
                out["overdue"] = json!(if days == 0 {
                    "Due today".to_string()
                } else {
                    format!("Overdue {days}d")
                });
            }
        }
        if !wait.every.is_empty() {
            out["every"] = json!(wait.every);
        }
        if !wait.since.is_empty() {
            out["since"] = json!(wait.since);
        }
        out
    }
}

/// When the coordinator last changed the item itself: its newest history event that is not the
/// user's (an answer, a settled ask) or a move from the board, else its creation.
pub fn coordinator_changed_at(item: &WorkItem) -> &str {
    item.history
        .iter()
        .rev()
        .find(|event| !matches!(event.kind.as_str(), "answer" | "settle" | "moved"))
        .map_or(item.created_at.as_str(), |event| event.at.as_str())
}

/// The user moved `item` to Not being worked on on the board. Stored as In progress, whose quiet
/// half that group is, with a `moved` event: `idle` is no stored status, and a gxserver from before
/// this skips the event and works the group out as ever.
pub(super) fn set_down_by_user(item: &mut WorkItem, at: &str) {
    item.record("moved", status_heading("idle"), at);
}

/// Whether the user's move to Not being worked on is the last thing that happened to `item`: any
/// change since then, the coordinator's or the user's own next move, takes it up again.
fn is_set_down(item: &WorkItem) -> bool {
    item.history
        .iter()
        .rev()
        .find(|event| !matches!(event.kind.as_str(), "answer" | "settle"))
        .is_some_and(|event| event.kind == "moved" && event.text == status_heading("idle"))
}

/// `W12`, `w12`, `B12` (the board's name for the same item) or `12`.
pub fn item_number_of(reference: &str) -> Option<i64> {
    reference
        .trim()
        .trim_start_matches(['W', 'w', 'B', 'b'])
        .parse()
        .ok()
        .filter(|number: &i64| *number > 0)
}

/// `Q12` as a question tag, uppercased.
pub(super) fn question_tag(word: &str) -> Option<String> {
    let word = word.trim();
    let digits = word.strip_prefix(['Q', 'q'])?;
    (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())).then(|| format!("Q{digits}"))
}

/// Whether a thread row's wait genuinely requires the user in Needs you (approval, folder trust,
/// sign-in, or an exhausted account pool with no auto-resume). Usage-limit pauses that stay calm
/// or auto-recover, exited agents, and coordinator-handled questions return `false`
/// (CDXC:Coordinators 2026-11-22 DECISION, Q4476-Q4478).
/// A legacy or remote row with `state == "waiting"` and no `waitKind` / `waitNeedsUser` metadata
/// keeps its existing behavior so older peers do not lose visibility.
pub(super) fn thread_wait_needs_user(row: &Value) -> bool {
    if let Some(needs) = row.get("waitNeedsUser").and_then(Value::as_bool) {
        return needs;
    }
    if row["needsApproval"] == true {
        return true;
    }
    match row.get("waitKind").and_then(Value::as_str) {
        Some("approval" | "secret" | "signIn") => true,
        Some("usageLimit" | "agentExited" | "question") => false,
        None => row["state"] == "waiting",
        Some(_) => false,
    }
}

/// Whether an attached thread row is dead or crashed (session closed/deleted, agent exited back to
/// shell, or self-heal gave up restarting it; work-items review Card 9).
fn thread_is_dead(row: &Value) -> bool {
    row["state"] == "closed" || row["waitKind"] == "agentExited"
}

/// Whether a thread row is paused on a usage limit or waiting on something the coordinator handles
/// (not promoted to Needs you, and kept in In progress instead of dropping to Not being worked on).
/// An exited/crashed agent (`agentExited`) is dead, never paused, and must drop to Not being worked
/// on at once (work-items review Card 9).
fn thread_has_paused_wait(row: &Value) -> bool {
    if thread_wait_needs_user(row) || row["waitKind"] == "agentExited" {
        return false;
    }
    row["waitKind"] == "usageLimit" || row["state"] == "waiting"
}

/// Normalizes a `--landed` argument (`main`, `app`, `release`, `phone`, `posted`, `none` and
/// common spellings), or `None` when unrecognized (work-items review Card 6).
pub fn parse_landed(word: &str) -> Option<&'static str> {
    let norm = word.trim().to_ascii_lowercase().replace(['_', ' '], "-");
    Some(match norm.as_str() {
        "main" | "on-main" | "merged" | "branch-merged" => "main",
        "app" | "in-app" | "in-your-app" | "in-the-app" | "rebuilt" | "rebuild" | "live" => "app",
        "release" | "in-release" | "in-a-release" | "released" | "shipped" => "release",
        "phone" | "on-phone" | "on-the-phone" | "ota" | "over-the-air" | "mobile" => "phone",
        "posted" | "post" | "sent" | "send" | "emailed" | "uploaded" | "upload" | "shared"
        | "published" | "outward" => "posted",
        "none" | "no-code" | "no-code-change" | "doc" | "docs" | "answered" | "chore" | "check" => {
            "none"
        }
        _ => return None,
    })
}

/// Infers where a finished item landed when the coordinator wrote it plainly in the `done` line
/// or supplied `--release`.
fn infer_landed(line: &str, release: &str) -> Option<&'static str> {
    let lower = line.to_ascii_lowercase();
    let has_word = |needle: &str| {
        lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|token| token == needle)
    };
    if [
        "on the phone",
        "on phone",
        "phone update",
        "phone build",
        "over-the-air",
        "over the air",
        "testflight",
        "app store",
        "play store",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
        || has_word("ota")
    {
        return Some("phone");
    }
    if [
        "in your app",
        "in the app",
        "live in the app",
        "rebuilt",
        "installed in",
        "restarted app",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
    {
        return Some("app");
    }
    if !release.trim().is_empty()
        || ["in release", "in a release", "released in", "shipped in"]
            .iter()
            .any(|phrase| lower.contains(phrase))
        || lower.split_whitespace().any(|token| {
            let trimmed = token.trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';' | ':'));
            let Some(rest) = trimmed.strip_prefix('v') else {
                return false;
            };
            let rest = rest.trim_end_matches('.');
            let parts: Vec<&str> = rest.split('.').collect();
            parts.len() >= 2
                && parts
                    .iter()
                    .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
                && (lower.contains(&format!("in {trimmed}"))
                    || lower.contains(&format!("release {trimmed}")))
        })
    {
        return Some("release");
    }
    if [
        "on main",
        "to main",
        "into main",
        "landed on main",
        "pushed to main",
        "merged to main",
        "merged into main",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
    {
        return Some("main");
    }
    if [
        "no code change",
        "no code changes",
        "docs only",
        "doc only",
        "config only",
        "already fixed",
        "already done",
        "wontfix",
        "won't fix",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
    {
        return Some("none");
    }
    None
}

/// Effective landed state for a finished item: `(kind, label, awaiting_rebuild, rebuilt_at)`.
/// An item finished on `main` shows as `"in your app after the next rebuild"` until a rebuild
/// happens after `finished_at`, when it flips automatically to `"in your app"`.
fn effective_landed(
    item: &WorkItem,
    context: &WorkContext<'_>,
) -> Option<(&'static str, String, bool, Option<String>)> {
    let finished_at = item.finished_at.as_deref()?;
    match item.landed.as_str() {
        "main" => {
            if let Some(ev) = context.delivered("rebuild", finished_at) {
                Some(("app", "in your app".to_string(), false, Some(ev.at)))
            } else {
                Some((
                    "main",
                    "in your app after the next rebuild".to_string(),
                    true,
                    None,
                ))
            }
        }
        "app" => Some(("app", "in your app".to_string(), false, None)),
        "release" => {
            let label = if item.release.is_empty() {
                "in a release".to_string()
            } else {
                format!("in release {}", item.release)
            };
            Some(("release", label, false, None))
        }
        "phone" => Some(("phone", "on the phone".to_string(), false, None)),
        "posted" => Some(("posted", "posted".to_string(), false, None)),
        "none" => Some(("none", "no code change".to_string(), false, None)),
        _ => None,
    }
}

/// Whether an attached thread row is actively running or waiting on live work (not exited to
/// shell).
fn thread_is_active_work(row: &Value) -> bool {
    row["state"] == "working"
        || (row["state"] == "waiting" && row["waitKind"] != "agentExited")
        || !text(row, "unfinished").is_empty()
}

fn same_work_thread(a: &WorkThread, b: &WorkThread) -> bool {
    (a.server_id.is_empty()
        || b.server_id.is_empty()
        || a.server_id.eq_ignore_ascii_case(&b.server_id))
        && a.project_id.eq_ignore_ascii_case(&b.project_id)
        && a.session_id.eq_ignore_ascii_case(&b.session_id)
}

/// Removes attached threads matching `raw` (`<sessionId>`, `<projectId>:<sessionId>`, or
/// `<serverId>:<projectId>:<sessionId>`), preferring exact remote `serverId` matches before
/// matching local threads whose stored `server_id` is empty. Returns the removed session IDs.
fn detach_matching_threads(threads: &mut Vec<WorkThread>, raw: &str) -> Vec<String> {
    let target = raw.trim();
    if target.is_empty() {
        return Vec::new();
    }
    let parts: Vec<&str> = target.split(':').collect();
    let exact_remote = match parts.as_slice() {
        [server, project, session] => threads.iter().any(|thread| {
            !thread.server_id.is_empty()
                && thread.server_id.eq_ignore_ascii_case(server)
                && thread.project_id.eq_ignore_ascii_case(project)
                && thread.session_id.eq_ignore_ascii_case(session)
        }),
        _ => false,
    };
    let mut removed = Vec::new();
    threads.retain(|thread| {
        let matches = match parts.as_slice() {
            [session] => thread.session_id.eq_ignore_ascii_case(session),
            [project, session] => {
                thread.project_id.eq_ignore_ascii_case(project)
                    && thread.session_id.eq_ignore_ascii_case(session)
            }
            [server, project, session] => {
                let server_ok = if exact_remote {
                    !thread.server_id.is_empty() && thread.server_id.eq_ignore_ascii_case(server)
                } else {
                    thread.server_id.is_empty() || thread.server_id.eq_ignore_ascii_case(server)
                };
                server_ok
                    && thread.project_id.eq_ignore_ascii_case(project)
                    && thread.session_id.eq_ignore_ascii_case(session)
            }
            _ => thread.session_id.eq_ignore_ascii_case(target),
        };
        if matches {
            removed.push(thread.session_id.clone());
        }
        !matches
    });
    removed
}

/// An attached thread that became active *after* `item.finished_at` without having moved on to an
/// open or more recently finished item (follow-up work started on an item already marked done,
/// work-items review Card 6).
fn reopening_thread<'a>(item: &WorkItem, context: &WorkContext<'a>) -> Option<&'a Value> {
    let finished = parse_time(item.finished_at.as_deref()?)?;
    item.threads
        .iter()
        .filter(|thread| !context.thread_moved_on(item, thread))
        .filter_map(|thread| context.thread(thread))
        .find(|row| {
            thread_is_active_work(row)
                && parse_time(row["activeAt"].as_str().unwrap_or_default())
                    .is_some_and(|at| at > finished)
        })
}

/// Whether any attached thread that has not moved on to another item has activity recorded
/// strictly after `item.finished_at`.
fn has_thread_activity_after_finish(item: &WorkItem, context: &WorkContext<'_>) -> bool {
    let Some(finished) = item.finished_at.as_deref().and_then(parse_time) else {
        return false;
    };
    item.threads
        .iter()
        .filter(|thread| !context.thread_moved_on(item, thread))
        .filter_map(|thread| context.thread(thread))
        .any(|row| {
            parse_time(row["activeAt"].as_str().unwrap_or_default()).is_some_and(|at| at > finished)
        })
}

/// Attached threads that block marking an item done (still working, waiting, or unfinished),
/// excluding `self_thread` when a worker thread itself is completing its own ticket and threads
/// that already moved on from an already-finished item.
fn active_threads_blocking_done(
    item: &WorkItem,
    context: &WorkContext<'_>,
    self_thread: Option<(&str, &str)>,
) -> Vec<String> {
    let mut active = Vec::new();
    for thread in &item.threads {
        if item.finished_at.is_some() && context.thread_moved_on(item, thread) {
            continue;
        }
        if let Some((pid, sid)) = self_thread {
            if thread.server_id.is_empty() && thread.project_id == pid && thread.session_id == sid {
                continue;
            }
        }
        let Some(row) = context.thread(thread) else {
            continue;
        };
        let state = text(row, "state");
        let unfinished = text(row, "unfinished");
        let reason = if state == "working" {
            "working".to_string()
        } else if state == "waiting" && row["waitKind"] != "agentExited" {
            "waiting".to_string()
        } else if !unfinished.is_empty() {
            unfinished
        } else {
            continue;
        };
        let title = text(row, "title");
        if title.is_empty() {
            active.push(format!("{} ({reason})", thread.session_id));
        } else {
            active.push(format!("{} {title} ({reason})", thread.session_id));
        }
    }
    active
}

/// Open or draft pull requests linked on the item itself or any of its attached threads.
fn open_prs_blocking_done(
    item: &WorkItem,
    extra_link: Option<&str>,
    context: &WorkContext<'_>,
) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut open = Vec::new();
    let mut push_pr = |pr: &Value| {
        let state = text(pr, "state").to_ascii_lowercase();
        if !matches!(state.as_str(), "open" | "draft") {
            return;
        }
        let key = pr
            .get("number")
            .and_then(Value::as_u64)
            .map(|n| format!("#{n}"))
            .or_else(|| {
                let label = text(pr, "label");
                (!label.is_empty()).then_some(label)
            })
            .or_else(|| {
                let url = text(pr, "url");
                (!url.is_empty()).then_some(url)
            })
            .unwrap_or_else(|| "PR".to_string());
        if seen.insert(key.clone()) {
            let label = if key.starts_with('#') {
                format!("PR {key}")
            } else {
                key
            };
            open.push(format!("{label} ({state})"));
        }
    };
    let mut all_links = super::work_requests::normalized_links(item);
    if let Some(extra) = extra_link {
        let extra = extra.trim();
        if !extra.is_empty() && !all_links.iter().any(|existing| existing == extra) {
            all_links.push(extra.to_string());
        }
    }
    for link in &all_links {
        if let Some(pr) = super::board::item_pr(link) {
            push_pr(&pr);
        }
    }
    for thread in &item.threads {
        let Some(row) = context.thread(thread) else {
            continue;
        };
        if let Some(pr) = row.get("pullRequest").filter(|pr| pr.is_object()) {
            push_pr(pr);
        }
        for link in row["links"].as_array().into_iter().flatten() {
            if text(link, "kind").eq_ignore_ascii_case("pr") {
                push_pr(link);
            }
        }
    }
    open
}

/// Open items that can move right now with zero open waits, zero open asks, and no active thread
/// on them (work-items review Card 10, modeled on `bd ready`). Ordered so delivered waits and
/// Not being worked on items come first, followed by parents whose children are all done, then
/// `Later` items (`next` ahead of `held`/`backlog`/`parked`). Parent containers that still have
/// open unfinished children are skipped because their individual children are the actionable work.
pub fn ready_items(work: &Value) -> Vec<Value> {
    let mut scored: Vec<(u8, i64, Value)> = Vec::new();
    for row in work["items"].as_array().into_iter().flatten() {
        if row["kind"] != "item" {
            continue;
        }
        let status = row["status"].as_str().unwrap_or_default();
        let target_unmet = row["targetUnmet"] == true;
        if !target_unmet
            && matches!(
                status,
                "finished" | "dropped" | "needs" | "blocked" | "waiting"
            )
        {
            continue;
        }
        let has_open_ask = row["asks"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|ask| ask["open"] == true);
        if has_open_ask {
            continue;
        }
        let has_open_wait = row["waits"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|wait| wait["open"] == true);
        if has_open_wait {
            continue;
        }
        let has_active_thread = row["threads"].as_array().into_iter().flatten().any(|t| {
            t["state"] == "working"
                || (t["state"] == "waiting" && t["waitKind"] != "agentExited")
                || !text(t, "unfinished").is_empty()
        });
        if has_active_thread {
            continue;
        }
        let child_total = row
            .pointer("/children/total")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let child_done = row
            .pointer("/children/done")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if child_total > 0 && child_done < child_total {
            continue;
        }
        let delivered = text(row, "delivered");
        let target_label = text(row, "target");
        let (rank, reason) = if target_unmet {
            (
                0u8,
                format!("merged to main, target {target_label} awaits rebuild/verification"),
            )
        } else if !delivered.is_empty() {
            (0u8, format!("delivered ({delivered})"))
        } else if status == "idle" {
            if !target_label.is_empty() {
                (0u8, format!("not being worked on (target: {target_label})"))
            } else {
                (1u8, "not being worked on".to_string())
            }
        } else if child_total > 0 && child_done == child_total {
            (2u8, format!("all {child_total} children done"))
        } else if status == "moving" {
            // Only cleared-wait or coordinator-owned items reach here (no active thread).
            if row["waits"].as_array().is_some_and(|w| !w.is_empty()) {
                (2u8, "wait cleared".to_string())
            } else if !target_label.is_empty() {
                (1u8, format!("unowned outcome (target: {target_label})"))
            } else {
                continue;
            }
        } else if status == "later" {
            match text(row, "reason").as_str() {
                "next" => (3u8, "next".to_string()),
                "" => (4u8, "later".to_string()),
                "held" => (5u8, "held".to_string()),
                "backlog" => (5u8, "backlog".to_string()),
                "parked" => (6u8, "parked".to_string()),
                // CDXC:Coordinators 2026-12-12 DECISION (Q1104 `separate-reminders`):
                // Intentional "remind me later" user ideas stay separate from ready backlog work.
                "reminder" => continue,
                other => (5u8, other.to_string()),
            }
        } else {
            continue;
        };
        let mut out = row.clone();
        out["readyReason"] = json!(reason);
        let number = row["number"].as_i64().unwrap_or(i64::MAX);
        scored.push((rank, number, out));
    }
    scored.sort_by_key(|(rank, number, _)| (*rank, *number));
    scored.into_iter().map(|(_, _, item)| item).collect()
}

/// The status the user sees and who has the ball.
pub fn derive(item: &WorkItem, context: &WorkContext<'_>) -> (&'static str, Value) {
    let you = || json!({ "kind": "user", "label": "You" });
    let nobody = || json!({ "kind": "", "label": "" });
    if item.dropped_at.is_some() {
        return ("dropped", nobody());
    }
    let threads: Vec<&Value> = item
        .threads
        .iter()
        .filter_map(|thread| context.thread(thread))
        .collect();
    let thread_owner = |row: &Value| {
        json!({
            "kind": "thread",
            "label": text(row, "title"),
            "ref": text(row, "sessionId"),
        })
    };
    if item.finished_at.is_some() || item.status == "finished" {
        // A finished item that still asks the user something is theirs until it is answered: an
        // item with an open ask never hides under Finished (an ask stored on a finished item before
        // `item ask` moved it back, or by an older gxserver).
        if item.asks.iter().any(|ask| ask.is_open() && ask.holds) {
            return ("blocked", you());
        }
        if item.asks.iter().any(WorkAsk::is_open) {
            return ("needs", you());
        }
        // CDXC:Coordinators 2026-12-06 WHY (work-items review Card 6):
        // If a coordinator sent a follow-up to an attached thread after marking the item done, the
        // work is active again and must not stay hidden under Finished (unless that thread moved on
        // to an open or more recently finished item).
        if let Some(row) = reopening_thread(item, context) {
            return ("moving", thread_owner(row));
        }
        return ("finished", nobody());
    }
    // An item for one thread follows the thread: resolved is finished.
    if item.for_thread && !threads.is_empty() && threads.iter().all(|row| row["state"] == "done") {
        return ("finished", nobody());
    }
    // CDXC:Coordinators 2026-11-20 DECISION:
    // User, of W756 shown red Blocked while its thread was only in a long silent build ("why are
    // you showing ME this as blocked? I don't care about this, there's no action here"), then on
    // the Q4301 page, picking A: "let the coordinator fix the stuck threads, not me". Blocked is
    // only an open ask that holds the work up (`item ask --holds`). A thread quiet after Ghostex's
    // nudge stays In progress: healing it is the coordinator's job, which hears about it every 8
    // minutes and sees it as `quiet` in `item list` and `status` (`quiet_hint`). A stored
    // "blocked" with no holding ask (older items, the board's words) is In progress too.
    if item.asks.iter().any(|ask| ask.is_open() && ask.holds) {
        return ("blocked", you());
    }
    // CDXC:Coordinators 2026-11-22 DECISION (Q4476, Q4478):
    // Only promote a thread wait to Needs you when it truly requires the user (approval, folder
    // trust, sign-in, or an exhausted usage-limit pool requiring manual action). Calm /
    // auto-recovering usage limits and coordinator-handled pauses stay out of Needs you.
    if threads.iter().any(|row| thread_wait_needs_user(row)) {
        return ("needs", you());
    }
    if let Some(row) = threads.iter().find(|row| row["state"] == "working") {
        return ("moving", thread_owner(row));
    }
    if item.status == "waiting" {
        let waits: Vec<Value> = item.waits.iter().map(|wait| context.wait(wait)).collect();
        match waits.iter().find(|wait| wait["open"] == true) {
            Some(wait) => {
                let owner = match wait["kind"].as_str() {
                    Some("ask") => you(),
                    Some("item") => {
                        json!({ "kind": "item", "label": wait["label"], "ref": wait["on"] })
                    }
                    _ => json!({ "kind": "outside", "label": wait["label"] }),
                };
                return ("waiting", owner);
            }
            // Waiting with no wait named (moved from the board's On hold) stays Waiting; once
            // every wait it named is done, the coordinator has the ball again.
            None if waits.is_empty() => {
                return ("waiting", json!({ "kind": "outside", "label": "" }));
            }
            None => return context.coordinator_on(item),
        }
    }
    if matches!(item.status.as_str(), "moving" | "blocked") {
        // Keep usage-limit-paused and coordinator-paused threads in In progress with their thread
        // chip and calm limit pill, rather than promoting to Needs you or dropping to Idle.
        if let Some(row) = threads.iter().find(|row| thread_has_paused_wait(row)) {
            return ("moving", thread_owner(row));
        }
        // A thread that still owes work (a job running, a turn cut off), holds a verified
        // `task_wait`, or has an in-flight cloud run (`cloud_run_runs`, WK-2) keeps the ball.
        if let Some(row) = threads.iter().find(|row| {
            !text(row, "unfinished").is_empty()
                || !text(row, "taskWait").is_empty()
                || context.thread_has_open_cloud_run(row)
        }) {
            return ("moving", thread_owner(row));
        }
        // CDXC:Coordinators 2026-12-06 FIX (work-items review Card 9):
        // If an attached thread died (session closed, agent exited, or self-heal gave up) while
        // the item was In progress and no live thread remains on it, drop to Not being worked on
        // immediately rather than keeping it In progress until the coordinator's next turn.
        if threads.iter().any(|row| thread_is_dead(row)) {
            if item.asks.iter().any(WorkAsk::is_open) {
                return ("needs", you());
            }
            return ("idle", nobody());
        }
        return context.coordinator_on(item);
    }
    if item.asks.iter().any(WorkAsk::is_open) {
        return ("needs", you());
    }
    if item.status == "needs" {
        // A done item whose post-done asks are all closed, or a Needs you item the user already
        // cleared with Done, never stays under Needs you with no open ask.
        if said_done(item) || finished_before_asks(item) {
            return ("finished", nobody());
        }
        // CDXC:Coordinators 2026-12-15 FIX:
        // Legacy ask-less `needs` items (e.g. W464/W470 set via `--status needs-you` while a
        // worker's question Live page was already open in Inbox > Pings) wait quietly on the
        // Live page instead of rendering a second Done/Reply Ping card on desktop, web, or
        // 11.2.1+ phones.
        if !item.asks.iter().any(WorkAsk::is_open)
            && context.open_question_live_page_tag(item).is_some()
        {
            return ("waiting", you());
        }
        return ("needs", you());
    }
    ("later", nobody())
}

/// How much is kept of what the user writes beside an answer, as of a Reply.
pub(super) const MAX_NOTE_CHARS: usize = 2_000;

/// An ask's stored answers ("Yes*,No") as choices: `{label, recommended}`.
pub fn parse_answers(answers: &str) -> Vec<Value> {
    split_answers(answers)
        .into_iter()
        .filter(|answer| !answer.is_empty() && answer != "*")
        .map(|answer| match answer.strip_suffix('*') {
            Some(label) => json!({ "label": label.trim(), "recommended": true }),
            None => json!({ "label": answer, "recommended": false }),
        })
        .collect()
}

/// Stored answers split on their commas, a `\,` being a comma inside an answer, each trimmed.
///
/// CDXC:Coordinators 2026-11-10 WHY:
/// `item ask --answers "Too small to read, simplify it,Looks fine"` made three buttons of two
/// answers. An answer may hold a comma: the repeatable `--answer` flag takes it as is, and
/// `--answers` takes `\,`; both are stored with the comma escaped.
pub(super) fn split_answers(answers: &str) -> Vec<String> {
    split_answers_spaced(answers)
        .into_iter()
        .map(|(answer, _)| answer)
        .collect()
}

/// `split_answers`, each answer with whether a space followed the comma before it.
fn split_answers_spaced(answers: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut spaced = false;
    let mut chars = answers.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\\' if chars.peek() == Some(&',') => {
                current.push(',');
                chars.next();
            }
            ',' => {
                out.push((std::mem::take(&mut current).trim().to_string(), spaced));
                spaced = chars.peek().is_some_and(|next| next.is_whitespace());
            }
            _ => current.push(character),
        }
    }
    out.push((current.trim().to_string(), spaced));
    out
}

/// The answers of a `--answers "A,B"` (a `\,` is a comma inside an answer) with `--recommended
/// B`, as stored ("A,B*"), or why they can't be told apart.
///
/// CDXC:Coordinators 2026-12-24 WHY:
/// `item ask --answers "Yes, column in Classic too,Only in Flow" --recommended "Yes, column in Classic too"` drew two starred buttons, "Yes" and "column in Classic too": both flags were cut at the comma inside the label. A recommended answer that spans several pieces of a pick-one ask is one label. When some commas have a space after them and others don't, the spaced ones are most likely inside a label, but that is a guess, so the asker is told to give each answer on its own.
pub fn mark_answers(answers: &str, recommended: &str, multiple: bool) -> Result<String, String> {
    let mut pieces = split_answers_spaced(answers);
    pieces.retain(|(answer, _)| !answer.is_empty());
    let named = split_answers(recommended);
    if !multiple && named.len() > 1 {
        let start = pieces.windows(named.len()).position(|run| {
            run.iter().zip(&named).all(|((answer, _), named)| {
                answer
                    .trim_end_matches('*')
                    .eq_ignore_ascii_case(named.trim_end_matches('*'))
            })
        });
        if let Some(start) = start {
            let spaced = pieces[start].1;
            let label = recommended.trim().trim_end_matches('*').to_string();
            pieces.splice(start..start + named.len(), [(label, spaced)]);
        }
    }
    let between = pieces.iter().skip(1);
    if between.clone().any(|(_, spaced)| *spaced) && between.clone().any(|(_, spaced)| !spaced) {
        return Err(format!(
            "--answers \"{answers}\" can be read two ways: its commas split the answers, and some look like part of an answer. Give each answer with its own --answer \"<label>\", or write \\, for a comma inside an answer."
        ));
    }
    let answers: Vec<String> = pieces.into_iter().map(|(answer, _)| answer).collect();
    Ok(mark_answer_list(&answers, recommended))
}

/// A list of answers (`--answer` repeated, commas allowed) with the recommended ones marked, as
/// stored: commas escaped, joined with commas. `recommended` names one answer, or several split on
/// commas (`--recommended macOS,Windows` on a `--multiple` ask), a `\,` being a comma inside one.
pub fn mark_answer_list(answers: &[String], recommended: &str) -> String {
    let recommended = recommended.trim();
    // One answer that holds a comma ("Too small to read, simplify it") is that answer, not two.
    let whole = answers.iter().any(|answer| {
        answer
            .trim()
            .trim_end_matches('*')
            .eq_ignore_ascii_case(recommended)
    });
    let several = if whole {
        Vec::new()
    } else {
        split_answers(recommended)
    };
    let is_recommended = |answer: &str| {
        !recommended.is_empty()
            && (answer.eq_ignore_ascii_case(recommended)
                || several
                    .iter()
                    .any(|named| !named.is_empty() && answer.eq_ignore_ascii_case(named)))
    };
    answers
        .iter()
        .map(|answer| answer.trim())
        .filter(|answer| !answer.is_empty())
        .map(|answer| {
            let answer = answer.trim_end_matches('*');
            let escaped = answer.replace(',', "\\,");
            if is_recommended(answer) {
                format!("{escaped}*")
            } else {
                escaped
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn ask_value(ask: &WorkAsk) -> Value {
    // Each choice carries its `--answer-detail` as `detail` when it has one; older clients read
    // only `label` and `recommended`.
    let mut answers = parse_answers(&ask.answers);
    for choice in &mut answers {
        if let Some(detail) = choice["label"]
            .as_str()
            .and_then(|label| ask.answer_details.get(label))
        {
            choice["detail"] = json!(detail);
        }
    }
    let mut out = json!({
        "tag": ask.tag,
        "text": ask.text,
        "answers": answers,
        "holds": ask.holds,
        "open": ask.is_open(),
        "askedAt": ask.asked_at,
    });
    if ask.multiple {
        out["multiple"] = json!(true);
    }
    // Read by the chat before it sends a note beside an answer (gx-chat-core
    // coordinator_board/answers.rs `answer`): a gxserver from before notes would drop it.
    if ask.is_open() {
        out["takesNote"] = json!(true);
    }
    for (key, value) in [
        ("detail", &ask.detail),
        ("steps", &ask.steps),
        ("answered", &ask.answered),
        ("answerNote", &ask.answer_note),
        ("command", &ask.command),
    ] {
        if !value.is_empty() {
            out[key] = json!(value);
        }
    }
    if let Some(at) = &ask.settled_at {
        out["settledAt"] = json!(at);
    }
    // The thread whose to-do it is: its row's Jump to context opens that thread's chat
    // (gx-chat-core extras/work_cards/questions.rs `context_of`).
    if let Some(thread) = &ask.from_thread {
        out["fromThread"] = json!(thread);
    }
    if ask.withdrawn {
        out["withdrawn"] = json!(true);
    }
    // An open ask whose snooze has run out is back in the dock as a reminder: every Inbox draws it
    // with a clock (CDXC:Coordinators 2026-12-07 at `session_needs_you::REMINDER_KIND`).
    if ask.is_open() && crate::session_needs_you::snooze_ended(ask.snoozed_until.as_deref()) {
        out["reminder"] = json!(true);
    }
    // A snooze still running; one that has ended reads as if there was none.
    if let Some((until, at)) = ask.snoozed_until.as_deref().and_then(|until| {
        let at = DateTime::parse_from_rfc3339(until)
            .ok()?
            .with_timezone(&Local);
        (at.with_timezone(&Utc) > Utc::now()).then_some((until, at))
    }) {
        out["snoozedUntil"] = json!(until);
        // "3:40 PM" today, "Tue 9:40 AM" within 5 days, or "Wed Dec 9, 3:40 PM" at 6+ days away,
        // as the Work panel says it.
        let days_away = at
            .date_naive()
            .signed_duration_since(Local::now().date_naive())
            .num_days();
        let label = if snooze::is_indefinite(at.timestamp_millis()) {
            // Only apps from before snoozes with no end show it, after "Snoozed until".
            "you bring it back".to_string()
        } else if days_away == 0 {
            crate::clock_text::moment(&at, "{time}")
        } else if days_away < 6 {
            crate::clock_text::moment(&at, "%a {time}")
        } else {
            crate::clock_text::moment(&at, "%a %b %-d, {time}")
        };
        out["snoozedUntilLabel"] = json!(label);
    }
    out
}

/// A thread attached to an item, as its card names it.
fn thread_value(thread: &WorkThread, row: Option<&Value>) -> Value {
    let mut out = json!({
        "projectId": thread.project_id,
        "sessionId": thread.session_id,
        "title": row.map(|row| text(row, "title")).unwrap_or_default(),
        "state": row.map(|row| text(row, "state")).unwrap_or_default(),
    });
    if !thread.server_id.is_empty() {
        out["serverId"] = json!(thread.server_id);
    }
    let Some(row) = row else {
        return out;
    };
    for key in [
        "detail",
        "agent",
        "computer",
        "branch",
        "globalRef",
        "unfinished",
        "waitKind",
        "waitSummary",
        "waitResetsAt",
        "noReply",
    ] {
        let value = text(row, key);
        if !value.is_empty() {
            out[key] = json!(value);
        }
    }
    for key in ["stuck", "needsApproval", "untested", "waitAutoRecover"] {
        if row[key] == true {
            out[key] = json!(true);
        }
    }
    if !text(row, "resolvedAt").is_empty() {
        out["closed"] = json!(true);
    }
    if let Some(needs) = row.get("waitNeedsUser").and_then(Value::as_bool) {
        out["waitNeedsUser"] = json!(needs);
    }
    if let Some(pr) = row.get("pullRequest").filter(|pr| pr.is_object()) {
        out["pr"] = pr.clone();
    }
    if let Some(links) = row.get("links").filter(|links| links.is_array()) {
        out["links"] = links.clone();
    }
    out
}

/// The thread that asked, as [`thread_value`] names it: only what tells who it is and whether it
/// still takes a message.
fn asker_value(thread: &WorkThread, row: Option<&Value>) -> Value {
    let mut out = json!({
        "serverId": thread.server_id,
        "projectId": thread.project_id,
        "sessionId": thread.session_id,
    });
    if let Some(row) = row {
        for key in ["title", "state", "agent", "noReply"] {
            let value = text(row, key);
            if !value.is_empty() {
                out[key] = json!(value);
            }
        }
        if !text(row, "resolvedAt").is_empty() {
            out["closed"] = json!(true);
        }
    }
    out
}

/// One item as every client and the CLI read it.
pub fn item_value(item: &WorkItem, context: &WorkContext<'_>, history: usize) -> Value {
    let (status, owner) = derive(item, context);
    let shown_steps: Vec<&WorkStep> = item.steps.iter().filter(|step| !step.chore).collect();
    let title = if item.for_thread {
        item.threads
            .first()
            .and_then(|thread| context.thread(thread))
            .map(|row| text(row, "title"))
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| item.title.clone())
    } else {
        item.title.clone()
    };
    let mut out = json!({
        "key": format!("work:{}", item.number),
        "kind": "item",
        "ref": item.reference(),
        "number": item.number,
        "title": title,
        "status": status,
        "owner": owner,
        "now": item.now,
        "at": item.updated_at,
        "createdAt": item.created_at,
        "steps": {
            "done": shown_steps.iter().filter(|step| step.done).count(),
            "total": shown_steps.len(),
            "rows": shown_steps.iter().map(|step| json!({ "text": step.text, "done": step.done, "at": step.at })).collect::<Vec<_>>(),
        },
        "asks": item.asks.iter().map(|ask| {
            let mut out = ask_value(ask);
            // Whose question it was, by name: what stands under Recent says so.
            if let Some(thread) = &ask.from_thread {
                out["fromThread"] = asker_value(thread, context.thread(thread));
            }
            // Back after a day as a reminder, with its own choices (question_waits.rs).
            if ask.is_open() && !ask.is_snoozed(context.now) && context.waited_a_day_on(&ask.tag) {
                out["reminder"] = json!(true);
            }
            out
        }).collect::<Vec<_>>(),
        "waits": if status != "dropped" && (status == "waiting" || item.status == "waiting") {
            let mut waits: Vec<Value> = item.waits.iter().map(|wait| context.wait(wait)).collect();
            if waits.is_empty() && status == "waiting" {
                if let Some(tag) = context.open_question_live_page_tag(item) {
                    waits.push(json!({
                        "on": tag,
                        "kind": "ask",
                        "label": "your answer",
                        "open": true,
                    }));
                }
            }
            waits
        } else {
            Vec::new()
        },
        "threads": item.threads.iter().map(|thread| thread_value(thread, context.thread(thread))).collect::<Vec<_>>(),
        "history": item.history.iter().rev().take(history).rev().collect::<Vec<_>>(),
    });
    // Every wait it had is over and one was an event that has happened: delivered, for the
    // coordinator to check and finish (`idle_notice`). Never flag dropped items (W90, Card 5).
    if item.status == "waiting" && status != "waiting" && status != "dropped" {
        let delivered: Vec<String> = item
            .waits
            .iter()
            .map(|wait| context.wait(wait))
            .filter_map(|wait| {
                let name = wait["delivered"].as_str()?;
                Some(format!("{}: {name}", text(&wait, "event")))
            })
            .collect();
        if !delivered.is_empty() {
            out["delivered"] = json!(delivered.join(", "));
        }
    }
    if status == "waiting" {
        if let Some((days, label)) = overdue_wait(item, context.now) {
            out["overdueDays"] = json!(days);
            out["overdue"] = json!(label);
        }
    }
    if let Some(reason) = recheck_reason(item, status, context, context.now) {
        out["recheck"] = json!(reason);
    } else if let Some(reason) = parked_reason(item, status, context, context.now) {
        out["parked"] = json!(reason);
    }
    if let Some(hint) = quiet_hint(&item.threads, status, context) {
        out["quiet"] = json!(hint);
    }
    if matches!(status, "idle" | "needs") {
        let dead: Vec<String> = item
            .threads
            .iter()
            .filter_map(|thread| context.thread(thread))
            .filter(|row| thread_is_dead(row))
            .map(|row| {
                let sid = text(row, "sessionId");
                let reason = if row["waitKind"] == "agentExited" {
                    let summary = text(row, "waitSummary");
                    if summary.is_empty() {
                        "agent stopped".to_string()
                    } else {
                        summary
                    }
                } else {
                    "thread closed".to_string()
                };
                format!("{sid} ({reason})")
            })
            .collect();
        if !dead.is_empty() {
            out["deadThread"] = json!(dead.join(", "));
        }
    }
    // A Later kind says only what kind of Later it is.
    if status == "later" && !item.reason.is_empty() {
        out["reason"] = json!(item.reason);
    }
    for (key, value) in [
        ("release", &item.release),
        ("link", &item.link),
        ("tag", &item.tag),
    ] {
        if !value.is_empty() {
            out[key] = json!(value);
        }
    }
    if item.untested {
        out["untested"] = json!(true);
    }
    // The user said Done on it and the coordinator has not changed it since: its cards show Done
    // as given (gx-chat-core `work_panel`).
    if said_done(item) {
        out["saidDone"] = json!(true);
    }
    if !item.requests.is_empty() {
        out["requests"] = json!({
            "done": item.requests.iter().filter(|req| req.done).count(),
            "total": item.requests.len(),
            "rows": item.requests,
        });
    }
    if !item.asked_before.is_empty() {
        out["askedBefore"] = json!(item.asked_before);
    }
    // All links (multi-link `linksJson` plus legacy single `link`): each a PR with checks, an
    // issue, a ticket, a Live page titled from its record, or a file. On open items, omit
    // already-answered or retired Live pages so multi-round tasks do not stack old page chips.
    let link_urls = super::work_requests::normalized_links(item);
    if !link_urls.is_empty() {
        let hide_settled_pages = !matches!(status, "finished" | "dropped");
        let root_dir = context.root_dir();
        let mut rendered_links = Vec::with_capacity(link_urls.len());
        let mut first_pr: Option<Value> = None;
        for url in &link_urls {
            if hide_settled_pages && root_dir.is_some_and(|dir| is_settled_visual_link(dir, url)) {
                continue;
            }
            super::board::note_item_github_link(url);
            if let Some(pr) = super::board::item_pr(url) {
                rendered_links.push(json!({
                    "kind": "pr",
                    "label": format!("#{}", pr["number"]),
                    "state": pr["state"],
                    "checks": pr.get("checks").cloned().unwrap_or(Value::Null),
                    "url": url,
                }));
                if first_pr.is_none() {
                    first_pr = Some(pr);
                }
            } else {
                rendered_links.push(super::board::item_link_in(url, root_dir));
            }
        }
        if !rendered_links.is_empty() {
            out["links"] = json!(rendered_links);
        }
        if let Some(pr) = first_pr {
            out["pr"] = pr;
        }
    }
    if item.for_thread {
        out["forThread"] = json!(true);
    }
    if let Some(at) = &item.finished_at {
        out["finishedAt"] = json!(at);
        if status == "moving" {
            if let Some(row) = reopening_thread(item, context) {
                let label = format!("{} {}", text(row, "sessionId"), text(row, "title"));
                out["reopenedByThread"] = json!(label.trim());
            }
        }
        if let Some((kind, label, awaiting_rebuild, rebuilt_at)) = effective_landed(item, context) {
            out["landed"] = json!(kind);
            out["landedLabel"] = json!(label);
            if awaiting_rebuild {
                out["awaitingRebuild"] = json!(true);
            }
            if let Some(rebuilt_at) = rebuilt_at {
                out["rebuiltAt"] = json!(rebuilt_at);
            }
        }
    }
    if let Some(pnum) = item.parent_number {
        out["parent"] = json!(format!("W{pnum}"));
        if let Some(parent) = context.items.iter().find(|other| other.number == pnum) {
            out["parentTitle"] = json!(parent.title);
        }
    }
    let child_rows: Vec<Value> = context
        .items
        .iter()
        .filter(|other| other.parent_number == Some(item.number) && other.dropped_at.is_none())
        .map(|child| {
            let (child_status, _) = derive(child, context);
            let landed_info = effective_landed(child, context);
            let short_status = if child_status == "finished" {
                match landed_info.as_ref().map(|(kind, ..)| *kind) {
                    Some("main") => "On main".to_string(),
                    Some("app") => "In app".to_string(),
                    Some("release") => {
                        if child.release.is_empty() {
                            "Released".to_string()
                        } else {
                            format!("In {}", child.release)
                        }
                    }
                    Some("phone") => "On phone".to_string(),
                    Some("posted") => "Posted".to_string(),
                    _ => "Finished".to_string(),
                }
            } else {
                status_heading(child_status).to_string()
            };
            let mut row = json!({
                "ref": child.reference(),
                "title": child.title,
                "status": child_status,
                "statusLabel": short_status,
            });
            if let Some((kind, label, awaiting, _)) = landed_info {
                row["landed"] = json!(kind);
                row["landedLabel"] = json!(label);
                if awaiting {
                    row["awaitingRebuild"] = json!(true);
                }
            }
            row
        })
        .collect();
    if !child_rows.is_empty() {
        let done = child_rows
            .iter()
            .filter(|row| row["status"] == "finished")
            .count();
        out["children"] = json!({
            "done": done,
            "total": child_rows.len(),
            "rows": child_rows,
        });
    }
    if let Some(at) = &item.user_seen_at {
        out["userSeenAt"] = json!(at);
    }
    if let Some(at) = &item.dropped_at {
        out["droppedAt"] = json!(at);
    }
    out
}

/// When the coordinator last looked at the item: its latest change by any item command (an edit
/// with no change too), unless that change was the user's answer.
fn checked_at(item: &WorkItem) -> &str {
    match item.history.last() {
        Some(event)
            if matches!(event.kind.as_str(), "answer" | "settle" | "moved")
                && event.at == item.updated_at =>
        {
            coordinator_changed_at(item)
        }
        _ => item.updated_at.as_str(),
    }
}

/// The most overdue `--until` date among `item.waits`, if due today (`0`) or past due (`>= 1`).
fn overdue_wait(item: &WorkItem, now: DateTime<Utc>) -> Option<(i64, String)> {
    item.waits
        .iter()
        .filter_map(|wait| {
            let days = until_due_days(&wait.until, now)?;
            let label = if days == 0 {
                format!("Due today ({})", wait.until)
            } else {
                format!("Overdue {days}d (was due {})", wait.until)
            };
            Some((days, label))
        })
        .max_by_key(|(days, _)| *days)
}

/// An `--until` that is a date or time strictly ahead of today/now: the wait is expected later,
/// not forgotten. Today counts as due (`until_due_days == Some(0)`), never ahead.
pub(super) fn until_ahead(until: &str, now: DateTime<Utc>) -> bool {
    is_valid_until(until) && until_due_days(until, now).is_none()
}

/// What the coordinator is told, and the user is not, about an In progress item whose thread is
/// quiet after Ghostex's nudge (`stuck` on its row): "G9dxg Title (quiet)". The user sees In
/// progress; `item list` and `status` print this for the coordinator to heal it.
fn quiet_hint(threads: &[WorkThread], status: &str, context: &WorkContext<'_>) -> Option<String> {
    if status != "moving" {
        return None;
    }
    let quiet: Vec<String> = threads
        .iter()
        .filter_map(|thread| context.thread(thread))
        .filter(|row| row["stuck"] == true)
        .map(|row| format!("{} {}", text(row, "sessionId"), text(row, "title")))
        .collect();
    (!quiet.is_empty()).then(|| quiet.join("; "))
}

/// Why the coordinator should look at the item again, or `None`: Waiting for
/// `RECHECK_WAITING_DAYS` with no item command since (and no `--until` still ahead), or Later
/// with every thread done and no change since they finished. Any item command clears it.
///
/// CDXC:Coordinators 2026-11-15 DECISION:
/// User picked B on the stale-board options page: the end-of-turn check looked only at In progress
/// and Not being worked on, and saying what an item waits on was a way out of it, so Waiting and
/// Later items were never looked at again (W454 and W461 sat in Later a day after their threads
/// finished). `item list` and `status` now name these until the coordinator rechecks them.
fn recheck_reason(
    item: &WorkItem,
    status: &str,
    context: &WorkContext<'_>,
    now: DateTime<Utc>,
) -> Option<String> {
    if item.for_thread {
        return None;
    }
    let checked = parse_time(checked_at(item))?;
    match status {
        "waiting" => {
            if let Some((_, label)) = overdue_wait(item, now) {
                return Some(label);
            }
            let days = now.signed_duration_since(checked).num_days();
            if days < RECHECK_WAITING_DAYS
                || item.waits.iter().any(|wait| until_ahead(&wait.until, now))
            {
                return None;
            }
            Some(format!("Waiting {days}d with no recheck"))
        }
        "later" => {
            let rows: Vec<&Value> = item
                .threads
                .iter()
                .filter_map(|thread| context.thread(thread))
                .collect();
            let not_running = |row: &&Value| {
                matches!(
                    row["state"].as_str(),
                    Some("done" | "finished" | "sleeping" | "closed")
                )
            };
            if rows.is_empty() || !rows.iter().all(not_running) {
                return None;
            }
            let last_active = rows
                .iter()
                .filter_map(|row| parse_time(row["activeAt"].as_str().unwrap_or_default()))
                .max();
            let rechecked = match last_active {
                Some(at) => checked > at,
                // No time to compare: rechecked once the coordinator did more than add it and
                // attach its threads.
                None => item
                    .history
                    .iter()
                    .rev()
                    .find(|event| !matches!(event.kind.as_str(), "answer" | "settle" | "moved"))
                    .is_some_and(|event| !matches!(event.kind.as_str(), "add" | "thread")),
            };
            if rechecked {
                return None;
            }
            let finished = rows.iter().filter(|row| row["state"] == "finished").count();
            let sleeping = rows.iter().filter(|row| row["state"] == "sleeping").count();
            let closed = rows.iter().filter(|row| row["state"] == "closed").count();
            let message = if finished > 0 {
                if finished == 1 {
                    "Later, and its thread finished"
                } else {
                    "Later, and its threads finished"
                }
            } else if sleeping > 0 {
                if sleeping == 1 {
                    "Later, and its thread is sleeping"
                } else {
                    "Later, and its threads are sleeping"
                }
            } else if closed > 0 {
                if closed == 1 {
                    "Later, and its thread closed"
                } else {
                    "Later, and its threads closed"
                }
            } else {
                "Later, and its threads are done"
            };
            Some(message.to_string())
        }
        _ => None,
    }
}

/// "Later 4d with no thread": a Later item no thread is working or waiting on, which the
/// coordinator has not touched (any item command) for `RECHECK_PARKED_DAYS`. Any item command
/// restarts the count, so it comes back once every 3 days, not every turn.
///
/// CDXC:Coordinators 2026-12-03 DECISION:
/// User picked "Raise threadless Later items again after 3 days" (Q5818) after the side panel
/// pop-out and 34 other items sat parked from 28 Nov to 3 Dec: the check raised a Later item
/// only when its threads finished, so one with no thread (W32, parked since 15 Nov) was never
/// raised again. It now comes back after 3 days, to be started, asked about or dropped.
fn parked_reason(
    item: &WorkItem,
    status: &str,
    context: &WorkContext<'_>,
    now: DateTime<Utc>,
) -> Option<String> {
    if item.for_thread || status != "later" {
        return None;
    }
    // CDXC:Coordinators 2026-12-12 DECISION (Q1104 `separate-reminders`):
    // User reminders ("remind me later" notes like W106) stay separate from the bug/engineering
    // backlog and must not trigger the 3-day stale-Later nag.
    if item.reason == "reminder" {
        return None;
    }
    let running = item
        .threads
        .iter()
        .filter_map(|thread| context.thread(thread))
        .any(|row| matches!(text(row, "state").as_str(), "working" | "waiting"));
    if running {
        return None;
    }
    let days = now
        .signed_duration_since(parse_time(checked_at(item))?)
        .num_days();
    (days >= RECHECK_PARKED_DAYS).then(|| format!("Later {days}d with no thread"))
}

fn recent(at: &str, now: DateTime<Utc>, days: i64) -> bool {
    DateTime::parse_from_rfc3339(at).is_ok_and(|at| now.signed_duration_since(at).num_days() < days)
}

fn local_day(at: &str) -> Option<NaiveDate> {
    DateTime::parse_from_rfc3339(at)
        .ok()
        .map(|at| at.with_timezone(&Local).date_naive())
}

/// Every thread on no item, as a row of its own so nothing working goes unseen: its status from
/// its state, as the board placed it (board.rs `thread_row`). A dropped item hides its threads
/// until they work or wait on the user again.
fn loose_threads(threads: &[Value], items: &[WorkItem], now: DateTime<Utc>) -> Vec<Value> {
    let today = now.with_timezone(&Local).date_naive();
    let holders = thread_holders(items);
    threads
        .iter()
        .filter_map(|row| {
            let (project, session) = (text(row, "projectId"), text(row, "sessionId"));
            let holder = holders
                .get(&(project.as_str(), session.as_str()))
                .copied();
            if let Some(holder) = holder {
                let live = matches!(text(row, "state").as_str(), "working" | "waiting");
                let dropped = holder.dropped_at.as_deref();
                let moved_since = dropped.is_some_and(|at| text(row, "activeAt").as_str() > at);
                if dropped.is_none() || !(live || moved_since) {
                    return None;
                }
            }
            let board = super::board::thread_row(row, None, today, now)?;
            let status = match board["group"].as_str() {
                Some("needs") => "needs",
                Some("blocked") => "blocked",
                Some("moving") => "moving",
                Some("hold") => "waiting",
                Some("done") => "finished",
                _ => "later",
            };
            let mut out = json!({
                "key": format!("thread:{project}:{session}"),
                "kind": "thread",
                "ref": session,
                "title": text(row, "title"),
                "status": status,
                "owner": if matches!(status, "needs" | "blocked") {
                    json!({ "kind": "user", "label": "You" })
                } else {
                    json!({ "kind": "thread", "label": text(row, "title"), "ref": session })
                },
                "now": board["detail"],
                "at": board["at"],
                "threads": [thread_value(&WorkThread { server_id: text(row, "serverId"), project_id: project.clone(), session_id: session.clone() }, Some(row))],
            });
            for key in ["flag", "flagTone", "reason", "waiting"] {
                if let Some(value) = board.get(key) {
                    out[key] = value.clone();
                }
            }
            Some(out)
        })
        .collect()
}

/// The coordinator's work: every item (`all`) or the chat's copy (live items, and the finished and
/// dropped ones of the last few days with a short history), and every thread on no item.
pub fn work_value(
    threads: &[Value],
    items: &[WorkItem],
    all: bool,
    now: DateTime<Utc>,
    idle_floor: Option<DateTime<Utc>>,
    coordinator: Option<&SessionKey>,
) -> Value {
    let context = WorkContext::new(threads, items)
        .with_now(now)
        .with_idle_floor(idle_floor)
        .with_coordinator(coordinator);
    let today = now.with_timezone(&Local).date_naive();
    let mut rows: Vec<Value> = items
        .iter()
        .filter(|item| {
            all || (item.dropped_at.is_none() && item.asks.iter().any(WorkAsk::is_open))
                || (item.dropped_at.is_none()
                    && effective_landed(item, &context).is_some_and(|(_, _, awaiting, _)| awaiting))
                || item
                    .finished_at
                    .as_deref()
                    .or(item.dropped_at.as_deref())
                    .is_none_or(|at| recent(at, now, PANEL_RECENT_DAYS))
        })
        .map(|item| {
            let mut row = item_value(
                item,
                &context,
                if all { HISTORY_KEEP } else { PANEL_HISTORY },
            );
            if row["status"] == "finished" {
                let at = item
                    .finished_at
                    .clone()
                    .unwrap_or_else(|| item.updated_at.clone());
                row["today"] = json!(local_day(&at) == Some(today));
            }
            row
        })
        .collect();
    rows.extend(loose_threads(threads, items, now));
    let mut counts = Map::new();
    for status in WORK_STATUSES {
        let count = rows
            .iter()
            .filter(|row| {
                row["status"] == status && (status != "finished" || row["today"] != false)
            })
            .count();
        counts.insert(status.to_string(), json!(count));
    }
    // The asks waiting on the user, each naming its item, for Needs you and Blocked.
    let asks: Vec<Value> = items
        .iter()
        // A finished item's open question or task is still the user's (`withdraw_open_asks`).
        .filter(|item| item.dropped_at.is_none())
        .flat_map(|item| {
            item.asks.iter().filter(|ask| ask.is_open()).map(|ask| {
                let mut out = ask_value(ask);
                out["item"] = json!(item.reference());
                out["itemTitle"] = json!(item.title);
                out
            })
        })
        .collect();
    json!({ "items": rows, "asks": asks, "counts": counts })
}

/// What `item list` and `status` tell the coordinator about its items: the delivered ones (what
/// they waited on has happened), the ones nobody is on (`idle`) and the ones to recheck (Waiting a
/// while, or Later with their threads done), or `None` when there are none. It only asks: Ghostex
/// never finishes an item itself.
pub fn idle_notice(work: &Value) -> Option<String> {
    let rows: Vec<&Value> = work["items"].as_array().into_iter().flatten().collect();
    let named = |item: &Value| format!("{} {}", text(item, "ref"), text(item, "title"));
    let first = |list: &[String]| list[0].split(' ').next().unwrap_or("W1").to_string();
    let mut parts = Vec::new();
    let delivered: Vec<String> = rows
        .iter()
        .filter(|item| item["status"] != "dropped" && !text(item, "delivered").is_empty())
        .map(|item| format!("{} ({})", named(item), text(item, "delivered")))
        .collect();
    if !delivered.is_empty() {
        parts.push(format!(
            "Delivered (what it waited on has happened): {}. Check it is in what shipped and finish it: `ghostex coordinator item done {} \"<what was done; where it shipped>\"`, or say what it waits on now (`item wait`).",
            delivered.join("; "),
            first(&delivered)
        ));
    }
    let idle: Vec<String> = rows
        .iter()
        .filter(|item| item["status"] == "idle" && text(item, "delivered").is_empty())
        .map(|item| named(item))
        .collect();
    if !idle.is_empty() {
        let first = first(&idle);
        parts.push(format!(
            "Not being worked on (In progress, but no thread is on it and you have not changed it since your last turn): {}. Finished? Mark it done: `ghostex coordinator item done {first} \"<what was done>\"`. Otherwise say what it waits on (`item wait {first} --on ...`), ask the user (`item ask`), or say where it stands now (`item now`).",
            idle.join("; ")
        ));
    }
    let recheck: Vec<String> = rows
        .iter()
        .filter(|item| !text(item, "recheck").is_empty())
        .map(|item| format!("{} ({})", named(item), text(item, "recheck")))
        .collect();
    if !recheck.is_empty() {
        let first = first(&recheck);
        parts.push(format!(
            "Recheck: {}. Has it happened or shipped? Finish it (`item done {first} \"<line>\"`), say what it waits on now (`item wait {first} --on ...`), ask the user (`item ask`) or park it (`item edit {first} --status parked`). Any item command on it counts as a recheck.",
            recheck.join("; ")
        ));
    }
    let parked: Vec<String> = rows
        .iter()
        .filter(|item| !text(item, "parked").is_empty())
        .map(|item| format!("{} ({})", named(item), text(item, "parked")))
        .collect();
    if !parked.is_empty() {
        let first = first(&parked);
        parts.push(format!(
            "Parked with no thread: {}. Start it (`start-thread`, then `item edit {first} --thread <ref>`), ask the user whether to keep it (`item ask`) or drop it (`item drop {first}`). Any item command on it puts this off for {RECHECK_PARKED_DAYS} days.",
            parked.join("; ")
        ));
    }
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// One thing the end-of-turn check finds on an item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkProblem {
    /// `delivered`, `idle`, `mine`, `recheck`, `parked` or `quiet`.
    pub kind: &'static str,
    pub reference: String,
    pub title: String,
    /// What Ghostex said about it: the delivered event, the recheck reason, the quiet threads.
    pub detail: String,
}

/// The end-of-turn problem kinds in the order `--check` prints them: a heading, the words
/// `status` and the automatic `<ghostex-system>` note use, and the commands that settle one
/// (`W<n>` stands for its item).
pub const WORK_PROBLEM_KINDS: [(&str, &str, &str, &str); 11] = [
    (
        "request",
        "User requests with no work item yet",
        "untracked user request",
        "Attach each: `item add \"<title>\" --from R<n>`, `item link W<m> --from R<n>`, or `item skip R<n> \"<why>\"`.",
    ),
    (
        "overdue",
        "Due today or overdue",
        "overdue",
        "Run it and finish (`item done W<n> \"<line>\"` re-arms repeating chores), or push the date (`item wait W<n> --until YYYY-MM-DD`).",
    ),
    (
        "page",
        "Published Live page not pasted in chat (added to Needs you automatically)",
        "unpasted Live page",
        "Paste its ```visual block in your reply, or run `ghostex page retire <id>` if obsolete.",
    ),
    (
        "stale_page",
        "Coming Live page held by you for over a day (removed from user's In progress)",
        "stale coming page",
        "Show the page with `ghostex show`, or drop it with `ghostex coordinator page drop <id>`.",
    ),
    (
        "reopened",
        "Marked done, but a thread is active again",
        "active after done",
        "Move it back (`item now W<n> \"<line>\"`), wait for the thread, then finish again (`item done W<n> \"<line>\" --landed ...`), or attach the thread to its new item / run `item edit W<n> --detach` if reused.",
    ),
    (
        "delivered",
        "Delivered (what it waited on happened)",
        "delivered",
        "Check it shipped: item done W<n> \"<what; where it shipped>\", else item wait W<n> --on ...",
    ),
    (
        "idle",
        "Not being worked on (In progress, no thread on it)",
        "not being worked on",
        "Done? item done W<n> \"<what>\"; else item wait W<n> --on ..., item ask W<n>, or item now W<n>.",
    ),
    (
        "mine",
        "In progress on you, no thread on it (nobody's once your turn ends)",
        "In progress on you",
        "item done W<n> \"<what>\", item wait W<n> --on ..., item ask W<n>, or start a thread on it.",
    ),
    (
        "recheck",
        "Due a recheck",
        "due a recheck",
        "Happened or shipped? item done W<n> \"<line>\"; else item wait W<n> --on ... or item edit W<n> --status parked. Any item command counts as a recheck.",
    ),
    (
        "parked",
        "Later for 3 days or more with no thread",
        "parked with no thread",
        "Start it (start-thread, then item edit W<n> --thread <ref>), ask the user whether to keep it (item ask W<n>), or drop it (item drop W<n>). Any item command puts it off for 3 days.",
    ),
    (
        "quiet",
        "A thread on it is not moving, even after Ghostex nudged it",
        "with a thread not moving",
        "Heal it: ghostex coordinator thread <ref>.",
    ),
];

/// CDXC:Coordinators 2026-11-22 DECISION:
/// User (context-bloat page, fix 6): before every turn end the playbook had the coordinator read
/// the whole `item list` (5 to 15 KB, every item with every thread it ever had) to spot a few
/// problems. `item list --check` prints only those, and `drift.rs` pushes the same list into
/// `<ghostex-system>` automatically so a coordinator that skips `--check` (e.g. after compaction)
/// still hears about them.
pub fn turn_problems(work: &Value) -> Vec<WorkProblem> {
    let mut problems = Vec::new();
    for item in work["items"].as_array().into_iter().flatten() {
        let status = item
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if status == "dropped" {
            continue;
        }
        let mut add = |kind: &'static str, detail: &str| {
            problems.push(WorkProblem {
                kind,
                reference: text(item, "ref"),
                title: text(item, "title"),
                detail: detail.to_string(),
            })
        };
        let reopened = item
            .get("reopenedByThread")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !reopened.is_empty() {
            add("reopened", reopened);
        }
        let delivered = item
            .get("delivered")
            .and_then(Value::as_str)
            .unwrap_or_default();
        // CDXC:Coordinators 2026-12-12 DECISION (`Q1096 fix-check-false-positives`):
        // Never flag "In progress on you, no thread on it" (`mine`) or "Not being worked on"
        // (`idle`) when the item is already waiting on the user's open Live page question, has an
        // open work-item ask, or is a parent container whose children are still open. Dead threads
        // without an open Live page still surface so crashed workers are never hidden.
        let has_open_live_page = item.get("openLivePage").and_then(Value::as_bool) == Some(true);
        let has_open_ask = item["asks"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|ask| ask["open"] == true);
        let child_total = item
            .pointer("/children/total")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let child_done = item
            .pointer("/children/done")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let has_unfinished_children = child_total > 0 && child_done < child_total;
        if !delivered.is_empty() {
            add("delivered", delivered);
        } else if status == "idle" {
            let dead = item
                .get("deadThread")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let waiting_elsewhere = has_open_live_page || has_unfinished_children || has_open_ask;
            if !waiting_elsewhere || (!dead.is_empty() && !has_open_live_page) {
                add("idle", dead);
            }
        } else if status == "moving"
            && item["owner"]["kind"] == "coordinator"
            && !has_open_live_page
            && !has_unfinished_children
            && !has_open_ask
        {
            add("mine", "");
        }
        let overdue = item
            .get("overdue")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !overdue.is_empty() {
            add("overdue", overdue);
        } else {
            let recheck = item
                .get("recheck")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !recheck.is_empty() {
                add("recheck", recheck);
            }
        }
        let parked = item
            .get("parked")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !parked.is_empty() {
            add("parked", parked);
        }
        let quiet = item
            .get("quiet")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !quiet.is_empty() {
            add("quiet", quiet);
        }
    }
    for page in work["unpastedPages"].as_array().into_iter().flatten() {
        let id = page.get("id").and_then(Value::as_str).unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let short_id: String = id.chars().take(8).collect();
        let tags: Vec<&str> = page["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let detail = if tags.is_empty() {
            "not pasted in chat; added to Needs you".to_string()
        } else {
            format!(
                "not pasted in chat; added to Needs you ({})",
                tags.join(", ")
            )
        };
        problems.push(WorkProblem {
            kind: "page",
            reference: short_id,
            title: text(page, "title"),
            detail,
        });
    }
    for page in work["staleComingPages"].as_array().into_iter().flatten() {
        let id = page.get("id").and_then(Value::as_str).unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let age = text(page, "age");
        let detail = if age.is_empty() {
            format!("held by you; show it or run `ghostex coordinator page drop {id}`")
        } else {
            format!("held by you for {age}; show it or run `ghostex coordinator page drop {id}`")
        };
        problems.push(WorkProblem {
            kind: "stale_page",
            reference: format!("P{id}"),
            title: text(page, "title"),
            detail,
        });
    }
    for req in work["unlinkedRequests"].as_array().into_iter().flatten() {
        let reference = text(req, "ref");
        if reference.is_empty() {
            continue;
        }
        problems.push(WorkProblem {
            kind: "request",
            reference,
            title: text(req, "text"),
            detail: "no work item or skip reason yet".to_string(),
        });
    }
    problems
}

/// The title cut at `max` characters on a word, with "..." when it was cut.
pub fn short_work_title(title: &str, max: usize) -> String {
    if title.chars().count() <= max {
        return title.to_string();
    }
    let cut: String = title.chars().take(max).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    format!("{}…", cut.trim_end_matches([',', ';', ':', ' ']))
}

/// Compact `problems` rendering for `<ghostex-system>` and post-compaction summaries, capped at
/// `max_named` entries so a large board never floods context.
fn format_compact_problems(problems: &[WorkProblem], max_named: usize) -> String {
    let mut parts = Vec::new();
    let mut shown = 0usize;
    for (kind, _, words, _) in WORK_PROBLEM_KINDS {
        if shown >= max_named {
            break;
        }
        let mut group = Vec::new();
        for problem in problems.iter().filter(|problem| problem.kind == kind) {
            if shown >= max_named {
                break;
            }
            let title = short_work_title(&problem.title, 44);
            let entry = if problem.detail.is_empty() {
                format!("{} {title}", problem.reference)
            } else {
                format!("{} {title} ({})", problem.reference, problem.detail)
            };
            group.push(entry);
            shown += 1;
        }
        if !group.is_empty() {
            parts.push(format!("{words}: {}", group.join(", ")));
        }
    }
    if problems.len() > shown {
        parts.push(format!("and {} more", problems.len() - shown));
    }
    parts.join("; ")
}

/// Replaces volatile age numbers (`3d`, `14h`, `2 days`, `5m`) so elapsed time alone does not
/// churn `problems_fingerprint` and defeat Work items check deduplication (Q1132).
fn normalize_problem_detail_for_fingerprint(detail: &str) -> String {
    let mut out = String::with_capacity(detail.len());
    let mut in_digits = false;
    for ch in detail.chars() {
        if ch.is_ascii_digit() {
            if !in_digits {
                out.push('#');
                in_digits = true;
            }
        } else {
            in_digits = false;
            out.push(ch);
        }
    }
    out
}

fn problems_fingerprint(problems: &[WorkProblem]) -> String {
    let mut keys: Vec<String> = problems
        .iter()
        .map(|problem| {
            format!(
                "{}:{}:{}",
                problem.kind,
                problem.reference,
                normalize_problem_detail_for_fingerprint(&problem.detail)
            )
        })
        .collect();
    keys.sort();
    keys.join("|")
}

/// Evaluates open work items that wait `--on <done_ref>` after `<done_ref>` finished.
/// Returns `(unblocked_refs, still_waiting)`:
/// - `unblocked_refs`: open waiter items whose EVERY wait is now cleared (0 remaining open waits,
///   so the v2 coordinator should wake now).
/// - `still_waiting`: `(waiter_ref, remaining_open_waits)` for batch/release meta-items that still
///   wait on other unfinished items (`Q1095 batch-release-waiters`).
///
/// CDXC:Coordinators 2026-12-12 DECISION:
/// User picked `batch-release-waiters` (Q1095): when a release meta-item waits on multiple
/// sub-items (`--on W1 --on W2 ...`), finishing one sub-item while others remain open stays quiet
/// in the passive digest and wakes the coordinator only when the last open wait clears (or on a
/// failure/blocker or explicit `--wake`).
pub fn waiters_after_item_done(
    db: &Connection,
    coordinator: &SessionKey,
    threads: &[Value],
    done_ref: &str,
) -> (Vec<String>, Vec<(String, usize)>) {
    load_deliveries(db);
    let items = list_work_items(db, coordinator).unwrap_or_default();
    let context = WorkContext::new(threads, &items).with_coordinator(Some(coordinator));
    let mut unblocked = Vec::new();
    let mut still_waiting = Vec::new();
    for item in &items {
        if item.dropped_at.is_some() || item.finished_at.is_some() || item.status == "finished" {
            continue;
        }
        let references_done = item
            .waits
            .iter()
            .any(|w| w.on.trim().eq_ignore_ascii_case(done_ref));
        if !references_done {
            continue;
        }
        let remaining_open = item
            .waits
            .iter()
            .filter(|w| !w.on.trim().eq_ignore_ascii_case(done_ref))
            .filter(|w| context.wait(w)["open"] == true)
            .count();
        if remaining_open == 0 {
            unblocked.push(item.reference());
        } else {
            still_waiting.push((item.reference(), remaining_open));
        }
    }
    (unblocked, still_waiting)
}

/// Items waiting on a `release|ota|rebuild` event whose waits are all clear after `kind` was
/// delivered (`item delivered`). Returns `(ref, title)` pairs so the runtime can wake the
/// coordinator immediately (CDXC:Coordinators 2026-12-13, W181 Q1119 `unowned-pipeline-wake`).
pub fn waiters_after_delivered(
    db: &Connection,
    coordinator: &SessionKey,
    threads: &[Value],
    kind: &str,
) -> Vec<(String, String)> {
    load_deliveries(db);
    let items = list_work_items(db, coordinator).unwrap_or_default();
    let context = WorkContext::new(threads, &items).with_coordinator(Some(coordinator));
    let mut unblocked = Vec::new();
    for item in &items {
        if item.dropped_at.is_some() || item.finished_at.is_some() || item.status == "finished" {
            continue;
        }
        let waited_on_kind = item.waits.iter().any(|w| {
            wait_event(&w.on).is_some_and(|k| k.eq_ignore_ascii_case(kind))
                || parse_targeted_external_wait(&w.on)
                    .is_some_and(|(k, _, _)| k.eq_ignore_ascii_case(kind))
        });
        if !waited_on_kind {
            continue;
        }
        let remaining_open = item
            .waits
            .iter()
            .filter(|w| context.wait(w)["open"] == true)
            .count();
        if remaining_open == 0 {
            unblocked.push((item.reference(), item.title.clone()));
        }
    }
    unblocked
}

/// Enriches every work item row inside `work["items"]` with additive outcome/target/scope fields.
fn enrich_work_with_outcomes(
    db: &Connection,
    key: &SessionKey,
    work: &mut Value,
    items: &[WorkItem],
    now_ms: i64,
) {
    let outcomes = super::active_pipeline::read_item_outcomes(db, key);
    let by_num: HashMap<i64, &WorkItem> = items.iter().map(|it| (it.number, it)).collect();
    if let Some(arr) = work.get_mut("items").and_then(Value::as_array_mut) {
        for row in arr.iter_mut() {
            if row["kind"] != "item" {
                continue;
            }
            let Some(num) = row["number"].as_i64() else {
                continue;
            };
            if let Some(item) = by_num.get(&num) {
                super::active_pipeline::enrich_item_json(row, item, outcomes.get(&num), now_ms);
            }
        }
    }
}

/// The next free `Q<n>` number for `key` across its work items, chat transcript, published pages
/// and to-dos.
pub fn next_free_question_tag(db: &Connection, key: &SessionKey, items: &[WorkItem]) -> u64 {
    let published_max =
        crate::session_chat_open_questions::cached_published_page_tags(&key.0, &key.1)
            .keys()
            .filter_map(|tag| {
                tag.strip_prefix('Q')
                    .and_then(|digits| digits.parse::<u64>().ok())
            })
            .max()
            .unwrap_or(0);
    highest_ask_tag(items)
        .max(crate::session_chat_open_questions::highest_question_tag(
            &key.0, &key.1,
        ))
        .max(published_max)
        .max(crate::session_needs_you::highest_tag(db, key))
        + 1
}

/// Attaches any unpasted `ghostex show` pages to `work["unpastedPages"]` (from earlier turns or
/// while idle, reported by `turn_problems`, `item list --check` and automatic `<ghostex-system>`
/// notes) and `work["pendingPastePages"]` (published in the current working turn, shown in
/// `ghostex coordinator status`). Older clients ignore these optional keys.
/// True when `url` points at a `/visual/<id>` Live page that is already retired or answered.
pub(crate) fn is_settled_visual_link(gxserver_state_dir: &Path, url: &str) -> bool {
    crate::visual_pages::page_id_of(url).is_some_and(|id| {
        crate::visual_pages::is_page_retired(gxserver_state_dir, &id)
            || crate::visual_pages::page_answered(gxserver_state_dir, &id)
    })
}

/// Active unanswered, non-retired question Live pages owned by a coordinator (from
/// `session_chat_resources`), keyed by lowercase page ID and by originating worker thread.
pub(crate) struct OpenQuestionLivePages {
    pub(crate) page_tags: HashMap<String, String>,
    pub(crate) thread_tags: HashMap<(String, String), String>,
}

/// Reads active unanswered, non-retired question Live pages for `key` from
/// `session_chat_resources`.
pub(crate) fn open_question_live_pages_for_coordinator(
    gxserver_state_dir: &Path,
    db: &Connection,
    key: &SessionKey,
) -> OpenQuestionLivePages {
    let entries = crate::session_chat_resources::read_entries(db, &key.0, &key.1);
    let mut page_tags: HashMap<String, String> = HashMap::new();
    let mut thread_tags: HashMap<(String, String), String> = HashMap::new();
    for entry in entries {
        if entry.kind != "page"
            || entry.status != "waiting"
            || entry.awaits_seen
            || entry.tags.is_empty()
            || entry.id.trim().is_empty()
        {
            continue;
        }
        if crate::visual_pages::is_page_retired(gxserver_state_dir, &entry.id)
            || crate::visual_pages::page_answered(gxserver_state_dir, &entry.id)
        {
            continue;
        }
        let Some(first_tag) = entry.tags.iter().find_map(|tag| question_tag(tag)) else {
            continue;
        };
        page_tags.insert(entry.id.trim().to_ascii_lowercase(), first_tag.clone());
        for thread_ref in [entry.from_thread.as_ref(), entry.thread.as_ref()]
            .into_iter()
            .flatten()
        {
            let pid = thread_ref.project_id.trim();
            let sid = thread_ref.session_id.trim();
            if !pid.is_empty() && !sid.is_empty() {
                thread_tags.insert((pid.to_string(), sid.to_string()), first_tag.clone());
            }
        }
    }
    OpenQuestionLivePages {
        page_tags,
        thread_tags,
    }
}

/// Returns the first open `Q<n>` tag of an unanswered, non-retired question Live page linked on
/// `item` (checked newest-first directly against stored page files, plus `coord_pages` when
/// supplied) or published by one of `item`'s attached threads.
pub(crate) fn open_question_live_page_tag_on_item(
    gxserver_state_dir: &Path,
    item: &WorkItem,
    coord_pages: Option<&OpenQuestionLivePages>,
) -> Option<String> {
    let links = super::work_requests::normalized_links(item);
    for url in links.iter().rev() {
        let Some(page_id) = crate::visual_pages::page_id_of(url) else {
            continue;
        };
        if crate::visual_pages::is_page_retired(gxserver_state_dir, &page_id)
            || crate::visual_pages::page_answered(gxserver_state_dir, &page_id)
        {
            continue;
        }
        let lower = page_id.to_ascii_lowercase();
        if let Some(tag) = coord_pages.and_then(|cp| cp.page_tags.get(&lower)) {
            return Some(tag.clone());
        }
        let tags = crate::visual_pages::stored_page_tags(gxserver_state_dir, &page_id);
        if let Some(tag) = tags.iter().find_map(|t| question_tag(t)) {
            return Some(tag);
        }
    }
    if let Some(cp) = coord_pages {
        for thread in &item.threads {
            if thread.server_id.is_empty() {
                if let Some(tag) = cp
                    .thread_tags
                    .get(&(thread.project_id.clone(), thread.session_id.clone()))
                {
                    return Some(tag.clone());
                }
            }
        }
    }
    None
}

/// Attaches `url` (a Live page `/visual/<id>` address published directly by `worker`) to
/// `worker`'s active open work item on `coordinator`, replacing any older `/visual/<old_id>` link
/// listed in `replaced_ids` and pruning already-answered or retired Live pages so `Done:` cards
/// and work-item detail never pile up superseded page URLs (CDXC:Coordinators 2026-12-09 W151
/// Q1059; 2026-12-15 W464 fix). When the published page asks questions (`!awaits_seen` and
/// non-empty `question_tags`), automatically moves an open `moving` (or ask-less `needs`) item to
/// `waiting` on the page's first question tag so Active Pipeline never falsely wakes the
/// coordinator and no duplicate Ping card is created.
#[allow(clippy::too_many_arguments)]
pub fn attach_page_link_to_thread_item(
    gxserver_state_dir: &Path,
    db: &Connection,
    coordinator: &SessionKey,
    worker: &SessionKey,
    url: &str,
    replaced_ids: &[String],
    question_tags: &[String],
    awaits_seen: bool,
) -> bool {
    let url = url.trim();
    if url.is_empty() {
        return false;
    }
    let Ok(items) = list_work_items(db, coordinator) else {
        return false;
    };
    let mut candidate: Option<WorkItem> = items
        .into_iter()
        .filter(|item| {
            !item.for_thread
                && item.dropped_at.is_none()
                && item.finished_at.is_none()
                && item.status != "finished"
                && item.has_thread(&worker.0, &worker.1)
        })
        .max_by(|left, right| {
            let left_moving = left.status == "moving";
            let right_moving = right.status == "moving";
            left_moving
                .cmp(&right_moving)
                .then_with(|| left.updated_at.cmp(&right.updated_at))
                .then_with(|| left.number.cmp(&right.number))
        });
    let Some(item) = candidate.as_mut() else {
        return false;
    };
    let replaced_suffixes: Vec<String> = replaced_ids
        .iter()
        .map(|old_id| format!("/visual/{}", old_id.trim().to_ascii_lowercase()))
        .filter(|suffix| suffix.len() > "/visual/".len())
        .collect();
    let matches_replaced = |link: &str| {
        if replaced_suffixes.is_empty() {
            return false;
        }
        let path = link
            .trim()
            .split(['?', '#'])
            .next()
            .unwrap_or_default()
            .trim_end_matches('/')
            .to_ascii_lowercase();
        replaced_suffixes
            .iter()
            .any(|suffix| path.ends_with(suffix.as_str()))
    };
    let mut links: Vec<String> = super::work_requests::normalized_links(item)
        .into_iter()
        .filter(|existing| {
            existing.eq_ignore_ascii_case(url)
                || (!matches_replaced(existing)
                    && !is_settled_visual_link(gxserver_state_dir, existing))
        })
        .collect();
    if !links
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(url))
    {
        links.push(url.to_string());
    }
    let first_link = links.first().cloned().unwrap_or_default();
    let links_changed = item.links != links || item.link != first_link;
    item.link = first_link;
    item.links = links;

    let now = now_iso();
    let mut wait_changed = false;
    let first_question_tag = (!awaits_seen)
        .then(|| question_tags.iter().find_map(|tag| question_tag(tag)))
        .flatten();
    if let Some(tag) = first_question_tag {
        let should_auto_wait = item.status == "moving"
            || (item.status == "needs" && !item.asks.iter().any(WorkAsk::is_open));
        if should_auto_wait {
            item.status = "waiting".to_string();
            item.reason.clear();
            item.waits.retain(|w| !w.every.is_empty());
            if !item.waits.iter().any(|w| w.on.eq_ignore_ascii_case(&tag)) {
                item.waits.push(WorkWait {
                    on: tag,
                    until: String::new(),
                    since: now.clone(),
                    every: String::new(),
                    over: String::new(),
                });
            }
            item.record("wait", "Waiting on your answer", &now);
            wait_changed = true;
        } else if item.status == "waiting" {
            let published_tags = crate::session_chat_open_questions::cached_published_page_tags(
                &coordinator.0,
                &coordinator.1,
            );
            let chat_tags = crate::session_chat_open_questions::asked_question_tags(
                &coordinator.0,
                &coordinator.1,
            );
            let before_len = item.waits.len();
            item.waits.retain(|w| {
                if !w.every.is_empty() {
                    return true;
                }
                let Some(existing_tag) = question_tag(&w.on) else {
                    return true;
                };
                if existing_tag.eq_ignore_ascii_case(&tag) {
                    return true;
                }
                published_tags.get(&existing_tag) != Some(&true)
                    && chat_tags.get(&existing_tag) != Some(&true)
            });
            let added = if !item.waits.iter().any(|w| w.on.eq_ignore_ascii_case(&tag)) {
                item.waits.push(WorkWait {
                    on: tag,
                    until: String::new(),
                    since: now.clone(),
                    every: String::new(),
                    over: String::new(),
                });
                true
            } else {
                false
            };
            if added || item.waits.len() != before_len {
                item.record("wait", "Waiting on your answer", &now);
                wait_changed = true;
            }
        }
    }

    if !links_changed && !wait_changed {
        return false;
    }
    item.updated_at = now;
    write_work_item(db, coordinator, item).is_ok()
}

/// Moves any `waiting` work item linked to `/visual/<page_id>` back to `moving` (In progress)
/// when the user asks for changes on that page.
pub fn resume_item_for_page_update(db: &Connection, coordinator: &SessionKey, page_id: &str) {
    let suffix = format!("/visual/{}", page_id.trim().to_ascii_lowercase());
    let Ok(items) = list_work_items(db, coordinator) else {
        return;
    };
    let now = now_iso();
    for mut item in items {
        if item.finished_at.is_some() || item.dropped_at.is_some() || item.status != "waiting" {
            continue;
        }
        let linked = super::work_requests::normalized_links(&item)
            .into_iter()
            .any(|link| {
                link.trim()
                    .split(['?', '#'])
                    .next()
                    .unwrap_or_default()
                    .trim_end_matches('/')
                    .to_ascii_lowercase()
                    .ends_with(&suffix)
            });
        if !linked {
            continue;
        }
        item.status = "moving".to_string();
        item.reason.clear();
        item.waits.retain(|w| !w.every.is_empty());
        item.record("update", "Updating Live page after user request", &now);
        item.updated_at = now.clone();
        let _ = write_work_item(db, coordinator, &item);
    }
}

/// Clears question-tag waits on any work item linked to a withdrawn Live page.
pub fn clear_wait_for_withdrawn_page(db: &Connection, coordinator: &SessionKey, page_id: &str) {
    clear_waits_for_page(db, coordinator, page_id, "Live page withdrawn by user");
}

/// The same for one the user dismissed.
pub fn clear_wait_for_dismissed_page(db: &Connection, coordinator: &SessionKey, page_id: &str) {
    clear_waits_for_page(db, coordinator, page_id, "Live page dismissed by user");
}

fn clear_waits_for_page(db: &Connection, coordinator: &SessionKey, page_id: &str, why: &str) {
    let suffix = format!("/visual/{}", page_id.trim().to_ascii_lowercase());
    let Ok(items) = list_work_items(db, coordinator) else {
        return;
    };
    let now = now_iso();
    for mut item in items {
        if item.finished_at.is_some() || item.dropped_at.is_some() || item.waits.is_empty() {
            continue;
        }
        let linked = super::work_requests::normalized_links(&item)
            .into_iter()
            .any(|link| {
                link.trim()
                    .split(['?', '#'])
                    .next()
                    .unwrap_or_default()
                    .trim_end_matches('/')
                    .to_ascii_lowercase()
                    .ends_with(&suffix)
            });
        if !linked {
            continue;
        }
        let before = item.waits.len();
        item.waits
            .retain(|w| !w.every.is_empty() || question_tag(&w.on).is_none());
        if item.waits.len() != before {
            if item.status == "waiting" && item.waits.is_empty() {
                item.status = "moving".to_string();
                item.reason.clear();
            }
            item.record("withdrawn", why, &now);
            item.updated_at = now.clone();
            let _ = write_work_item(db, coordinator, &item);
        }
    }
}

/// Recent non-withdrawn Live pages owned by `key`, newest first, for v2 coordinator `status` and
/// post-compaction context reset summaries (CDXC:Coordinators 2026-12-09, W151 Q1060).
pub fn recent_live_pages_summary(
    gxserver_state_dir: &std::path::Path,
    db: &Connection,
    key: &SessionKey,
    limit: usize,
) -> Vec<Value> {
    if limit == 0 {
        return Vec::new();
    }
    let entries = crate::session_chat_resources::read_entries(db, &key.0, &key.1);
    let mut by_id: HashMap<String, ghostex_gx_chat_core::questions::resource_index::ResourceEntry> =
        HashMap::new();
    for entry in entries {
        if entry.kind != "page" || entry.status == "withdrawn" || entry.id.trim().is_empty() {
            continue;
        }
        if crate::visual_pages::is_page_retired(gxserver_state_dir, &entry.id) {
            continue;
        }
        let lower_id = entry.id.to_ascii_lowercase();
        let replace = match by_id.get(&lower_id) {
            None => true,
            Some(existing) => {
                (existing.thread.is_some() && entry.thread.is_none())
                    || (existing.thread.is_some() == entry.thread.is_some()
                        && entry.at_ms.unwrap_or(0) >= existing.at_ms.unwrap_or(0))
            }
        };
        if replace {
            by_id.insert(lower_id, entry);
        }
    }
    let mut pages: Vec<_> = by_id.into_values().collect();
    pages.sort_by(|left, right| {
        right
            .at_ms
            .unwrap_or(0)
            .cmp(&left.at_ms.unwrap_or(0))
            .then_with(|| left.id.cmp(&right.id))
    });
    pages
        .into_iter()
        .take(limit)
        .map(|entry| {
            let url = entry
                .url
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("/visual/{}", entry.id));
            let bucket = if entry.seen_only() {
                "Statuses"
            } else {
                "Pings"
            };
            let from_thread = entry
                .from_thread
                .as_ref()
                .or(entry.thread.as_ref())
                .map(|t| t.title.trim().to_string())
                .filter(|t| !t.is_empty());
            let mut row = json!({
                "id": entry.id,
                "title": if entry.title.trim().is_empty() { "Live page" } else { entry.title.trim() },
                "url": url,
                "status": if entry.status.is_empty() { "other" } else { entry.status.as_str() },
                "bucket": bucket,
                "tags": entry.tags,
            });
            if entry.requested {
                row["requested"] = json!(true);
            }
            if let Some(thread) = from_thread {
                row["fromThread"] = json!(thread);
            }
            row
        })
        .collect()
}

/// Marks open work items in `work["items"]` with `openLivePage: true` whenever the item links
/// to, or its attached thread published, an unanswered non-retired question Live page waiting on
/// the user (`Q1096 fix-check-false-positives`). Older clients ignore the additive field.
fn mark_items_with_open_live_pages(
    work: &mut Value,
    gxserver_state_dir: &Path,
    db: &Connection,
    key: &SessionKey,
) {
    let open = open_question_live_pages_for_coordinator(gxserver_state_dir, db, key);
    let Some(items) = work.get_mut("items").and_then(Value::as_array_mut) else {
        return;
    };
    for row in items {
        if row["kind"] != "item" {
            continue;
        }
        let link_matches = row["links"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|link| link.get("url").and_then(Value::as_str))
            .chain(row.get("link").and_then(Value::as_str))
            .any(|url| {
                let Some(id) = crate::visual_pages::page_id_of(url) else {
                    return false;
                };
                if crate::visual_pages::is_page_retired(gxserver_state_dir, &id)
                    || crate::visual_pages::page_answered(gxserver_state_dir, &id)
                {
                    return false;
                }
                open.page_tags.contains_key(&id.to_ascii_lowercase())
                    || !crate::visual_pages::stored_page_tags(gxserver_state_dir, &id).is_empty()
            });
        let thread_matches = !link_matches
            && row["threads"].as_array().into_iter().flatten().any(|t| {
                let pid = t
                    .get("projectId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let sid = t
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                !pid.is_empty()
                    && !sid.is_empty()
                    && open
                        .thread_tags
                        .contains_key(&(pid.to_string(), sid.to_string()))
            });
        if link_matches || thread_matches {
            row["openLivePage"] = json!(true);
        }
    }
}

/// Attaches `work["unpastedPages"]` (v1 coordinators) or `work["unlinkedPages"]` +
/// `work["recentPages"]` (v2 coordinators). Older clients ignore these optional keys.
pub(super) fn attach_unpasted_pages(work: &mut Value, db: &Connection, key: &SessionKey) {
    let root = crate::paths::get_gxserver_paths(None).root_dir;
    mark_items_with_open_live_pages(work, &root, db, key);
    let now = Utc::now();
    let stale_pages = super::coming_pages::stale_coordinator_pages(db, key, now);
    if !stale_pages.is_empty() {
        let rows: Vec<Value> = stale_pages
            .into_iter()
            .map(|page| {
                let age = parse_time(&page.asked_at)
                    .map(|at| {
                        let hours = now.signed_duration_since(at).num_hours().max(1);
                        if hours >= 48 {
                            format!("{}d", hours / 24)
                        } else {
                            format!("{hours}h")
                        }
                    })
                    .unwrap_or_default();
                json!({
                    "id": page.id.to_string(),
                    "title": page.title,
                    "askedAt": page.asked_at,
                    "age": age,
                })
            })
            .collect();
        work["staleComingPages"] = json!(rows);
    }
    // Coordinators v2: `ghostex show` pages surface straight into the Inbox (both direct worker
    // publishes and the coordinator's own pages on turn end), so nagging the coordinator to paste
    // ```visual blocks or re-list `unlinkedPages` bloats chat replies for nothing (Q1129).
    // Expose `recentPages` only so `coordinator status` and compaction still carry full URLs.
    if super::v2_rollout::is_coordinator_v2(db, key) {
        let recent = recent_live_pages_summary(&root, db, key, 8);
        if !recent.is_empty() {
            work["recentPages"] = json!(recent);
        }
        return;
    }
    let pages = crate::session_chat_open_questions::list_unpasted_pages(&root, db, key);
    if pages.is_empty() {
        return;
    }
    let mut unpasted = Vec::new();
    let mut pending = Vec::new();
    for page in pages {
        let row = json!({ "id": page.id, "title": page.title, "tags": page.tags });
        if page.current_turn {
            pending.push(row);
        } else {
            unpasted.push(row);
        }
    }
    if !unpasted.is_empty() {
        work["unpastedPages"] = json!(unpasted);
    }
    if !pending.is_empty() {
        work["pendingPastePages"] = json!(pending);
    }
}

/// A coordinator's cached `work_value` for automatic system notes and post-compaction summaries.
fn cached_coordinator_work(db: &Connection, key: &SessionKey) -> Option<(Vec<WorkItem>, Value)> {
    load_deliveries(db);
    let items = list_work_items(db, key).ok()?;
    let threads = super::panel::cached_thread_rows(key);
    let now = Utc::now();
    let floor = super::turns::idle_floor_for(db, key, now);
    let mut work = work_value(&threads, &items, false, now, Some(floor), Some(key));
    attach_unpasted_pages(&mut work, db, key);
    super::work_requests::attach_unlinked_requests(&mut work, db, key, &items);
    Some((items, work))
}

/// Stable per-item cooldown family key for `Work items check` deduplication (WK-1):
/// `mine` ("In progress on you") and `idle` ("not being worked on") share the `"unowned"` family
/// so an untouched item flipping from `mine` to `idle` one turn later does not bypass its
/// 30-minute cooldown.
pub fn problem_cooldown_key(problem: &WorkProblem) -> String {
    let family = match problem.kind {
        "mine" | "idle" => "unowned",
        other => other,
    };
    format!("{}:{family}", problem.reference)
}

/// Lists open work-item problems for `key`, optionally excluding `mine` while mid-turn.
pub fn work_problems_list(
    db: &Connection,
    key: &SessionKey,
    include_mine: bool,
) -> Vec<WorkProblem> {
    let Some((_, work)) = cached_coordinator_work(db, key) else {
        return Vec::new();
    };
    turn_problems(&work)
        .into_iter()
        .filter(|problem| include_mine || problem.kind != "mine")
        .collect()
}

/// Formats a non-empty slice of [`WorkProblem`]s as the compact `<ghostex-system>` note.
pub fn format_work_problems_note(problems: &[WorkProblem]) -> String {
    let summary = format_compact_problems(problems, 10);
    format!(
        "Work items check ({} to fix): {summary}. Run `ghostex coordinator item list --check` for exact commands.",
        problems.len()
    )
}

/// A compact `<ghostex-system>` note naming the coordinator's open work-item problems, paired
/// with a stable digest for deduplication (`drift.rs`). `None` when all clear.
///
/// CDXC:Coordinators 2026-12-06 DECISION (work-items review Card 7):
/// After a context compaction, a coordinator went 8.5 hours without calling `item list --check`,
/// leaving hidden problems, empty `done` lines and drifted sections. gxserver now pushes open
/// work-item problems automatically on message delivery instead of waiting to be asked.
pub fn work_problems_note(
    db: &Connection,
    key: &SessionKey,
    include_mine: bool,
) -> Option<(String, String)> {
    let problems = work_problems_list(db, key, include_mine);
    if problems.is_empty() {
        return None;
    }
    let digest = problems_fingerprint(&problems);
    let note = format_work_problems_note(&problems);
    Some((digest, note))
}

/// Same as [`compaction_summary`], also returning the per-item cooldown keys included in the
/// summary so `drift.rs` seeds its per-item cooldown map cleanly (WK-1).
pub fn compaction_summary_with_keys(
    db: &Connection,
    key: &SessionKey,
) -> Option<(String, Option<String>, Vec<String>)> {
    let (summary, digest) = compaction_summary(db, key)?;
    let keys = work_problems_list(db, key, true)
        .iter()
        .map(problem_cooldown_key)
        .collect();
    Some((summary, digest, keys))
}

/// A short summary of a coordinator's open work, next free question tag, memory notes, global
/// playbook overrides, and open item problems, sent right after a context reset (compaction or
/// `/clear`) so the coordinator does not lose track of open problems or reuse question tags.
/// Returns `(summary_text, problems_digest)` where `problems_digest` is `Some` when open problems
/// were included in the summary.
pub fn compaction_summary(db: &Connection, key: &SessionKey) -> Option<(String, Option<String>)> {
    let (items, work) = cached_coordinator_work(db, key)?;
    let count = |status: &str| work["counts"][status].as_u64().unwrap_or(0);
    let mut counts = Vec::new();
    for (status, label) in [
        ("needs", "needs you"),
        ("blocked", "blocked"),
        ("moving", "in progress"),
        ("idle", "not being worked on"),
        ("waiting", "waiting"),
        ("later", "later"),
    ] {
        let n = count(status);
        if n > 0 {
            counts.push(format!("{n} {label}"));
        }
    }
    let open_line = if counts.is_empty() {
        "none open".to_string()
    } else {
        counts.join(", ")
    };
    let next_tag = next_free_question_tag(db, key, &items);
    let memory_count = super::records::read_coordinator(db, &key.0, &key.1)
        .ok()
        .flatten()
        .map_or(0, |record| record.memory.len());
    let is_v2 = super::v2_rollout::is_coordinator_v2(db, key);
    let override_count = if is_v2 {
        0
    } else {
        super::playbook::playbook_overrides(db)
            .ok()
            .map_or(0, |text| {
                text.lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .count()
            })
    };
    let rules_line = if is_v2 {
        format!(
            "- Rules & memory: {memory_count} memory {} (`ghostex coordinator status memory`), Control Panel (`ghostex coordinator panel show`).",
            if memory_count == 1 { "note" } else { "notes" },
        )
    } else {
        format!(
            "- Rules & memory: {memory_count} memory {} (`ghostex coordinator status memory`), {override_count} playbook {} (`ghostex coordinator guide`).",
            if memory_count == 1 { "note" } else { "notes" },
            if override_count == 1 { "override" } else { "overrides" },
        )
    };
    let mut lines = vec![
        "Context reset summary:".to_string(),
        format!(
            "- Work items: {open_line}. Next free question tag: Q{next_tag} (`ghostex coordinator next-tag` reserves it)."
        ),
        rules_line,
    ];
    let problems = turn_problems(&work);
    let digest = if problems.is_empty() {
        lines.push("- Item problems: none.".to_string());
        None
    } else {
        lines.push(format!(
            "- Item problems ({}): {}.",
            problems.len(),
            format_compact_problems(&problems, 8)
        ));
        Some(problems_fingerprint(&problems))
    };
    let clip_title = |raw: &str| -> String {
        let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut out = String::new();
        for (idx, ch) in collapsed.chars().enumerate() {
            if idx >= 50 {
                out.push('\u{2026}');
                break;
            }
            out.push(ch);
        }
        if out.is_empty() {
            "Live page".to_string()
        } else {
            out
        }
    };
    if let Some(unlinked) = work["unlinkedPages"]
        .as_array()
        .filter(|arr| !arr.is_empty())
    {
        let refs: Vec<String> = unlinked
            .iter()
            .filter_map(|page| {
                let url = page["url"].as_str()?.trim();
                if url.is_empty() {
                    return None;
                }
                let title = clip_title(page["title"].as_str().unwrap_or("Live page"));
                Some(format!("[{title}]({url})"))
            })
            .collect();
        if !refs.is_empty() {
            lines.push(format!(
                "- Unlinked Live pages (link in your next reply): {}.",
                refs.join(", ")
            ));
        }
    }
    let root = crate::paths::get_gxserver_paths(None).root_dir;
    let recent = recent_live_pages_summary(&root, db, key, 6);
    if !recent.is_empty() {
        let refs: Vec<String> = recent
            .iter()
            .filter_map(|page| {
                let url = page["url"].as_str()?.trim();
                if url.is_empty() {
                    return None;
                }
                let title = clip_title(page["title"].as_str().unwrap_or("Live page"));
                let status = page["status"].as_str().unwrap_or("other");
                Some(format!("[{title}]({url}) ({status})"))
            })
            .collect();
        if !refs.is_empty() {
            lines.push(format!("- Recent Live pages: {}.", refs.join(", ")));
        }
    }
    Some((lines.join("\n"), digest))
}

/// [`idle_notice`] for one coordinator, read from its items and its panel's thread rows.
pub fn idle_notice_for(db: &Connection, key: &SessionKey) -> Option<String> {
    let (_, work) = cached_coordinator_work(db, key)?;
    idle_notice(&work)
}

fn param_text(params: &Map<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn param_list(params: &Map<String, Value>, key: &str) -> Vec<String> {
    match params.get(key) {
        Some(Value::Array(values)) => values
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::String(value)) if !value.trim().is_empty() => vec![value.trim().to_string()],
        _ => Vec::new(),
    }
}

fn bad(message: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(message.into())
}

/// The threads a request attaches: `threads` (a list of `{serverId, projectId, sessionId}`) or one
/// `threadProjectId`/`threadSessionId`.
fn param_threads(params: &Map<String, Value>) -> Vec<WorkThread> {
    let mut threads: Vec<WorkThread> = params
        .get("threads")
        .and_then(|value| serde_json::from_value::<Vec<WorkThread>>(value.clone()).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|thread| !thread.session_id.is_empty())
        .collect();
    if let (Some(project_id), Some(session_id)) = (
        param_text(params, "threadProjectId"),
        param_text(params, "threadSessionId"),
    ) {
        threads.push(WorkThread {
            server_id: param_text(params, "threadServerId").unwrap_or_default(),
            project_id,
            session_id,
        });
    }
    threads
}

fn attach_threads(item: &mut WorkItem, threads: Vec<WorkThread>, at: &str) {
    for thread in threads {
        if item.has_thread(&thread.project_id, &thread.session_id) {
            continue;
        }
        let words = format!("Thread {} attached", thread.session_id);
        item.threads.push(thread);
        item.record("thread", words, at);
    }
}

/// The highest question tag the coordinator's items use, so a new ask takes the next one.
fn highest_ask_tag(items: &[WorkItem]) -> u64 {
    items
        .iter()
        .flat_map(|item| item.asks.iter())
        .filter_map(|ask| ask.tag.strip_prefix('Q')?.parse::<u64>().ok())
        .max()
        .unwrap_or(0)
}

/// A dropped item's open asks end with it. A finished item keeps them: a question or a task the
/// user still has stays under Needs you until they answer it or mark it done, or the coordinator
/// withdraws it (`item ask --withdraw`).
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User, through the coordinator, of "item done" withdrawing a "Remove the test app from Paired
/// devices" task: item done must not silently withdraw an open ask that is a task for the user;
/// it stays under Needs you until he marks it done. Then the same for a question: "Post the
/// thank-you note on PR #537?" showed as Withdrawn after its item was done, and "a question that
/// still waits for the user must outlive its item just like a task does". Only dropping the work
/// withdraws its asks.
pub(super) fn withdraw_open_asks(item: &mut WorkItem, at: &str) {
    for ask in item.asks.iter_mut().filter(|ask| ask.is_open()) {
        ask.settled_at = Some(at.to_string());
        ask.withdrawn = true;
    }
}

/// Whether the item was already marked done and only post-done asks/answers followed (never
/// reopened by `now`, `wait`, `status` or `restore`).
fn finished_before_asks(item: &WorkItem) -> bool {
    // Finished by the coordinator (`done`) or by the user's Done on its card.
    let Some(done_index) = item.history.iter().rposition(|event| {
        event.kind == "done" || (event.kind == "answer" && event.text == "Done")
    }) else {
        return false;
    };
    item.history[done_index + 1..]
        .iter()
        .all(|event| matches!(event.kind.as_str(), "ask" | "answer" | "settle" | "reply"))
}

/// After an ask settles: an item that was only waiting on the user (Needs you by the
/// coordinator's word) is finished once nothing is asked any more, as an answered board card was.
pub(super) fn finish_if_only_asking(item: &mut WorkItem, at: &str) {
    if item.status == "needs"
        && (item.threads.is_empty() || finished_before_asks(item))
        && !item.asks.is_empty()
        && item.asks.iter().all(|ask| !ask.is_open())
    {
        item.status = "finished".to_string();
        item.finished_at = Some(at.to_string());
        item.record("done", "Nothing more is asked", at);
    }
}

/// Whether the user said Done on the item (it had no open question) and the coordinator has not
/// changed it since: its latest change is that answer.
fn said_done(item: &WorkItem) -> bool {
    item.history.last().is_some_and(|event| {
        event.kind == "answer" && event.text == "Done" && event.at == item.updated_at
    })
}

/// A coordinator's idle floor (turns.rs). An ordinary session's items have none: its turns are
/// not followed, so its In progress items stay In progress, as its Work panel shows them
/// (session_work.rs builds them without one).
fn coordinator_idle_floor(
    db: &Connection,
    key: &SessionKey,
    now: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    super::records::read_coordinator(db, &key.0, &key.1)
        .ok()
        .flatten()
        .map(|_| super::turns::idle_floor_for(db, key, now))
}

/// What a request for an item answers: the item as clients and the CLI read it.
fn answer(item: &WorkItem, threads: &[Value], db: &Connection, key: &SessionKey) -> Value {
    let items = list_work_items(db, key).unwrap_or_default();
    let now_utc = Utc::now();
    let floor = coordinator_idle_floor(db, key, now_utc);
    let context = WorkContext::new(threads, &items)
        .with_now(now_utc)
        .with_idle_floor(floor)
        .with_coordinator(Some(key));
    let mut out = item_value(item, &context, PANEL_HISTORY);
    let meta = super::active_pipeline::read_item_outcome(db, key, item.number);
    super::active_pipeline::enrich_item_json(
        &mut out,
        item,
        Some(&meta),
        now_utc.timestamp_millis(),
    );
    out
}

/// `op: delivered`: records that `kind` (release, ota or rebuild) happened now for the
/// coordinator's project, named `name` ("v11.7.1"), and answers with this coordinator's items it
/// delivered (`item delivered`, run by the release flow).
fn delivered_request(
    db: &Connection,
    key: &SessionKey,
    threads: &[Value],
    params: &Map<String, Value>,
    now: &str,
) -> Result<(Value, bool), DomainStateError> {
    let word = param_text(params, "event").unwrap_or_default();
    let kind = wait_event(&word).ok_or_else(|| {
        bad(format!(
            "Name the event: release, ota, rebuild, cloud or pr (not \"{word}\")."
        ))
    })?;
    let name = param_text(params, "name").unwrap_or_default();
    record_delivery(db, &key.0, kind, &name, now)?;
    let items = list_work_items(db, key)?;
    let floor = super::turns::idle_floor_for(db, key, Utc::now());
    let work = work_value(threads, &items, false, Utc::now(), Some(floor), Some(key));
    let delivered: Vec<Value> = work["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| text(item, "delivered").contains(&format!("{kind}:")))
        .map(|item| json!({ "ref": item["ref"], "title": item["title"], "now": item["now"] }))
        .collect();
    let rebuilt: Vec<Value> = if kind == "rebuild" {
        work["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| text(item, "rebuiltAt") == now)
            .map(|item| json!({ "ref": item["ref"], "title": item["title"], "now": item["now"] }))
            .collect()
    } else {
        Vec::new()
    };
    let mut response = json!({
        "event": kind,
        "name": name,
        "at": now,
        "items": delivered,
        "notice": idle_notice(&work),
    });
    if !rebuilt.is_empty() {
        response["rebuilt"] = json!(rebuilt);
    }
    Ok((response, true))
}

/// `/api/coordinatorWork`. `op` is `list` (default; `all` for finished and dropped too), `delivered`
/// (an event happened: `event`, `name`), `add`,
/// `now`, `step`, `ask`, `wait`, `done`, `drop`, `restore`, `edit` (title, link, release, untested,
/// status, reason, threads), `answer` (an ask's one-click answer, recorded once), `settle` (an ask
/// done or withdrawn) or `tag` (the user's tag). `ask_floor` is the highest question tag the
/// coordinator's chat used, so a new ask's tag follows it, and `chat_tags` the tags its chat asked
/// (uppercased) with whether each is settled: an ask's own `--tag` may name one still open there,
/// never a settled one. Returns the answer and whether the work changed.
pub fn handle_work_request(
    db: &Connection,
    key: &SessionKey,
    threads: &[Value],
    params: &Map<String, Value>,
    ask_floor: u64,
    chat_tags: &std::collections::HashMap<String, bool>,
) -> Result<(Value, bool), DomainStateError> {
    let op = param_text(params, "op").unwrap_or_else(|| "list".to_string());
    let now = now_iso();
    load_deliveries(db);
    if op == "delivered" {
        return delivered_request(db, key, threads, params, &now);
    }
    // CDXC:Coordinators 2026-12-08 DECISION: User: "i dont like the idea of 'finished since u last looked'. we already share this info in the done area in inbox this is useless pls lets take this feature out". The reminder, `item page --unseen`, `item mark-seen` and the Work panel's "N finished since you looked" bar are gone; this op still answers so older desktops' Mark seen button and older CLIs keep working, and `userSeenAt` (migration 0097) stays in the database unused.
    if op == "markSeen" {
        let wanted: Vec<i64> = param_list(params, "items")
            .iter()
            .filter_map(|raw| item_number_of(raw))
            .collect();
        let items = list_work_items(db, key)?;
        let mut marked = 0usize;
        for mut item in items {
            if item.dropped_at.is_some()
                || item.finished_at.is_none()
                || item.user_seen_at.is_some()
                || item.for_thread
            {
                continue;
            }
            if !wanted.is_empty() && !wanted.contains(&item.number) {
                continue;
            }
            item.user_seen_at = Some(now.clone());
            write_work_item(db, key, &item)?;
            marked += 1;
        }
        return Ok((json!({ "markedCount": marked, "seenAt": now }), marked > 0));
    }
    if op == "requests" {
        let all = params.get("all").and_then(Value::as_bool) == Some(true);
        let items = list_work_items(db, key)?;
        let linked = super::work_requests::request_links_map(&items);
        let rows: Vec<Value> = if all {
            super::work_requests::list_user_requests(db, key)?
        } else {
            super::work_requests::unlinked_user_requests(db, key, &items)
        }
        .into_iter()
        .map(|req| {
            let rref = req.reference();
            let mut out = json!({
                "ref": rref,
                "number": req.number,
                "text": req.text,
                "createdAt": req.created_at,
                "linkedTo": linked.get(&rref).cloned().unwrap_or_default(),
            });
            if let Some(at) = req.skipped_at {
                out["skippedAt"] = json!(at);
                out["skippedReason"] = json!(req.skipped_reason);
            }
            out
        })
        .collect();
        return Ok((json!({ "requests": rows, "all": all }), false));
    }
    if op == "skip" {
        let raw = param_text(params, "request")
            .or_else(|| param_text(params, "item"))
            .ok_or_else(|| bad("Name the request to skip (R<n>)."))?;
        let number = super::work_requests::request_number_of(&raw)
            .ok_or_else(|| bad(format!("{raw} is not a request reference (use R<n>).")))?;
        let reason = param_text(params, "reason")
            .or_else(|| param_text(params, "text"))
            .unwrap_or_default();
        let skipped = super::work_requests::skip_user_request(db, key, number, &reason, &now)?;
        return Ok((
            json!({
                "ref": skipped.reference(),
                "text": skipped.text,
                "skippedReason": skipped.skipped_reason,
                "skippedAt": skipped.skipped_at,
            }),
            true,
        ));
    }
    if op == "transfer" {
        let from_project = param_text(params, "fromProjectId")
            .ok_or_else(|| bad("Transfer requires fromProjectId and fromSessionId."))?;
        let from_session = param_text(params, "fromSessionId")
            .ok_or_else(|| bad("Transfer requires fromProjectId and fromSessionId."))?;
        let all_open = params.get("allOpen").and_then(Value::as_bool) == Some(true);
        let refs = param_list(params, "items");
        let source_key = (from_project, from_session);
        let result =
            super::work_requests::transfer_items(db, &source_key, key, &refs, all_open, &now)?;
        let changed = result["transferred"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty());
        return Ok((result, changed));
    }
    if op == "ready" {
        let items = list_work_items(db, key)?;
        let now_utc = Utc::now();
        let floor = coordinator_idle_floor(db, key, now_utc);
        let mut work = work_value(threads, &items, false, now_utc, floor, Some(key));
        enrich_work_with_outcomes(db, key, &mut work, &items, now_utc.timestamp_millis());
        let ready = ready_items(&work);
        return Ok((
            json!({
                "items": ready,
                "count": ready.len(),
                "counts": work["counts"],
            }),
            false,
        ));
    }
    if op == "search" {
        let query = param_text(params, "search")
            .or_else(|| param_text(params, "query"))
            .unwrap_or_default();
        let items = list_work_items(db, key)?;
        let now_utc = Utc::now();
        let floor = coordinator_idle_floor(db, key, now_utc);
        let work = work_value(threads, &items, true, now_utc, floor, Some(key));
        let live_rows = work["items"].as_array().cloned().unwrap_or_default();
        return Ok((
            super::work_requests::search_items_and_archive(db, key, &live_rows, &query),
            false,
        ));
    }
    if op == "list" {
        let items = list_work_items(db, key)?;
        if let Some(query) = param_text(params, "search") {
            let now_utc = Utc::now();
            let floor = coordinator_idle_floor(db, key, now_utc);
            let work = work_value(threads, &items, true, now_utc, floor, Some(key));
            let live_rows = work["items"].as_array().cloned().unwrap_or_default();
            return Ok((
                super::work_requests::search_items_and_archive(db, key, &live_rows, &query),
                false,
            ));
        }
        let all = params.get("all").and_then(Value::as_bool) == Some(true);
        let now = Utc::now();
        let floor = coordinator_idle_floor(db, key, now);
        let mut work = work_value(threads, &items, all, now, floor, Some(key));
        enrich_work_with_outcomes(db, key, &mut work, &items, now.timestamp_millis());
        let next_tag = next_free_question_tag(db, key, &items);
        work["nextFreeTag"] = json!(format!("Q{next_tag}"));
        // The notice is worded for a coordinator; an ordinary session's agent is not told it.
        if floor.is_some() {
            if let Some(notice) = idle_notice(&work) {
                work["idleNotice"] = json!(notice);
            }
        }
        return Ok((work, false));
    }
    if op == "add" {
        let title = param_text(params, "title").ok_or_else(|| bad("An item needs a title."))?;
        let mut title_warning = super::work_requests::check_title_smell(&title)?;
        let existing_items = list_work_items(db, key)?;
        let incoming_threads = param_threads(params);
        let explicit_status = param_text(params, "status").is_some();
        let mut linked_requests: Vec<super::work_requests::WorkRequestLink> = Vec::new();
        for from_ref in param_list(params, "from") {
            let req =
                super::work_requests::resolve_request_ref(db, key, &existing_items, &from_ref)?;
            let rref = req.reference();
            if !linked_requests
                .iter()
                .any(|existing| existing.id.eq_ignore_ascii_case(&rref))
            {
                linked_requests.push(super::work_requests::WorkRequestLink {
                    id: rref,
                    text: req.text,
                    at: req.created_at,
                    done: false,
                    done_at: None,
                });
            }
        }
        let query_text = format!(
            "{title} {}",
            linked_requests
                .iter()
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        );
        let earlier =
            super::work_requests::find_earlier_matches(db, key, &existing_items, None, &query_text);
        let asked_before = earlier
            .first()
            .map(|m| {
                let d = m["date"].as_str().unwrap_or_default();
                let r = m["ref"].as_str().unwrap_or_default();
                if r.is_empty() {
                    d.to_string()
                } else {
                    format!("{d} ({r})")
                }
            })
            .unwrap_or_default();
        let parent_number = match param_text(params, "parent") {
            Some(raw) => Some(validate_parent_ref(&existing_items, None, &raw)?),
            None => None,
        };
        let mut item = WorkItem {
            number: 0,
            title,
            // CDXC:Coordinators 2026-12-06 WHY (work-items review Card 7):
            // Adding an item with `--thread` used to store `status = "later"`, so the moment its
            // thread finished or slept the item vanished back into Later instead of surfacing as
            // Not being worked on (`idle`). Start it `moving` unless the caller explicitly asked
            // for `--later` or `--status`.
            status: if !incoming_threads.is_empty() && !explicit_status {
                "moving".to_string()
            } else {
                "later".to_string()
            },
            requests: linked_requests,
            asked_before,
            parent_number,
            created_at: now.clone(),
            updated_at: now.clone(),
            ..WorkItem::default()
        };
        item.record("add", item.title.clone(), &now);
        if let Some(line) = param_text(params, "now") {
            if let Some(refusal) = super::user_handoff::now_refusal("W<n>", &line, true) {
                return Err(bad(refusal));
            }
            item.now = line;
            item.status = "moving".to_string();
        }
        apply_edit(&mut item, params, &now, None)?;
        if params.get("reminder").and_then(Value::as_bool) == Some(true) {
            item.status = "later".to_string();
            item.reason = "reminder".to_string();
        }
        attach_threads(&mut item, incoming_threads, &now);
        let matching_later: Vec<Value> = if item.status != "later" || !item.threads.is_empty() {
            super::later_hygiene::find_matching_open_later(
                &existing_items,
                &item.title,
                &super::work_requests::normalized_links(&item),
            )
            .into_iter()
            .map(|m| {
                json!({
                    "ref": m.reference(),
                    "title": m.title,
                    "reason": m.reason,
                })
            })
            .collect()
        } else {
            Vec::new()
        };
        let earliest_req = item
            .requests
            .iter()
            .filter_map(|r| (!r.at.trim().is_empty()).then_some(r.at.as_str()))
            .min()
            .unwrap_or(item.created_at.as_str())
            .to_string();
        let incoming_target = param_text(params, "target");
        let incoming_done_when = param_text(params, "doneWhen");
        super::playbook::in_write_transaction(db, |db| {
            insert_new_work_item_in_tx(db, key, &mut item)?;
            super::active_pipeline::upsert_item_outcome(
                db,
                key,
                item.number,
                Some(&earliest_req),
                incoming_target.as_deref(),
                incoming_done_when.as_deref(),
            );
            super::active_pipeline::record_item_milestone(
                db,
                key,
                item.number,
                "requested",
                &item.title,
            );
            Ok(())
        })?;
        after_work_item_written(db, key, &item);
        prune(db, key)?;
        let mut out = answer(&item, threads, db, key);
        if !earlier.is_empty() {
            out["earlierMatches"] = json!(earlier);
        }
        if !matching_later.is_empty() {
            out["matchingLater"] = json!(matching_later);
            let refs: Vec<String> = matching_later
                .iter()
                .filter_map(|m| {
                    Some(format!(
                        "{} ({})",
                        m.get("ref")?.as_str()?,
                        m.get("title")?.as_str()?
                    ))
                })
                .collect();
            let later_note = format!(
                "Matching open Later item(s) exist: {}. Reuse or close them if this covers the same work.",
                refs.join("; ")
            );
            title_warning = Some(match title_warning {
                Some(existing_warn) => format!("{existing_warn} {later_note}"),
                None => later_note,
            });
        }
        if let Some(warning) = title_warning {
            out["warning"] = json!(warning);
        }
        return Ok((out, true));
    }
    let reference = param_text(params, "item").ok_or_else(|| bad("Name the item (W7)."))?;
    let number = item_number_of(&reference)
        .ok_or_else(|| bad(format!("{reference} is not an item: name one as W7.")))?;
    // Allow restoring an archived finished item (Card 1). Fast-path WAL check avoids taking
    // BEGIN IMMEDIATE on steady-state restores of missing/non-archived items.
    if op == "restore"
        && read_item(db, key, number)?.is_none()
        && super::work_requests::read_archived_item(db, key, number)?.is_some()
    {
        let restored = super::playbook::in_write_transaction(db, |db| {
            if read_item(db, key, number)?.is_some() {
                return Ok(None);
            }
            let Some(archived) = super::work_requests::read_archived_item(db, key, number)? else {
                return Ok(None);
            };
            let mut restored = WorkItem {
                number: archived.number,
                title: archived.title,
                status: "later".to_string(),
                now: archived.summary,
                asked_before: format!(
                    "done {}",
                    super::work_requests::short_day_label(&archived.finished_at)
                ),
                created_at: archived.created_at,
                updated_at: now.clone(),
                ..WorkItem::default()
            };
            restored.record(
                "restore",
                format!(
                    "Reopened from archive (was finished {})",
                    super::work_requests::short_day_label(&archived.finished_at)
                ),
                &now,
            );
            if !try_insert_work_item_row(db, key, &restored)? {
                return Ok(None);
            }
            super::work_requests::delete_archived_item(db, key, number)?;
            Ok(Some(restored))
        })?;
        if let Some(restored) = restored {
            after_work_item_written(db, key, &restored);
            return Ok((answer(&restored, threads, db, key), true));
        }
    }
    let mut item = read_item(db, key, number)?
        .ok_or_else(|| bad(format!("This session has no item W{number}.")))?;
    let name = item.reference();
    if item.dropped_at.is_some() && !matches!(op.as_str(), "restore" | "tag") {
        return Err(bad(format!(
            "{name} was dropped. ghostex work item restore {name} brings it back."
        )));
    }
    match op.as_str() {
        "now" => {
            let line = param_text(params, "text").ok_or_else(|| bad("Say where it stands."))?;
            if let Some(refusal) = super::user_handoff::now_refusal(&name, &line, false) {
                return Err(bad(refusal));
            }
            item.now = line.clone();
            item.status = "moving".to_string();
            item.finished_at = None;
            item.landed.clear();
            item.user_seen_at = None;
            // Drop one-off waits; keep any repeating-chore template so `item done` still re-arms it.
            item.waits.retain(|wait| !wait.every.is_empty());
            attach_threads(&mut item, param_threads(params), &now);
            item.record("now", line, &now);
        }
        "link" => {
            let from_refs = param_list(params, "from");
            if from_refs.is_empty() {
                return Err(bad(format!(
                    "Name the request to link: `ghostex coordinator item link {name} --from R<n>` (or `--from last`)."
                )));
            }
            let existing_items = list_work_items(db, key)?;
            let mut added_ids = Vec::new();
            for raw in from_refs {
                let req = super::work_requests::resolve_request_ref(
                    db,
                    key,
                    &existing_items,
                    &raw,
                )?;
                let rref = req.reference();
                if !item
                    .requests
                    .iter()
                    .any(|existing| existing.id.eq_ignore_ascii_case(&rref))
                {
                    item.requests.push(super::work_requests::WorkRequestLink {
                        id: rref.clone(),
                        text: req.text,
                        at: req.created_at,
                        done: false,
                        done_at: None,
                    });
                    added_ids.push(rref);
                }
            }
            if !added_ids.is_empty() {
                item.record("edit", format!("Linked {}", added_ids.join(", ")), &now);
            } else {
                item.updated_at = now.clone();
            }
        }
        "step" => {
            if let Some(req_ref) = param_text(params, "request") {
                let target_num = super::work_requests::request_number_of(&req_ref).ok_or_else(|| {
                    bad(format!("{req_ref} is not a request reference (use R<n>)."))
                })?;
                let target_id = format!("R{target_num}");
                let undone = params.get("undone").and_then(Value::as_bool) == Some(true);
                let done = if undone {
                    false
                } else {
                    params.get("done").and_then(Value::as_bool).unwrap_or(true)
                };
                let req = item
                    .requests
                    .iter_mut()
                    .find(|row| row.id.eq_ignore_ascii_case(&target_id))
                    .ok_or_else(|| {
                        bad(format!("{name} has no linked request {target_id}."))
                    })?;
                req.done = done;
                req.done_at = done.then(|| now.clone());
                let label = format!(
                    "{}: {target_id} {}",
                    if done { "Done" } else { "Reopened" },
                    short_work_title(&req.text, 60)
                );
                item.record("step", label, &now);
            } else {
                let words = param_text(params, "text").ok_or_else(|| bad("Name the step."))?;
                let done = params.get("done").and_then(Value::as_bool) == Some(true);
                let chore = params.get("chore").and_then(Value::as_bool) == Some(true);
                match item
                    .steps
                    .iter_mut()
                    .find(|step| step.text.eq_ignore_ascii_case(&words))
                {
                    Some(step) => {
                        step.done = done;
                        step.at = now.clone();
                    }
                    None => item.steps.push(WorkStep {
                        text: words.clone(),
                        done,
                        at: now.clone(),
                        chore,
                    }),
                }
                // A chore is kept, never shown (Q2094 "hidden"): no history line for the cards.
                if chore {
                    item.updated_at = now.clone();
                } else {
                    item.record("step", if done { format!("Done: {words}") } else { words }, &now);
                }
            }
        }
        "ask" => {
            let words = param_text(params, "text").ok_or_else(|| bad("Say what you ask."))?;
            let detail = param_text(params, "detail").unwrap_or_default();
            let answers_raw = param_text(params, "answers").unwrap_or_default();
            let items = list_work_items(db, key)?;
            let steps = param_text(params, "steps").unwrap_or_default();
            let command = param_text(params, "command").unwrap_or_default();
            let descriptions = param_list(params, "answerDetails");
            let answers = split_answers(&answers_raw);
            // CDXC:Coordinators 2026-12-10 FIX:
            // W182 (G5dug) asked "Narrow window: what gives way so the browser panel fits?" via
            // `ghostex coordinator item ask` with "Options: (A, recommended)... (B)... (C)... (D)..."
            // in --detail and no --answer flags, so the user's Inbox card showed only Done / Reply
            // with no choices or dropdown ("i got this inbox question but issue is it didn't give
            // me the choices as a dropdown there ... so it can fix this later pls").
            // `handle_thread_work_request` sets `fromThread` so answers route back to the worker,
            // and checking `fromThread.is_none()` here previously bypassed every ask guard for
            // direct worker `item ask` calls. Only `session_needs_you/thread.rs` (which already
            // ran `NewItem::checked()`) sets `fromNeedsYou: true`; direct worker `item ask` calls
            // now run the full ask guard suite, including `decision_title_refusal`.
            let from_needs_you = params.get("fromNeedsYou").and_then(Value::as_bool) == Some(true);
            if !from_needs_you {
                // The same question still open on this item is not asked twice (issue #971, the
                // why is at `open_ask_repeat`): the open one's tag comes back, nothing changes.
                match super::ask_guard::open_ask_repeat(&item.asks, &words, &answers_raw) {
                    Some(super::ask_guard::OpenAskRepeat::Same(tag)) => {
                        let mut out = answer(&item, threads, db, key);
                        out["alreadyOpen"] = json!(tag);
                        return Ok((out, false));
                    }
                    Some(super::ask_guard::OpenAskRepeat::OtherAnswers(tag)) => {
                        return Err(bad(format!(
                            "{name} already asks this ({tag}, still open) with other answers. To change its answers, withdraw it first (`ghostex coordinator item ask {name} --withdraw {tag}`), then ask again."
                        )));
                    }
                    None => {}
                }
                if let Some(refusal) = super::ask_guard::ask_refusal(&words, &detail, &items) {
                    return Err(bad(refusal));
                }
                // A to-do that asks the user to paste, post or run something must hold it in its
                // Details (Q4860 "Refuse"; the why is at `paste_refusal`).
                // At most 4 short answer labels; longer choices go on a Live page (the why is at
                // `answers_refusal`).
                if let Some(refusal) = super::ask_guard::answers_refusal(&answers) {
                    return Err(bad(refusal));
                }
                // A question or decision title (ending with "?" or opening with Decide/Choose/Pick/
                // Should/Which/What should/How should) must carry real `--answer` choices unless
                // `--free-text` is passed or `--tag` links an already-open chat question.
                let free_text = params.get("freeText").and_then(Value::as_bool) == Some(true);
                let links_chat_question = param_text(params, "tag")
                    .and_then(|tag| question_tag(&tag))
                    .is_some_and(|tag| chat_tags.get(&tag) == Some(&false));
                if !links_chat_question {
                    if let Some(refusal) =
                        super::ask_guard::decision_title_refusal(&words, &answers, free_text)
                    {
                        return Err(bad(refusal));
                    }
                }
                // Choices written only in the description go on the card as answers (the why is
                // at `choices_refusal`); `--free-text` keeps a question answered in words.
                if let Some(refusal) =
                    super::ask_guard::choices_refusal(&detail, &answers, free_text)
                {
                    return Err(bad(refusal));
                }
                if let Some(refusal) = super::card_words::card_words_refusal(
                    &words,
                    &detail,
                    links_chat_question
                        || free_text
                        || super::card_words::has_choices(&answers),
                ) {
                    return Err(bad(refusal));
                }
                if let Some(refusal) = super::ask_guard::live_page_pointer_refusal(
                    answers.iter().chain(&descriptions).map(String::as_str).chain([steps.as_str(), command.as_str()])
                ) {
                    return Err(bad(refusal));
                }
                if let Some(refusal) = crate::session_needs_you::command_refusal(&command) {
                    return Err(bad(refusal));
                }
                if let Some(refusal) =
                    crate::session_needs_you::paste_refusal(&words, &detail, &command, &answers)
                {
                    return Err(bad(refusal));
                }
            }
            let explicit_tag = match param_text(params, "tag") {
                Some(raw_tag) => Some(
                    question_tag(&raw_tag)
                        .ok_or_else(|| bad(format!("{raw_tag} is not a question tag: use Q12.")))?,
                ),
                None => None,
            };
            // `--answer-detail "<label>=<text>"`: one short description per answer (the why is at
            // session_needs_you/answer_details.rs).
            let answer_details = crate::session_needs_you::checked_answer_details(
                &descriptions, &answers,
            )
            .map_err(bad)?;
            let multiple = params.get("multiple").and_then(Value::as_bool) == Some(true);
            if multiple && parse_answers(&answers_raw).len() < 2 {
                return Err(bad(
                    "--multiple needs at least two answers: give them with --answers \"A,B,C\".",
                ));
            }
            let holds = params.get("holds").and_then(Value::as_bool) == Some(true);
            // Set only by gxserver itself (session_needs_you/thread.rs), never by the CLI's
            // own params: `fromThread` is the thread whose to-do this ask is.
            let from_thread = params
                .get("fromThread")
                .and_then(|thread| serde_json::from_value(thread.clone()).ok());
            let screen_target = params
                .get("screenTarget")
                .and_then(|value| serde_json::from_value(value.clone()).ok());

            // Allocate Q<n> and persist the ask inside one write transaction under the canonical
            // lock order (`session_needs_you::write_lock() -> BEGIN IMMEDIATE`) so concurrent
            // `item ask`, `next-tag`, `needs-you add`, and Live page publishes never share a tag
            // or overwrite each other's asks on the same item.
            debug_assert!(
                db.is_autocommit(),
                "item ask must acquire session_needs_you::write_lock() before BEGIN IMMEDIATE"
            );
            let ny_lock = crate::session_needs_you::write_lock();
            let (updated_item, already_open) = super::playbook::in_write_transaction(db, |db| {
                let mut current = read_item(db, key, number)?
                    .ok_or_else(|| bad(format!("This session has no item W{number}.")))?;
                if current.dropped_at.is_some() {
                    return Err(bad(format!(
                        "{name} was dropped. ghostex work item restore {name} brings it back."
                    )));
                }
                if !from_needs_you {
                    match super::ask_guard::open_ask_repeat(&current.asks, &words, &answers_raw) {
                        Some(super::ask_guard::OpenAskRepeat::Same(tag)) => {
                            let tag = tag.to_string();
                            return Ok((current, Some(tag)));
                        }
                        Some(super::ask_guard::OpenAskRepeat::OtherAnswers(tag)) => {
                            return Err(bad(format!(
                                "{name} already asks this ({tag}, still open) with other answers. To change its answers, withdraw it first (`ghostex coordinator item ask {name} --withdraw {tag}`), then ask again."
                            )));
                        }
                        None => {}
                    }
                }
                let tx_items = list_work_items(db, key)?;
                let tx_floor = highest_ask_tag(&tx_items)
                    .max(ask_floor)
                    .max(crate::session_needs_you::highest_tag(db, key));
                let tag = match &explicit_tag {
                    Some(tag) => {
                        // CDXC:Coordinators 2026-11-12 WHY:
                        // Issue #579: an ask reusing a tag the chat had already settled was settled at once by that tag's old answer ("has no open ask"), so the user never saw it. `--tag` still puts a question the chat asked and is waiting on onto the board; a settled tag, or one another item or a to-do already took, is refused with the next free one.
                        let used_on_item = tx_items.iter().any(|other| {
                            other.asks.iter().any(|ask| {
                                ask.tag.eq_ignore_ascii_case(tag)
                                    && !(other.number == current.number && ask.is_open())
                            })
                        });
                        let used_by_todo = crate::session_needs_you::todo_tags(db, key)
                            .iter()
                            .any(|taken| taken.eq_ignore_ascii_case(tag));
                        if used_on_item || used_by_todo || chat_tags.get(tag) == Some(&true) {
                            let next = tx_floor + 1;
                            return Err(bad(format!(
                                "{tag} is already taken by another question in this conversation (asked and settled, or on another item or to-do), and a tag means one question. Leave out --tag to take the next free one (Q{next})."
                            )));
                        }
                        if current
                            .asks
                            .iter()
                            .any(|ask| ask.is_open() && ask.tag == *tag)
                        {
                            return Err(bad(format!("{name} already asks {tag}.")));
                        }
                        if let Some(num) = tag.strip_prefix('Q').and_then(|d| d.parse::<u64>().ok())
                        {
                            crate::session_needs_you::hold_tags_locked(db, key, num, &ny_lock)?;
                        }
                        tag.clone()
                    }
                    None => {
                        let num =
                            crate::session_needs_you::reserve_tag_in_tx(db, key, tx_floor, &ny_lock)?;
                        format!("Q{num}")
                    }
                };
                // A tag the chat asked and still waits on is that question put on the board: its answer
                // there settles the ask. Any other ask is its own card's question.
                let chat_question = chat_tags.get(&tag) == Some(&false);
                current.asks.push(WorkAsk {
                    tag: tag.clone(),
                    text: words.clone(),
                    detail: detail.clone(),
                    answers: answers_raw.clone(),
                    multiple,
                    holds,
                    steps: steps.clone(),
                    asked_at: now.clone(),
                    command: command.clone(),
                    from_thread: from_thread.clone(),
                    chat_question: Some(chat_question),
                    answer_details: answer_details.clone(),
                    screen_target: screen_target.clone(),
                    ..WorkAsk::default()
                });
                // CDXC:Coordinators 2026-11-25 WHY:
                // A finished item that asks the user something goes back to Needs you, so the ask
                // shows in Needs you, the Inbox, the counts and `item list` like any other. Kept
                // finished (2026-11-22), W1026's new ask Q4864 stayed out of Needs you and the Inbox
                // until the coordinator moved it by hand. Once nothing is asked any more it finishes
                // again by itself (`finish_if_only_asking`, `finished_before_asks`).
                current.finished_at = None;
                if current.status == "finished" {
                    current.status = "needs".to_string();
                }
                current.record("ask", format!("{tag}: {words}"), &now);
                write_work_item_row(db, key, &current)?;
                Ok((current, None))
            })?;
            drop(ny_lock);
            if let Some(existing_tag) = already_open {
                let mut out = answer(&updated_item, threads, db, key);
                out["alreadyOpen"] = json!(existing_tag);
                return Ok((out, false));
            }
            after_work_item_written(db, key, &updated_item);
            prune(db, key)?;
            return Ok((answer(&updated_item, threads, db, key), true));
        }
        "wait" => {
            let on = param_list(params, "on");
            let mut until = param_text(params, "until").unwrap_or_default();
            let every_raw = param_text(params, "every").unwrap_or_default();
            let (repeat_days, every) = if every_raw.is_empty() {
                (None, String::new())
            } else {
                let (days, norm) = parse_repeat_days(&every_raw).ok_or_else(|| {
                    bad(format!(
                        "Invalid repeat interval \"{every_raw}\". Use e.g. 7d, 1w, 14d, 30d, daily, weekly or monthly."
                    ))
                })?;
                (Some(days), norm)
            };
            if until.is_empty() {
                if let Some(days) = repeat_days {
                    until = (Local::now().date_naive() + chrono::Duration::days(days))
                        .format("%Y-%m-%d")
                        .to_string();
                }
            } else if !is_valid_until(&until) {
                return Err(bad(format!(
                    "Use a real date for --until (got \"{until}\"): YYYY-MM-DD (such as 2026-12-12) or an RFC 3339 timestamp."
                )));
            }
            if on.is_empty() && until.is_empty() {
                return Err(bad(
                    "Say what it waits on: --on W12, --on Q12, --on cloud[:<runId>], --on pr[:<num>], --on release, --on ota, --on rebuild, or a due date (--until YYYY-MM-DD [--every 7d]).",
                ));
            }
            if let Some(refusal) = super::user_handoff::wait_refusal(
                &name,
                &on,
                param_text(params, "text").as_deref(),
            ) {
                return Err(bad(refusal));
            }
            let others = list_work_items(db, key)?;
            let root = crate::paths::get_gxserver_paths(None).root_dir;
            let published_tags =
                crate::session_chat_open_questions::published_page_tags(&root, db, key);
            let mut wait_warnings: Vec<String> = Vec::new();
            let mut parsed_waits: Vec<WorkWait> = Vec::new();
            if on.is_empty() {
                parsed_waits.push(WorkWait {
                    on: "date".to_string(),
                    until: until.clone(),
                    since: now.clone(),
                    every: every.clone(),
                    over: String::new(),
                });
            }
            for wait in &on {
                if let Some(tag) = question_tag(wait) {
                    // CDXC:Coordinators 2026-12-06 DECISION (work-items review Card 2):
                    // Refuse `--on Q<n>` when the question was never sent to the user or is settled.
                    let ask_match = others
                        .iter()
                        .filter(|other| other.dropped_at.is_none())
                        .find_map(|other| {
                            other
                                .asks
                                .iter()
                                .find(|ask| ask.tag.eq_ignore_ascii_case(&tag))
                                .map(|ask| (other.reference(), ask))
                        });
                    if let Some((holder_ref, ask)) = ask_match {
                        if !ask.is_open() {
                            return Err(bad(format!(
                                "{tag} on {holder_ref} is already settled, so {name} cannot wait on it."
                            )));
                        }
                    } else if let Some(&settled) = chat_tags.get(&tag) {
                        if settled {
                            return Err(bad(format!(
                                "{tag} was already answered or settled in this chat, so {name} cannot wait on it."
                            )));
                        }
                    } else if let Some(settled) =
                        crate::session_needs_you::todo_tag_state(db, key, &tag)
                    {
                        if settled {
                            return Err(bad(format!(
                                "{tag} is already done, so {name} cannot wait on it."
                            )));
                        }
                    } else if let Some((answered, _, title)) = published_tags.get(&tag) {
                        if *answered {
                            return Err(bad(format!(
                                "{tag} on page “{title}” was already answered, so {name} cannot wait on it."
                            )));
                        }
                        if !super::v2_rollout::is_coordinator_v2(db, key) {
                            wait_warnings.push(format!(
                                "{tag} is on published page “{title}”, which is not pasted in a chat reply yet. Paste its ```visual block in your reply (Ghostex will also put it in Needs you if missed)."
                            ));
                        }
                    } else {
                        return Err(bad(format!(
                            "{tag} has not been sent to the user (no open ask, to-do, chat form/page, or active Live page has {tag}). Ask it with `ghostex coordinator item ask {name}` or publish the page with `ghostex show` first."
                        )));
                    }
                    parsed_waits.push(WorkWait {
                        on: tag,
                        until: until.clone(),
                        since: now.clone(),
                        every: every.clone(),
                        over: String::new(),
                    });
                } else if is_bare_item_ref(wait) {
                    let target_num = item_number_of(wait)
                        .ok_or_else(|| bad(format!("{wait} is not a valid work item reference.")))?;
                    if target_num == item.number {
                        return Err(bad(format!("{name} cannot wait on itself.")));
                    }
                    let target = others
                        .iter()
                        .find(|other| other.number == target_num)
                        .ok_or_else(|| {
                            bad(format!(
                                "W{target_num} does not exist, so {name} cannot wait on it."
                            ))
                        })?;
                    if target.finished_at.is_some() || target.status == "finished" {
                        return Err(bad(format!(
                            "W{target_num} is already finished, so {name} cannot wait on it."
                        )));
                    }
                    if target.dropped_at.is_some() {
                        return Err(bad(format!(
                            "W{target_num} was dropped, so {name} cannot wait on it."
                        )));
                    }
                    parsed_waits.push(WorkWait {
                        on: format!("W{target_num}"),
                        until: until.clone(),
                        since: now.clone(),
                        every: every.clone(),
                        over: String::new(),
                    });
                } else if let Some((_, _, normalized)) = parse_targeted_external_wait(wait) {
                    parsed_waits.push(WorkWait {
                        on: normalized,
                        until: until.clone(),
                        since: now.clone(),
                        every: every.clone(),
                        over: String::new(),
                    });
                } else if let Some(kind) = wait_event(wait) {
                    parsed_waits.push(WorkWait {
                        on: kind.to_string(),
                        until: until.clone(),
                        since: now.clone(),
                        every: every.clone(),
                        over: String::new(),
                    });
                } else if wait.trim().eq_ignore_ascii_case("date") {
                    if until.is_empty() {
                        return Err(bad(
                            "`--on date` requires `--until YYYY-MM-DD` (or `--every 7d`).",
                        ));
                    }
                    parsed_waits.push(WorkWait {
                        on: "date".to_string(),
                        until: until.clone(),
                        since: now.clone(),
                        every: every.clone(),
                        over: String::new(),
                    });
                } else if is_valid_until(wait) {
                    parsed_waits.push(WorkWait {
                        on: "date".to_string(),
                        until: wait.trim().to_string(),
                        since: now.clone(),
                        every: every.clone(),
                        over: String::new(),
                    });
                } else {
                    // CDXC:Coordinators 2026-12-06 DECISION (work-items review Card 5):
                    // Plain-text waits never clear ("after 12.9.0 ships"). Refuse them with the
                    // matching typed form.
                    return Err(bad(refuse_free_text_wait(&name, wait)));
                }
            }
            item.waits = parsed_waits;
            item.status = "waiting".to_string();
            item.finished_at = None;
            item.landed.clear();
            item.user_seen_at = None;
            if let Some(line) = param_text(params, "text") {
                item.now = line;
            }
            // Named as the user reads them: another item by its title, an ask as "your answer",
            // known events or dates in plain words, never a bare W-ID.
            let words = item
                .waits
                .iter()
                .map(|wait| {
                    if let Some((kind, target_id, _)) = parse_targeted_external_wait(&wait.on) {
                        if kind == "cloud" {
                            format!("cloud run {target_id}")
                        } else {
                            format!("PR #{target_id}")
                        }
                    } else if let Some(kind) = wait_event(&wait.on) {
                        wait_event_words(kind).to_string()
                    } else if question_tag(&wait.on).is_some() {
                        "your answer".to_string()
                    } else if wait.on == "date" && !wait.until.is_empty() {
                        if wait.every.is_empty() {
                            format!("due {}", wait.until)
                        } else {
                            format!("due {} (every {})", wait.until, wait.every)
                        }
                    } else if is_bare_item_ref(&wait.on) {
                        item_number_of(&wait.on)
                            .and_then(|number| others.iter().find(|other| other.number == number))
                            .map(|other| other.title.clone())
                            .unwrap_or_else(|| "another item".to_string())
                    } else {
                        strip_wait_prefix(&wait.on).to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            item.record("wait", format!("Waiting on {words}"), &now);
            if !wait_warnings.is_empty() {
                write_work_item(db, key, &item)?;
                prune(db, key)?;
                let mut out = answer(&item, threads, db, key);
                out["warning"] = json!(wait_warnings.join(" "));
                return Ok((out, true));
            }
        }
        "done" => {
            // CDXC:Coordinators 2026-12-06 DECISION (work-items review Card 6):
            // Marking an item done from the coordinator CLI requires a summary line and where it
            // landed (`main`, `app`, `release`, `phone`, `none`), refuses while an attached thread
            // is still active or a linked PR is still open/draft (unless `--force`), and is
            // idempotent on already-finished items. User clicks/drags through `/api/coordinatorBoard`
            // pass internal `byUser: true` (stripped on `/api/coordinatorWork`) so desktop, web and
            // 11.2.1+ phone users are never blocked.
            let by_user = params.get("byUser").and_then(Value::as_bool) == Some(true);
            let by_thread: Option<(String, String)> = params.get("byThread").and_then(|v| {
                Some((
                    v.get("projectId")?.as_str()?.to_string(),
                    v.get("sessionId")?.as_str()?.to_string(),
                ))
            });
            let force = params.get("force").and_then(Value::as_bool) == Some(true);
            let final_done = params.get("final").and_then(Value::as_bool) == Some(true);
            let no_status = params.get("noStatus").and_then(Value::as_bool) == Some(true);
            let incoming_headline = param_text(params, "headline")
                .or_else(|| param_text(params, "title"));
            let incoming_note = param_text(params, "note");
            let explicit_landed = match param_text(params, "landed") {
                Some(raw) => Some(parse_landed(&raw).ok_or_else(|| {
                    bad(format!(
                        "Unknown --landed value \"{raw}\". Use main, app, release, phone, posted, or none."
                    ))
                })?),
                None => None,
            };
            let repeating = if final_done {
                None
            } else {
                item.waits.iter().find_map(|wait| {
                    parse_repeat_days(&wait.every).map(|(days, norm)| (days, norm, wait.clone()))
                })
            };
            let all_items = list_work_items(db, key)?;
            let context = WorkContext::new(threads, &all_items).with_coordinator(Some(key));
            let incoming_line = param_text(params, "text");
            let incoming_link = param_text(params, "link");
            let incoming_release = param_text(params, "release");
            if !by_user
                && !force
                && repeating.is_none()
                && item.finished_at.is_some()
                && !has_thread_activity_after_finish(&item, &context)
                && !(item.landed.is_empty() && explicit_landed.is_some())
            {
                let mut out = answer(&item, threads, db, key);
                out["alreadyDone"] = json!(true);
                return Ok((out, false));
            }
            if !by_user {
                let line = incoming_line.as_deref().ok_or_else(|| {
                    bad(format!(
                        "Say what changed and where it landed: `ghostex coordinator item done {name} \"<what changed>\" --landed main|app|release|phone|posted|none`."
                    ))
                })?;
                if !force {
                    let self_ref = by_thread
                        .as_ref()
                        .map(|(p, s)| (p.as_str(), s.as_str()));
                    let active = active_threads_blocking_done(&item, &context, self_ref);
                    if !active.is_empty() {
                        return Err(bad(format!(
                            "Cannot mark {name} done while its thread is still active: {}. Wait for it to finish, detach it, or pass --force.",
                            active.join("; ")
                        )));
                    }
                    let open_prs = open_prs_blocking_done(&item, incoming_link.as_deref(), &context);
                    if !open_prs.is_empty() {
                        return Err(bad(format!(
                            "Cannot mark {name} done while its pull request is still open: {}. Merge it first, or pass --force.",
                            open_prs.join("; ")
                        )));
                    }
                    // CDXC:Coordinators 2026-12-24 WHY:
                    // GitHub #2130: a result finished with a step left unticked was held out of Inbox > Finished (Q1105 in completion_gate.rs) until that step finished, but the item was already closed, so nothing ever ticked it and the user never saw the report. The agent now ticks its steps first, the way it already does for linked requests.
                    let open_steps = super::open_step_names(&item);
                    if repeating.is_none()
                        && !open_steps.is_empty()
                        && super::is_coordinator_v2(db, key)
                    {
                        let named: Vec<String> = open_steps
                            .iter()
                            .map(|step| format!("\"{step}\""))
                            .collect();
                        return Err(bad(format!(
                            "Cannot mark {name} done while it has open steps: {}. Tick each one that is finished or no longer needed with `item step {name} \"<step>\" --done`, then run item done again.",
                            named.join("; ")
                        )));
                    }
                    if repeating.is_none() {
                        // Coordinators v2: auto-tick a single linked user request (or any request
                        // when a worker completes its own ticket) so agents stop spending hundreds
                        // of bookkeeping `item step --request --done` calls.
                        if by_thread.is_some() || item.requests.len() == 1 {
                            for req in &mut item.requests {
                                if !req.done {
                                    req.done = true;
                                    req.done_at = Some(now.clone());
                                }
                            }
                        }
                        let unticked: Vec<String> = item
                            .requests
                            .iter()
                            .filter(|req| !req.done)
                            .map(|req| {
                                let preview = short_work_title(&req.text, 52);
                                if req.id.is_empty() {
                                    format!("\"{preview}\"")
                                } else {
                                    format!("{} \"{preview}\"", req.id)
                                }
                            })
                            .collect();
                        if !unticked.is_empty() {
                            let first_id = item
                                .requests
                                .iter()
                                .find(|req| !req.done && !req.id.is_empty())
                                .map(|req| req.id.as_str())
                                .unwrap_or("R<m>");
                            return Err(bad(format!(
                                "Cannot mark {name} done while linked user request(s) are unticked: {}. Tick each with `ghostex coordinator item step {name} --request {first_id} --done`, split into its own item (`item add \"<title>\" --from {first_id}`), or pass --force.",
                                unticked.join("; ")
                            )));
                        }
                    }
                }
                if repeating.is_none() {
                    let effective_release = incoming_release
                        .as_deref()
                        .unwrap_or(item.release.as_str());
                    let landed = explicit_landed
                        .or_else(|| infer_landed(line, effective_release))
                        .ok_or_else(|| {
                            bad(format!(
                                "Say where {name} landed: pass `--landed main|app|release|phone|posted|none`, or include it in the line (\"on main\", \"in your app\", \"in release v12.9\", \"on the phone\", \"no code change\")."
                            ))
                        })?;
                    // CDXC:Coordinators 2026-12-10 DECISION (Q1086-Q1090):
                    // Enforce plain-English outcome headline and summary on Coordinator v2 `item done`
                    // whenever an Inbox Done status card will be posted (bypassed on `--no-status`,
                    // `--force`, repeating chores, or user board clicks).
                    if !force && !no_status && super::is_coordinator_v2(db, key) {
                        let effective_headline = incoming_headline
                            .as_deref()
                            .unwrap_or(item.title.as_str());
                        if let Some(reason) =
                            super::done_guard::check_done_card(effective_headline, line, &all_items)
                        {
                            return Err(bad(reason));
                        }
                        if let Some(reason) = super::done_guard::check_untried_is_told(
                            line,
                            incoming_note.as_deref().unwrap_or_default(),
                        ) {
                            return Err(bad(reason));
                        }
                    }
                    item.landed = landed.to_string();
                } else {
                    item.landed.clear();
                }
            } else if let Some(landed) = explicit_landed {
                item.landed = landed.to_string();
            }
            if let Some(line) = incoming_line {
                item.now = line;
            }
            if let Some(link) = incoming_link {
                let mut links = super::work_requests::normalized_links(&item);
                if !links.iter().any(|existing| existing == &link) {
                    links.push(link);
                }
                item.link = links.first().cloned().unwrap_or_default();
                item.links = links;
            }
            for extra in param_list(params, "links") {
                let mut links = super::work_requests::normalized_links(&item);
                if !links.iter().any(|existing| existing == &extra) {
                    links.push(extra);
                }
                item.link = links.first().cloned().unwrap_or_default();
                item.links = links;
            }
            if let Some(release) = incoming_release {
                item.release = release;
            }
            if let Some((days, norm, template)) = repeating {
                let today = Local::now().date_naive();
                let old_due = NaiveDate::parse_from_str(template.until.trim(), "%Y-%m-%d")
                    .or_else(|_| {
                        parse_time(&template.until)
                            .map(|at| at.with_timezone(&Local).date_naive())
                            .ok_or(())
                    })
                    .unwrap_or(today);
                let next_due = (old_due.max(today) + chrono::Duration::days(days))
                    .format("%Y-%m-%d")
                    .to_string();
                let words = item.now.clone();
                item.record("done", words, &now);
                item.status = "waiting".to_string();
                item.finished_at = None;
                item.waits = vec![WorkWait {
                    on: if template.on.is_empty() {
                        "date".to_string()
                    } else {
                        template.on
                    },
                    until: next_due.clone(),
                    since: now.clone(),
                    every: norm.clone(),
                    over: String::new(),
                }];
                item.record(
                    "wait",
                    format!("Next occurrence due {next_due} (every {norm})"),
                    &now,
                );
                write_work_item(db, key, &item)?;
                super::coming_pages::settle_coming_pages_for_threads(db, key, &item.threads);
                prune(db, key)?;
                let mut out = answer(&item, threads, db, key);
                out["rearmedUntil"] = json!(next_due);
                out["every"] = json!(norm);
                return Ok((out, true));
            }
            item.status = "finished".to_string();
            item.finished_at = Some(now.clone());
            item.user_seen_at = None;
            item.waits.clear();
            // Its open asks stay the user's (`withdraw_open_asks`).
            let words = match incoming_note.as_deref().filter(|n| !n.trim().is_empty()) {
                Some(note) if !item.now.is_empty() => format!("{} ({})", item.now, note.trim()),
                Some(note) => note.trim().to_string(),
                None => item.now.clone(),
            };
            item.record("done", words, &now);
            super::coming_pages::settle_coming_pages_for_threads(db, key, &item.threads);
            write_work_item(db, key, &item)?;
            let milestone_kind = if item.landed.eq_ignore_ascii_case("main") {
                "merged"
            } else {
                "verified"
            };
            super::active_pipeline::record_item_milestone(
                db,
                key,
                item.number,
                milestone_kind,
                &item.now,
            );
            // CDXC:Coordinators 2026-12-12 DECISION (Q1102 `smart-match-auto-close`, Q1104
            // `retire-older-releases`):
            // Auto-close matching open threadless Later twins and superseded older `Release <ver>`
            // Later items when real work finishes, so finished items never rot in Later.
            let auto_candidates =
                super::later_hygiene::find_auto_close_candidates_on_done(&all_items, &item);
            let mut auto_closed_rows = Vec::new();
            for cand in auto_candidates {
                if let Ok(Some(mut twin)) = read_item(db, key, cand.number) {
                    if twin.dropped_at.is_some()
                        || twin.finished_at.is_some()
                        || twin.status == "finished"
                    {
                        continue;
                    }
                    twin.status = "finished".to_string();
                    twin.finished_at = Some(now.clone());
                    twin.user_seen_at = Some(now.clone());
                    twin.landed = cand.landed.clone();
                    twin.waits.clear();
                    twin.now = cand.reason.clone();
                    twin.record("auto-close", cand.reason.clone(), &now);
                    if write_work_item(db, key, &twin).is_ok() {
                        auto_closed_rows.push(json!({
                            "ref": twin.reference(),
                            "title": twin.title,
                            "reason": cand.reason,
                        }));
                    }
                }
            }
            prune(db, key)?;
            let mut out = answer(&item, threads, db, key);
            if let Some(headline) = incoming_headline {
                out["doneHeadline"] = json!(headline);
            }
            if let Some(note) = incoming_note {
                out["doneNote"] = json!(note);
            }
            if !auto_closed_rows.is_empty() {
                out["autoClosedLater"] = json!(auto_closed_rows);
            }
            return Ok((out, true));
        }
        "drop" => {
            item.dropped_at = Some(now.clone());
            // Clear waits so a dropped item never resurfaces as "delivered" (W90, Card 5).
            item.waits.clear();
            if item.status == "waiting" {
                item.status = "later".to_string();
            }
            withdraw_open_asks(&mut item, &now);
            item.record("drop", "", &now);
            super::coming_pages::settle_coming_pages_for_threads(db, key, &item.threads);
        }
        "restore" => {
            if item.dropped_at.is_some() {
                item.dropped_at = None;
                item.record("restore", "", &now);
            } else if let Some(finished_at) = item.finished_at.take() {
                item.status = "later".to_string();
                item.landed.clear();
                item.user_seen_at = None;
                if item.asked_before.is_empty() {
                    item.asked_before = format!(
                        "done {}",
                        super::work_requests::short_day_label(&finished_at)
                    );
                }
                item.record(
                    "restore",
                    format!(
                        "Reopened (was finished {})",
                        super::work_requests::short_day_label(&finished_at)
                    ),
                    &now,
                );
            } else {
                return Err(bad(format!("{name} was neither dropped nor finished.")));
            }
        }
        "scope" => {
            // CDXC:Coordinators 2026-12-13 DECISION (W181, Q1119 `scope-version-guard`):
            // Bumping scope on an active work item increments `scopeVersion`, records the updated
            // criteria + milestone, and returns active threads + open asks so `coordinator_runtime`
            // can push the new scope immediately and retire superseded reviews before Inbox.
            let criteria = param_text(params, "text")
                .or_else(|| param_text(params, "scope"))
                .ok_or_else(|| bad("Say what changed in the scope."))?;
            let (new_ver, updated_at, clean) =
                super::active_pipeline::bump_item_scope(db, key, item.number, &criteria);
            let retire_reviews = params
                .get("retireReviews")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let mut retired_asks: Vec<String> = Vec::new();
            if retire_reviews {
                for ask in &mut item.asks {
                    if ask.is_open() && !ask.withdrawn {
                        ask.withdrawn = true;
                        ask.settled_at = Some(now.clone());
                        if !ask.tag.is_empty() {
                            retired_asks.push(ask.tag.clone());
                        }
                    }
                }
            }
            item.updated_at = now.clone();
            item.record("scope", format!("Scope v{new_ver}: {clean}"), &now);
            write_work_item(db, key, &item)?;
            prune(db, key)?;
            let mut out = answer(&item, threads, db, key);
            out["scopeBumped"] = json!(true);
            out["scopeVersion"] = json!(new_ver);
            out["scopeNote"] = json!(clean);
            out["scopeUpdatedAt"] = json!(updated_at);
            out["retireReviews"] = json!(retire_reviews);
            if !retired_asks.is_empty() {
                out["retiredAsks"] = json!(retired_asks);
            }
            return Ok((out, true));
        }
        "edit" => {
            let explicit_status = param_text(params, "status").is_some();
            let was_later = item.status == "later";
            let incoming_target = param_text(params, "target");
            let incoming_done_when = param_text(params, "doneWhen");
            let incoming_scope = param_text(params, "scope");
            let outcome_changed =
                incoming_target.is_some() || incoming_done_when.is_some() || incoming_scope.is_some();
            let snapshot_before = (
                item.status.clone(),
                item.reason.clone(),
                item.title.clone(),
                item.link.clone(),
                item.links.clone(),
                item.release.clone(),
                item.now.clone(),
                item.untested,
                item.parent_number,
                item.threads.clone(),
                item.requests.len(),
            );
            let explicit_nonempty_note = params
                .get("note")
                .and_then(Value::as_str)
                .is_some_and(|v| !v.trim().is_empty());
            if params.get("clearParent").and_then(Value::as_bool) == Some(true) {
                item.parent_number = None;
            } else if let Some(raw_parent) = param_text(params, "parent") {
                let all_items = list_work_items(db, key)?;
                item.parent_number = Some(validate_parent_ref(&all_items, Some(item.number), &raw_parent)?);
            }
            for raw_req in param_list(params, "unlinkRequest") {
                if let Some(req_num) = super::work_requests::request_number_of(&raw_req) {
                    let target_id = format!("R{req_num}");
                    let before_len = item.requests.len();
                    item.requests
                        .retain(|r| !r.id.eq_ignore_ascii_case(&target_id));
                    if item.requests.len() < before_len {
                        item.record("edit", format!("Unlinked {target_id}"), &now);
                    }
                }
            }
            let open_live_page_tag = if param_text(params, "status")
                .and_then(|word| parse_status(&word))
                .is_some_and(|(s, _)| s == "needs")
                && !item.asks.iter().any(WorkAsk::is_open)
            {
                let root = crate::paths::get_gxserver_paths(None).root_dir;
                let coord_pages = open_question_live_pages_for_coordinator(&root, db, key);
                open_question_live_page_tag_on_item(&root, &item, Some(&coord_pages))
            } else {
                None
            };
            let was_set_down = is_set_down(&item);
            apply_edit(&mut item, params, &now, open_live_page_tag.as_deref())?;
            if params.get("setDown").and_then(Value::as_bool) == Some(true) {
                set_down_by_user(&mut item, &now);
            } else if was_set_down && explicit_status && is_set_down(&item) {
                // Back to In progress, which it is stored as already.
                item.record("status", status_heading(&item.status), &now);
            }
            if params.get("reminder").and_then(Value::as_bool) == Some(true) {
                if item.status != "later" || item.reason != "reminder" {
                    item.status = "later".to_string();
                    item.reason = "reminder".to_string();
                    item.record("status", "Later (reminder)", &now);
                }
            }
            let threads_before = item.threads.len();
            attach_threads(&mut item, param_threads(params), &now);
            if item.threads.len() > threads_before && !explicit_status && item.status == "later" {
                item.status = "moving".to_string();
                item.reason.clear();
                item.record("status", status_heading("moving"), &now);
            }
            let detach_all = params.get("detachAll").and_then(Value::as_bool) == Some(true)
                || params.get("detach").and_then(Value::as_bool) == Some(true);
            let mut unmatched_detach = Vec::new();
            if detach_all {
                for thread in std::mem::take(&mut item.threads) {
                    item.record("thread", format!("Thread {} detached", thread.session_id), &now);
                }
            } else {
                for detached in param_list(params, "detach") {
                    let removed = detach_matching_threads(&mut item.threads, &detached);
                    if removed.is_empty() {
                        unmatched_detach.push(detached);
                    } else {
                        for sid in removed {
                            item.record("thread", format!("Thread {sid} detached"), &now);
                        }
                    }
                }
            }
            let snapshot_after = (
                item.status.clone(),
                item.reason.clone(),
                item.title.clone(),
                item.link.clone(),
                item.links.clone(),
                item.release.clone(),
                item.now.clone(),
                item.untested,
                item.parent_number,
                item.threads.clone(),
                item.requests.len(),
            );
            let meaningfully_changed =
                snapshot_before != snapshot_after || explicit_nonempty_note || outcome_changed;
            // CDXC:Coordinators 2026-12-12 DECISION (Q1104 `close-snooze-loophole`):
            // A no-op `item edit W<n> --status later` with no real change or explicit `--note`
            // must NOT reset `updated_at` (which silently snoozed 16 stale Later items for 3 days).
            if was_later && item.status == "later" && !meaningfully_changed && unmatched_detach.is_empty() {
                let mut out = answer(&item, threads, db, key);
                out["timerNotReset"] = json!(true);
                out["warning"] = json!(format!(
                    "{name} is already Later with no change; its {RECHECK_PARKED_DAYS}d stale timer was not reset. Pass --note \"<why still later>\" after rechecking, start a thread, or close/drop it."
                ));
                return Ok((out, false));
            }
            if incoming_target.is_some() || incoming_done_when.is_some() {
                super::active_pipeline::upsert_item_outcome(
                    db,
                    key,
                    item.number,
                    None,
                    incoming_target.as_deref(),
                    incoming_done_when.as_deref(),
                );
                if let Some(ref t) = incoming_target {
                    item.record("edit", format!("Target: {t}"), &now);
                }
            }
            let mut scope_bumped_info: Option<(u32, String, String)> = None;
            if let Some(ref criteria) = incoming_scope {
                let bumped = super::active_pipeline::bump_item_scope(db, key, item.number, criteria);
                item.record("scope", format!("Scope v{}: {}", bumped.0, bumped.2), &now);
                scope_bumped_info = Some(bumped);
            }
            item.updated_at = now.clone();
            if !unmatched_detach.is_empty() {
                write_work_item(db, key, &item)?;
                prune(db, key)?;
                let mut out = answer(&item, threads, db, key);
                out["warning"] = json!(format!(
                    "{name} has no attached thread matching {}.",
                    unmatched_detach.join(", ")
                ));
                return Ok((out, true));
            }
            if let Some((ver, updated_at, clean)) = scope_bumped_info {
                write_work_item(db, key, &item)?;
                prune(db, key)?;
                let mut out = answer(&item, threads, db, key);
                out["scopeBumped"] = json!(true);
                out["scopeVersion"] = json!(ver);
                out["scopeNote"] = json!(clean);
                out["scopeUpdatedAt"] = json!(updated_at);
                out["retireReviews"] = json!(true);
                return Ok((out, true));
            }
        }
        // A card's one-click answer, recorded once: the client sends the coordinator its message
        // only after this succeeds, so a second click, another client or a reload cannot send it
        // again.
        "answer" => {
            let given = param_text(params, "answer").ok_or_else(|| bad("Say the answer."))?;
            let wanted = param_text(params, "ask").and_then(|tag| question_tag(&tag));
            let note: String = param_text(params, "note")
                .map(|note| note.chars().take(MAX_NOTE_CHARS).collect())
                .unwrap_or_default();
            // The Done on an item that waits on the user with no question (the client then tells
            // the coordinator "W7: Done"): kept as said until the coordinator next changes the
            // item (`said_done`), so a second click or another client cannot send it again.
            //
            // CDXC:Coordinators 2026-11-10 DECISION:
            // User, of a Needs you item with no question whose card had only Show in chat and
            // Mention: "why don't i see a button to say All good on this task???? please fix for
            // always". Every Needs you item with no open question offers Done.
            if wanted.is_none() && given == "Done" && !item.asks.iter().any(WorkAsk::is_open) {
                if said_done(&item) || item.finished_at.is_some() || item.status == "finished" {
                    return Err(bad(format!("{name} was already answered: Done.")));
                }
                item.status = "finished".to_string();
                item.finished_at = Some(now.clone());
                item.waits.clear();
                // Before the Done, which `said_done` reads as the last event.
                if !note.is_empty() {
                    item.record("reply", note.chars().take(120).collect::<String>(), &now);
                }
                item.record("answer", "Done", &now);
                write_work_item(db, key, &item)?;
                prune(db, key)?;
                return Ok((answer(&item, threads, db, key), true));
            }
            // A task's Mark done on its card ("Done"): the ask is done, recorded once.
            let task = item.asks.iter().position(|ask| {
                wanted.as_ref().is_some_and(|tag| ask.tag == *tag)
                    && ask.answers.is_empty()
                    && given == "Done"
            });
            if let Some(index) = task {
                let ask = &mut item.asks[index];
                if !ask.is_open() {
                    return Err(bad(format!("{name} was already answered: {}.", ask.answered)));
                }
                ask.answered = given.clone();
                ask.answer_note = note;
                ask.settled_at = Some(now.clone());
                let words = format!("{} done", ask.tag);
                item.record("answer", words, &now);
                finish_if_only_asking(&mut item, &now);
                write_work_item(db, key, &item)?;
                prune(db, key)?;
                return Ok((answer(&item, threads, db, key), true));
            }
            // A pick-several ask's answer is the ticked answers (`picks`, or `given` split on its
            // commas), each one it offers, kept in the order it shows them: "macOS, Windows".
            let picks: Vec<String> = params
                .get("picks")
                .and_then(Value::as_array)
                .map(|picks| {
                    picks
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|pick| pick.trim().to_string())
                        .filter(|pick| !pick.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let several = item.asks.iter().position(|ask| {
                ask.multiple
                    && wanted.as_ref().is_some_and(|tag| ask.tag == *tag)
                    && !parse_answers(&ask.answers)
                        .iter()
                        .any(|choice| choice["label"] == given.as_str())
            });
            let given = match several {
                Some(index) => {
                    let offered: Vec<String> = parse_answers(&item.asks[index].answers)
                        .iter()
                        .map(|choice| choice["label"].as_str().unwrap_or_default().to_string())
                        .collect();
                    let picks = if picks.is_empty() {
                        given.split(',').map(|pick| pick.trim().to_string()).collect()
                    } else {
                        picks
                    };
                    if let Some(stray) = picks.iter().find(|pick| !offered.contains(pick)) {
                        return Err(bad(format!("{name} offers no answer {stray}.")));
                    }
                    let joined = offered
                        .iter()
                        .filter(|label| picks.contains(label))
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ");
                    if joined.is_empty() {
                        return Err(bad("Say the answer."));
                    }
                    joined
                }
                None => given,
            };
            let ask = item
                .asks
                .iter_mut()
                .filter(|ask| wanted.as_ref().is_none_or(|tag| ask.tag == *tag))
                .find(|ask| {
                    (ask.multiple && several.is_some())
                        || parse_answers(&ask.answers)
                            .iter()
                            .any(|choice| choice["label"] == given.as_str())
                })
                .ok_or_else(|| bad(format!("{name} offers no answer {given}.")))?;
            if !ask.answered.is_empty() || !ask.is_open() {
                return Err(bad(format!(
                    "{name} was already answered: {}.",
                    if ask.answered.is_empty() { "withdrawn" } else { ask.answered.as_str() }
                )));
            }
            ask.answered = given.clone();
            ask.answer_note = note;
            ask.settled_at = Some(now.clone());
            let tag = ask.tag.clone();
            item.record("answer", format!("{tag}: {given}").trim_start_matches(": ").to_string(), &now);
            finish_if_only_asking(&mut item, &now);
        }
        // The user snoozed an open ask from its card (`SnoozeFor`: hours, a picked end, or no end),
        // or cancelled it:
        // cancelled, it is withdrawn for good and the client tells the coordinator so, as it sends
        // an answer (gx-chat-core `coordinator_board::answer`).
        //
        // CDXC:Coordinators 2026-11-10 DECISION:
        // User: "for any ask i should be able to click 'Snooze' and snooze it for 1h 6h 24h or
        // cancel it" (the lengths since 2026-12-22 are in gx-protocol snooze.rs). A snoozed ask leaves the dock and the Needs you count until its end and comes
        // back by itself (`snoozedUntil` is read against the clock); the Work panel keeps it under
        // a quiet "Snoozed until".
        // The user's own words for an open ask (the dock's Reply): recorded once as its answer,
        // whatever answers it offers; the client then tells the coordinator "W7 Q12: words".
        //
        // CDXC:Coordinators 2026-11-10 DECISION:
        // User: "whenever u send me a question card (needs you) ALWAYS have a button i can click to
        // reply to the question with my own text", then "WE MUST HAVE REPLY BUTTON FOR NEEDS YOU
        // STUFF".
        "reply" => {
            let given = param_text(params, "answer").ok_or_else(|| bad("Say the reply."))?;
            let tag = param_text(params, "ask").and_then(|tag| question_tag(&tag));
            // The user's words on an item with no open question ("W7: words"): kept in its
            // history; the item stays where it is for the coordinator to act on.
            if tag.is_none() && !item.asks.iter().any(WorkAsk::is_open) {
                let words: String = given.chars().take(120).collect();
                item.record("reply", words, &now);
                write_work_item(db, key, &item)?;
                prune(db, key)?;
                return Ok((answer(&item, threads, db, key), true));
            }
            let ask = item
                .asks
                .iter_mut()
                .find(|ask| tag.as_ref().is_none_or(|tag| ask.tag == *tag))
                .ok_or_else(|| bad(format!("{name} has no ask{}.", tag.as_ref().map(|tag| format!(" {tag}")).unwrap_or_default())))?;
            if !ask.is_open() {
                return Err(bad(format!("{name} was already answered: {}.", if ask.answered.is_empty() { "withdrawn" } else { ask.answered.as_str() })));
            }
            ask.answered = given.chars().take(2_000).collect();
            ask.settled_at = Some(now.clone());
            let words = format!("{}: {}", ask.tag, ask.answered.chars().take(120).collect::<String>());
            item.record("answer", words, &now);
            finish_if_only_asking(&mut item, &now);
        }
        "snooze" | "cancel" | "unsnooze" => {
            let tag = param_text(params, "ask").and_then(|tag| question_tag(&tag));
            let reference = item.reference();
            let ask = item
                .asks
                .iter_mut()
                .filter(|ask| ask.is_open())
                .find(|ask| tag.as_ref().is_none_or(|tag| ask.tag == *tag))
                .ok_or_else(|| bad(format!("{name} has no open ask{}.", tag.as_ref().map(|tag| format!(" {tag}")).unwrap_or_default())))?;
            if op == "cancel" {
                ask.settled_at = Some(now.clone());
                ask.withdrawn = true;
                // Dismiss sends the coordinator nothing now: its next message says so
                // (session_chat_dismissed.rs, where the user's decision lives).
                let title: String = ask.text.split_whitespace().collect::<Vec<_>>().join(" ");
                let title: String = title.replace('"', "'").chars().take(80).collect();
                let name = format!("{reference} {}", ask.tag);
                let name = if title.is_empty() { name } else { format!("{name} \"{title}\"") };
                crate::session_chat_dismissed::record(db, &key.0, &key.1, name.trim());
                let words = format!("{} dismissed by the user", ask.tag);
                item.record("settle", words.trim().to_string(), &now);
                finish_if_only_asking(&mut item, &now);
            } else if op == "unsnooze" {
                // Unsnooze from the dock's Snoozed row: back under Needs you now.
                ask.snoozed_until = None;
            } else {
                let until = SnoozeFor::from_params(params)
                    .unwrap_or(SnoozeFor::Hours(0))
                    .ends_at(Utc::now().timestamp_millis())
                    .map_err(bad)?;
                ask.snoozed_until = Some(crate::session_needs_you::snooze_end_iso(until));
                crate::session_snoozed_waits::wake_at(&key.0, &key.1, until);
            }
        }
        // An ask the user did (a task's Mark done, `item ask W7 --done Q12`) or the coordinator
        // withdrew (`--withdraw`).
        "settle" => {
            let tag = param_text(params, "ask").and_then(|tag| question_tag(&tag));
            let withdraw = params.get("withdraw").and_then(Value::as_bool) == Some(true);
            let ask = item
                .asks
                .iter_mut()
                .filter(|ask| ask.is_open())
                .find(|ask| tag.as_ref().is_none_or(|tag| ask.tag == *tag))
                .ok_or_else(|| {
                    let hint = match tag.as_deref() {
                        Some(tag) => format!(
                            " For a Live page or form question, run `ghostex question withdraw {tag}` (or `ghostex page retire <id>`)."
                        ),
                        None => String::new(),
                    };
                    bad(format!(
                        "{name} has no open ask{}.{hint}",
                        tag.as_ref().map(|tag| format!(" {tag}")).unwrap_or_default()
                    ))
                })?;
            ask.settled_at = Some(now.clone());
            if withdraw {
                ask.withdrawn = true;
            } else if ask.answered.is_empty() {
                ask.answered = "Done".to_string();
            }
            let words = format!(
                "{} {}",
                ask.tag,
                if withdraw { "withdrawn" } else { "done" }
            );
            item.record("settle", words.trim().to_string(), &now);
            finish_if_only_asking(&mut item, &now);
        }
        "tag" => {
            let tag = param_text(params, "tag").unwrap_or_default();
            if !tag.is_empty()
                && ghostex_gx_core::tag_choice(&tag, None).is_none()
                && !crate::custom_session_tags::is_custom_session_tag_id(&tag)
            {
                return Err(bad(format!("Unknown tag {tag}.")));
            }
            // A tag is the user's label, not the work moving: the item keeps its place and age.
            item.tag = tag;
        }
        other => {
            return Err(bad(format!(
                "Unknown work request {other}. Use list, add, now, step, ask, wait, done, drop, restore, edit, answer, settle or tag."
            )))
        }
    }
    write_work_item(db, key, &item)?;
    prune(db, key)?;
    Ok((answer(&item, threads, db, key), true))
}

/// Validates an optional `--parent W<n>` reference: must exist, not be dropped, not be self, and
/// stay one level deep (neither targeting a child item nor nesting an existing parent).
fn validate_parent_ref(
    items: &[WorkItem],
    self_number: Option<i64>,
    raw: &str,
) -> Result<i64, DomainStateError> {
    let target_num = item_number_of(raw)
        .ok_or_else(|| bad(format!("{raw} is not a work item reference (use W<n>).")))?;
    if self_number == Some(target_num) {
        return Err(bad(format!("W{target_num} cannot be its own parent.")));
    }
    let target = items
        .iter()
        .find(|other| other.number == target_num)
        .ok_or_else(|| bad(format!("This session has no item W{target_num}.")))?;
    if target.dropped_at.is_some() {
        return Err(bad(format!(
            "W{target_num} was dropped and cannot be a parent."
        )));
    }
    if target.parent_number.is_some() {
        return Err(bad(format!(
            "W{target_num} is already nested under another item (parent grouping is one level deep)."
        )));
    }
    if let Some(me) = self_number {
        if items
            .iter()
            .any(|other| other.parent_number == Some(me) && other.dropped_at.is_none())
        {
            return Err(bad(format!(
                "W{me} already has child items, so it cannot be nested under W{target_num}."
            )));
        }
    }
    Ok(target_num)
}

/// The fields `add` and `edit` set: title, link, release, untested, status and its Later kind.
fn apply_edit(
    item: &mut WorkItem,
    params: &Map<String, Value>,
    at: &str,
    open_live_page_tag: Option<&str>,
) -> Result<(), DomainStateError> {
    if let Some(word) = param_text(params, "status") {
        let (status, reason) = parse_status(&word).ok_or_else(|| {
            bad(format!(
                "Unknown status {word}. Use needs-you, blocked, moving, waiting, later (or next, held, parked, backlog) or finished."
            ))
        })?;
        // Blocked is only an open ask that holds the work up: no ask, no Blocked.
        if status == "blocked" && !item.asks.iter().any(|ask| ask.is_open() && ask.holds) {
            return Err(bad(format!(
                "{} is not Blocked: Blocked means the user must act before it can go on. Ask them with `item ask {} \"<question>\" --holds`; work that is only quiet or waiting stays In progress (a thread that stopped is yours to heal) or Waiting (`item wait`).",
                item.reference(),
                item.reference()
            )));
        }
        // CDXC:Coordinators 2026-12-15 DECISION:
        // User, on a bare W464 Needs you card showing six raw hex Live page IDs and a stale
        // status line with only Done/Reply while the Live page was already open in Inbox > Pings:
        // "this notice that i receieved on ghostex pm v2 is SO BAD please fix so users don't get
        // this again". Never allow an agent to flip an item to `--status needs-you` without an
        // open ask (matching `--status blocked`): point to `item wait --on Q<n>` when a Live page
        // already holds the question, or `item ask` for a real question.
        if status == "needs"
            && params.get("byUser").and_then(Value::as_bool) != Some(true)
            && !item.asks.iter().any(WorkAsk::is_open)
        {
            if let Some(tag) = open_live_page_tag {
                return Err(bad(format!(
                    "{} already has an open Live page waiting on the user ({tag}). Wait on it with `ghostex coordinator item wait {} --on {tag}` instead of `--status needs-you` so the user does not get a second Inbox ping.",
                    item.reference(),
                    item.reference()
                )));
            }
            return Err(bad(format!(
                "{} cannot be set to Needs you without an open ask: a bare Needs you item puts an unactionable Done/Reply card in the user's Inbox. Ask a real question with `ghostex coordinator item ask {} \"<question>\" --detail \"...\" --answer ...`, or wait on an open Live page with `ghostex coordinator item wait {} --on Q<n>`.",
                item.reference(),
                item.reference(),
                item.reference()
            )));
        }
        if status == "finished" {
            let by_user = params.get("byUser").and_then(Value::as_bool) == Some(true);
            if !by_user {
                return Err(bad(format!(
                    "Finish {} with `ghostex coordinator item done {} \"<what changed>\" --landed main|app|release|phone|posted|none` so open threads, open PRs, and where it landed are checked.",
                    item.reference(),
                    item.reference()
                )));
            }
            item.finished_at = Some(at.to_string());
        } else {
            item.finished_at = None;
            item.landed.clear();
            item.user_seen_at = None;
        }
        if status != item.status || reason != item.reason {
            item.status = status.to_string();
            item.reason = reason.to_string();
            item.record("status", status_heading(status), at);
        }
        if status != "waiting" {
            item.waits.clear();
        }
    }
    if let Some(reason) = param_text(params, "reason") {
        item.reason = match parse_status(&reason) {
            Some(("later", reason)) if !reason.is_empty() => reason.to_string(),
            _ => {
                return Err(bad(
                    "A Later kind is next, held, parked, backlog or reminder.",
                ))
            }
        };
    }
    if let Some(title) = param_text(params, "title") {
        if title != item.title && !item.history.is_empty() {
            item.record("edit", format!("Renamed: {title}"), at);
        }
        item.title = title;
        item.for_thread = false;
    }
    let incoming_links = param_list(params, "links");
    if !incoming_links.is_empty() {
        let mut merged = super::work_requests::normalized_links(item);
        for url in incoming_links {
            if !merged.iter().any(|existing| existing == &url) {
                merged.push(url);
            }
        }
        item.link = merged.first().cloned().unwrap_or_default();
        item.links = merged;
    } else if let Some(value) = params.get("link").and_then(Value::as_str) {
        let trimmed = value.trim().to_string();
        if trimmed.is_empty() {
            item.link.clear();
            item.links.clear();
        } else {
            let mut merged = super::work_requests::normalized_links(item);
            if !merged.iter().any(|existing| existing == &trimmed) {
                merged.push(trimmed);
            }
            item.link = merged.first().cloned().unwrap_or_default();
            item.links = merged;
        }
    }
    for (key, field) in [("release", &mut item.release), ("note", &mut item.now)] {
        if let Some(value) = params.get(key).and_then(Value::as_str) {
            *field = value.trim().to_string();
        }
    }
    if let Some(untested) = params.get("untested").and_then(Value::as_bool) {
        item.untested = untested;
    }
    // A release says the item is held for it.
    if !item.release.is_empty() && item.status == "later" && item.reason.is_empty() {
        item.reason = "held".to_string();
    }
    Ok(())
}

/// Settles the coordinator's open asks whose questions its chat has settled, and finishes the
/// Needs you items (moved from the board) that name a question once it is, and says whether any
/// changed. `settled` says of a tag whether its question was answered or withdrawn (`Some(true)`),
/// still waits (`Some(false)`), or was never asked in the coordinator's chat (`None`).
///
/// CDXC:Coordinators 2026-11-05 DECISION (carried over from the board):
/// A Discord user: "I've replied to a few inline questions in the coordinator response ... and the
/// questions pill disappeared from the composer, but the board still shows them". An ask (or a
/// Needs you item) that names a question's tag settles the way the question leaves the ? pill:
/// answered in the form, a one-click link or a page, withdrawn or asked again, and also answered
/// in plain words ("Q12: yes"), which the ledger reads from the user's messages
/// (server/src/session_chat_open_questions.rs).
///
/// Only an ask that is the chat's own question (`WorkAsk::chat_question`) settles this way: an
/// ask with its own card that only shares a tag with a form or page is not answered by it.
pub fn settle_answered_items(
    db: &Connection,
    key: &SessionKey,
    settled: impl Fn(&str) -> Option<bool>,
) -> Result<bool, DomainStateError> {
    use ghostex_gx_chat_core::transcript::open_questions::TagState;
    settle_answered_items_with(db, key, |tag| {
        settled(tag).map(|done| {
            if done {
                TagState::Answered
            } else {
                TagState::Open
            }
        })
    })
}

/// [`settle_answered_items`] with how each tag's question settled (answered, withdrawn, skipped),
/// so an ask reads "Answered in the chat" only when the user answered it.
pub fn settle_answered_items_with(
    db: &Connection,
    key: &SessionKey,
    states: impl Fn(&str) -> Option<ghostex_gx_chat_core::transcript::open_questions::TagState>,
) -> Result<bool, DomainStateError> {
    use ghostex_gx_chat_core::transcript::open_questions::TagState;
    let settled = |tag: &str| states(tag).map(|state| state != TagState::Open);
    let is_settled = |tags: Vec<String>| {
        let asked: Vec<bool> = tags.iter().filter_map(|tag| settled(tag)).collect();
        !asked.is_empty() && !asked.contains(&false)
    };
    let mut changed = false;
    for mut item in list_work_items(db, key)? {
        // A finished item's open task still settles when the user answers it.
        if item.dropped_at.is_some() {
            continue;
        }
        let now = now_iso();
        let mut touched = false;
        for index in 0..item.asks.len() {
            let ask = &item.asks[index];
            if !ask.is_open()
                || !ask.settles_with_chat()
                || !is_settled(item.question_tags(Some(ask)))
            {
                continue;
            }
            // How the chat settled it: an ask with no tag of its own names several, and reads as
            // answered when any of them was.
            let outcome = item
                .question_tags(Some(ask))
                .iter()
                .filter_map(|tag| states(tag))
                .max_by_key(|state| match state {
                    TagState::Answered => 3,
                    TagState::Skipped => 2,
                    TagState::Withdrawn => 1,
                    TagState::Open => 0,
                })
                .unwrap_or(TagState::Answered);
            let ask = &mut item.asks[index];
            ask.settled_at = Some(now.clone());
            let words = match outcome {
                TagState::Withdrawn => {
                    ask.withdrawn = true;
                    format!("{} withdrawn", ask.tag)
                }
                TagState::Skipped => {
                    if ask.answered.is_empty() {
                        ask.answered = "Skipped".to_string();
                    }
                    format!("{} skipped", ask.tag)
                }
                _ => {
                    if ask.answered.is_empty() {
                        ask.answered = "Answered in the chat".to_string();
                    }
                    format!("{} answered", ask.tag)
                }
            };
            item.record("settle", words.trim().to_string(), &now);
            touched = true;
        }
        if touched {
            finish_if_only_asking(&mut item, &now);
        } else if item.status == "needs"
            && item.asks.is_empty()
            && item.threads.is_empty()
            && is_settled(item.question_tags(None))
        {
            item.status = "finished".to_string();
            item.finished_at = Some(now.clone());
            item.record("done", "Its question was answered", &now);
            touched = true;
        }
        if touched {
            write_work_item(db, key, &item)?;
            changed = true;
        }
    }
    Ok(changed)
}

/// Asks again what an answer that was taken back had settled (visual_pages/take_back.rs): the asks
/// of `key`'s items whose question is one of `tags`, settled at `since` or later, and the waits
/// that ended on them. An item that was finished only because nothing was asked any more needs the
/// user again.
pub fn reopen_page_asks(
    db: &Connection,
    key: &SessionKey,
    tags: &[String],
    since: &str,
) -> Result<bool, DomainStateError> {
    let (Some(since), false) = (parse_time(since), tags.is_empty()) else {
        return Ok(false);
    };
    let named = |tag: &str| tags.iter().any(|known| known.eq_ignore_ascii_case(tag));
    let after = |at: Option<&str>| at.and_then(parse_time).is_some_and(|at| at >= since);
    super::playbook::in_write_transaction(db, |db| {
        let mut changed = false;
        for mut item in list_work_items(db, key)? {
            if item.dropped_at.is_some() {
                continue;
            }
            let now = now_iso();
            let mut touched = false;
            for index in 0..item.asks.len() {
                let ask = &item.asks[index];
                if ask.withdrawn
                    || !ask.settles_with_chat()
                    || !after(ask.settled_at.as_deref())
                    || !item.question_tags(Some(ask)).iter().any(|tag| named(tag))
                {
                    continue;
                }
                let ask = &mut item.asks[index];
                ask.settled_at = None;
                ask.answered = String::new();
                ask.answer_note = String::new();
                let words = format!("{} answer taken back", ask.tag);
                item.record("ask", words.trim().to_string(), &now);
                touched = true;
            }
            for wait in &mut item.waits {
                if wait.over == "answered" && question_tag(&wait.on).is_some_and(|tag| named(&tag))
                {
                    wait.over = String::new();
                    touched = true;
                }
            }
            if !touched {
                continue;
            }
            let asked_only = item.history.iter().rev().any(|event| {
                event.kind == "done"
                    && matches!(
                        event.text.as_str(),
                        "Nothing more is asked" | "Its question was answered"
                    )
                    && after(Some(&event.at))
            });
            if item.status == "finished" && asked_only {
                item.status = "needs".to_string();
                item.finished_at = None;
            }
            write_work_item(db, key, &item)?;
            changed = true;
        }
        Ok(changed)
    })
}

/// The "W7 Q12: words" answers in a message the user sent: each line that starts so begins an
/// answer, which runs to the next such line or the end, and each answer pill naming a work item
/// ask (`[<title>](answering:W7.Q12) words`). Words may be empty (a picture alone).
pub fn chat_replies(text: &str) -> Vec<(i64, String, String)> {
    let mut replies: Vec<(i64, String, String)> = Vec::new();
    for line in text.lines() {
        let opener = line.trim_start().split_once(':').and_then(|(head, rest)| {
            let (item, tag) = head.trim().split_once(' ')?;
            let number = item.strip_prefix(['W', 'w'])?.parse::<i64>().ok()?;
            Some((number, question_tag(tag)?, rest.trim().to_string()))
        });
        match (opener, replies.last_mut()) {
            (Some(reply), _) => replies.push(reply),
            (None, Some((_, _, words))) => {
                words.push('\n');
                words.push_str(line);
            }
            (None, None) => {}
        }
    }
    for (_, _, words) in &mut replies {
        *words = words.trim().to_string();
    }
    // A Reply in chat box's pill, `[<title>](answering:W7.Q12) words`, answers the same way
    // (gx-chat-core `questions::answer_pills`, CDXC:Coordinators 2026-11-16 DECISION there).
    for (pill, words) in ghostex_gx_chat_core::questions::answer_pills::answers_in(text) {
        if !pill.settles {
            continue;
        }
        let Some(number) = pill.item() else {
            continue;
        };
        for tag in pill.questions() {
            replies.push((number, tag, words.clone()));
        }
    }
    replies
}

/// Whether `text` answers a question by its tag: "W7 Q12: words", or the "Q12: words" an answer in the Inbox is sent as.
pub fn answers_question(text: &str) -> bool {
    text.trim_start()
        .split_once(':')
        .is_some_and(|(head, _)| question_tag(head).is_some())
        || !chat_replies(text).is_empty()
}

/// Settles the open asks the user answered in a message that reached the coordinator ("W7 Q12:
/// words"), as the dock's Reply records them (`reply` above), and says whether any changed. An
/// answer already recorded (the dock's Send answer records before its message goes) is left as it
/// is.
///
/// CDXC:Coordinators 2026-11-11 WHY:
/// User, of a question he had answered with the dock's Reply: "i answered this question with a
/// reply, why do i still see it as needs you!!!". Enter in the Reply box is Add to prompt, which
/// puts "W218 Q2498: words" in the chat box; that message reached the coordinator, who takes the
/// prefix as recorded, but nothing recorded it, so Q2498 stayed open and in Needs you. A message
/// with that prefix now settles its ask whichever way it was sent (Add to prompt, typed, the
/// phone, the web), with words, a picture alone, or both.
pub fn settle_chat_replies(
    db: &Connection,
    key: &SessionKey,
    text: &str,
    pictures: usize,
) -> Result<bool, DomainStateError> {
    let mut changed = false;
    for (number, tag, words) in chat_replies(text) {
        let Some(mut item) = read_item(db, key, number)? else {
            continue;
        };
        let Some(ask) = item
            .asks
            .iter_mut()
            .find(|ask| ask.tag == tag && ask.is_open())
        else {
            continue;
        };
        let now = now_iso();
        // Ticked answers that went through the chat box with a note (Reply in chat box).
        let (picked, note) = split_note(&words);
        let labels: Vec<(String, usize)> = parse_answers(&ask.answers)
            .iter()
            .filter_map(|choice| choice["label"].as_str().map(str::to_string))
            .enumerate()
            .map(|(index, label)| (label, index))
            .collect();
        let mut indices = Vec::new();
        let picks = !picked.is_empty()
            && split_picks(picked, &labels, 0, &mut indices)
            && (ask.multiple || indices.len() == 1);
        ask.answered = if picks {
            ask.answer_note = note.chars().take(MAX_NOTE_CHARS).collect();
            let picked: Vec<&str> = indices.iter().map(|at| labels[*at].0.as_str()).collect();
            picked.join(", ")
        } else if !words.is_empty() {
            words.chars().take(2_000).collect()
        } else if pictures > 0 {
            "Sent a picture".to_string()
        } else {
            "Answered in the chat".to_string()
        };
        ask.settled_at = Some(now.clone());
        let line = format!(
            "{tag}: {}",
            ask.answered.chars().take(120).collect::<String>()
        );
        item.record("answer", line, &now);
        finish_if_only_asking(&mut item, &now);
        write_work_item(db, key, &item)?;
        changed = true;
    }
    if changed {
        prune(db, key)?;
    }
    Ok(changed)
}

/// Withdraws any open ask on `key`'s non-dropped work items (including asks with their own cards,
/// `chat_question == Some(false)`) when `should_withdraw(tag, asked_at_ms)` returns `true`.
/// Returns `(item_ref, tag)` for every ask withdrawn.
pub fn withdraw_asks_with(
    db: &Connection,
    key: &SessionKey,
    should_withdraw: impl Fn(&str, Option<i64>) -> bool,
) -> Result<Vec<(String, String)>, DomainStateError> {
    let mut withdrawn = Vec::new();
    let now = now_iso();
    let items = list_work_items_where(
        db,
        key,
        "SELECT * FROM coordinator_work_items WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND droppedAt IS NULL AND asksJson != '[]' ORDER BY itemNumber",
    )?;
    for mut item in items {
        let mut touched = false;
        let item_ref = item.reference();
        for ask in &mut item.asks {
            if !ask.is_open() || ask.tag.trim().is_empty() {
                continue;
            }
            let asked_ms = chrono::DateTime::parse_from_rfc3339(ask.asked_at.trim())
                .ok()
                .map(|dt| dt.timestamp_millis());
            if !should_withdraw(&ask.tag, asked_ms) {
                continue;
            }
            ask.settled_at = Some(now.clone());
            ask.withdrawn = true;
            let tag = ask.tag.clone();
            withdrawn.push((item_ref.clone(), tag));
            touched = true;
        }
        if touched {
            let tags: Vec<&str> = withdrawn
                .iter()
                .filter(|(r, _)| r == &item_ref)
                .map(|(_, t)| t.as_str())
                .collect();
            for tag in tags {
                item.record("settle", format!("{tag} withdrawn"), &now);
            }
            finish_if_only_asking(&mut item, &now);
            write_work_item(db, key, &item)?;
        }
    }
    if !withdrawn.is_empty() {
        prune(db, key)?;
    }
    Ok(withdrawn)
}

/// Whether the coordinator has an open ask or Needs you item naming a tag, so its ledger is worth
/// asking about tags (`settle_answered_items`).
pub fn has_question_items(db: &Connection, key: &SessionKey) -> bool {
    let names_a_tag = |items: &[WorkItem]| {
        items.iter().any(|item| {
            item.dropped_at.is_none()
                && (item.asks.iter().any(|ask| {
                    ask.is_open()
                        && ask.settles_with_chat()
                        && !item.question_tags(Some(ask)).is_empty()
                }) || (item.finished_at.is_none()
                    && item.status == "needs"
                    && !said_done(item)
                    && !finished_before_asks(item)
                    && item.asks.is_empty()
                    && !item.question_tags(None).is_empty()))
        })
    };
    if let Some(items) = kept_work_items(db, key) {
        return names_a_tag(&items);
    }
    // Only the items that can pass the test above are read: not dropped, and with asks or Needs
    // you and unfinished.
    list_work_items_where(
        db,
        key,
        "SELECT * FROM coordinator_work_items WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND droppedAt IS NULL AND (asksJson != '[]' OR (finishedAt IS NULL AND status = 'needs')) ORDER BY itemNumber",
    )
    .is_ok_and(|items| names_a_tag(&items))
}

/// Each item's `tag` turned into its look (`tagLook`: label, glyph, colour), as the board does
/// (board.rs `add_tag_looks`), and the tag list the Work panel's menu offers.
pub fn add_work_tag_looks(work: &mut Value, custom_tags: &Value) {
    let custom: Option<ghostex_gx_protocol::CustomSessionTagsState> =
        serde_json::from_value(custom_tags.clone()).ok();
    for row in work["items"].as_array_mut().into_iter().flatten() {
        let Some(tag) = row.get("tag").and_then(Value::as_str).map(str::to_string) else {
            continue;
        };
        match ghostex_gx_core::tag_choice(&tag, custom.as_ref()) {
            Some(look) => row["tagLook"] = json!(look),
            None => {
                if let Some(row) = row.as_object_mut() {
                    row.remove("tag");
                }
            }
        }
    }
    work["tagOptions"] = json!(ghostex_gx_core::tag_choices(custom.as_ref()));
}

/// Every question tag the coordinator's work items ask, open or settled, uppercased: a form or
/// one-click question in its chat with only these tags is that ask, counted once as its card
/// (server/src/session_chat_open_questions.rs, gx-chat-core extras/work_cards/cache.rs `card_tags`).
/// The ask that holds `tag` as a question of its own card, named for a refusal ("W7's question
/// “Post the reply?”"), when a Live page in the chat may not take that tag. An ask that is the
/// chat's own question on the board (`item ask --tag`) holds nothing: the page asks it again.
pub fn own_ask_holding(db: &Connection, key: &SessionKey, tag: &str) -> Option<String> {
    list_work_items(db, key)
        .unwrap_or_default()
        .iter()
        .find_map(|item| {
            item.asks
                .iter()
                .find(|ask| ask.chat_question == Some(false) && ask.tag.eq_ignore_ascii_case(tag))
                .map(|ask| format!("{}'s question “{}”", item.reference(), ask.text))
        })
}

/// An ask with its own card (`chat_question` false) is not the chat's question, so a form or page
/// that only shares its tag still counts as its own.
pub fn ask_tags(db: &Connection, key: &SessionKey) -> std::collections::BTreeSet<String> {
    let tags = |asks: &mut dyn Iterator<Item = &WorkAsk>| {
        asks.filter(|ask| ask.settles_with_chat())
            .map(|ask| ask.tag.to_ascii_uppercase())
            .filter(|tag| !tag.is_empty())
            .collect()
    };
    if let Some(items) = kept_work_items(db, key) {
        return tags(&mut items.iter().flat_map(|item| &item.asks));
    }
    let Ok(mut statement) = db.prepare_cached(
        "SELECT asksJson FROM coordinator_work_items WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND asksJson != '[]' ORDER BY itemNumber",
    ) else {
        return Default::default();
    };
    let Ok(asks) = statement
        .query_map([&key.0, &key.1], |row| {
            Ok(json_list::<WorkAsk>(row, "asksJson"))
        })
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
    else {
        return Default::default();
    };
    tags(&mut asks.iter().flatten())
}

#[cfg(test)]
mod answer_label_tests {
    use super::{mark_answer_list, mark_answers, parse_answers};

    fn labels(stored: &str) -> Vec<(String, bool)> {
        parse_answers(stored)
            .iter()
            .map(|answer| {
                (
                    answer["label"].as_str().unwrap().to_string(),
                    answer["recommended"] == true,
                )
            })
            .collect()
    }

    fn pairs(expected: &[(&str, bool)]) -> Vec<(String, bool)> {
        expected
            .iter()
            .map(|(label, recommended)| (label.to_string(), *recommended))
            .collect()
    }

    #[test]
    fn a_recommended_label_with_a_comma_stays_one_answer() {
        let expected = pairs(&[
            ("Yes, column in Classic too", true),
            ("Only in Flow", false),
        ]);
        for (answers, recommended) in [
            (
                "Yes, column in Classic too,Only in Flow",
                "Yes, column in Classic too",
            ),
            (
                "Yes, column in Classic too, Only in Flow",
                "Yes, column in Classic too",
            ),
            (
                "Yes\\, column in Classic too,Only in Flow",
                "Yes, column in Classic too",
            ),
        ] {
            let stored = mark_answers(answers, recommended, false).unwrap();
            assert_eq!(labels(&stored), expected, "{answers}");
        }
        let each = ["Yes, column in Classic too".into(), "Only in Flow".into()];
        let stored = mark_answer_list(&each, "Yes, column in Classic too");
        assert_eq!(labels(&stored), expected);
    }

    #[test]
    fn plain_lists_split_as_before() {
        let expected = pairs(&[("Yes", true), ("No", false)]);
        for answers in ["Yes,No", "Yes, No", "Yes*,No"] {
            let stored = mark_answers(answers, "Yes", false).unwrap();
            assert_eq!(labels(&stored), expected, "{answers}");
        }
        for recommended in ["macOS,Windows", "macOS, Windows"] {
            let stored = mark_answers("macOS,Windows,Linux", recommended, true).unwrap();
            assert_eq!(
                labels(&stored),
                pairs(&[("macOS", true), ("Windows", true), ("Linux", false)])
            );
        }
    }

    #[test]
    fn commas_that_read_two_ways_are_refused() {
        assert!(mark_answers("Yes, column in Classic too,Only in Flow", "", false).is_err());
        assert!(mark_answers("Yes, both,No", "No", true).is_err());
    }
}
