//! CDXC:AgentProviders 2026-10-11 DECISION:
//! User, about a session that sat quietly at its usage limit while every account was full: "dont know what u mean but fix this best way i trust u". While recovery waits with no account that has room (`NO_ROOM`), the session's usage-limit card says so in plain words (which limit, every account is full, and when work continues: the soonest reset among the accounts, or as soon as one has room), and the bell gets one row per wait, never one per pass. Both go away when the session switches, resumes or is stopped. The card's wording is gx-chat-core's (`questions/account_wait.rs`); gxserver only carries the facts on the notice as `accountWait`.
//! SEE-ALSO: server/src/session_chat_notice/watchdog_store.rs (`resolve_session_chat_terminal_notice` attaches the wait), server/src/session_chat_read.rs (the long-poll fingerprint), packages/gx-chat-core/src/questions/account_wait.rs.
use super::{endpoint, launch, model::*};
use crate::{
    domain::{DomainRepository, DomainStateError},
    notification_feed::{
        broadcast_notification_feed_changed,
        store::{
            account_notification_session_id, dismiss_notification, insert_notification_feed_row,
            mark_notification_read, notification_agent_icon, NewNotificationFeedRow,
            ACCOUNT_NOTIFICATION_PROJECT_ID, NOTIFICATION_FEED_KIND_CUSTOM,
            NOTIFICATION_FEED_KIND_FAILED,
        },
    },
    server::AppState,
};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Mutex, OnceLock},
};

/// The recovery reason of a usage-limit wait with no account that has room.
pub(crate) const NO_ROOM: &str = "Waiting for an eligible account to have capacity.";

/// `blockedAlertedBy` stamped on sessions blocked by an exhausted account pool: the pool's own
/// single notification alerts once, so clients draw each session's red dot without firing a
/// separate sound and banner per chat (Q4472).
pub(crate) const POOL_BLOCKED_ALERTED_BY: &str = "accountPool";

const POOL_EPISODES_KEY: &str = "accounts.poolLimitEpisodes.v1";

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct PoolEpisode {
    #[serde(default)]
    resets_at: Option<String>,
    #[serde(default)]
    account_name: Option<String>,
    #[serde(default)]
    notification_id: Option<String>,
    since: String,
    #[serde(default)]
    acknowledged_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    allowed_ids: Option<Vec<String>>,
}

fn read_pool_episodes(db: &Connection) -> BTreeMap<String, PoolEpisode> {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [POOL_EPISODES_KEY],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|raw| serde_json::from_str::<BTreeMap<String, PoolEpisode>>(&raw).ok())
    .unwrap_or_default()
}

fn write_pool_episodes(db: &Connection, episodes: &BTreeMap<String, PoolEpisode>) {
    let Ok(raw) = serde_json::to_string(episodes) else {
        return;
    };
    let _ = db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        rusqlite::params![POOL_EPISODES_KEY, raw, Utc::now().to_rfc3339()],
    );
}

pub(super) fn provider_title_name(provider: Provider) -> &'static str {
    provider.label()
}

fn pool_notification_session_id(pool_key: &str) -> String {
    account_notification_session_id(&format!("pool:{pool_key}"))
}

fn wait_pool_key(wait: &Value) -> Option<String> {
    wait["poolKey"]
        .as_str()
        .or_else(|| wait["provider"].as_str())
        .map(str::to_string)
}

/// The waits in progress, by session, as saved in `accountRecovery.accountWait`: the card's facts plus the bell row's id.
fn waits() -> &'static Mutex<HashMap<(String, String), Value>> {
    static WAITS: OnceLock<Mutex<HashMap<(String, String), Value>>> = OnceLock::new();
    WAITS.get_or_init(|| Mutex::new(HashMap::new()))
}
fn key(project: &str, session: &str) -> (String, String) {
    (project.to_string(), session.to_string())
}

/// The sessions with a wait in progress, for the recovery pass to settle the ones it does not plan.
pub(super) fn waiting_sessions() -> Vec<(String, String)> {
    waits()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .keys()
        .cloned()
        .collect()
}

/// What the session's usage-limit notice carries while it waits: `limit`, `resetsAt` and `account`, each optional.
pub(crate) fn notice_wait(project: &str, session: &str) -> Option<Value> {
    let waits = waits().lock().unwrap_or_else(|e| e.into_inner());
    let wait = waits.get(&key(project, session))?;
    // Everything but the bell row's bookkeeping: `model`, `accountLimit`, `blocked` and
    // `alternative` joined the first three on 2026-11-13 (model_fallback.rs); a client that
    // predates them reads the first three as before. `since` joined on 2026-12-27: it is what a
    // coordinator's dismissed card knows the same limit by (coordinators/dismissed_cards.rs).
    let mut facts = wait.clone();
    if let Some(fields) = facts.as_object_mut() {
        fields.remove("notificationId");
        fields.remove("poolKey");
    }
    Some(facts)
}

