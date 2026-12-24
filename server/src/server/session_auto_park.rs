//! Tidy idle chats: the pass that moves a chat to Parked by itself when it has been idle for the
//! days set in Settings, or when its pull request merged.
//!
//! CDXC:Sessions 2026-12-03 DECISION:
//! User (28 Nov chat features page, Q5429, picked "Build now" again on 3 Dec): "Chats idle for N
//! days, or whose PR merged, move to Parked by themselves; a setting turns it off." This wires the
//! server's tidy rule to today's sidebar, whose shelf is Parked (`isParked`), instead of the
//! settled shelf of a sidebar version no client uses (session_lifecycle/sweep.rs). Options page,
//! user's picks: Settings shows it as "two rows" (Q5883), and it is "on, 7 days" by default (Q5884).
//!
//! CDXC:Sessions 2026-12-03 WHY:
//! The rules, each one a reason a chat must stay where the user left it:
//! - Only while parking is on (`enableSessionParking`): with it off there is no Parked section.
//! - Never a chat that works or waits on the user, a pinned one (a pin says "keep this in
//!   front"), a snoozed one (its wake time says when it matters), a coordinator or a
//!   coordinator's thread (they live under their coordinator, coordinators/endpoint.rs
//!   `set_parked`), or one already parked.
//! - Once per quiet stretch and once per merged PR: the pass records what it parked for
//!   (`runtimeSettings.autoPark`: the activity time it saw and the PR), so a chat the user takes
//!   back out of Parked stays out until it has new activity and goes quiet again, or another PR
//!   merges. Without this the next pass, a minute later, would park it again.
//! - "Merged" is the chat's own linked PR as work mode shows it (work_mode/presentation.rs),
//!   which is the PR the row's chip shows; outside work mode only the idle rule applies.
//! - It sleeps the chat when "Sleep session when parking" is on, as the Park action does.
//! - Never a chat the user is using: one on screen in a focused Ghostex window or typed into
//!   counts as active (`ClientPresence::note_session_used`, GitHub #1634).
//!
//! SEE-ALSO: packages/settings-catalog/src/general/sidebar.rs (the two settings rows),
//! server/src/server/background_tasks.rs (the minute pass this rides).

use std::sync::Arc;

use serde_json::{json, Map, Value};

use super::{schedule_presentation_session_delta, AppState};
use crate::domain::{DomainRepository, DomainStateError};
use crate::presentation::{is_active, presentation_activity};
use crate::session_lifecycle::session_last_activity_ms;
use crate::session_status::parse_iso_ms;
use crate::storage::open_gxserver_database;
use crate::work_mode::{presentation_session_work, work_cleanup_pull_request_key};

/// Days a chat stays idle before it is parked, while the setting says nothing.
pub(crate) const DEFAULT_AUTO_PARK_IDLE_DAYS: f64 = 7.0;
/// Whether a merged PR parks its chat, while the setting says nothing.
pub(crate) const DEFAULT_AUTO_PARK_ON_MERGE: bool = true;
/// At most this many chats parked in one pass, so a first pass after an update that finds a long
/// backlog spreads its deltas over a few minutes.
const MAX_PARKED_PER_PASS: usize = 50;

const DAY_MS: i64 = 24 * 60 * 60 * 1_000;
/// How stale the saved `runtimeSettings.lastUsedAt` may get before the pass writes a newer use, so
/// a chat on screen all day costs one row write an hour.
const USED_AT_SAVE_INTERVAL_MS: i64 = 60 * 60 * 1_000;

/// What the two settings say: the idle window (None is off) and the merge rule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AutoParkSettings {
    pub idle_days: Option<f64>,
    pub on_merge: bool,
}

