//! The early warning before the account a coordinator runs on runs out, and the one Needs you line
//! for a coordinator whose threads are out of usage.
//!
//! CDXC:AgentProviders 2026-11-27 DECISION:
//! User, after their coordinator and five threads stopped on Claude #1's weekly limit while #4 and
//! #5 were signed out on this computer: "i want a warning when you're about to run out of usage on
//! the coordinator and the account for it isn't logged in!! u just went dead all of a sudden without
//! the app saying anything". On the account-switch page they picked: the warning shows in all four
//! places (Q5294: a card in the coordinator's chat, a Needs you item, the bell with a system
//! notification, and a phone push), at 70%, 85% and 95% (Q5295), and only while no other automatic
//! account can take over on this computer; a stopped thread's row reads "Out of usage" and the
//! coordinator says why once, in one Needs you line, with no message to the threads (Q5297).
//!
//! How it reads: every minute, for each running coordinator, the accounts it and its running
//! threads use (the account panel's identity, `session_identity`). An account counts as close to
//! out at a threshold when a shared window that is not the 5h one (7d, a month) is at it, or the 5h
//! one is with an hour or more before it resets (a 5h wall that frees within the hour is a short
//! wait, never a warning). A window at 100% is the limit itself, which the no-room card covers
//! (limit_wait.rs). "No other account can take over" means no other automatic account
//! (`auto_switchable`, in the workspace's pool) is ready with a trusted reading under 100%.
//! Each account window (keyed by account and window, resetting only when the window actually
//! resets) warns once: one bell row and push per account, one Needs you item per coordinator and
//! one card per coordinator, each updated in place as the percentage climbs. Put away anywhere
//! (Not now on any card, or Done, Dismiss or an answer on any to-do), it is gone from every
//! coordinator using that account until the window resets. Everything ends when the account is
//! no longer close to out, another account can take over, or the coordinator moves.
//!
//! CDXC:AgentProviders 2026-12-09 DECISION:
//! GitHub #1520 (the card came at 85% and again at 95% and kept coming back after Not now; the
//! reporter asked for an off switch). User: "Show it once per usage window instead. Also, make
//! sure we show it once. If it's dismissed, we don't show it on any of the chats. That's using
//! that account, so it's just dismissed for that usage window, for all of the chats, not just the
//! chat he dismissed it in. It has to be like this." Supersedes the 2026-11-27 warning at each of
//! 70%, 85% and 95% (Q5295): 70% still starts it, and the later thresholds no longer warn again.
//! A dismissal covers every window of the account that is at least half used at that moment, so
//! the card cannot come back by switching to the account's other window; a window that resets
//! starts fresh. Limits are enforced as before.
//! SEE-ALSO: packages/gx-chat-core/src/questions/account_wait.rs (`decorate_usage_warning`, the
//! card's dropdown), server/src/session_chat_notice/watchdog_store.rs (where the card joins the
//! chat), server/src/ghostex_cli/coordinator/usage_room.rs (the coordinator's own LOW line).

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::Duration,
};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{endpoint, launch, model::*, runtime, store};
use crate::{
    domain::{DomainRepository, DomainStateError},
    logging::{GxserverLogInput, LogLevel},
    notification_feed::{
        broadcast_notification_feed_changed,
        store::{
            account_notification_session_id, insert_notification_feed_row, NewNotificationFeedRow,
            ACCOUNT_NOTIFICATION_PROJECT_ID, NOTIFICATION_FEED_KIND_FAILED,
        },
    },
    server::AppState,
    session_chat_notice::{
        SessionChatTerminalNotice, SessionChatTerminalNoticeAction,
        SessionChatTerminalNoticeActionKind, SessionChatTerminalNoticeSeverity,
        SessionChatTerminalNoticeSource,
    },
};

/// The card's notice kind (gx-chat-core `USAGE_WARNING_KIND`).
pub(crate) const NOTICE_KIND: &str = "usageWarning";
/// The card's Not now.
pub(crate) const ACTION_DISMISS: &str = "dismissUsageWarning";
/// The bell row's account id prefix: the desktop turns a new one into a system notification
/// (apps/desktop/src/notification_feed/reset_banners.rs).
pub(crate) const BELL_ACCOUNT_PREFIX: &str = "low:";

const THRESHOLDS: [f64; 3] = [70.0, 85.0, 95.0];
const SHORT_RESET_HOURS: i64 = 1;
const TICK: Duration = Duration::from_secs(60);
const FIRST_TICK: Duration = Duration::from_secs(45);
const STATE_KEY: &str = "accounts.usageWarnings.v1";
/// Two reset timestamps within this span belong to the same usage window, not a new one, and a
/// stored episode waits this long past its anchored reset time before expiring on the clock alone.
const SAME_WINDOW_DRIFT_MINUTES: i64 = 30;
/// A live reading this far below the first threshold proves a warned window has actually reset,
/// even when a reset credit keeps the reset clock close to the old one.
const RESET_USED_PERCENT: f64 = 50.0;

/// What was already said about one account window (`<account id>|<window id>`).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
struct Episode {
    /// Above 0 once the bell and the phone heard about this window (they hear once per window).
    announced: f64,
    /// Above 0 once the warning was put away for this window, in every chat
    /// ([`WHOLE_WINDOW`]).
    dismissed: f64,
    /// Per-coordinator dismissals written before 2026-12-09; any entry now counts as put away for
    /// every chat on the account. Read only.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    coordinator_dismissed: BTreeMap<String, f64>,
    /// When the window resets (RFC3339), anchored when the episode starts so drift between
    /// readings never creates a new episode, while a real reset starts fresh.
    resets_at: Option<String>,
}

/// The Needs you item Ghostex keeps on a coordinator: which warning it is about, its tag and the
/// highest threshold it has shown.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
struct Item {
    /// `low:<episode>` or `out:<provider>`.
    about: String,
    tag: String,
    /// The highest threshold this to-do has shown (70, 85 or 95 for `low:`; 0 for `out:`).
    #[serde(default)]
    threshold: f64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct Saved {
    episodes: BTreeMap<String, Episode>,
    /// By coordinator (`<project>/<session>`).
    items: BTreeMap<String, Item>,
}

/// The card a coordinator shows now.
#[derive(Clone, Debug, PartialEq)]
struct Card {
    episode: String,
    threshold: f64,
    title: String,
    detail: String,
    facts: Value,
}

fn cards() -> &'static Mutex<HashMap<(String, String), Card>> {
    static CARDS: OnceLock<Mutex<HashMap<(String, String), Card>>> = OnceLock::new();
    CARDS.get_or_init(Default::default)
}

/// Serializes read-modify-write updates to `accounts.usageWarnings.v1` across the 60s tick,
/// `answer_dismiss` and to-do settlement hooks. When both are needed it is taken before `cards()`
/// (never the other way round), so a pass swaps in its cards before another pass can start.
fn state_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// CDXC:AgentProviders 2026-11-29 WHY:
/// GitHub #794: Claude Swap and Claude Code's `/usage` screen report `resetsAt` with seconds or
/// minute drift between polls (for example `13:59:59.8Z` vs `14:00:00.1Z` or `13:59:00Z`). Keying
/// episodes on `{id}|{window}|{resets_at}` treated every ~6-minute usage poll as a brand-new
/// episode, dropping and re-adding the Needs you to-do even after Done or an answer and bypassing
/// fixed-grid bucket boundaries when a reset sits on an hour or half-hour mark. Keying on
/// `{id}|{window}` alone and storing the anchored `resets_at` inside `Episode` absorbs drift
/// within `SAME_WINDOW_DRIFT_MINUTES` and still detects real resets via a reset-time jump, clock
/// expiry past grace, or a live reading dropping below `RESET_USED_PERCENT`.
fn episode_key(account_id: &str, window_id: &str) -> String {
    format!("{account_id}|{window_id}")
}

/// Normalizes a stored episode key (both current `{id}|{window}` and legacy 12.5.0
/// `{id}|{window}|{resets_at}`) to `{id}|{window}`.
fn canonical_episode_key(raw: &str) -> String {
    let mut parts = raw.splitn(3, '|');
    match (parts.next(), parts.next()) {
        (Some(account_id), Some(window_id)) => episode_key(account_id, window_id),
        _ => raw.to_string(),
    }
}

fn same_window(saved: Option<DateTime<Utc>>, live: Option<DateTime<Utc>>) -> bool {
    match (saved, live) {
        (Some(a), Some(b)) => (b - a).num_seconds().abs() <= SAME_WINDOW_DRIFT_MINUTES * 60,
        _ => true,
    }
}

fn episode_expired(episode: &Episode, now: DateTime<Utc>) -> bool {
    parse_time(episode.resets_at.as_deref())
        .is_some_and(|at| at + chrono::Duration::minutes(SAME_WINDOW_DRIFT_MINUTES) <= now)
}

/// What `dismissed` and `announced` hold once the warning was put away or announced for a window:
/// the top threshold, so a gxserver from before 2026-12-09 (which warned once per threshold) keeps
/// it quiet too after someone goes back to it.
const WHOLE_WINDOW: f64 = THRESHOLDS[2];