/// The facts of a wait: the limit the current account hit, and the eligible account (the current one included) whose full windows reset soonest.
#[allow(dead_code, clippy::too_many_arguments)]
pub(super) fn describe(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    current: Option<&str>,
    model: &str,
    model_label: Option<&str>,
    alternative: Option<&super::model_fallback::Alternative>,
    now: DateTime<Utc>,
) -> Value {
    describe_in_pool(
        registry,
        snapshot,
        provider,
        current,
        model,
        model_label,
        alternative,
        None,
        now,
    )
}

/// Like [`describe`], scoped to `allowed_ids` when the session's workspace pins a Claude account
/// pool so wait reset times and blocked accounts stay inside that workspace.
#[allow(clippy::too_many_arguments)]
pub(super) fn describe_in_pool(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    current: Option<&str>,
    model: &str,
    model_label: Option<&str>,
    alternative: Option<&super::model_fallback::Alternative>,
    allowed_ids: Option<&[String]>,
    now: DateTime<Utc>,
) -> Value {
    describe_counting(
        registry,
        snapshot,
        provider,
        current,
        &|w| super::recovery::relevant(w, model),
        model_label,
        alternative,
        allowed_ids,
        now,
    )
}

/// Like [`describe_in_pool`] for the early warning (usage_warning.rs), which has no limit notice
/// and so no model read off the agent's screen: a window counts when it applies to `model`, the
/// model the session was started with, and only shared windows count when that is unknown.
///
/// CDXC:AgentProviders 2026-12-03 WHY:
/// The warning passed no model, and `recovery::relevant` counts every model's window when the
/// model is blank, so ST (55% of its week, its Fable window full) read "full" for a coordinator
/// running Opus, and the warning said no account could take over while ST could.
pub(super) fn describe_for_model(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    current: &str,
    model: Option<&str>,
    allowed_ids: Option<&[String]>,
    now: DateTime<Utc>,
) -> Value {
    describe_counting(
        registry,
        snapshot,
        provider,
        Some(current),
        &|w| super::autopilot::window_applies_to_model(w, model),
        None,
        None,
        allowed_ids,
        now,
    )
}