pub(crate) fn auto_park_settings(settings: Option<&Value>) -> Option<AutoParkSettings> {
    let get = |key: &str| settings.and_then(|settings| settings.get(key));
    if get("enableSessionParking").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    // Settings > Sidebar > Park idle sessions after: "never", or a whole number of days as text
    // (AUTO_PARK_IDLE_OPTIONS in packages/settings-catalog). A number is read too.
    let idle_days = match get("autoParkIdleSessions") {
        None => Some(DEFAULT_AUTO_PARK_IDLE_DAYS),
        Some(Value::String(text)) => text.trim().parse::<f64>().ok(),
        Some(value) => value.as_f64(),
    }
    .filter(|days| days.is_finite() && *days > 0.0);
    let on_merge = get("autoParkWhenPullRequestMerges")
        .and_then(Value::as_bool)
        .unwrap_or(DEFAULT_AUTO_PARK_ON_MERGE);
    if idle_days.is_none() && !on_merge {
        return None;
    }
    Some(AutoParkSettings {
        idle_days,
        on_merge,
    })
}

/// Why the pass parks a chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AutoParkReason {
    Idle,
    Merged(String),
}

/// The pure rule for one chat, given what the store knows about it.
pub(crate) fn auto_park_reason(
    session: &Value,
    settings: AutoParkSettings,
    now_ms: i64,
    now_iso: &str,
    is_coordinator_or_thread: bool,
    merged_pull_request: Option<String>,
    used_at_ms: Option<i64>,
) -> Option<AutoParkReason> {
    let flag = |key: &str| session.get(key).and_then(Value::as_bool) == Some(true);
    if !is_active(session) || flag("isParked") || flag("isPinned") || is_coordinator_or_thread {
        return None;
    }
    let snoozed = session
        .get("snoozedUntil")
        .and_then(Value::as_str)
        .and_then(parse_iso_ms)
        .is_some_and(|wake_ms| wake_ms > now_ms);
    if snoozed || presentation_activity(session, now_iso) != "idle" {
        return None;
    }
    let record = session.pointer("/runtimeSettings/autoPark");
    let last_activity_ms = auto_park_activity_ms(session, now_iso, used_at_ms);
    if settings.on_merge {
        if let Some(key) = merged_pull_request {
            let parked_for = record
                .and_then(|record| record.get("pullRequest"))
                .and_then(Value::as_str);
            let saw_open = record
                .and_then(|record| record.get("openPullRequest"))
                .and_then(Value::as_str);
            if parked_for != Some(key.as_str()) && saw_open == Some(key.as_str()) {
                return Some(AutoParkReason::Merged(key));
            }
        }
    }
    let (Some(days), Some(last_activity_ms)) = (settings.idle_days, last_activity_ms) else {
        return None;
    };
    let window_ms = (days * DAY_MS as f64) as i64;
    if last_activity_ms >= now_ms.saturating_sub(window_ms) {
        return None;
    }
    // Parked once already for this quiet stretch, and the user took it back out.
    let parked_for_activity = record
        .and_then(|record| record.get("activityAt"))
        .and_then(Value::as_str)
        .and_then(parse_iso_ms);
    if parked_for_activity.is_some_and(|at| at >= last_activity_ms) {
        return None;
    }
    Some(AutoParkReason::Idle)
}

/// CDXC:Sessions 2026-12-10 WHY:
/// Issue #1544: after updating, every recently used chat came back Parked. The idle clock was the
/// sidebar's sort clock alone (`session_last_activity_ms`), which skips working stints shorter
/// than the meaningful threshold and waking or opening a chat (a plain terminal's clock even falls
/// back to its creation time), so a chat used an hour ago could read as idle for weeks. "Idle for
/// N days" means nothing happened there for N days, so the clock is the latest of that sort clock,
/// `lastActiveAt` (the last time the agent worked or asked), and the agent activity's own last
/// change (any turn, wake, terminal title activity or acknowledgement).
/// CDXC:Sessions 2026-12-15 WHY:
/// Issue #1634: a chat whose terminal was in use was still parked, because working in a terminal
/// moves none of those clocks. The clock also takes the last time the chat was on screen in a
/// focused Ghostex window or typed into (`used_at_ms`, held in memory by `ClientPresence`), and its
/// saved copy `runtimeSettings.lastUsedAt`, so a gxserver restart does not forget it.
pub(super) fn auto_park_activity_ms(
    session: &Value,
    now_iso: &str,
    used_at_ms: Option<i64>,
) -> Option<i64> {
    let parse = |value: Option<&Value>| value.and_then(Value::as_str).and_then(parse_iso_ms);
    [
        session_last_activity_ms(session, now_iso),
        parse(session.get("lastActiveAt")),
        parse(session.pointer("/runtimeSettings/agentActivity/lastChangedAt")),
        parse(session.pointer("/runtimeSettings/lastUsedAt")),
        used_at_ms,
    ]
    .into_iter()
    .flatten()
    .max()
}