fn episode_dismissed(episode: &Episode) -> bool {
    episode.dismissed > 0.0 || episode.coordinator_dismissed.values().any(|t| *t > 0.0)
}

fn window_dismissed(saved: &Saved, ep_key: &str) -> bool {
    saved.episodes.get(ep_key).is_some_and(episode_dismissed)
}

fn episode_account(ep_key: &str) -> &str {
    ep_key.split('|').next().unwrap_or_default()
}

/// Puts the warning for `ep_key`'s account away in every chat until the window resets: that
/// episode, every other tracked window of the account, and every window its live reading has at
/// least half used (anchored at that window's own reset), so the card can't come back by moving
/// to the account's other window.
fn dismiss_account(saved: &mut Saved, ep_key: &str, snapshot: Option<&Snapshot>) {
    let account_id = episode_account(ep_key).to_string();
    saved.episodes.entry(ep_key.to_string()).or_default();
    if let Some(reading) = snapshot.and_then(|snapshot| {
        snapshot.accounts.iter().find(|d| {
            endpoint::account_id(d) == account_id && d.status == "ready" && d.usage_error.is_none()
        })
    }) {
        for window in reading.usage.iter().filter(|w| {
            w.model.is_none() && w.id != "spend" && w.used_percent >= RESET_USED_PERCENT
        }) {
            let episode = saved
                .episodes
                .entry(episode_key(&account_id, &window.id))
                .or_default();
            if episode.resets_at.is_none() {
                episode.resets_at = window.resets_at.clone();
            }
        }
    }
    let prefix = format!("{account_id}|");
    for (key, episode) in saved.episodes.iter_mut() {
        if key.starts_with(&prefix) {
            episode.dismissed = WHOLE_WINDOW;
        }
    }
}

/// Takes every coordinator's card about `account_id` down at once and republishes those chats.
fn remove_account_cards(state: &AppState, account_id: &str) {
    let removed: Vec<(String, String)> = cards()
        .lock()
        .ok()
        .map(|mut cards| {
            let keys: Vec<(String, String)> = cards
                .iter()
                .filter(|(_, card)| episode_account(&card.episode) == account_id)
                .map(|(key, _)| key.clone())
                .collect();
            for key in &keys {
                cards.remove(key);
            }
            keys
        })
        .unwrap_or_default();
    for (project_id, session_id) in removed {
        crate::server::republish_session_chat(state, &project_id, &session_id);
    }
}

/// Upgrades 12.5.0 state keyed by `{id}|{window}|{resets_at}` into `{id}|{window}` in place so
/// an already-open or already-dismissed to-do does not fire again on upgrade.
fn migrate_saved(saved: &mut Saved, now: DateTime<Utc>) {
    let has_legacy_episode = saved
        .episodes
        .keys()
        .any(|key| key.matches('|').count() >= 2);
    let has_legacy_item = saved.items.values().any(|item| {
        item.about
            .strip_prefix("low:")
            .is_some_and(|ep| ep.matches('|').count() >= 2 || item.threshold == 0.0)
    });
    if !has_legacy_episode && !has_legacy_item {
        return;
    }
    let mut merged: BTreeMap<String, Episode> = BTreeMap::new();
    for (raw_key, episode) in std::mem::take(&mut saved.episodes) {
        if episode_expired(&episode, now) {
            continue;
        }
        let key = canonical_episode_key(&raw_key);
        match merged.get_mut(&key) {
            None => {
                merged.insert(key, episode);
            }
            Some(existing) => {
                let existing_at = parse_time(existing.resets_at.as_deref());
                let incoming_at = parse_time(episode.resets_at.as_deref());
                if same_window(existing_at, incoming_at) {
                    existing.announced = existing.announced.max(episode.announced);
                    existing.dismissed = existing.dismissed.max(episode.dismissed);
                    for (coord, threshold) in episode.coordinator_dismissed {
                        let entry = existing.coordinator_dismissed.entry(coord).or_insert(0.0);
                        *entry = entry.max(threshold);
                    }
                    if incoming_at > existing_at {
                        existing.resets_at = episode.resets_at;
                    }
                } else if incoming_at > existing_at {
                    *existing = episode;
                }
            }
        }
    }
    saved.episodes = merged;
    for item in saved.items.values_mut() {
        if let Some(raw_ep) = item.about.strip_prefix("low:") {
            let canonical = canonical_episode_key(raw_ep);
            item.about = format!("low:{canonical}");
            if item.threshold == 0.0 {
                let inferred = saved
                    .episodes
                    .get(&canonical)
                    .map(|episode| episode.announced)
                    .unwrap_or(0.0)
                    .max(THRESHOLDS[0]);
                item.threshold = inferred;
            }
        }
    }
}

/// Drops episodes whose window has expired or reset according to `snapshot`, returning their keys
/// so stale `saved.items` entries from the old window are cleared before reconciling the new one.
fn detect_resets(saved: &mut Saved, snapshot: &Snapshot, now: DateTime<Utc>) -> HashSet<String> {
    let mut reset = HashSet::new();
    saved.episodes.retain(|key, episode| {
        if episode_expired(episode, now) {
            reset.insert(key.clone());
            return false;
        }
        let Some((account_id, window_id)) = key.split_once('|') else {
            return true;
        };
        let live_window = snapshot
            .accounts
            .iter()
            .find(|d| {
                endpoint::account_id(d) == account_id
                    && d.status == "ready"
                    && d.usage_error.is_none()
            })
            .and_then(|d| d.usage.iter().find(|w| w.id == window_id));
        if let Some(window) = live_window {
            let jumped = !same_window(
                parse_time(episode.resets_at.as_deref()),
                parse_time(window.resets_at.as_deref()),
            );
            if jumped || window.used_percent < RESET_USED_PERCENT {
                reset.insert(key.clone());
                return false;
            }
        }
        true
    });
    for item in saved.items.values() {
        if let Some(ep) = item.about.strip_prefix("low:") {
            if !saved.episodes.contains_key(ep) {
                reset.insert(ep.to_string());
            }
        }
    }
    reset
}

/// Records that the user settled (Done, Dismiss or answered) a usage-warning to-do: like Not now,
/// it puts the warning away for that account in every chat until the window resets, and the other
/// coordinators' to-dos about it go with the next pass, run at once.
pub(crate) fn note_todo_settled(
    state: &AppState,
    db: &Connection,
    project_id: &str,
    session_id: &str,
    tag: &str,
) {
    let item_key = format!("{project_id}/{session_id}");
    let account_id = {
        let _guard = state_lock();
        let mut saved = read_saved(db);
        migrate_saved(&mut saved, Utc::now());
        let Some(item) = saved.items.get(&item_key).cloned() else {
            return;
        };
        if !item.tag.eq_ignore_ascii_case(tag) {
            return;
        }
        let Some(ep_key) = item.about.strip_prefix("low:") else {
            return;
        };
        dismiss_account(&mut saved, ep_key, Some(&runtime::current_snapshot()));
        write_saved(db, &saved);
        episode_account(ep_key).to_string()
    };
    remove_account_cards(state, &account_id);
    refresh_now(state);
}

/// Undoes a dismissal recorded by [`note_todo_settled`] when the user presses Undo on a dismissed
/// to-do: the warning about that account shows again (in every chat, as the dismissal hid it).
pub(crate) fn note_todo_restored(
    state: &AppState,
    db: &Connection,
    project_id: &str,
    session_id: &str,
    tag: &str,
) {
    let item_key = format!("{project_id}/{session_id}");
    {
        let _guard = state_lock();
        let mut saved = read_saved(db);
        migrate_saved(&mut saved, Utc::now());
        let Some(item) = saved.items.get(&item_key).cloned() else {
            return;
        };
        if !item.tag.eq_ignore_ascii_case(tag) {
            return;
        }
        let Some(ep_key) = item.about.strip_prefix("low:") else {
            return;
        };
        let prefix = format!("{}|", episode_account(ep_key));
        for (key, episode) in saved.episodes.iter_mut() {
            if key.starts_with(&prefix) {
                episode.dismissed = 0.0;
                episode.coordinator_dismissed.clear();
            }
        }
        write_saved(db, &saved);
    }
    refresh_now(state);
}

fn read_saved(db: &Connection) -> Saved {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [STATE_KEY],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|raw| serde_json::from_str(&raw).ok())
    .unwrap_or_default()
}

fn write_saved(db: &Connection, saved: &Saved) {
    let Ok(raw) = serde_json::to_string(saved) else {
        return;
    };
    let _ = db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        rusqlite::params![STATE_KEY, raw, Utc::now().to_rfc3339()],
    );
}

fn log(state: &AppState, level: LogLevel, event: &str, error: Option<String>, details: Value) {
    let _ = state.logger.log(GxserverLogInput {
        level,
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error,
        details: Some(details),
    });
}

/// The coordinator's card, when it has one showing (`resolve_session_chat_terminal_notice`).
pub(crate) fn card(project_id: &str, session_id: &str) -> Option<SessionChatTerminalNotice> {
    let card = cards()
        .lock()
        .ok()?
        .get(&(project_id.to_string(), session_id.to_string()))?
        .clone();
    Some(warning_notice(card))
}