#[allow(clippy::too_many_arguments)]
fn describe_counting(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    current: Option<&str>,
    counts: &dyn Fn(&UsageWindow) -> bool,
    model_label: Option<&str>,
    alternative: Option<&super::model_fallback::Alternative>,
    allowed_ids: Option<&[String]>,
    now: DateTime<Utc>,
) -> Value {
    let in_pool = |id: &str| super::workspace_pool::in_pool(id, allowed_ids);
    let reading = |id: &str| {
        snapshot
            .accounts
            .iter()
            .find(|d| endpoint::account_id(d) == id)
            .filter(|d| d.status == "ready" && d.usage_error.is_none())
    };
    let resets = |w: &UsageWindow| {
        w.resets_at
            .as_deref()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&Utc))
    };
    let full = |d: &'_ DiscoveredAccount| -> Vec<UsageWindow> {
        d.limits()
            .filter(|w| counts(w) && w.used_percent >= 100.)
            .cloned()
            .collect()
    };
    let limit = current.and_then(reading).and_then(|d| {
        full(d)
            .into_iter()
            .max_by_key(|w| resets(w))
            .map(|w| format!("{} limit", w.label))
    });
    // An account frees up when every window it has used up has reset.
    let soonest = registry
        .accounts
        .iter()
        .filter(|a| {
            a.provider == provider
                && ((a.takes_chats() && in_pool(&a.id)) || Some(a.id.as_str()) == current)
        })
        .filter_map(|a| {
            let windows = full(reading(&a.id)?);
            let free_at = windows
                .iter()
                .map(&resets)
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .max()?;
            let last = windows.iter().max_by_key(|w| resets(w))?;
            (free_at > now).then_some((free_at, a.display_name(), window_name(last)))
        })
        .min_by_key(|(at, _, _)| *at);
    // Why each other account of this provider cannot take the session: turned off here, set to
    // manual only, signed out (or never signed in on this computer), or a window this model counts
    // against used up. The card names them in one sentence, with a fix for the ones it can fix.
    //
    // CDXC:AgentProviders 2026-11-22 DECISION:
    // User, of a Windows session whose card said only "m•••m's 7d limit is full" while another of
    // their accounts had room: "i was confused why this session says it can't switch to another
    // account even tho i do have an account that has credits. then i remembered it's because i
    // didn't login to xyzt70 claude account or i didn't enable it there. pls make this clear in
    // the notice". So an account turned off here is named too (`off`, with Turn on), one synced
    // from another computer and never signed in here says so (`signIn` with `here: false`, with
    // Sign in), and a manual-only account says whether it has room (`room`, with Use it for this
    // session); a manual-only account whose window is used up is named by that window instead.
    // Each carries `accountId` for its fix. An account turned off after its subscription was
    // refused (`disabled`) stays out: turning it on would not help. Room is only claimed from this
    // computer's own reading: a turned-off or signed-out account has none here.
    let blocked: Vec<Value> = registry
        .accounts
        .iter()
        .filter(|a| a.provider == provider && Some(a.id.as_str()) != current && in_pool(&a.id))
        .filter(|a| !(a.user_disabled && a.disabled.is_some()))
        // CDXC:AgentProviders 2026-12-03 WHY:
        // An account the user said isn't used on this computer while it is signed out here
        // (`sign_in_ignored`, SP on m7-arch) is no reason work can't move: naming it as "isn't
        // signed in on this computer" with a Sign in button is the warning the user dismissed.
        .filter(|a| !a.sign_in_ignored)
        .filter_map(|a| {
            let name = a.display_name();
            if a.user_disabled {
                return Some(json!({ "account": name, "accountId": a.id, "why": "off" }));
            }
            if a.login_expired_at.is_some() || a.selector.is_empty() {
                return Some(json!({
                    "account": name,
                    "accountId": a.id,
                    "why": "signIn",
                    "here": !a.selector.is_empty(),
                }));
            }
            // CDXC:AgentProviders 2026-11-27 WHY:
            // The user, after their coordinator and five threads stopped at account #1's weekly
            // limit: "the app didn't show me a card saying why it failed to switch to another
            // account (it was cuz ST and MS accounts were not logged in on this pc)". Accounts
            // #4 and #5 read Needs sign-in to cswap (`relogin_required`), but only a login a
            // session reported expired (`login_expired_at`) was named here, so both fell through
            // every branch and the card and bell said "Every automatic account is full" with no
            // Sign in button. An account this computer reads signed out is named as such.
            if let Some(found) = snapshot.accounts.iter().find(|d| {
                endpoint::account_id(d) == a.id
                    && matches!(d.status.as_str(), "loginRequired" | "identityChanged")
            }) {
                let never_here = found.provider == Provider::Claude
                    && super::restore::last_plan(&a.selector)
                        == Some(super::restore::Plan::NoSavedLogin);
                return Some(json!({
                    "account": name,
                    "accountId": a.id,
                    "why": "signIn",
                    "here": !never_here,
                }));
            }
            let read = reading(&a.id);
            // CDXC:AgentProviders 2026-12-05 WHY:
            // A signed-in account with no fresh reading still carries its last one (Claude Swap's `lastGoodUsage`), and usage only grows inside a window, so a window the session's own model counts against that read 100% stays full until its reset. Such an account is named full by that window instead of "no usage reading right now" with a Switch to it; a window of another model (Fable for an Opus session) never counts here, as with a fresh reading.
            let last_known_full = || -> Vec<UsageWindow> {
                snapshot
                    .accounts
                    .iter()
                    .find(|d| {
                        endpoint::account_id(d) == a.id
                            && d.status == "ready"
                            && d.usage_error.is_some()
                    })
                    .map(|d| {
                        full(d)
                            .into_iter()
                            .filter(|w| resets(w).is_some_and(|at| at > now))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let windows = read.map(full).unwrap_or_else(last_known_full);
            if let Some(window) = windows
                .iter()
                .find(|w| w.model.is_some())
                .or_else(|| windows.first())
            {
                // It has room again once every one of them has reset.
                let free_at = windows
                    .iter()
                    .map(&resets)
                    .collect::<Option<Vec<_>>>()
                    .and_then(|times| times.into_iter().max());
                return Some(json!({
                    "account": name,
                    "accountId": a.id,
                    "why": "full",
                    "limit": window_name(window),
                    "resetsAt": free_at.map(|at| at.to_rfc3339()),
                }));
            }
            let room = read.is_some_and(|d| {
                super::recovery::reading_time(d).is_some()
                    && !d.usage.is_empty()
                    && d.limits()
                        .filter(|w| counts(w))
                        .all(|w| w.used_percent < 100.)
            });
            if !a.eligible {
                return Some(json!({
                    "account": name,
                    "accountId": a.id,
                    "why": "manual",
                    "room": a.disabled.is_none() && room,
                }));
            }
            // CDXC:AgentProviders 2026-12-03 WHY:
            // A signed-in automatic account whose usage can't be read right now (70 on m7-arch,
            // its token renewing) can't be picked automatically, since a switch needs a trusted
            // reading, yet it fell through every branch here, so the card named neither it nor a
            // way to move to it. It is named (`unread`), with Switch to it by hand, unless its last
            // reading shows it out on the session's own model (named `full` above; user,
            // 2026-12-05, CDXC:AgentProviders in packages/gx-chat-core/src/questions/account_wait.rs).
            let signed_in = snapshot
                .accounts
                .iter()
                .any(|d| endpoint::account_id(d) == a.id && d.status == "ready");
            (signed_in && !room && a.disabled.is_none())
                .then(|| json!({ "account": name, "accountId": a.id, "why": "unread" }))
        })
        .collect();
    json!({
        "provider": provider.id(),
        "limit": limit,
        "resetsAt": soonest.as_ref().map(|(at, _, _)| at.to_rfc3339()),
        "account": soonest.as_ref().map(|(_, name, _)| name.clone()),
        "accountLimit": soonest.map(|(_, _, limit)| limit),
        "model": model_label,
        "blocked": blocked,
        "alternative": alternative.map(super::model_fallback::Alternative::to_json),
    })
}

/// A window as the card names it: a model's own window by the model ("Fable"), others by their
/// label ("7d").
fn window_name(window: &UsageWindow) -> String {
    window
        .model
        .clone()
        .filter(|model| !model.trim().is_empty())
        .unwrap_or_else(|| window.label.clone())
}

/// Enters or refreshes the wait on `recovery` (saved by the caller). Emits ONE per-pool bell row
/// and push notification per exhaustion episode (Q4472), never one per chat and never repeated on
/// later passes or restarts.
///
/// Keyed by the accounts the session may move to (`pool`), so a workspace or a Space that ran out
/// gets its own single bell row and push notification without colliding with the others or being
/// cleared when another's accounts have room.
pub(super) fn enter_in_pool(
    state: &AppState,
    repo: &DomainRepository<'_>,
    session: &Value,
    recovery: &mut Value,
    mut wait: Value,
    provider: Provider,
    pool: Option<&super::workspace_pool::Pool>,
) {
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return;
    };
    let pool_key = super::workspace_pool::pool_key(provider, pool);
    let scoped_ids = pool.map(|ids| ids.to_vec());
    let accounts_name = match pool.and_then(|pool| pool.space.as_ref()) {
        Some(space) => format!("{}: {}", space.name, provider_title_name(provider)),
        None => provider_title_name(provider).to_string(),
    };
    let mut episodes = read_pool_episodes(repo.db);
    let session_ack = recovery
        .pointer("/accountWait/acknowledgedAt")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut episodes_dirty = false;
    let episode = match episodes.get_mut(&pool_key) {
        Some(existing) => {
            if let Some(next_resets) = wait["resetsAt"].as_str() {
                let now = Utc::now();
                let next_at = DateTime::parse_from_rfc3339(next_resets)
                    .ok()
                    .map(|at| at.with_timezone(&Utc));
                let existing_at = existing
                    .resets_at
                    .as_deref()
                    .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
                    .map(|at| at.with_timezone(&Utc));
                let replace_reset = match (existing_at, next_at) {
                    (None, Some(_)) => true,
                    (Some(cur), Some(next)) if cur <= now && next > now => true,
                    (Some(cur), Some(next)) if next > now && next < cur => true,
                    (None, None) if existing.resets_at.is_none() => true,
                    _ => false,
                };
                if replace_reset {
                    existing.resets_at = Some(next_resets.to_string());
                    if let Some(name) = wait["account"].as_str() {
                        existing.account_name = Some(name.to_string());
                    }
                    episodes_dirty = true;
                }
            }
            if existing.account_name.is_none() {
                if let Some(name) = wait["account"].as_str() {
                    existing.account_name = Some(name.to_string());
                    episodes_dirty = true;
                }
            }
            if existing.acknowledged_at.is_none() {
                if let Some(ack) = session_ack.clone() {
                    existing.acknowledged_at = Some(ack);
                    episodes_dirty = true;
                }
            }
            if existing.allowed_ids != scoped_ids {
                existing.allowed_ids = scoped_ids.clone();
                episodes_dirty = true;
            }
            existing.clone()
        }
        None => {
            let since = recovery
                .pointer("/accountWait/since")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| Utc::now().to_rfc3339());
            let pool_session_id = pool_notification_session_id(&pool_key);
            let (title, subtitle, body) =
                super::space_hold::bell(&wait, provider).unwrap_or_else(|| {
                    (
                        format!("{accounts_name} accounts at limit"),
                        pool_subtitle(&wait),
                        pool_body(&wait),
                    )
                });
            let notification_id = insert_notification_feed_row(
                repo.db,
                NewNotificationFeedRow {
                    project_id: ACCOUNT_NOTIFICATION_PROJECT_ID.to_string(),
                    session_id: pool_session_id.clone(),
                    kind: NOTIFICATION_FEED_KIND_FAILED,
                    title: title.clone(),
                    subtitle,
                    body,
                    agent_name: Some(provider.id().to_string()),
                    attention_event_id: None,
                },
            )
            .ok()
            .and_then(|item| item["id"].as_str().map(str::to_string));
            if let Some(id) = notification_id.as_deref() {
                broadcast_notification_feed_changed(state);
                crate::push::announce_pool_blocked(state, &title, &pool_session_id, id);
            }
            let created = PoolEpisode {
                resets_at: wait["resetsAt"].as_str().map(str::to_string),
                account_name: wait["account"].as_str().map(str::to_string),
                notification_id,
                since,
                acknowledged_at: session_ack.clone(),
                allowed_ids: scoped_ids,
            };
            episodes.insert(pool_key.clone(), created.clone());
            episodes_dirty = true;
            created
        }
    };
    if episodes_dirty {
        write_pool_episodes(repo.db, &episodes);
    }
    wait["provider"] = json!(provider.id());
    if pool_key != provider.id() {
        wait["poolKey"] = json!(pool_key);
    } else if let Some(fields) = wait.as_object_mut() {
        fields.remove("poolKey");
    }
    wait["notificationId"] = json!(episode.notification_id);
    wait["since"] = json!(episode.since);
    if let Some(ack) = episode.acknowledged_at.or(session_ack) {
        wait["acknowledgedAt"] = json!(ack);
    }
    // Once per wait: a pass keeps what the one before saved.
    if let Some(named) = wait["exactModel"].as_str() {
        if recovery["accountWait"]["exactModel"].is_null() {
            super::next_model::announce_exact(state, repo, session, named);
        }
    }
    recovery["accountWait"] = wait.clone();
    waits()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key(pid, sid), wait);
}