/// Saves the chat's last use (`runtimeSettings.lastUsedAt`) when the remembered one is newer than
/// the saved one by more than `USED_AT_SAVE_INTERVAL_MS`.
fn save_used_at(
    db: &rusqlite::Connection,
    session: &Value,
    project_id: &str,
    session_id: &str,
    used_at_ms: Option<i64>,
) -> Result<(), DomainStateError> {
    let Some(used_at_ms) = used_at_ms else {
        return Ok(());
    };
    let saved_ms = session
        .pointer("/runtimeSettings/lastUsedAt")
        .and_then(Value::as_str)
        .and_then(parse_iso_ms);
    if saved_ms.is_some_and(|saved| used_at_ms.saturating_sub(saved) < USED_AT_SAVE_INTERVAL_MS) {
        return Ok(());
    }
    db.execute(
        "UPDATE sessions SET runtimeSettingsJson = json_set(COALESCE(runtimeSettingsJson, '{}'), '$.lastUsedAt', ?1) \
         WHERE projectId = ?2 AND sessionId = ?3",
        rusqlite::params![
            crate::session_status::iso_from_ms(used_at_ms),
            project_id,
            session_id
        ],
    )
    .map_err(db_error)?;
    Ok(())
}

fn db_error(error: impl std::fmt::Display) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    }
}

fn is_coordinator_or_thread(db: &rusqlite::Connection, project_id: &str, session_id: &str) -> bool {
    crate::coordinators::read_coordinator(db, project_id, session_id)
        .ok()
        .flatten()
        .is_some()
        || crate::coordinators::read_thread(db, project_id, session_id)
            .ok()
            .flatten()
            .is_some()
}

/// The chat's own linked PR as work mode shows it: its key (work_mode/cleanup.rs) and whether it
/// merged.
fn linked_pull_request(project: Option<&Value>, session: &Value) -> Option<(String, bool)> {
    let pull_request = presentation_session_work(project?, session)?
        .get("pullRequest")
        .cloned()?;
    let state = pull_request.get("state").and_then(Value::as_str)?;
    let key = work_cleanup_pull_request_key(
        pull_request
            .get("number")
            .and_then(Value::as_u64)
            .unwrap_or_default(),
        pull_request.get("url").and_then(Value::as_str),
    );
    Some((key, state == "merged"))
}

/// CDXC:Sessions 2026-12-17 WHY:
/// Issue #1746: a chat started minutes earlier came up Parked. Its folder was on a branch whose
/// PR had merged long before, so the merge rule parked it at its first quiet minute. A merged PR
/// parks only a chat the pass saw while that PR was still open (`autoPark.openPullRequest`), so
/// "the PR merged" means it merged while this chat worked on it.
fn remember_open_pull_request(
    db: &rusqlite::Connection,
    session: &Value,
    project_id: &str,
    session_id: &str,
    key: &str,
) -> Result<(), DomainStateError> {
    let seen = session
        .pointer("/runtimeSettings/autoPark/openPullRequest")
        .and_then(Value::as_str);
    if seen == Some(key) {
        return Ok(());
    }
    let mut record = session
        .pointer("/runtimeSettings/autoPark")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    record.insert("openPullRequest".to_string(), json!(key));
    db.execute(
        "UPDATE sessions SET runtimeSettingsJson = json_set(COALESCE(runtimeSettingsJson, '{}'), '$.autoPark', json(?1)) \
         WHERE projectId = ?2 AND sessionId = ?3",
        rusqlite::params![Value::Object(record).to_string(), project_id, session_id],
    )
    .map_err(db_error)?;
    Ok(())
}

