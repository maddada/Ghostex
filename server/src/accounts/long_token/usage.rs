//! The usage of an account whose login here is a one-year token. Such a token may not read the
//! account's own usage page, so its numbers come from two other places, and the newest of each
//! limit counts:
//!
//! - the chats that run on it here: Claude Code reports the limits Claude sends with every answer;
//! - the user's other computers: one that is signed in normally reads the account's usage, one on
//!   a token has its own chats. Each hands over what it read itself, never what it was given, so
//!   nothing travels in circles.
//!
//! CDXC:AgentProviders 2026-12-28 DECISION:
//! User (on the page about one-year sign-ins): "I'll keep logins on macbook 16 so i get usages […]
//! we can use the usage percentages from this machine for the others too", and "get usage from it
//! so i dont need to keep any pc on regular sign in". So any connected computer may send readings,
//! not only the one that made the token, and they stay with their age when it is off.
//!
//! CDXC:AgentProviders 2026-12-28 WHY:
//! No request is sent to Claude just to learn the numbers. A tiny one would answer, but it is
//! usage of its own and may start a 5-hour window nobody asked for.

use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::receive::{login, swap_allowed, swap_row, text, Login};
use super::send::{call, reachable, Failed, Key};
use crate::accounts::{endpoint, endpoint::account_id, helpers, model::*, store, usage_screen};
use crate::cloud_boxes::long_token as tokens;
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::server::AppState;

/// Claude Swap goes by a reading this long, so chats still see limits when one is late.
const USAGE_HOLD: Duration = Duration::from_secs(15 * 60);
/// A reading up to this old counts as current: the other computer sends one every 4 minutes.
const CURRENT_FOR: chrono::Duration = chrono::Duration::minutes(15);
/// A computer that has no token of the account is offered its readings again after this.
const OFFER_AGAIN_AFTER: Duration = Duration::from_secs(30 * 60);
/// Two resets of the same limit this close are the same window: they are rounded differently.
const SAME_WINDOW: chrono::Duration = chrono::Duration::minutes(10);
/// Kept apart from the saved accounts, which an older Ghostex rewrites without unknown fields.
const KEY: &str = "accounts.longTokenUsage.v1";

/// The computer a reading came from.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Sender {
    server_id: String,
    name: String,
}

/// One limit as last read.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Limit {
    used: f64,
    #[serde(default)]
    resets_at: Option<DateTime<Utc>>,
    read_at: DateTime<Utc>,
    /// `None`: a chat on this computer.
    #[serde(default)]
    from: Option<Sender>,
}

/// An account's limits by window id: `fiveHour`, `sevenDay`, or the model of a model's own week.
type Limits = BTreeMap<String, Limit>;

static KEPT: RwLock<BTreeMap<String, Limits>> = RwLock::new(BTreeMap::new());
static PATHS: OnceLock<GxserverPaths> = OnceLock::new();
/// One change of the kept limits at a time, so two never write each other's away.
static CHANGING: Mutex<()> = Mutex::new(());

/// What a computer said about an account's readings.
#[derive(Clone, Copy, PartialEq)]
enum Wants {
    Yes,
    NotUntil(Instant),
}
static WANTS: LazyLock<Mutex<HashMap<Key, Wants>>> = LazyLock::new(Default::default);

fn wants() -> std::sync::MutexGuard<'static, HashMap<Key, Wants>> {
    WANTS.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn load(paths: &GxserverPaths, db: Option<&Connection>) {
    let _ = PATHS.set(paths.clone());
    let kept = db.and_then(|db| {
        db.query_row("SELECT value FROM metadata WHERE key = ?1", [KEY], |row| {
            row.get::<_, String>(0)
        })
        .optional()
        .ok()
        .flatten()
    });
    if let Some(kept) = kept.and_then(|raw| serde_json::from_str(&raw).ok()) {
        *KEPT.write().unwrap_or_else(|e| e.into_inner()) = kept;
    }
}