/// Ends the wait once the saved recovery no longer waits for room: a switch, a resume, Stop, or
/// another state. Legacy per-session bell rows (without `provider`) are dismissed here; shared
/// per-pool rows are settled in `settle_pools`.
pub(super) fn settle(state: &AppState, repo: &DomainRepository<'_>, pid: &str, sid: &str) {
    let Some(wait) = waits()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key(pid, sid))
        .cloned()
    else {
        return;
    };
    let session = match repo.get_session(pid, sid) {
        Ok(session) => session,
        Err(_) => return,
    };
    if let Some(saved) = session.as_ref().and_then(shown) {
        waits()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key(pid, sid), saved);
        return;
    }
    waits()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key(pid, sid));
    if wait["provider"].is_null() {
        if let Some(id) = wait["notificationId"].as_str() {
            if dismiss_notification(repo.db, id).is_ok_and(|removed| removed > 0) {
                broadcast_notification_feed_changed(state);
            }
        }
    }
}

/// Settles per-pool exhaustion episodes once the provider has an eligible account with room again
/// or no session is waiting on that pool anymore. Dismisses the shared pool bell row so a future
/// exhaustion starts a fresh red episode.
pub(super) fn settle_pools(
    state: &AppState,
    repo: &DomainRepository<'_>,
    registry: &Registry,
    snapshot: &Snapshot,
) {
    // Never settle persisted episodes before the first live usage discovery completes: an
    // unfetched snapshot treats every provider as having room and would wipe the episode and
    // re-fire bell/sound/banner/push on the next pass.
    if snapshot.fetched_at.is_none() {
        return;
    }
    let mut episodes = read_pool_episodes(repo.db);
    if episodes.is_empty() {
        return;
    }
    let mut active_pools: std::collections::HashSet<String> = waits()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .filter_map(wait_pool_key)
        .collect();
    // Also check persisted non-stopped sessions waiting or paused on a usage limit (including
    // `afterRestart` waits) so a restart never prematurely clears an active pool episode.
    if let Ok(sessions) = repo.list_sessions_excluding_stopped(None) {
        for session in sessions {
            let Some(recovery) = session.pointer("/runtimeSettings/accountRecovery") else {
                continue;
            };
            if recovery["trigger"] != crate::session_chat_notice::SESSION_CHAT_NOTICE_USAGE_LIMIT {
                continue;
            }
            if !matches!(recovery["status"].as_str(), Some("waiting" | "paused")) {
                continue;
            }
            if let Some(pool_key) = recovery.get("accountWait").and_then(wait_pool_key) {
                active_pools.insert(pool_key);
                continue;
            }
            if let Some(pid) = session["projectId"].as_str() {
                if let Some(project) = repo.get_project(pid).ok().flatten() {
                    if let Some(provider) = launch::provider(&project, &session) {
                        let pool = super::workspace_pool::session_pool(
                            repo.db, &project, &session, provider,
                        );
                        active_pools
                            .insert(super::workspace_pool::pool_key(provider, pool.as_ref()));
                    }
                }
            }
        }
    }
    let mut removed_any = false;
    let mut dismissed_any = false;
    episodes.retain(|episode_key, episode| {
        let provider = super::workspace_pool::provider_from_pool_key(episode_key);
        let has_room = provider.is_some_and(|p| {
            super::autopilot::provider_has_eligible_room_in_pool(
                registry,
                snapshot,
                p,
                episode.allowed_ids.as_deref(),
            )
        });
        let still_waiting = active_pools.contains(episode_key);
        if !has_room && still_waiting {
            return true;
        }
        removed_any = true;
        if let Some(id) = episode.notification_id.as_deref() {
            if dismiss_notification(repo.db, id).is_ok_and(|removed| removed > 0) {
                dismissed_any = true;
            }
        }
        false
    });
    if removed_any {
        write_pool_episodes(repo.db, &episodes);
    }
    if dismissed_any {
        broadcast_notification_feed_changed(state);
    }
}