/// One pass. Blocking: runs on the lifecycle sweep's worker.
pub(crate) fn run_session_auto_park_once(state: &Arc<AppState>) -> Result<(), DomainStateError> {
    let settings = crate::shared_settings_file::read_shared_settings(&state.paths);
    let Some(rules) = auto_park_settings(settings.as_ref()) else {
        return Ok(());
    };
    let sleep_when_parking = settings
        .as_ref()
        .and_then(|settings| settings.get("sleepSessionWhenParking"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let db = open_gxserver_database(&state.paths).map_err(db_error)?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let now = chrono::Utc::now();
    let now_ms = now.timestamp_millis();
    let now_iso = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let parked = repository.try_with_project_metadata(|projects| {
        let projects_by_id: std::collections::HashMap<&str, &Value> = projects
            .iter()
            .filter_map(|project| Some((project.get("projectId")?.as_str()?, project)))
            .collect();
        let mut parked = Vec::new();
        for session in repository.list_sessions_excluding_stopped(None)? {
            if parked.len() >= MAX_PARKED_PER_PASS {
                break;
            }
            let (Some(project_id), Some(session_id)) = (
                session.get("projectId").and_then(Value::as_str),
                session.get("sessionId").and_then(Value::as_str),
            ) else {
                continue;
            };
            let project = projects_by_id.get(project_id).copied();
            let used_at_ms = state
                .client_presence
                .session_used_at_ms(project_id, session_id);
            save_used_at(&db, &session, project_id, session_id, used_at_ms)?;
        let merged = match rules.on_merge {
            true => match linked_pull_request(project, &session) {
                Some((key, true)) => Some(key),
                Some((key, false)) => {
                    remember_open_pull_request(&db, &session, project_id, session_id, &key)?;
                    None
                }
                None => None,
            },
            false => None,
        };
        let Some(reason) = auto_park_reason(
            &session,
            rules,
            now_ms,
            &now_iso,
            false,
            merged,
            used_at_ms,
        ) else {
            continue;
        };
        if is_coordinator_or_thread(&db,project_id,session_id){continue;}
        let mut update = Map::new();
        update.insert("projectId".to_string(), json!(project_id));
        update.insert("sessionId".to_string(), json!(session_id));
        update.insert("isParked".to_string(), Value::Bool(true));
        let tx = rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
            .map_err(db_error)?;
        repository.update_session(&update)?;
        let activity_at = auto_park_activity_ms(&session, &now_iso, used_at_ms)
            .map(crate::session_status::iso_from_ms)
            .unwrap_or_else(|| now_iso.clone());
        let previous_pull_request = session
            .pointer("/runtimeSettings/autoPark/pullRequest")
            .cloned()
            .unwrap_or(Value::Null);
        let (reason_text, pull_request) = match &reason {
            AutoParkReason::Idle => ("idle", previous_pull_request),
            AutoParkReason::Merged(key) => ("merged", json!(key)),
        };
        let record = json!({
            "at": now_iso,
            "reason": reason_text,
            "activityAt": activity_at,
            "pullRequest": pull_request,
            "openPullRequest": session
                .pointer("/runtimeSettings/autoPark/openPullRequest")
                .cloned()
                .unwrap_or(Value::Null),
        });
        db.execute(
            "UPDATE sessions SET runtimeSettingsJson = json_set(COALESCE(runtimeSettingsJson, '{}'), '$.autoPark', json(?1)) \
             WHERE projectId = ?2 AND sessionId = ?3",
            rusqlite::params![record.to_string(), project_id, session_id],
        )
        .map_err(db_error)?;
        tx.commit().map_err(db_error)?;
        schedule_presentation_session_delta(state, &db, &repository, project_id, session_id)?;
        let asleep = session.get("lifecycleState").and_then(Value::as_str) == Some("sleeping");
        parked.push((project_id.to_string(), session_id.to_string(), asleep));
    }
    Ok(parked)
    })?;
    drop(repository);
    drop(db);
    if sleep_when_parking {
        for (project_id, session_id, asleep) in parked {
            if asleep {
                continue;
            }
            let mut params = Map::new();
            params.insert("projectId".to_string(), json!(project_id));
            params.insert("sessionId".to_string(), json!(session_id));
            let _ = super::zmx_http::dispatch_zmx_lifecycle_http_blocking(
                state,
                "/api/sleepSession".to_string(),
                "auto-park".to_string(),
                params,
            );
        }
    }
    Ok(())
}