fn kept(id: &str) -> Limits {
    KEPT.read()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .cloned()
        .unwrap_or_default()
}

/// Whether `new` says more than `known`.
///
/// A limit only fills up inside its window, so a chat's reading counts when its window is a later
/// one or when it is fuller: an idle chat keeps repeating the numbers of its last answer. `exact`
/// is a reading of the account's usage itself, where the newer one is right also when it is lower,
/// as after a used reset.
fn says_more(new: &Limit, known: &Limit, exact: bool) -> bool {
    if let (Some(new_reset), Some(known_reset)) = (new.resets_at, known.resets_at) {
        if new_reset - known_reset > SAME_WINDOW {
            return true;
        }
        if known_reset - new_reset > SAME_WINDOW {
            return false;
        }
    }
    if exact {
        return new.read_at > known.read_at;
    }
    new.used > known.used
        || (new.used == known.used && new.read_at > known.read_at)
        || (known.resets_at.is_none() && new.resets_at.is_some() && new.read_at > known.read_at)
}

/// Keeps what is news in `limits`; false when nothing is.
fn keep(id: &str, limits: Limits, exact: bool) -> bool {
    let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = KEPT.read().unwrap_or_else(|e| e.into_inner()).clone();
    let known = all.entry(id.to_string()).or_default();
    // Some plans have no 5-hour limit, and Claude can stop sending it: an ended one that a newer
    // reading no longer names isn't shown as a fresh one.
    let read_at = limits.get("sevenDay").map(|limit| limit.read_at);
    let gone = !limits.contains_key("fiveHour")
        && known
            .get("fiveHour")
            .and_then(|limit| limit.resets_at)
            .is_some_and(|reset| read_at.is_some_and(|read_at| read_at > reset));
    let mut changed = gone && known.remove("fiveHour").is_some();
    for (window, limit) in limits {
        if known
            .get(&window)
            .is_none_or(|known| says_more(&limit, known, exact))
        {
            known.insert(window, limit);
            changed = true;
        }
    }
    if !changed {
        return false;
    }
    let raw = serde_json::to_string(&all).unwrap_or_default();
    *KEPT.write().unwrap_or_else(|e| e.into_inner()) = all;
    // Only so that a restart doesn't forget it: the next reading replaces it anyway.
    if let Some(db) = PATHS
        .get()
        .and_then(|paths| crate::storage::open_gxserver_database(paths).ok())
    {
        if let Err(error) = db.execute(
            "INSERT INTO metadata (key,value,updatedAt) VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updatedAt=excluded.updatedAt",
            rusqlite::params![KEY, raw, Utc::now().to_rfc3339()],
        ) {
            eprintln!("Could not keep the usage of an account on a long-lasting token: {error}");
        }
    }
    true
}

/// A limit a chat on this computer reported: its window id, percentage and reset.
pub(crate) struct ChatLimit {
    pub(crate) window: String,
    pub(crate) used: f64,
    pub(crate) resets_at: Option<DateTime<Utc>>,
}

/// Limits a chat on account `id` reported, read at `read_at`.
pub(crate) fn note_chat(id: &str, limits: Vec<ChatLimit>, read_at: DateTime<Utc>) -> bool {
    let limits = limits
        .into_iter()
        .map(|limit| {
            (
                limit.window,
                Limit {
                    used: limit.used.clamp(0., 100.),
                    resets_at: limit.resets_at,
                    read_at,
                    from: None,
                },
            )
        })
        .collect();
    keep(id, limits, false)
}