/// User clicked Wait or Dismiss on an every-account-full card (Q4472): clears the red blocked dot
/// into the calm amber waiting clock across the pool's waiting chats and marks the pool bell row
/// read, while keeping automatic resume at reset active.
pub(crate) fn acknowledge(
    state: &AppState,
    repo: &DomainRepository<'_>,
    provider: Provider,
    clicked: &Value,
) -> Result<(), DomainStateError> {
    let now = Utc::now().to_rfc3339();
    let clicked_pool_key = clicked
        .pointer("/runtimeSettings/accountRecovery/accountWait")
        .and_then(wait_pool_key)
        .unwrap_or_else(|| provider.id().to_string());
    let mut episodes = read_pool_episodes(repo.db);
    let mut notification_to_read: Option<String> = None;
    let mut episodes_dirty = false;
    if let Some(episode) = episodes.get_mut(&clicked_pool_key) {
        if episode.acknowledged_at.is_none() {
            episode.acknowledged_at = Some(now.clone());
            episodes_dirty = true;
        }
        notification_to_read = episode.notification_id.clone();
    }
    if episodes_dirty {
        write_pool_episodes(repo.db, &episodes);
    }
    if let Some(id) = notification_to_read.as_deref() {
        if mark_notification_read(repo.db, id).is_ok_and(|changed| changed > 0) {
            broadcast_notification_feed_changed(state);
        }
    }
    let mut to_update: Vec<Value> = Vec::new();
    let clicked_key = (
        clicked["projectId"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        clicked["sessionId"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    );
    for session in repo.list_sessions_excluding_stopped(None)? {
        let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
        else {
            continue;
        };
        if waiting(&session).is_none() {
            continue;
        }
        let same_clicked = pid == clicked_key.0 && sid == clicked_key.1;
        let session_pool_key = session
            .pointer("/runtimeSettings/accountRecovery/accountWait")
            .and_then(wait_pool_key)
            .or_else(|| {
                repo.get_project(pid).ok().flatten().and_then(|project| {
                    let p = launch::provider(&project, &session)?;
                    let pool = super::workspace_pool::session_pool(repo.db, &project, &session, p);
                    Some(super::workspace_pool::pool_key(p, pool.as_ref()))
                })
            });
        let same_pool = session_pool_key.as_deref() == Some(clicked_pool_key.as_str());
        if same_clicked || same_pool {
            to_update.push(session);
        }
    }
    for session in to_update {
        let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
        else {
            continue;
        };
        let mut runtime = session["runtimeSettings"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let Some(recovery) = runtime
            .get_mut("accountRecovery")
            .and_then(Value::as_object_mut)
        else {
            continue;
        };
        let Some(wait) = recovery
            .get_mut("accountWait")
            .and_then(Value::as_object_mut)
        else {
            continue;
        };
        if wait.get("acknowledgedAt").and_then(Value::as_str).is_some() {
            continue;
        }
        wait.insert("acknowledgedAt".to_string(), json!(now));
        let wait_value = Value::Object(wait.clone());
        waits()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key(pid, sid), wait_value);
        let updated =
            endpoint::update_session_members(repo, &session, &runtime, &["accountRecovery"])?;
        endpoint::publish(state, repo, &updated)?;
        crate::session_chat_options::session_chat_terminal_notice_publisher(state, pid, sid)();
    }
    Ok(())
}

/// A usage-limit wait that no every-account-full card covers (Wait for reset, or a login Ghostex
/// does not track): the limit card says when Ghostex continues the session, `at`, and offers Stop
/// (CDXC:AgentProviders 2026-11-14 in recovery.rs, Q3229). No bell row or push: nothing is blocked,
/// the session waits as its settings say. Returns whether `recovery` changed and needs saving.
pub(super) fn enter_reset(
    state: &AppState,
    repo: &DomainRepository<'_>,
    session: &Value,
    recovery: &mut Value,
    at: Option<DateTime<Utc>>,
    next_model: &super::next_model::Next,
) -> bool {
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return false;
    };
    let existing = recovery
        .get("accountWait")
        .filter(|w| w.is_object())
        .cloned();
    if existing.as_ref().is_some_and(|w| w["mode"] != "reset") {
        return false;
    }
    let resets_at = at.map(|t| t.to_rfc3339());
    let since = existing
        .as_ref()
        .and_then(|w| w["since"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| Utc::now().to_rfc3339());
    let mut wait = json!({ "mode": "reset", "resetsAt": resets_at, "since": since });
    super::next_model::add_card_facts(&mut wait, next_model);
    let changed = existing.as_ref() != Some(&wait);
    // A thread that stays only because its model was asked for by name does say so.
    if let super::next_model::Next::Exact { named, .. } = next_model {
        if existing.is_none_or(|before| before["exactModel"].is_null()) {
            super::next_model::announce_exact(state, repo, session, named);
        }
    }
    recovery["accountWait"] = wait.clone();
    waits()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key(pid, sid), wait);
    changed
}

/// Drops the session's wait (and any legacy per-session bell row), before its recovery is replaced
/// at startup. Shared per-pool rows are settled in `settle_pools`.
pub(super) fn forget(state: &AppState, repo: &DomainRepository<'_>, session: &Value) {
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return;
    };
    waits()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key(pid, sid));
    let is_pool = session
        .pointer("/runtimeSettings/accountRecovery/accountWait/provider")
        .and_then(Value::as_str)
        .is_some();
    if !is_pool {
        if let Some(id) = session
            .pointer("/runtimeSettings/accountRecovery/accountWait/notificationId")
            .and_then(Value::as_str)
        {
            if dismiss_notification(repo.db, id).is_ok_and(|removed| removed > 0) {
                broadcast_notification_feed_changed(state);
            }
        }
    }
}