/// A simulated card (`simulate`), which takes its session's card over whatever else it would
/// show: it exists only when a test asked for it, and a test server's agent has no login, so its
/// own start-failure card would otherwise always win.
pub(crate) fn simulated_card(
    project_id: &str,
    session_id: &str,
) -> Option<SessionChatTerminalNotice> {
    match simulated()
        .lock()
        .ok()?
        .get(&(project_id.to_string(), session_id.to_string()))?
        .clone()
    {
        Simulated::Warning(card) => Some(warning_notice(card)),
        Simulated::NoRoom(wait) => {
            let mut notice = SessionChatTerminalNotice::new(
                crate::session_chat_notice::SESSION_CHAT_NOTICE_USAGE_LIMIT,
                SessionChatTerminalNoticeSeverity::Warning,
                SessionChatTerminalNoticeSource::Watchdog,
                "You've hit your limit",
            );
            // The same limit on every read: a coordinator's card goes by when it was seen, and a new
            // time each read made it a new card every few seconds.
            if let Some(since) = wait["since"].as_str() {
                notice.detected_at = since.to_string();
            }
            notice.account_wait = Some(wait);
            Some(notice)
        }
    }
}

fn warning_notice(card: Card) -> SessionChatTerminalNotice {
    let mut notice = SessionChatTerminalNotice::new(
        NOTICE_KIND,
        SessionChatTerminalNoticeSeverity::Warning,
        SessionChatTerminalNoticeSource::Watchdog,
        card.title,
    )
    .with_detail(card.detail)
    .with_actions(vec![SessionChatTerminalNoticeAction {
        id: ACTION_DISMISS.to_string(),
        label: "Not now".to_string(),
        kind: SessionChatTerminalNoticeActionKind::RestartAgent,
        send: None,
    }])
    .with_input_blocking(false);
    notice.usage_warning = Some(card.facts);
    notice
}

/// A card a test server shows on any session without a single real account
/// (`/api/agentAccounts` `usageWarningSimulate`), in memory only, until `clear` or a restart.
///
/// CDXC:AgentProviders 2026-11-27 WHY: both account cards need account readings, and a test
/// server has no logins (it runs with a HOME of its own), so neither could be checked or
/// screenshotted outside the user's own app. Like `resetWatch`'s `simulate`, this builds made-up
/// accounts and runs the real wording on them: `warning_card` for the early warning and
/// `limit_wait::describe_in_pool` for the no-room card. It never reads or changes a saved
/// account, a session's account or any login. Since 2026-12-03 the made-up accounts are the five
/// Claude accounts m7-arch had when the user saw "# isn't signed in" (see `made_up_accounts`).
#[derive(Clone)]
enum Simulated {
    Warning(Card),
    NoRoom(Value),
}

fn simulated() -> &'static Mutex<HashMap<(String, String), Simulated>> {
    static SIMULATED: OnceLock<Mutex<HashMap<(String, String), Simulated>>> = OnceLock::new();
    SIMULATED.get_or_init(Default::default)
}

/// Made-up Claude accounts, as m7-arch had them on 2026-12-03: MS (slot 2, the session's) at
/// `used`% of its week with its Fable window full; ST (slot 1, automatic) at 55% of its week with
/// its Fable window full; 70 (slot 3, automatic) signed in with its usage unreadable while its
/// token renews; 71 synced from another computer and turned off here; SP synced and marked as not
/// used on this computer. Names come from `name`, so a test of the email fallback blanks it.
fn made_up_accounts(used: f64, now: DateTime<Utc>) -> (Registry, Snapshot, String) {
    let window = |id: &str, label: &str, used: f64, hours: i64, model: Option<&str>| UsageWindow {
        id: id.to_string(),
        label: label.to_string(),
        used_percent: used,
        limit_window_seconds: None,
        resets_at: Some((now + chrono::Duration::hours(hours)).to_rfc3339()),
        model: model.map(str::to_string),
    };
    // (name, slot, email, status, usage error, saved fields, windows)
    let made_up = [
        (
            "MS",
            "2",
            "made-up-ms@example.com",
            "ready",
            None,
            json!({ "eligible": true }),
            vec![
                window("sevenDay", "7d", used, 52, None),
                window("fable", "7d", 100.0, 52, Some("Fable")),
            ],
        ),
        (
            "ST",
            "1",
            "made-up-st@example.com",
            "ready",
            None,
            json!({ "eligible": true }),
            vec![
                window("sevenDay", "7d", 55.0, 95, None),
                window("fable", "7d", 100.0, 95, Some("Fable")),
            ],
        ),
        (
            "70",
            "3",
            "made-up-70@example.com",
            "ready",
            Some("The login is renewing its token."),
            json!({ "eligible": true }),
            Vec::new(),
        ),
        (
            "71",
            "",
            "made-up-71@example.com",
            "disabled",
            None,
            json!({ "eligible": false, "userDisabled": true,
                    "synced": { "from": "Made-up MacBook", "number": "3", "email": "made-up-71@example.com" } }),
            Vec::new(),
        ),
        (
            "SP",
            "",
            "made-up-sp@example.com",
            "unavailable",
            None,
            json!({ "eligible": false, "signInIgnored": true,
                    "synced": { "from": "Made-up MacBook", "number": "2", "email": "made-up-sp@example.com" } }),
            Vec::new(),
        ),
    ];
    let mut registry = Registry::default();
    let mut snapshot = Snapshot {
        fetched_at: Some(std::time::Instant::now()),
        ..Snapshot::default()
    };
    for (name, slot, email, status, usage_error, fields, usage) in made_up {
        let found = DiscoveredAccount {
            provider: Provider::Claude,
            selector: slot.to_string(),
            identity: format!("{email}:made-up-organization"),
            name: email.to_string(),
            email: email.to_string(),
            status: status.to_string(),
            shared_history: false,
            usage,
            reset_credits: None,
            reset_credit_details: None,
            reset_credits_error: None,
            usage_updated_at: Some(now.to_rfc3339()),
            usage_error: usage_error.map(str::to_string),
            usage_stale: false,
            plan: None,
            login_ends_at: None,
            long_token: false,
        };
        let mut saved = json!({
            "id": endpoint::account_id(&found),
            "provider": "claude",
            "selector": slot,
            "identity": found.identity,
            "name": name,
            "indicator": name,
            "color": "",
            "sharedHistory": false,
        });
        if let (Some(saved), Some(fields)) = (saved.as_object_mut(), fields.as_object()) {
            saved.extend(fields.clone());
        }
        if let Ok(saved) = serde_json::from_value::<SavedAccount>(saved) {
            registry.accounts.push(saved);
        }
        // An account synced from another computer has no slot here, so this computer reads none.
        if !slot.is_empty() {
            snapshot.accounts.push(found);
        }
    }
    let current = snapshot
        .accounts
        .first()
        .map(endpoint::account_id)
        .unwrap_or_default();
    (registry, snapshot, current)
}

/// Two made-up resets, for all usage or only for Fable.
fn made_up_resets(kind: &str, now: DateTime<Utc>) -> Vec<ResetCredit> {
    let fable = kind == "fable";
    let clears: &[&str] = if fable {
        &["seven_day_overage_included"]
    } else {
        &["five_hour", "seven_day", "seven_day_overage_included"]
    };
    [3, 20]
        .map(|days| ResetCredit {
            id: "made-up-reset".to_string(),
            expires_at: Some((now + chrono::Duration::days(days)).to_rfc3339()),
            note: None,
            paused: false,
            requires_limit: false,
            clears: Some(clears.iter().map(|name| name.to_string()).collect()),
            scope: fable.then(|| "Fable".to_string()),
        })
        .to_vec()
}