/// Puts the newest limits of a token's account into its row. What Claude Swap said about it stays
/// where nothing is known here.
pub(crate) fn apply(id: &str, account: &mut DiscoveredAccount, now: DateTime<Utc>) {
    let limits = kept(id);
    let Some(newest) = newest(&limits) else {
        return;
    };
    // Claude Swap may hold a newer one: a sign-in that ended lately, or a reading it was given.
    let swap_read_at = account
        .usage_updated_at
        .as_deref()
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.with_timezone(&Utc));
    let ahead = chrono::Duration::minutes(1);
    if !account.usage.is_empty() && swap_read_at.is_some_and(|at| at > newest.read_at + ahead) {
        return;
    }
    let mut usage: Vec<UsageWindow> = limits
        .iter()
        .map(|(window, limit)| usage_window(window, limit, now))
        .collect();
    usage.sort_by_key(|window| match window.id.as_str() {
        "fiveHour" => 0,
        "sevenDay" => 1,
        _ => 2,
    });
    account.usage = usage;
    account.usage_updated_at = Some(newest.read_at.to_rfc3339());
    // A limit only fills up, so one seen full stays full until its reset, however old the reading:
    // chats waiting for it go by that time.
    let full = ["fiveHour", "sevenDay"].iter().any(|window| {
        limits
            .get(*window)
            .is_some_and(|limit| limit.used >= 100. && limit.resets_at.is_some_and(|at| at > now))
    });
    account.usage_stale = !full && now - newest.read_at > CURRENT_FOR;
    account.usage_error = account.usage_stale.then(|| {
        notice(
            newest.from.as_ref().map(|from| from.name.as_str()),
            now - newest.read_at,
        )
    });
}

/// The newest of the account's shared limits, which says how old its row is.
fn newest(limits: &Limits) -> Option<&Limit> {
    ["fiveHour", "sevenDay"]
        .iter()
        .filter_map(|window| limits.get(*window))
        .max_by_key(|limit| limit.read_at)
}

fn usage_window(window: &str, limit: &Limit, now: DateTime<Utc>) -> UsageWindow {
    // Its window ended since: what is used in the next one is what a chat or computer reports.
    let over = limit.resets_at.is_some_and(|at| at <= now);
    let (label, model) = match window {
        "fiveHour" => ("5h".to_string(), None),
        "sevenDay" => ("7d".to_string(), None),
        model => (format!("{model} 7d"), Some(model.to_string())),
    };
    UsageWindow {
        id: window.to_string(),
        label,
        used_percent: if over { 0. } else { limit.used },
        // Without a reset time the length says how much room an hour has (default_account.rs).
        limit_window_seconds: over.then_some(if window == "fiveHour" {
            18_000
        } else {
            604_800
        }),
        resets_at: limit.resets_at.filter(|_| !over).map(|at| at.to_rfc3339()),
        model,
    }
}

fn notice(from: Option<&str>, age: chrono::Duration) -> String {
    let age = helpers::age_text(age.num_seconds() as f64);
    match from {
        Some(from) => format!(
            "Usage is from {age} ago, read on {from}. It updates when a chat uses this account or {from} is on."
        ),
        None => format!("Usage is from {age} ago. It updates when a chat uses this account."),
    }
}

/// An account row's `usageFrom`: the computer its numbers were read on and when, or null when that
/// was this one.
pub(crate) fn from_value(account: &DiscoveredAccount, id: &str) -> Value {
    if !account.long_token {
        return Value::Null;
    }
    let limits = kept(id);
    match newest(&limits) {
        Some(Limit {
            read_at,
            from: Some(from),
            ..
        }) if account.usage_updated_at.as_deref() == Some(read_at.to_rfc3339().as_str()) => {
            json!({ "computer": from.name, "serverId": from.server_id, "readAt": read_at.to_rfc3339() })
        }
        _ => Value::Null,
    }
}

