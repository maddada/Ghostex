/*
CDXC:Telemetry 2026-12-06 WHY:
The December 2026 PostHog audit found `onboarding.step` `project_added` and
`project_opened` never fired and `first_session` / `first_prompt` barely did:
nothing emitted the last three, and the desktop sent `project_added` only from
the Add Project dialog while its project list was empty (onboarding adds the
first project elsewhere). gxserver now owns the four milestones, so every
client (desktop, web, phone, CLI) counts once: `first_session` from the one
session INSERT, `first_prompt` from every prompt route, `project_added` from the
project INSERT, and `project_opened` from the desktop's project activation
(the only place a project is "opened") through `/api/recordClientEvent`.

A milestone fires only for an install whose first-run onboarding this gxserver
saw start (`started`), at most once per milestone, and only within
`FUNNEL_WINDOW_DAYS` of that start. Without that marker every existing install
would report its next session as its "first". The marker lives in
`analytics.state.v1` (`onboardingFunnel`), so it is wiped with the rest of the
product state when analytics are turned off or hard opted out.
*/

use std::sync::{LazyLock, Mutex};

use rusqlite::Connection;
use serde_json::{json, Value};

/// Milestones the funnel dedupes; `started`, `cli_detected`, `completed` and
/// `skipped` keep their old one-event-per-call behaviour.
pub const FUNNEL_MILESTONES: &[&str] = &[
    "first_prompt",
    "first_session",
    "project_added",
    "project_opened",
];

/// How long after onboarding started a milestone still counts as part of it.
pub const FUNNEL_WINDOW_DAYS: i64 = 14;

pub const ONBOARDING_FUNNEL_KEY: &str = "onboardingFunnel";

#[derive(Default)]
struct Funnel {
    loaded: bool,
    started_at: Option<chrono::DateTime<chrono::Utc>>,
    fired: Vec<&'static str>,
    dirty: bool,
}

static FUNNEL: LazyLock<Mutex<Funnel>> = LazyLock::new(Mutex::default);

fn lock() -> std::sync::MutexGuard<'static, Funnel> {
    FUNNEL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Reads the saved funnel once per process. A read only, so it is safe beside a
/// write transaction on another connection.
fn load_if_needed(funnel: &mut Funnel) {
    if funnel.loaded {
        return;
    }
    funnel.loaded = true;
    let Some(telemetry) = super::queue::handle() else {
        return;
    };
    let Ok(db) = crate::storage::open_gxserver_database(telemetry.paths()) else {
        return;
    };
    let Some(saved) = super::state::read_analytics_state(&db)
        .and_then(|state| state.get(ONBOARDING_FUNNEL_KEY).cloned())
    else {
        return;
    };
    funnel.started_at = saved
        .get("startedAt")
        .and_then(Value::as_str)
        .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
        .map(|parsed| parsed.with_timezone(&chrono::Utc));
    funnel.fired = saved
        .get("fired")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|step| super::taxonomy::match_enum(FUNNEL_MILESTONES, step))
        .collect();
}

/// Whether analytics may record anything for the funnel right now.
fn recording_allowed() -> bool {
    super::queue::handle().is_some_and(|telemetry| telemetry.is_enabled())
}

/// First-run onboarding started on this install: opens the funnel (once).
pub fn note_started() {
    if !recording_allowed() {
        return;
    }
    let mut funnel = lock();
    load_if_needed(&mut funnel);
    if funnel.started_at.is_none() {
        funnel.started_at = Some(chrono::Utc::now());
        funnel.dirty = true;
    }
}

/// First-run onboarding started on this gxserver (the gate releases its hold on
/// `completed` and `skipped` before it asks this).
pub(super) fn started_in_this_process() -> bool {
    lock().started_at.is_some()
}

/// Claims `milestone` for this install: true exactly once, while the funnel is
/// open. The caller captures the event only when this returns true.
pub fn claim(milestone: &'static str) -> bool {
    if !FUNNEL_MILESTONES.contains(&milestone) || !recording_allowed() {
        return false;
    }
    let mut funnel = lock();
    load_if_needed(&mut funnel);
    claim_in(&mut funnel, milestone, chrono::Utc::now())
}

fn claim_in(
    funnel: &mut Funnel,
    milestone: &'static str,
    now: chrono::DateTime<chrono::Utc>,
) -> bool {
    let Some(started_at) = funnel.started_at else {
        return false;
    };
    if now.signed_duration_since(started_at).num_days() >= FUNNEL_WINDOW_DAYS {
        return false;
    }
    if funnel.fired.contains(&milestone) {
        return false;
    }
    funnel.fired.push(milestone);
    funnel.dirty = true;
    true
}

/// Writes the funnel into `analytics.state.v1` when it changed (from the flush
/// task, like the activity timestamp, so emitters never write SQLite).
pub fn persist_pending(db: &Connection) {
    let saved = {
        let mut funnel = lock();
        if !funnel.dirty {
            return;
        }
        funnel.dirty = false;
        let Some(started_at) = funnel.started_at else {
            return;
        };
        json!({
            "startedAt": started_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "fired": funnel.fired,
        })
    };
    super::state::write_onboarding_funnel(db, saved);
}

/// Forgets the funnel in memory (the saved copy goes with the state wipe).
pub fn clear() {
    *lock() = Funnel {
        loaded: true,
        ..Funnel::default()
    };
}