/// `/api/agentAccounts` `usageWarningSimulate`: `projectId`, `sessionId`, `card` (`warning`,
/// `noRoom` or `clear`) and, for `warning`, an optional `usedPercent` (87 by default).
pub(crate) fn simulate(
    state: &AppState,
    params: &serde_json::Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .ok_or_else(|| DomainStateError::bad_request(format!("{key} is required.")))
    };
    let key = (text("projectId")?, text("sessionId")?);
    let kind = text("card")?;
    let now = Utc::now();
    let used = params
        .get("usedPercent")
        .and_then(Value::as_f64)
        .unwrap_or(87.0)
        .clamp(70.0, 99.0);
    // `model`: the session's model (Opus by default, as the coordinator the user saw ran);
    // `unnamed`: blank every short name, to see the email fallback.
    let model = params
        .get("model")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| "opus[1m]".to_string());
    // `reset`: a made-up reset on ST, `all` for one of all its usage or `fable`; `full`: ST's week is
    // out too, as when no account is left; `threads`: how many stop with the coordinator.
    let unnamed = params.get("unnamed").and_then(Value::as_bool) == Some(true);
    let full = params.get("full").and_then(Value::as_bool) == Some(true);
    let threads = params.get("threads").and_then(Value::as_u64).unwrap_or(2) as usize;
    let reset = params.get("reset").and_then(Value::as_str);
    let made_up = |used: f64| {
        let (mut registry, mut snapshot, current) = made_up_accounts(used, now);
        if let Some(other) = snapshot.accounts.get_mut(1) {
            if full {
                other.usage[0].used_percent = 100.0;
            }
            if let Some(kind) = reset {
                other.reset_credit_details = Some(made_up_resets(kind, now));
                other.reset_credits = Some(2);
            }
        }
        if unnamed {
            for account in &mut registry.accounts {
                account.name.clear();
                account.indicator.clear();
            }
        }
        (registry, snapshot, current)
    };
    let (registry, snapshot, current) = made_up(used);
    let mut can_take_over = None;
    let next = match kind.as_str() {
        "warning" => {
            let reading = snapshot
                .accounts
                .first()
                .ok_or_else(|| DomainStateError::bad_request("No made-up account was built."))?;
            let low = low(reading, now, |_| false)
                .ok_or_else(|| DomainStateError::bad_request("usedPercent is under 70."))?;
            // Whether the real pass would warn at all: it doesn't while another account can take over.
            can_take_over = Some(another_can_take_over(
                &registry,
                &snapshot,
                Provider::Claude,
                &current,
                Some(model.as_str()).filter(|model| !model.is_empty()),
                None,
            ));
            Some(Simulated::Warning(warning_card(
                &registry,
                &snapshot,
                Provider::Claude,
                &current,
                (true, threads),
                &low,
                Some(model.as_str()).filter(|model| !model.is_empty()),
                None,
                now,
            )))
        }
        "noRoom" => {
            let (registry, snapshot, current) = made_up(100.0);
            let mut wait = super::limit_wait::describe_in_pool(
                &registry,
                &snapshot,
                Provider::Claude,
                Some(&current),
                &model,
                None,
                None,
                None,
                now,
            );
            wait["since"] = json!(now.to_rfc3339());
            Some(Simulated::NoRoom(wait))
        }
        "clear" => None,
        _ => {
            return Err(DomainStateError::bad_request(
                "card is warning, noRoom or clear.",
            ))
        }
    };
    let shown = match &next {
        Some(Simulated::Warning(card)) => {
            json!({ "title": card.title, "detail": card.detail, "facts": card.facts, "anotherCanTakeOver": can_take_over })
        }
        Some(Simulated::NoRoom(wait)) => json!({ "accountWait": wait }),
        None => json!({ "cleared": true }),
    };
    if let Ok(mut simulated) = simulated().lock() {
        match next {
            Some(card) => {
                simulated.insert(key.clone(), card);
            }
            None => {
                simulated.remove(&key);
            }
        }
    }
    crate::server::republish_session_chat(state, &key.0, &key.1);
    Ok(shown)
}

/// Takes a made-up warning off its chat; false when there was none.
fn drop_simulated(state: &AppState, project_id: &str, session_id: &str) -> bool {
    let dropped = simulated().lock().ok().and_then(|mut simulated| {
        let key = (project_id.to_string(), session_id.to_string());
        matches!(simulated.get(&key), Some(Simulated::Warning(_)))
            .then(|| simulated.remove(&key))
            .flatten()
    });
    if dropped.is_some() {
        crate::server::republish_session_chat(state, project_id, session_id);
    }
    dropped.is_some()
}

/// The menu may still be open after a dismissal or a change of account, model or credit.
fn matches_offer(offer: &Value, answer: &serde_json::Map<String, Value>) -> bool {
    ["accountId", "creditId", "requestId"].iter().all(|&key| {
        offer[key].as_str().is_some_and(|value| {
            !value.is_empty() && answer.get(key).and_then(Value::as_str) == Some(value)
        })
    })
}

/// The menu's Use a reset (`kind: "useReset"` with `accountId`, `creditId` and `requestId`): the
/// Usage panel's own claim, then the warning is looked at again. A reset that was not used is an
/// error with its reason. On a made-up card nothing is claimed.
pub(crate) fn answer_use_reset(
    state: &AppState,
    params: &serde_json::Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let key = (text("projectId"), text("sessionId"));
    if drop_simulated(state, &key.0, &key.1) {
        return Ok(json!({ "outcome": "success", "message": "" }));
    }
    let changed = || DomainStateError {
        code: "invalidState",
        message: "The usage warning changed. No reset was used.".to_string(),
    };
    // Re-evaluate the offer using the latest local readings and session choices. Never
    // hold the warning lock while the claim talks to the provider.
    let snapshot = runtime::current_snapshot();
    if snapshot.fetched_at.is_none() {
        return Err(changed());
    }
    pass_with_snapshot(state, &snapshot, Utc::now())?;
    if !cards().lock().ok().is_some_and(|cards| {
        cards
            .get(&key)
            .is_some_and(|card| matches_offer(&card.facts["reset"], params))
    }) {
        return Err(changed());
    }
    let mut request = serde_json::Map::new();
    request.insert("id".to_string(), json!(text("accountId")));
    for key in ["creditId", "requestId"] {
        request.insert(key.to_string(), json!(text(key)));
    }
    let result = super::reset_claim::redeem(state, &request)?;
    refresh_now(state);
    Ok(result)
}

/// The card's Not now: the warning about that account is put away in every chat (cards and
/// to-dos) until its window resets.
pub(crate) async fn answer_dismiss(
    state: &AppState,
    params: &serde_json::Map<String, Value>,
) -> Result<(), DomainStateError> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let (project_id, session_id) = (text("projectId"), text("sessionId"));
    if drop_simulated(state, &project_id, &session_id) {
        return Ok(());
    }
    let account_id = {
        // `state_lock` before `cards()`, the order `pass_with_snapshot` takes them in.
        let _guard = state_lock();
        let Some(card) = cards().lock().ok().and_then(|cards| {
            cards
                .get(&(project_id.clone(), session_id.clone()))
                .cloned()
        }) else {
            return Ok(());
        };
        let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
        let mut saved = read_saved(&db);
        migrate_saved(&mut saved, Utc::now());
        let episode_id = canonical_episode_key(&card.episode);
        dismiss_account(&mut saved, &episode_id, Some(&runtime::current_snapshot()));
        write_saved(&db, &saved);
        episode_account(&episode_id).to_string()
    };
    remove_account_cards(state, &account_id);
    // The to-dos about it (this coordinator's and every other's) go with this pass.
    refresh_now(state);
    Ok(())
}

pub(crate) fn start(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut delay = FIRST_TICK;
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(delay) => {}
            }
            delay = TICK;
            let pass_state = state.clone();
            match tokio::task::spawn_blocking(move || pass(&pass_state)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => log(
                    &state,
                    LogLevel::Warn,
                    "accountUsageWarningFailed",
                    Some(error.message),
                    json!({}),
                ),
                Err(join) => log(
                    &state,
                    LogLevel::Error,
                    "accountUsageWarningPanicked",
                    Some(join.to_string()),
                    json!({}),
                ),
            }
        }
    });
}

/// CDXC:AgentProviders 2026-12-05 WHY:
/// The cards were only rebuilt by the minute tick, so after the user switched the Win PM coordinator off the account its "is at 75% of its week" card named, the card kept naming the old account until the next pass came round (and longer while the switch itself was still settling). A session that moves to another account now reruns the pass at once: the card goes, or updates to what is still true (a thread left on the old account keeps it, worded for that thread).
/// At most one refresh waits at a time: one asked for while another waits is served by it.
pub(crate) fn refresh_now(state: &AppState) {
    static QUEUED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if QUEUED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let state = state.clone();
    std::thread::spawn(move || {
        // Cleared before the pass reads anything, so a move made while it runs queues another.
        QUEUED.store(false, std::sync::atomic::Ordering::SeqCst);
        if let Err(error) = pass(&state) {
            log(
                &state,
                LogLevel::Warn,
                "accountUsageWarningFailed",
                Some(error.message),
                json!({}),
            );
        }
    });
}

/// How close one account is to out, read off its shared windows.
#[derive(Clone, Debug)]
struct Low {
    window_id: String,
    /// "week" for 7d, "5-hour window", or the window's own label.
    window_words: String,
    percent: f64,
    threshold: f64,
    resets_at: Option<DateTime<Utc>>,
}

fn parse_time(text: Option<&str>) -> Option<DateTime<Utc>> {
    text.and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.with_timezone(&Utc))
}

/// The fullest window of `account` that counts, at or past the first threshold and under 100%,
/// leaving out the windows `skip` names (put away until they reset).
fn low(
    account: &DiscoveredAccount,
    now: DateTime<Utc>,
    skip: impl Fn(&str) -> bool,
) -> Option<Low> {
    if account.status != "ready" || account.usage_error.is_some() {
        return None;
    }
    account
        .usage
        .iter()
        .filter(|w| w.model.is_none() && w.id != "spend")
        .filter(|w| w.used_percent < 100.0)
        .filter(|w| !skip(&w.id))
        .filter_map(|w| {
            let resets_at = parse_time(w.resets_at.as_deref());
            if w.label == "5h"
                && resets_at.is_some_and(|at| at - now < chrono::Duration::hours(SHORT_RESET_HOURS))
            {
                return None;
            }
            let threshold = THRESHOLDS
                .iter()
                .copied()
                .filter(|t| w.used_percent >= *t)
                .fold(None, |_, t| Some(t))?;
            Some(Low {
                window_id: w.id.clone(),
                window_words: match w.label.as_str() {
                    "7d" => "week".to_string(),
                    "5h" => "5-hour window".to_string(),
                    other => format!("{other} window"),
                },
                percent: w.used_percent,
                threshold,
                resets_at,
            })
        })
        .max_by(|a, b| a.percent.total_cmp(&b.percent))
}