/// Hands what this computer read itself to the computers that run the account on a token.
/// BLOCKING.
pub(super) fn push(state: &AppState) {
    let ticked = tokens::computers_on_tokens(&state.paths);
    let computers: Vec<_> = crate::connected_computers::list()
        .into_iter()
        .filter(|computer| reachable(computer).is_ok())
        .collect();
    if computers.is_empty() {
        return;
    }
    let waited_for = !ticked.is_empty() || wants().values().any(|wants| *wants == Wants::Yes);
    // Reads the accounts only when another computer goes by them.
    let snapshot = if waited_for {
        state.accounts.refresh(&state.paths.home_dir, false)
    } else {
        state.accounts.snapshot()
    };
    let now = Utc::now();
    let readings: Vec<(String, Value, f64, bool)> = snapshot
        .accounts
        .iter()
        .filter(|account| account.provider == Provider::Claude)
        .filter_map(|account| {
            let id = account_id(account);
            let (usage, age) = if account.long_token {
                chat_reading(&kept(&id), now)?
            } else {
                reading(account, now)?
            };
            Some((id, usage, age, !account.long_token))
        })
        .collect();
    std::thread::scope(|scope| {
        for computer in &computers {
            let (ticked, readings) = (&ticked, &readings);
            let started = std::thread::Builder::new()
                .name("gx-account-usage".to_string())
                .spawn_scoped(scope, move || {
                    for (id, usage, age, exact) in readings {
                        let key = (id.clone(), computer.server_id.clone());
                        let is_ticked = ticked.contains(&key);
                        let not_yet = matches!(wants().get(&key), Some(Wants::NotUntil(at)) if *at > Instant::now());
                        if not_yet && !is_ticked {
                            continue;
                        }
                        let params = json!({
                            "op": "usage", "accountId": id, "usage": usage, "ageSeconds": age, "exact": exact,
                        });
                        let answer = match call(computer, params) {
                            Ok(answer) => answer,
                            // It isn't there: the other readings wouldn't arrive either.
                            Err(Failed::Away(_)) => return,
                            Err(Failed::Older | Failed::Refused(_)) => Value::Null,
                        };
                        if answer["state"] == "taken" {
                            wants().insert(key, Wants::Yes);
                            continue;
                        }
                        wants().insert(
                            key,
                            Wants::NotUntil(Instant::now() + OFFER_AGAIN_AFTER),
                        );
                        if is_ticked && answer["state"] == "notHeld" {
                            let _ = tokens::note_gone(&state.paths, id, &computer.server_id);
                            crate::cloud_boxes::logins_changed(state);
                        }
                    }
                });
            if let Err(error) = started {
                eprintln!("Could not start sending usage to a computer: {error}");
            }
        }
    });
}

/// Sends the account's reading at the next push also where it wasn't wanted before: the computer
/// just got the token.
pub(super) fn offer_again(key: &Key) {
    wants().remove(key);
}

/// The account's live reading in `cswap list`'s shape, and its age in seconds.
fn reading(account: &DiscoveredAccount, now: DateTime<Utc>) -> Option<(Value, f64)> {
    if account.status != "ready" || account.usage_error.is_some() || account.usage_stale {
        return None;
    }
    let read_at = DateTime::parse_from_rfc3339(account.usage_updated_at.as_deref()?).ok()?;
    let age = (now - read_at.with_timezone(&Utc)).num_milliseconds() as f64 / 1000.;
    let window =
        |window: &UsageWindow| json!({ "pct": window.used_percent, "resetsAt": window.resets_at });
    let mut usage = json!({});
    let mut scoped = Vec::new();
    for item in &account.usage {
        match (item.id.as_str(), &item.model) {
            (id @ ("fiveHour" | "sevenDay"), _) => usage[id] = window(item),
            (_, Some(model)) => {
                let mut row = window(item);
                row["name"] = json!(model);
                scoped.push(row);
            }
            // Extra usage is about paying, not room.
            _ => {}
        }
    }
    if !scoped.is_empty() {
        usage["scoped"] = json!(scoped);
    }
    (usage["fiveHour"].is_object() || usage["sevenDay"].is_object()).then_some((usage, age.max(0.)))
}