/// After a restart: a wait saved before it shows again at once, and one that ended while gxserver was down loses its bell row on the next `settle`.
pub(super) fn restore(session: &Value) {
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return;
    };
    if let Some(wait) = session
        .pointer("/runtimeSettings/accountRecovery/accountWait")
        .filter(|w| w.is_object())
    {
        waits()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key(pid, sid), wait.clone());
    }
}

/// Takes the wait of `session` off its card, before its recovery is replaced.
pub(super) fn drop_wait(session: &Value) {
    if let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str()) {
        waits()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&key(pid, sid));
    }
}

/// Whether a recovery state is a usage limit recovery gave up on: no account it could move the
/// session to (`needsAttention` with the `usageLimit` trigger). Nothing retries it, and no failed
/// row covers it, since a usage limit is no error.
pub(crate) fn limit_gave_up(recovery: &Value) -> bool {
    recovery["status"] == "needsAttention" && recovery["trigger"] == "usageLimit"
}

/// The bell row and the phone push for a usage limit recovery just gave up on: blocked, which
/// always alerts (CDXC:Notifications 2026-11-08 in packages/gx-core/src/alert_rule.rs).
pub(super) fn announce_limit_gave_up(
    state: &AppState,
    repo: &DomainRepository<'_>,
    session: &Value,
) {
    announce_blocked_chat(
        state,
        repo,
        session,
        LIMIT_GAVE_UP_REASON,
        crate::push::BlockedWhy::Usage,
    );
}