/// Whether another automatic account of `provider` could take over now: a trusted reading under
/// 100% in every window that counts for `model` (only shared windows when it is unknown).
fn another_can_take_over(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    current: &str,
    model: Option<&str>,
    pool: Option<&[String]>,
) -> bool {
    registry
        .accounts
        .iter()
        .filter(|a| {
            a.provider == provider
                && a.id != current
                && a.takes_chats()
                && super::workspace_pool::in_pool(&a.id, pool)
        })
        .any(|a| {
            snapshot.accounts.iter().any(|d| {
                endpoint::account_id(d) == a.id
                    && d.status == "ready"
                    && d.usage_error.is_none()
                    && super::recovery::reading_time(d).is_some()
                    && !d.usage.is_empty()
                    && d.limits()
                        .filter(|w| super::autopilot::window_applies_to_model(w, model))
                        .all(|w| w.used_percent < 100.0)
            })
        })
}

/// The model whose windows decide whether another account has room for `session`: the one it was
/// started with. `None` (shared windows only) when that is unknown, or when it runs Fable and
/// Fable falling back to Opus is on, since a Fable session then carries on on any account with
/// room (model_fallback.rs).
fn room_model(state: &AppState, provider: Provider, session: &Value) -> Option<String> {
    let model = session_model(session)?;
    let fable_falls_back = provider == Provider::Claude
        && model.to_ascii_lowercase().contains("fable")
        && super::model_fallback::enabled(state);
    (!fable_falls_back).then_some(model)
}

/// The model `session` was started with.
fn session_model(session: &Value) -> Option<String> {
    [
        "/runtimeSettings/agentModelPin/model",
        "/runtimeSettings/agentModel",
        "/runtimeSettings/model",
    ]
    .iter()
    .find_map(|pointer| session.pointer(pointer).and_then(Value::as_str))
    .map(str::trim)
    .filter(|model| !model.is_empty())
    .map(str::to_string)
}

fn provider_label(provider: Provider) -> &'static str {
    provider.label()
}

/// The account as every surface of this warning names it: its short name, else its email
/// (`SavedAccount::display_name`, CDXC:AgentProviders 2026-12-03).
fn account_name(registry: &Registry, id: &str) -> String {
    registry
        .accounts
        .iter()
        .find(|a| a.id == id)
        .map(SavedAccount::display_name)
        .unwrap_or_else(|| "another account".to_string())
}

/// `name` as the words gxserver writes show it: emails masked while Settings hides them (the
/// chat masks the facts' names itself).
fn shown(name: &str) -> String {
    if crate::session_chat_notice::account_emails_hidden() {
        ghostex_gx_core::mask_account_text(name)
    } else {
        name.to_string()
    }
}

fn join_names(names: &[String]) -> String {
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// Why each other account can't take over, in one sentence, from the no-room card's own facts.
fn blocked_sentence(blocked: &[Value]) -> String {
    let names = |why: &str| -> Vec<String> {
        blocked
            .iter()
            .filter(|entry| entry["why"] == why)
            .filter(|entry| why != "manual" || entry["room"] == true)
            .filter_map(|entry| entry["account"].as_str().map(shown))
            .collect()
    };
    let mut parts = Vec::new();
    let are = |names: &[String]| if names.len() == 1 { "isn't" } else { "aren't" };
    let signed_out = names("signIn");
    if !signed_out.is_empty() {
        parts.push(format!(
            "{} {} signed in on this computer",
            join_names(&signed_out),
            are(&signed_out)
        ));
    }
    let off = names("off");
    if !off.is_empty() {
        parts.push(format!(
            "{} {} turned off here",
            join_names(&off),
            if off.len() == 1 { "is" } else { "are" }
        ));
    }
    // "ST's Fable limit is full": the window, as the no-room card names it.
    for entry in blocked.iter().filter(|entry| entry["why"] == "full") {
        let Some(account) = entry["account"].as_str().map(shown) else {
            continue;
        };
        parts.push(match entry["limit"].as_str() {
            Some(limit) => format!("{account}\u{2019}s {limit} limit is full"),
            None => format!("{account} is full"),
        });
    }
    let unread = names("unread");
    if !unread.is_empty() {
        parts.push(format!(
            "{} {} no usage reading right now",
            join_names(&unread),
            if unread.len() == 1 { "has" } else { "have" }
        ));
    }
    let manual = names("manual");
    if !manual.is_empty() {
        parts.push(format!(
            "{} {} room but {} manual only",
            join_names(&manual),
            if manual.len() == 1 { "has" } else { "have" },
            if manual.len() == 1 { "is" } else { "are" }
        ));
    }
    match parts.split_last() {
        None => "No other account can take over on this computer".to_string(),
        // Every part starts with an account's name, kept as the user wrote it (never "Made-up@…").
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{}, and {last}", rest.join(", ")),
    }
}

fn local_clock(at: DateTime<Utc>) -> String {
    crate::clock_text::moment(&at.with_timezone(&chrono::Local), "%a %-d %b, {time}")
}

/// The no-room card's facts for `current`: why each other account can't take over, counting the
/// windows of `model` (`room_model`).
fn blocked_facts(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    current: &str,
    model: Option<&str>,
    pool: Option<&[String]>,
    now: DateTime<Utc>,
) -> Vec<Value> {
    let wait = super::limit_wait::describe_for_model(
        registry, snapshot, provider, current, model, pool, now,
    );
    wait["blocked"].as_array().cloned().unwrap_or_default()
}

/// One running session's agent account: provider and account id.
fn session_account(
    state: &AppState,
    repository: &DomainRepository<'_>,
    registry: &Registry,
    session: &Value,
) -> Option<(Provider, String)> {
    let project = repository
        .get_project(session["projectId"].as_str()?)
        .ok()
        .flatten()?;
    let provider = launch::provider(&project, session)?;
    if launch::session_uses_own_login(provider, session) {
        return None;
    }
    let id = super::session_identity::display_account_id(
        registry,
        provider,
        session,
        &state.paths.home_dir,
    )?;
    Some((provider, id.to_string()))
}

/// A thread or coordinator waiting at its limit with no account to move to (limit_wait.rs).
fn out_of_usage(session: &Value) -> Option<&Value> {
    let wait = session.pointer("/runtimeSettings/accountRecovery/accountWait")?;
    (wait["provider"].as_str().is_some_and(|p| !p.is_empty()) && wait["mode"].is_null())
        .then_some(wait)
}

/// The warning card for `id`: its title, its sentence and the facts the dropdown is built from.
#[allow(clippy::too_many_arguments)]
fn warning_card(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    id: &str,
    (on_it, threads_that_stop): (bool, usize),
    low: &Low,
    model: Option<&str>,
    pool: Option<&[String]>,
    now: DateTime<Utc>,
) -> Card {
    let episode = episode_key(id, &low.window_id);
    let name = account_name(registry, id);
    let account = shown(&name);
    let blocked = blocked_facts(registry, snapshot, provider, id, model, pool, now);
    let title = format!(
        "{} {account} is at {}% of its {}",
        provider_label(provider),
        low.percent.floor(),
        low.window_words
    );
    let until = low
        .resets_at
        .map(|at| format!(" until {}", local_clock(at)))
        .unwrap_or_default();
    let impact = match (on_it, threads_that_stop) {
        (false, 0) => "At 100%, the threads continue on another model.".to_string(),
        (true, 0) => format!("At 100%, this coordinator pauses{until}."),
        (true, 1) => format!("At 100%, this coordinator and 1 thread pause{until}."),
        (true, n) => format!("At 100%, this coordinator and {n} threads pause{until}."),
        (false, 1) => format!("At 100%, 1 thread pauses{until}."),
        (false, n) => format!("At 100%, {n} threads pause{until}."),
    };
    let detail = format!("{}. {impact}", blocked_sentence(&blocked));
    Card {
        episode,
        threshold: low.threshold,
        title,
        detail,
        facts: json!({
            "provider": provider.id(),
            "accountId": id,
            "account": name,
            "usedPercent": low.percent,
            "threshold": low.threshold,
            "resetsAt": low.resets_at.map(|at| at.to_rfc3339()),
            "window": low.window_words,
            "coordinator": on_it,
            // How many of its threads stop with the account.
            "threads": threads_that_stop,
            "blocked": blocked,
            "reset": useful_reset(registry, snapshot, provider, id, low, model, pool, now),
        }),
    }
}

/// The saved reset the card's menu offers, if one would really help now.
///
/// CDXC:AgentProviders 2027-01-02 DECISION:
/// User, picking the quiet mark for this warning: "keep the menu with multiple things there / 1 of them should be use a reset but only when the resets available for one of my claude accounts is relevant (like if fable isn't out then don't suggest a fable reset because it would be useless to use it, but if i have a non-fable reset u can suggest that one for example". Another account whose limits are out comes first, when the reset clears every limit that stops this model there (the shared rule, autopilot_reset.rs `fit` and `frees`); else the account that runs low, when a reset for all its usage clears the limit it runs into and can be used before it is out. Only the person's own press spends it (answer_http.rs `useReset`).
#[allow(clippy::too_many_arguments)]
fn useful_reset(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    current: &str,
    low: &Low,
    model: Option<&str>,
    pool: Option<&[String]>,
    now: DateTime<Utc>,
) -> Option<Value> {
    use super::autopilot_reset::{current_reading, fit, frees};
    use ghostex_gx_protocol::limit_resets::{names_limit, ResetFit};
    if provider != Provider::Claude
        || !snapshot
            .accounts
            .iter()
            .any(|d| endpoint::account_id(d) == current && current_reading(d, now))
    {
        return None;
    }
    let usable = |credit: &&ResetCredit| {
        !credit.paused
            && parse_time(credit.expires_at.as_deref()).is_none_or(|expires| expires > now)
    };
    let soonest = |a: &&ResetCredit, b: &&ResetCredit| {
        let at = |credit: &ResetCredit| {
            parse_time(credit.expires_at.as_deref()).unwrap_or(DateTime::<Utc>::MAX_UTC)
        };
        at(a).cmp(&at(b))
    };
    let mut best: Option<(bool, DateTime<Utc>, Value)> = None;
    for saved in registry.accounts.iter().filter(|a| {
        a.provider == provider
            && (a.id == current || (a.takes_chats() && super::workspace_pool::in_pool(&a.id, pool)))
    }) {
        let Some(reading) = snapshot.accounts.iter().find(|d| {
            endpoint::account_id(d) == saved.id
                && current_reading(d, now)
                && d.reset_credits_error.is_none()
        }) else {
            continue;
        };
        let credits = reading.reset_credit_details.as_deref().unwrap_or(&[]);
        let is_current = saved.id == current;
        let stops: Vec<&UsageWindow> = reading
            .limits()
            .filter(|w| super::autopilot::window_applies_to_model(w, model))
            .filter(|w| {
                if is_current {
                    w.id == low.window_id
                } else {
                    w.used_percent >= 100.0
                }
            })
            .collect();
        // It lifts by itself within half an hour: nothing worth a reset.
        let lifts_at = stops
            .iter()
            .filter_map(|w| parse_time(w.resets_at.as_deref()))
            .max();
        if stops.is_empty() || lifts_at.is_some_and(|at| at <= now + chrono::Duration::minutes(30))
        {
            continue;
        }
        let helps = |credit: &&ResetCredit| {
            frees(credit, &stops)
                && if is_current {
                    credit.scope.is_none() && !credit.requires_limit
                } else {
                    fit(reading, credit) == ResetFit::Helps
                }
        };
        let Some(credit) = credits.iter().filter(usable).filter(helps).min_by(soonest) else {
            continue;
        };
        let left = credits.iter().filter(usable).count();
        let clears: Vec<&str> = reading
            .limits()
            .filter(|w| match &credit.clears {
                Some(names) => names
                    .iter()
                    .any(|name| names_limit(name, &w.id, w.model.as_deref())),
                None => w.model.is_none(),
            })
            .map(|w| w.model.as_deref().unwrap_or(&w.label))
            .collect();
        let expires = parse_time(credit.expires_at.as_deref()).unwrap_or(DateTime::<Utc>::MAX_UTC);
        let offer = json!({
            "accountId": saved.id,
            "account": saved.display_name(),
            "creditId": credit.id,
            "requestId": reset_request_id(&saved.id, &credit.id, left, lifts_at),
            "scope": credit.scope,
            "clears": clears,
            "leftAfter": left.saturating_sub(1),
        });
        if best
            .as_ref()
            .is_none_or(|(current, at, _)| (is_current, expires) < (*current, *at))
        {
            best = Some((is_current, expires, offer));
        }
    }
    best.map(|(_, _, offer)| offer)
}

/// The claim's idempotency key, the same for as long as the card offers the same reset, so an
/// answer sent again after a lost reply can never spend a second one.
fn reset_request_id(
    account_id: &str,
    credit_id: &str,
    left: usize,
    lifts_at: Option<DateTime<Utc>>,
) -> String {
    use sha2::{Digest, Sha256};
    let hour = lifts_at.map_or(0, |at| (at.timestamp() + 1800) / 3600);
    let hash = Sha256::digest(format!("{account_id}|{credit_id}|{left}|{hour}"));
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash[..16]);
    uuid::Builder::from_random_bytes(bytes)
        .into_uuid()
        .to_string()
}