/// What the chats here reported lately about a token's account, in the same shape.
fn chat_reading(limits: &Limits, now: DateTime<Utc>) -> Option<(Value, f64)> {
    let (mut usage, mut scoped, mut read_at) = (json!({}), Vec::new(), None);
    for (window, limit) in limits {
        if limit.from.is_some() || now - limit.read_at > CURRENT_FOR {
            continue;
        }
        let mut row =
            json!({ "pct": limit.used, "resetsAt": limit.resets_at.map(|at| at.to_rfc3339()) });
        if matches!(window.as_str(), "fiveHour" | "sevenDay") {
            usage[window.as_str()] = row;
        } else {
            row["name"] = json!(window);
            scoped.push(row);
        }
        // The oldest, so none is taken for newer than it is.
        read_at = Some(read_at.map_or(limit.read_at, |at: DateTime<Utc>| at.min(limit.read_at)));
    }
    if !scoped.is_empty() {
        usage["scoped"] = json!(scoped);
    }
    let age = (now - read_at?).num_milliseconds() as f64 / 1000.;
    Some((usage, age.max(0.)))
}

/// Takes the reading another of the user's computers has of an account that runs on a token here.
pub(super) fn take(
    state: &AppState,
    server_id: &str,
    from_name: &str,
    params: &Map<String, Value>,
) -> Result<&'static str, DomainStateError> {
    let home = &state.paths.home_dir;
    let id = text(params, "accountId");
    swap_allowed(home)?;
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    // Not in Ghostex here, so no chat runs on it.
    let Some(identity) = store::read(&db)?
        .accounts
        .into_iter()
        .find(|saved| saved.id == id)
        .map(|saved| saved.identity)
    else {
        return Ok("notHeld");
    };
    let Some(row) = swap_row(home, &identity) else {
        return Ok("notHeld");
    };
    let Login::Token(fingerprint) = login(home, &row)? else {
        return Ok("notHeld");
    };
    let held = super::held::find(id);
    // The computer that made the token counts on "notHeld" to learn that its token is gone.
    if held
        .as_ref()
        .is_some_and(|held| held.from == server_id && held.token_sha256 != fingerprint)
    {
        return Ok("notHeld");
    }
    let age = params
        .get("ageSeconds")
        .and_then(Value::as_f64)
        .filter(|age| (0. ..=31. * 24. * 3600.).contains(age));
    let (Some(usage), Some(age)) = (params.get("usage").filter(|v| v.is_object()), age) else {
        return Err(incomplete());
    };
    let from = Sender {
        server_id: server_id.to_string(),
        name: from_name.to_string(),
    };
    let read_at = Utc::now() - chrono::Duration::milliseconds((age * 1000.) as i64);
    let limits = parse(usage, read_at, &from);
    if limits.is_empty() {
        return Err(incomplete());
    }
    // An older Ghostex sends only readings of the account's usage itself.
    let exact = params.get("exact").and_then(Value::as_bool) != Some(false);
    let changed = keep(id, limits, exact);
    // For Claude Swap's own list. It names a token only while it holds no reading for it
    // (`says_token` in helpers.rs), so only an account known here to be on a sent one gets it.
    if exact && held.is_some_and(|held| held.token_sha256 == fingerprint) {
        usage_screen::import(
            home,
            &json!({ "email": row.email, "organizationUuid": row.organization }),
            usage.clone(),
            age,
            Some(USAGE_HOLD),
        )
        .map_err(DomainStateError::bad_request)?;
    }
    if changed {
        // The next reader of the accounts shows it.
        state.accounts.invalidate();
        endpoint::meters_changed(state);
    }
    Ok("taken")
}

fn incomplete() -> DomainStateError {
    DomainStateError::bad_request("The usage reading arrived incomplete.")
}