/// The bell row and the phone push for a chat that is blocked for `reason`.
pub(super) fn announce_blocked_chat(
    state: &AppState,
    repo: &DomainRepository<'_>,
    session: &Value,
    reason: &str,
    why: crate::push::BlockedWhy,
) {
    let (Some(pid), Some(sid)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return;
    };
    let subtitle = repo
        .get_project(pid)
        .ok()
        .flatten()
        .and_then(|p| p["name"].as_str().map(str::to_string))
        .unwrap_or_default();
    let Ok(item) = insert_notification_feed_row(
        repo.db,
        NewNotificationFeedRow {
            project_id: pid.to_string(),
            session_id: sid.to_string(),
            kind: NOTIFICATION_FEED_KIND_CUSTOM,
            title: session["title"]
                .as_str()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .unwrap_or("Session")
                .to_string(),
            subtitle,
            body: reason.to_string(),
            agent_name: notification_agent_icon(session),
            attention_event_id: Some(crate::notification_feed::blocks::BLOCKS_MARK.to_string()),
        },
    ) else {
        return;
    };
    broadcast_notification_feed_changed(state);
    if let Some(id) = item["id"].as_str() {
        crate::push::announce_blocked(
            state,
            repo,
            session,
            id,
            why,
            crate::push::PushRoute::default(),
        );
    }
}

/// What a session blocked at a usage limit recovery gave up on says, on its red dot and its row.
pub(crate) const LIMIT_GAVE_UP_REASON: &str =
    "Blocked: it hit its usage limit and Ghostex couldn't move it to an account with room.";

/// Since when the session waits with every account out of usage: the blocked red dot
/// (CDXC:Notifications 2026-11-08 in packages/gx-core/src/alert_rule.rs). Cleared once the user
/// clicks Wait or Dismiss (Q4472), turning the red dot into the calm amber waiting clock while
/// keeping automatic resume active.
pub(crate) fn blocked_since(session: &Value) -> Option<String> {
    let wait = waiting(session)?;
    if wait["acknowledgedAt"].is_string() {
        return None;
    }
    wait["since"]
        .as_str()
        .or_else(|| {
            session
                .pointer("/runtimeSettings/accountRecovery/updatedAt")
                .and_then(Value::as_str)
        })
        .map(str::to_string)
}