/// How many of `threads` on account `id` really stop when it runs out: a thread whose list has
/// another model with room goes on with that one (next_model.rs).
fn threads_that_stop(
    state: &AppState,
    repository: &DomainRepository<'_>,
    registry: &Registry,
    snapshot: &Snapshot,
    threads: &[Value],
    (provider, id, window_id): (Provider, &str, &str),
    pool: Option<&[String]>,
) -> usize {
    // A different model on this account shares the window that is about to fill.
    let mut at_limit = snapshot.clone();
    if let Some(window) = at_limit
        .accounts
        .iter_mut()
        .find(|d| endpoint::account_id(d) == id)
        .and_then(|d| d.usage.iter_mut().find(|w| w.id == window_id))
    {
        window.used_percent = 100.0;
    }
    threads
        .iter()
        .filter(|thread| {
            session_account(state, repository, registry, thread)
                .is_some_and(|(own, on)| own == provider && on == id)
        })
        .filter(|thread| {
            let policy = launch::effective_policy(registry, provider, thread);
            if !policy.enabled || policy.at_limit != LimitAction::Switch {
                return true;
            }
            let model = session_model(thread).unwrap_or_default();
            let accounts = super::next_model::Accounts {
                registry,
                snapshot: &at_limit,
                provider,
                current: Some(id),
                priority: policy.priority,
                pool,
            };
            !matches!(
                super::next_model::next(state, repository, thread, &model, Some(&accounts)),
                Ok(super::next_model::Next::Go(_))
            )
        })
        .count()
}

/// What a coordinator's Needs you line should say now.
struct WantedItem {
    /// `low:<account id>|<window id>` or `out:<provider>`.
    about: String,
    /// For `low:`: the episode key and threshold (70, 85 or 95). `None` for `out:`.
    low: Option<(String, f64)>,
    title: String,
    detail: String,
}

enum WantedAction {
    /// Reconcile against this target (`None` clears any open warning).
    Set(Option<WantedItem>),
    /// Transient usage-read error on the same account: keep any existing to-do/card intact.
    KeepExisting,
}

fn same_low_account(a: &str, b: &str) -> bool {
    fn account(about: &str) -> Option<&str> {
        about.strip_prefix("low:")?.split('|').next()
    }
    matches!((account(a), account(b)), (Some(x), Some(y)) if x == y)
}

fn pass(state: &AppState) -> Result<(), DomainStateError> {
    let snapshot = runtime::current_snapshot();
    if snapshot.fetched_at.is_none() {
        return Ok(());
    }
    pass_with_snapshot(state, &snapshot, Utc::now())
}