/// The limits in a reading of `cswap list`'s shape.
fn parse(usage: &Value, read_at: DateTime<Utc>, from: &Sender) -> Limits {
    let limit = |value: &Value| {
        Some(Limit {
            used: value["pct"]
                .as_f64()
                .filter(|n| n.is_finite())?
                .clamp(0., 100.),
            resets_at: value["resetsAt"]
                .as_str()
                .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
                .map(|at| at.with_timezone(&Utc)),
            read_at,
            from: Some(from.clone()),
        })
    };
    let mut limits: Limits = ["fiveHour", "sevenDay"]
        .into_iter()
        .filter_map(|window| Some((window.to_string(), limit(&usage[window])?)))
        .collect();
    for row in usage["scoped"].as_array().into_iter().flatten().take(8) {
        let name = row["name"].as_str().map(str::trim).unwrap_or_default();
        if (1..=40).contains(&name.len()) && !matches!(name, "fiveHour" | "sevenDay") {
            if let Some(limit) = limit(row) {
                limits.insert(name.to_string(), limit);
            }
        }
    }
    limits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minutes_ago: i64) -> DateTime<Utc> {
        Utc::now() - chrono::Duration::minutes(minutes_ago)
    }

    fn chat(window: &str, used: f64, resets_in_minutes: i64) -> ChatLimit {
        ChatLimit {
            window: window.to_string(),
            used,
            resets_at: Some(at(-resets_in_minutes)),
        }
    }

    fn sent(used: f64, resets_in_minutes: i64, read_minutes_ago: i64) -> Limits {
        let window = json!({ "pct": used, "resetsAt": at(-resets_in_minutes).to_rfc3339() });
        let from = Sender {
            server_id: "S1".into(),
            name: "MacBook".into(),
        };
        parse(
            &json!({ "fiveHour": window, "sevenDay": window }),
            at(read_minutes_ago),
            &from,
        )
    }

    fn used(id: &str) -> f64 {
        kept(id)["fiveHour"].used
    }

    #[test]
    fn an_idle_chat_never_lowers_a_reading_and_a_later_window_replaces_it() {
        let id = "usage-test-idle";
        assert!(keep(id, sent(40., 120, 5), true));
        // It repeats the numbers of its last answer.
        assert!(!note_chat(id, vec![chat("fiveHour", 12., 120)], at(0)));
        assert_eq!(used(id), 40.);
        assert!(note_chat(id, vec![chat("fiveHour", 41., 120)], at(0)));
        assert!(note_chat(id, vec![chat("fiveHour", 3., 420)], at(0)));
        assert_eq!(used(id), 3.);
    }

    #[test]
    fn the_newer_of_two_computers_readings_counts_whatever_order_they_arrive_in() {
        let id = "usage-test-order";
        assert!(keep(id, sent(80., 120, 2), true));
        assert!(!keep(id, sent(70., 120, 9), true));
        assert_eq!(used(id), 80.);
        // A used reset: lower, newer and read from the account itself.
        assert!(keep(id, sent(10., 120, 1), true));
        assert_eq!(used(id), 10.);
    }

    #[test]
    fn what_another_computer_read_is_never_passed_on_as_read_here() {
        let id = "usage-test-circle";
        keep(id, sent(40., 120, 1), true);
        assert!(chat_reading(&kept(id), Utc::now()).is_none());
        note_chat(id, vec![chat("fiveHour", 44., 120)], at(0));
        let (usage, _) = chat_reading(&kept(id), Utc::now()).unwrap();
        assert_eq!(usage["fiveHour"]["pct"], json!(44.));
        assert!(usage["sevenDay"].is_null());
    }

    #[test]
    fn a_five_hour_limit_that_ended_and_is_no_longer_named_goes() {
        let id = "usage-test-gone";
        keep(id, sent(40., -10, 30), true);
        assert!(note_chat(id, vec![chat("sevenDay", 50., 5000)], at(0)));
        assert!(!kept(id).contains_key("fiveHour"));
    }
}