/// Whether this session's red blocked dot is already announced by the per-pool notification, so
/// clients draw the red dot without firing a separate sound and banner per chat (Q4472).
pub(crate) fn is_pool_blocked(session: &Value) -> bool {
    waiting(session)
        .is_some_and(|wait| wait["provider"].is_string() && !wait["acknowledgedAt"].is_string())
}

/// Additive sidebar presentation fields `(quotaResetsAt, quotaWaitState)` for sessions waiting on
/// an exhausted account pool or a reset wait (Q4472, harmonious with Antigravity Q4460/Q4461):
/// `"blocked"` while unacknowledged (red dot + amber countdown), `"waiting"` after Wait/Dismiss
/// or for a Wait-for-reset session (calm amber clock + countdown, no red dot).
pub(crate) fn presentation_fields(session: &Value) -> Option<(Option<String>, &'static str)> {
    if let Some(wait) = waiting(session) {
        let resets_at = wait["resetsAt"]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let state = if wait["acknowledgedAt"].is_string() {
            "waiting"
        } else {
            "blocked"
        };
        return Some((resets_at, state));
    }
    let recovery = session.pointer("/runtimeSettings/accountRecovery")?;
    if recovery["status"] == "waiting" && recovery["accountWait"]["mode"] == "reset" {
        let resets_at = recovery["accountWait"]["resetsAt"]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        return Some((resets_at, "waiting"));
    }
    None
}

/// The saved wait while the limit card should still show it: every account full, a wait for the
/// reset (`enter_reset`), or a wait a restart paused until the user continues it.
fn shown(session: &Value) -> Option<Value> {
    let recovery = session.pointer("/runtimeSettings/accountRecovery")?;
    let wait = recovery["accountWait"].clone();
    let keep = match recovery["status"].as_str() {
        Some("waiting") => recovery["reason"] == NO_ROOM || wait["mode"] == "reset",
        Some("paused") => wait["mode"] == "afterRestart",
        _ => false,
    };
    (keep && wait.is_object()).then_some(wait)
}

/// The saved wait, while the session's recovery is still waiting for an account with room.
fn waiting(session: &Value) -> Option<Value> {
    let recovery = session.pointer("/runtimeSettings/accountRecovery")?;
    (recovery["status"] == "waiting" && recovery["reason"] == NO_ROOM)
        .then(|| recovery["accountWait"].clone())
        .filter(Value::is_object)
}

fn pool_subtitle(wait: &Value) -> String {
    match wait["resetsAt"]
        .as_str()
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
    {
        Some(at) => format!("Paused until {}", local_clock_short(at.with_timezone(&Utc))),
        None => "Waiting to resume".to_string(),
    }
}

fn pool_body(wait: &Value) -> String {
    // Signed-out accounts first: they are why the pool reads at its limit while one of them may
    // have room, and signing one in keeps work going before the reset (see `describe_in_pool`).
    let signed_out: Vec<&str> = wait["blocked"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["why"] == "signIn")
        .filter_map(|entry| entry["account"].as_str())
        .collect();
    if let Some((last, rest)) = signed_out.split_last() {
        let names = if rest.is_empty() {
            format!("{last} isn't")
        } else {
            format!("{} and {last} aren't", rest.join(", "))
        };
        let when = match wait["resetsAt"]
            .as_str()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        {
            Some(at) => format!(
                "Otherwise work waits until {}.",
                local_clock_short(at.with_timezone(&Utc))
            ),
            None => "Otherwise work waits until an account has room.".to_string(),
        };
        return format!(
            "Couldn't move to another account: {names} signed in on this computer. Sign in to keep going now. {when}"
        );
    }
    match (
        wait["resetsAt"]
            .as_str()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok()),
        wait["account"]
            .as_str()
            .map(str::trim)
            .filter(|name| !name.is_empty()),
    ) {
        (Some(at), Some(account)) => format!(
            "Paused until {} when {account} resets. Waiting to resume automatically.",
            local_clock_short(at.with_timezone(&Utc))
        ),
        (Some(at), None) => format!(
            "Paused until {}. Waiting to resume automatically.",
            local_clock_short(at.with_timezone(&Utc))
        ),
        (None, _) => {
            "Every automatic account is full. Waiting to resume automatically when one resets."
                .to_string()
        }
    }
}

fn local_clock_short(at: DateTime<Utc>) -> String {
    let local = at.with_timezone(&chrono::Local);
    let today = chrono::Local::now().date_naive();
    let clock = crate::clock_text::moment(&local, "{time}");
    if local.date_naive() == today {
        format!("{clock}")
    } else if Some(local.date_naive()) == today.succ_opt() {
        format!("tomorrow {clock}")
    } else {
        format!("{} {clock}", local.format("%b %-d"))
    }
}