fn pass_with_snapshot(
    state: &AppState,
    snapshot: &Snapshot,
    now: DateTime<Utc>,
) -> Result<(), DomainStateError> {
    let mut next_cards: HashMap<(String, String), Card> = HashMap::new();
    let mut kept_cards: HashSet<(String, String)> = HashSet::new();

    // Held until the cards are swapped in: a pass that read an account a session has since left
    // must not overwrite the cards of the pass `refresh_now` ran after the move.
    let guard = state_lock();
    {
        let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
        let repository = DomainRepository::new(&db, &state.metadata.server_id);
        let registry = store::read(&db)?;
        let mut saved = read_saved(&db);
        let before = saved.clone();
        migrate_saved(&mut saved, now);
        let reset_episodes = detect_resets(&mut saved, snapshot, now);
        let mut wanted_items: BTreeMap<String, WantedAction> = BTreeMap::new();
        // Bell and phone once per account episode, however many coordinators run on it.
        let mut announce: BTreeMap<String, (String, String, String, String, f64)> = BTreeMap::new();

        for coordinator in crate::coordinators::list_coordinators(&db)? {
            let key = (
                coordinator.project_id.clone(),
                coordinator.session_id.clone(),
            );
            let item_key = format!("{}/{}", key.0, key.1);
            let Some(session) = repository.get_session(&key.0, &key.1)? else {
                continue;
            };
            if session["lifecycleState"].as_str() != Some("running") {
                wanted_items.insert(item_key, WantedAction::Set(None));
                continue;
            }
            // Safety net: if a tracked `low:` to-do was settled while this pass wasn't looking
            // (or before a 12.5.1 upgrade), put the warning away for its account before deciding
            // cards and to-dos for this pass.
            if let Some(item) = saved.items.get(&item_key).cloned() {
                if let Some(ep_key) = item.about.strip_prefix("low:") {
                    if !reset_episodes.contains(ep_key)
                        && saved.episodes.contains_key(ep_key)
                        && !crate::session_needs_you::ghostex_item_open(&session, &item.tag)
                    {
                        dismiss_account(&mut saved, ep_key, Some(snapshot));
                    }
                }
            }
            let threads: Vec<Value> = crate::coordinators::list_threads_for(&db, &key.0, &key.1)?
                .into_iter()
                .filter(|thread| thread.resolved_at.is_none())
                .filter_map(|thread| {
                    repository
                        .get_session(&thread.project_id, &thread.session_id)
                        .ok()
                        .flatten()
                })
                .filter(|thread| thread["lifecycleState"].as_str() == Some("running"))
                .collect();

            // Threads (or the coordinator) already out with nowhere to go: one line for them all.
            let out: Vec<&Value> = std::iter::once(&session)
                .chain(threads.iter())
                .filter(|member| out_of_usage(member).is_some())
                .collect();
            let mut wanted: Option<WantedItem> = None;
            if let Some(first) = out.first().and_then(|member| out_of_usage(member)) {
                let provider = first["provider"].as_str().unwrap_or_default();
                let label = match provider {
                    "codex" => "Codex",
                    _ => "Claude",
                };
                let count = out.len();
                let who = if count == 1 {
                    "1 session is".to_string()
                } else {
                    format!("{count} sessions are")
                };
                let blocked: Vec<Value> = first["blocked"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|mut entry| {
                        if let Some(account) = entry["accountId"]
                            .as_str()
                            .and_then(|id| registry.accounts.iter().find(|a| a.id == id))
                        {
                            entry["account"] = json!(account.display_name());
                        }
                        entry
                    })
                    .collect();
                let when = parse_time(first["resetsAt"].as_str())
                    .filter(|at| *at > now)
                    .map(|at| format!("Otherwise they wait until {}.", local_clock(at)))
                    .unwrap_or_else(|| {
                        "Otherwise they wait until an account has room.".to_string()
                    });
                wanted = Some(WantedItem {
                    about: format!("out:{provider}"),
                    low: None,
                    title: format!("{who} out of {label} usage"),
                    detail: format!(
                        "Couldn't move them to another {label} account. {}. Sign in to one in Settings > Accounts and they carry on by themselves. {when}",
                        blocked_sentence(&blocked)
                    ),
                });
            }

            // The early warning: the fullest account this coordinator or its threads use.
            let mut in_use: BTreeMap<(String, String), (Provider, bool)> = BTreeMap::new();
            // The model whose windows count for each account: the coordinator's when it is on it,
            // else its first thread's on it (`room_model`).
            let mut models: BTreeMap<(String, String), Option<String>> = BTreeMap::new();
            if let Some((provider, id)) = session_account(state, &repository, &registry, &session) {
                let key = (provider.id().to_string(), id);
                models
                    .entry(key.clone())
                    .or_insert_with(|| room_model(state, provider, &session));
                in_use.insert(key, (provider, true));
            }
            for thread in &threads {
                if let Some((provider, id)) = session_account(state, &repository, &registry, thread)
                {
                    let key = (provider.id().to_string(), id);
                    models
                        .entry(key.clone())
                        .or_insert_with(|| room_model(state, provider, thread));
                    in_use.entry(key).or_insert((provider, false));
                }
            }
            let model_of = |key: &(String, String)| models.get(key).cloned().flatten();
            let pool = repository
                .get_project(&key.0)
                .ok()
                .flatten()
                .and_then(|project| {
                    launch::provider(&project, &session).and_then(|provider| {
                        super::workspace_pool::session_pool(&db, &project, &session, provider)
                    })
                });
            let warning = in_use
                .iter()
                .filter_map(|(key, (provider, on_it))| {
                    let id = &key.1;
                    let reading = snapshot
                        .accounts
                        .iter()
                        .find(|d| endpoint::account_id(d) == *id)?;
                    let low = low(reading, now, |window_id| {
                        window_dismissed(&saved, &episode_key(id, window_id))
                    })?;
                    let model = model_of(key);
                    if another_can_take_over(
                        &registry,
                        snapshot,
                        *provider,
                        id,
                        model.as_deref(),
                        pool.as_deref(),
                    ) {
                        return None;
                    }
                    Some((id.clone(), *provider, *on_it, low, model))
                })
                .max_by(|a, b| a.3.percent.total_cmp(&b.3.percent));
            if let Some((id, provider, on_it, low, model)) = warning {
                let stopping = threads_that_stop(
                    state,
                    &repository,
                    &registry,
                    snapshot,
                    &threads,
                    (provider, &id, &low.window_id),
                    pool.as_deref(),
                );
                let card = warning_card(
                    &registry,
                    snapshot,
                    provider,
                    &id,
                    (on_it, stopping),
                    &low,
                    model.as_deref(),
                    pool.as_deref(),
                    now,
                );
                let (ep_key, title, detail) = (
                    card.episode.clone(),
                    card.title.clone(),
                    card.detail.clone(),
                );
                let label = provider_label(provider);
                let account = shown(&account_name(&registry, &id));
                // Sign-ins only, or an account a click moves this coordinator to.
                let switchable = card.facts["blocked"].as_array().is_some_and(|blocked| {
                    blocked.iter().any(|entry| {
                        entry["why"] == "unread"
                            || (entry["why"] == "manual" && entry["room"] == true)
                    })
                });
                let episode = saved.episodes.entry(ep_key.clone()).or_default();
                if episode.resets_at.is_none() {
                    episode.resets_at = low.resets_at.map(|at| at.to_rfc3339());
                }
                if episode.announced <= 0.0 {
                    announce.entry(ep_key.clone()).or_insert((
                        key.0.clone(),
                        key.1.clone(),
                        title.clone(),
                        detail.clone(),
                        low.threshold,
                    ));
                }
                // One card per window, updated in place as it climbs (a put-away window was
                // left out above).
                next_cards.insert(key.clone(), card);
                if wanted.is_none() {
                    wanted = Some(WantedItem {
                        about: format!("low:{ep_key}"),
                        low: Some((ep_key, low.threshold)),
                        title: if switchable && on_it {
                            format!("Switch to another {label} account before {account} runs out")
                        } else {
                            format!("Sign in to another {label} account before {account} runs out")
                        },
                        detail: if switchable && on_it {
                            format!("{title}. {detail} Press the percentage on the Inbox bar to switch accounts.")
                        } else {
                            format!("{title}. {detail} Sign in in Settings > Accounts.")
                        },
                    });
                }
            } else if wanted.is_none() {
                // Keep an existing `low:` warning intact across transient usage-read errors (for
                // example a temporary 429) while the coordinator is still on that account and no
                // other account can take over.
                let transient_unreadable = saved
                    .items
                    .get(&item_key)
                    .and_then(|item| item.about.strip_prefix("low:"))
                    .filter(|ep| !reset_episodes.contains(*ep))
                    .and_then(|ep| ep.split('|').next())
                    .is_some_and(|account_id| {
                        in_use.iter().any(|(key, (provider, _))| {
                            key.1 == account_id
                                && !another_can_take_over(
                                    &registry,
                                    snapshot,
                                    *provider,
                                    &key.1,
                                    model_of(key).as_deref(),
                                    pool.as_deref(),
                                )
                                && snapshot.accounts.iter().any(|d| {
                                    endpoint::account_id(d) == account_id
                                        && d.status == "ready"
                                        && d.usage_error.is_some()
                                })
                        })
                    });
                if transient_unreadable {
                    kept_cards.insert(key);
                    wanted_items.insert(item_key, WantedAction::KeepExisting);
                    continue;
                }
            }
            wanted_items.insert(item_key, WantedAction::Set(wanted));
        }

        // The bell row (the desktop also raises it as a system notification) and the phone's push.
        for (ep_key, (project_id, session_id, title, detail, threshold)) in announce {
            let account_id = ep_key.split('|').next().unwrap_or_default().to_string();
            let notification_id = insert_notification_feed_row(
                &db,
                NewNotificationFeedRow {
                    project_id: ACCOUNT_NOTIFICATION_PROJECT_ID.to_string(),
                    session_id: account_notification_session_id(&format!(
                        "{BELL_ACCOUNT_PREFIX}{account_id}"
                    )),
                    kind: NOTIFICATION_FEED_KIND_FAILED,
                    title: title.clone(),
                    subtitle: "Running low".to_string(),
                    body: detail,
                    agent_name: None,
                    attention_event_id: None,
                },
            )
            .ok()
            .and_then(|row| row["id"].as_str().map(str::to_string));
            if let Some(id) = notification_id.as_deref() {
                broadcast_notification_feed_changed(state);
                crate::push::announce_usage_low(state, &project_id, &session_id, id, &title);
            }
            let episode = saved.episodes.entry(ep_key.clone()).or_default();
            episode.announced = WHOLE_WINDOW.max(threshold);
            log(
                state,
                LogLevel::Warn,
                "accountUsageWarning",
                None,
                json!({ "projectId": project_id, "sessionId": session_id, "episode": ep_key, "threshold": threshold }),
            );
        }

        // One Needs you line per coordinator: kept in place while open (updated when the wording
        // changes), dropped once the warning ends or is put away anywhere, and remembered across
        // Done, Dismiss, an answer or Not now until the window resets.
        for (item_key, action) in wanted_items {
            let WantedAction::Set(wanted) = action else {
                continue;
            };
            let Some((project_id, session_id)) = item_key.split_once('/') else {
                continue;
            };
            let mut current = saved.items.get(&item_key).cloned();
            if let Some(item) = current.as_ref() {
                if item
                    .about
                    .strip_prefix("low:")
                    .is_some_and(|ep| reset_episodes.contains(ep))
                {
                    if repository
                        .get_session(project_id, session_id)?
                        .as_ref()
                        .is_some_and(|session| {
                            crate::session_needs_you::ghostex_item_open(session, &item.tag)
                        })
                    {
                        let _ = crate::session_needs_you::drop_ghostex_item(
                            state,
                            &db,
                            &repository,
                            project_id,
                            session_id,
                            &item.tag,
                        );
                    }
                    saved.items.remove(&item_key);
                    current = None;
                }
            }

            let mut needs_add: Option<WantedItem> = None;
            match (current, wanted) {
                (None, None) => {}
                (Some(item), None) => {
                    let open = repository
                        .get_session(project_id, session_id)?
                        .as_ref()
                        .is_some_and(|session| {
                            crate::session_needs_you::ghostex_item_open(session, &item.tag)
                        });
                    // A to-do the user settled stays tracked while its window is put away, so
                    // Undo on it brings the warning back (`note_todo_restored`).
                    if !open
                        && item
                            .about
                            .strip_prefix("low:")
                            .is_some_and(|ep| window_dismissed(&saved, ep))
                    {
                        continue;
                    }
                    if open {
                        let _ = crate::session_needs_you::drop_ghostex_item(
                            state,
                            &db,
                            &repository,
                            project_id,
                            session_id,
                            &item.tag,
                        );
                    }
                    saved.items.remove(&item_key);
                }
                (Some(item), Some(wanted))
                    if item.about == wanted.about
                        || same_low_account(&item.about, &wanted.about) =>
                {
                    match crate::session_needs_you::update_ghostex_item(
                        state,
                        &db,
                        &repository,
                        project_id,
                        session_id,
                        &item.tag,
                        &wanted.title,
                        &wanted.detail,
                    ) {
                        Ok(true) => {
                            let next_threshold =
                                wanted.low.as_ref().map_or(0.0, |(_, threshold)| *threshold);
                            let kept_threshold = if item.about == wanted.about {
                                item.threshold.max(next_threshold)
                            } else {
                                next_threshold
                            };
                            saved.items.insert(
                                item_key.clone(),
                                Item {
                                    about: wanted.about,
                                    tag: item.tag,
                                    threshold: kept_threshold,
                                },
                            );
                        }
                        Ok(false) => {
                            if item.about == wanted.about {
                                // Settled while this pass wasn't looking: put away everywhere.
                                if let Some((ep_key, _)) = wanted.low.as_ref() {
                                    dismiss_account(&mut saved, ep_key, Some(snapshot));
                                }
                            } else {
                                saved.items.remove(&item_key);
                                needs_add = Some(wanted);
                            }
                        }
                        Err(error) => log(
                            state,
                            LogLevel::Warn,
                            "accountUsageWarningNeedsYouFailed",
                            Some(error.message),
                            json!({ "projectId": project_id, "sessionId": session_id }),
                        ),
                    }
                }
                (Some(item), Some(wanted)) => {
                    if repository
                        .get_session(project_id, session_id)?
                        .as_ref()
                        .is_some_and(|session| {
                            crate::session_needs_you::ghostex_item_open(session, &item.tag)
                        })
                    {
                        let _ = crate::session_needs_you::drop_ghostex_item(
                            state,
                            &db,
                            &repository,
                            project_id,
                            session_id,
                            &item.tag,
                        );
                    }
                    saved.items.remove(&item_key);
                    needs_add = Some(wanted);
                }
                (None, Some(wanted)) => {
                    needs_add = Some(wanted);
                }
            }

            if let Some(wanted) = needs_add {
                let suppressed = wanted
                    .low
                    .as_ref()
                    .is_some_and(|(ep_key, _)| window_dismissed(&saved, ep_key));
                if !suppressed {
                    let threshold = wanted.low.as_ref().map_or(0.0, |(_, threshold)| *threshold);
                    match crate::session_needs_you::add_ghostex_item(
                        state,
                        &db,
                        &repository,
                        project_id,
                        session_id,
                        &wanted.title,
                        &wanted.detail,
                    ) {
                        Ok(tag) => {
                            saved.items.insert(
                                item_key.clone(),
                                Item {
                                    about: wanted.about,
                                    tag,
                                    threshold,
                                },
                            );
                        }
                        Err(error) => log(
                            state,
                            LogLevel::Warn,
                            "accountUsageWarningNeedsYouFailed",
                            Some(error.message),
                            json!({ "projectId": project_id, "sessionId": session_id }),
                        ),
                    }
                }
            }
        }

        // A window put away during this pass takes the cards already built for it down too.
        next_cards.retain(|_, card| !window_dismissed(&saved, &card.episode));
        if serde_json::to_value(&saved).ok() != serde_json::to_value(&before).ok() {
            write_saved(&db, &saved);
        }
    }

    // The cards: republish every coordinator whose card came, went or changed.
    let changed: Vec<(String, String)> = {
        let Ok(mut cards) = cards().lock() else {
            return Ok(());
        };
        for key in kept_cards {
            if let Some(mut existing) = cards.get(&key).cloned() {
                // A transient read failure keeps the warning but cannot justify spending a reset.
                existing.facts["reset"] = Value::Null;
                next_cards.entry(key).or_insert(existing);
            }
        }
        let mut changed: Vec<(String, String)> = cards
            .iter()
            .filter(|(key, card)| next_cards.get(*key) != Some(*card))
            .map(|(key, _)| key.clone())
            .collect();
        changed.extend(
            next_cards
                .iter()
                .filter(|(key, card)| cards.get(*key) != Some(*card))
                .map(|(key, _)| key.clone()),
        );
        *cards = next_cards;
        changed
    };
    drop(guard);
    for (project_id, session_id) in changed {
        crate::server::republish_session_chat(state, &project_id, &session_id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reset offered on the made-up accounts, where ST's week is out (`full`) or not.
    fn offered(kind: &str, full: bool, model: &str) -> Option<Value> {
        let now = Utc::now();
        let (registry, mut snapshot, current) = made_up_accounts(72.0, now);
        let other = &mut snapshot.accounts[1];
        if full {
            other.usage[0].used_percent = 100.0;
        }
        other.reset_credit_details = Some(made_up_resets(kind, now));
        let low = low(&snapshot.accounts[0], now, |_| false).unwrap();
        useful_reset(
            &registry,
            &snapshot,
            Provider::Claude,
            &current,
            &low,
            Some(model),
            None,
            now,
        )
    }

    #[test]
    fn confirmation_belongs_to_the_specific_offer() {
        let offer = offered("all", true, "opus").unwrap();
        let answer = offer.as_object().unwrap();
        assert!(matches_offer(&offer, answer));
        assert!(!matches_offer(&Value::Null, answer));
        for key in ["accountId", "creditId", "requestId"] {
            let mut changed = offer.clone();
            changed[key] = json!("different");
            assert!(!matches_offer(&changed, answer));
        }
    }

    #[test]
    fn a_reset_is_offered_only_where_it_gives_room() {
        let all = offered("all", true, "opus").expect("its week is out and the reset clears it");
        assert_eq!(all["account"], "ST");
        assert_eq!(all["leftAfter"], 1);
        // The user's example: a Fable reset does nothing for a full week, or for an Opus chat.
        assert_eq!(offered("fable", true, "opus"), None);
        assert_eq!(offered("fable", false, "opus"), None);
        assert_eq!(offered("fable", true, "fable"), None);
        // Fable itself is out there and the chat runs on it.
        let fable = offered("fable", false, "fable").expect("the Fable limit is what is out");
        assert_eq!(fable["scope"], "Fable");
        // Nothing is out for this model: that account takes over by itself.
        assert_eq!(offered("all", false, "opus"), None);
    }

    #[test]
    fn the_account_running_low_offers_only_a_reset_it_can_use_now() {
        let now = Utc::now();
        let (registry, mut snapshot, current) = made_up_accounts(72.0, now);
        let low = low(&snapshot.accounts[0], now, |_| false).unwrap();
        let mut offer = |resets: Vec<ResetCredit>| {
            snapshot.accounts[0].reset_credit_details = Some(resets);
            useful_reset(
                &registry,
                &snapshot,
                Provider::Claude,
                &current,
                &low,
                Some("opus"),
                None,
                now,
            )
        };
        assert_eq!(
            offer(made_up_resets("all", now)).map(|reset| reset["account"].clone()),
            Some(json!("MS"))
        );
        assert_eq!(offer(made_up_resets("fable", now)), None);
        let changed = |change: fn(&mut ResetCredit)| {
            let mut resets = made_up_resets("all", now);
            resets.iter_mut().for_each(change);
            resets
        };
        assert_eq!(offer(changed(|reset| reset.requires_limit = true)), None);
        assert_eq!(offer(changed(|reset| reset.paused = true)), None);
        assert_eq!(
            offer(changed(
                |reset| reset.expires_at = Some("2026-01-01T00:00:00Z".to_string())
            )),
            None
        );
    }
}
