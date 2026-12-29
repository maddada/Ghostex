//! The "Keep this machine up to date" / Auto-update switch: installs an available Ghostex update
//! on its own once nobody is using this computer and no agent here is working.
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use serde_json::{Map, Value};
use tokio::sync::Notify;

use super::http::start_install;
use super::record::{age_ms, now_iso, read_settled_record, write_record, AutoAttempt};
use super::status::{ask_app, AppAnswer};
use crate::client_presence::ActivePresence;
use crate::domain::DomainRepository;
use crate::free_computers::Use;
use crate::presentation::presentation_activity;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

const FIRST_PASS_DELAY: Duration = Duration::from_secs(3 * 60);
const PASS_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// A version the switch already tried is tried again only after this long.
const RETRY_SAME_VERSION_AFTER_MS: i64 = 6 * 60 * 60 * 1000;
/// An open Inbox card, Live page, question or pop-up holds an automatic update while the screen
/// stays awake, so someone reading without touching the mouse is not interrupted; after this long
/// with no input it stops waiting forever (a locked or sleeping screen never waits for it).
const OPEN_SURFACE_MAX_WAIT_MS: i64 = 2 * 60 * 60 * 1000;

static WAKE: LazyLock<Notify> = LazyLock::new(Notify::new);

pub(super) fn wake_auto_update() {
    WAKE.notify_one();
}

pub(crate) fn spawn_app_auto_update_task(state: &Arc<AppState>) -> tokio::task::JoinHandle<()> {
    let state = state.clone();
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut wait = FIRST_PASS_DELAY;
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(wait) => {}
                _ = WAKE.notified() => {}
            }
            wait = PASS_INTERVAL;
            run_pass(&state).await;
        }
    })
}

/// Live signals from the desktop app's `appUpdate` status answer (all optional so older apps stay
/// compatible).
#[derive(Clone, Copy, Debug, Default)]
struct AppActivity {
    typing: bool,
    in_call: bool,
    dictating: bool,
    remote_control_open: bool,
    open_surface: bool,
    window_focused: bool,
    app_idle_ms: Option<i64>,
    app_uptime_ms: Option<i64>,
}

impl AppActivity {
    fn from_report(report: &Map<String, Value>) -> Self {
        let flag = |key: &str| report.get(key).and_then(Value::as_bool) == Some(true);
        let millis = |key: &str| {
            report
                .get(key)
                .and_then(Value::as_u64)
                .and_then(|ms| i64::try_from(ms).ok())
        };
        Self {
            typing: flag("typing"),
            in_call: flag("inCall"),
            dictating: flag("dictating"),
            remote_control_open: flag("remoteControlOpen"),
            open_surface: flag("openSurface"),
            window_focused: flag("windowFocused"),
            app_idle_ms: millis("appIdleMs"),
            app_uptime_ms: millis("appUptimeMs"),
        }
    }
}

/// What the automatic update pass needs to decide whether to install now or wait for the next pass.
#[derive(Clone, Copy, Debug)]
struct AutoInstallCheck {
    now_ms: i64,
    away_after_ms: i64,
    any_agent_working: bool,
    remote_controlled: bool,
    server_call_active: bool,
    local_client_active: bool,
    using: Use,
    since_ms: Option<i64>,
    screen_off: bool,
    app: AppActivity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaitReason {
    AgentWorking,
    Typing,
    InCall,
    Dictating,
    RemoteControl,
    InUse,
    OpenSurface,
}

/// Decides whether an automatic Ghostex update must wait for a later pass.
///
/// CDXC:RemoteMachines 2026-12-29 WHY:
/// GitHub #3258: "Keep this machine up to date" / Settings > Updates Auto-update used to check
/// only `any_agent_working`, so on macOS and Windows it closed and relaunched Ghostex while the
/// user was reading an Inbox card or Live page. It now reuses `free_computers::own_now()` (the
/// same in-use / away detector as `ghostex computers`, with the user's away-after limit and screen
/// lock/sleep) plus the app's own live state: it never restarts while an agent works, text is
/// typed, a call, dictation or remote control runs, or the computer is `Use::InUse`. An open card,
/// Live page, question or pop-up also waits while the screen is awake, up to
/// `OPEN_SURFACE_MAX_WAIT_MS` (2 hours) so a page left open overnight never stalls updates forever
/// (a locked or sleeping screen installs without waiting for that cap). When OS input cannot be
/// read (`Use::NotSure`), the check falls back to Ghostex's own interaction clock (`appIdleMs` /
/// `appUptimeMs` / `local_client_active`) and the same open-surface cap so those machines still
/// receive updates once left idle. Manual updates (`start_install(state, "request")`) never call
/// this gate and go at once.
fn wait_reason(check: &AutoInstallCheck) -> Option<WaitReason> {
    if check.any_agent_working {
        return Some(WaitReason::AgentWorking);
    }
    if check.app.typing {
        return Some(WaitReason::Typing);
    }
    if check.server_call_active || check.app.in_call {
        return Some(WaitReason::InCall);
    }
    if check.app.dictating {
        return Some(WaitReason::Dictating);
    }
    if check.remote_controlled || check.app.remote_control_open {
        return Some(WaitReason::RemoteControl);
    }
    match check.using {
        Use::InUse => Some(WaitReason::InUse),
        Use::Away => {
            if check.screen_off || !check.app.open_surface {
                return None;
            }
            let away_for = check
                .since_ms
                .map(|since| check.now_ms.saturating_sub(since));
            if away_for.is_some_and(|ms| ms >= OPEN_SURFACE_MAX_WAIT_MS) {
                None
            } else {
                Some(WaitReason::OpenSurface)
            }
        }
        Use::NotSure => {
            if check.local_client_active {
                return Some(WaitReason::InUse);
            }
            let idle_ms = check.app.app_idle_ms.or(check.app.app_uptime_ms);
            if idle_ms.is_some_and(|ms| ms < check.away_after_ms) {
                return Some(WaitReason::InUse);
            }
            if check.app.open_surface {
                if idle_ms.is_some_and(|ms| ms >= OPEN_SURFACE_MAX_WAIT_MS) {
                    None
                } else {
                    Some(WaitReason::OpenSurface)
                }
            } else if check.app.window_focused && idle_ms.is_none() {
                Some(WaitReason::InUse)
            } else {
                None
            }
        }
    }
}

/// CDXC:RemoteMachines 2026-10-16 WHY:
/// The update restarts the app and gxserver but not the zmx sessions, so agents keep running through it; the switch still waits for a moment when nobody is using the computer and no agent is working, because the app's windows close and reopen under the user and a turn that is streaming would lose its live view for those seconds. A version that failed is retried after six hours, not every pass.
async fn run_pass(state: &Arc<AppState>) {
    let record = read_settled_record(&state.paths);
    if !record.auto_update || record.pending_install.is_some() {
        return;
    }
    let AppAnswer::Report(report) = ask_app(state, "status").await else {
        return;
    };
    let supported = report.get("supported").and_then(Value::as_bool) == Some(true);
    let phase = report
        .get("phase")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(version) = report
        .get("availableVersion")
        .and_then(Value::as_str)
        .filter(|version| !version.trim().is_empty())
        .map(str::to_string)
    else {
        return;
    };
    if !supported || phase != "available" {
        return;
    }
    if record.last_auto_attempt.as_ref().is_some_and(|attempt| {
        attempt.version == version
            && age_ms(&attempt.at).is_some_and(|age| age < RETRY_SAME_VERSION_AFTER_MS)
    }) {
        return;
    }
    let busy_state = state.clone();
    let (any_working, away_after_ms) = tokio::task::spawn_blocking(move || {
        (
            any_agent_working(&busy_state),
            crate::free_computers::away_after_ms(&busy_state),
        )
    })
    .await
    .unwrap_or((true, 15 * 60_000));
    let own = crate::free_computers::own_now();
    let (using, since_ms, screen_off) = match own {
        Some(own) => (own.using, own.since, own.screen_off),
        None => (Use::NotSure, None, false),
    };
    let local_client_active = matches!(
        state.client_presence.active_source(),
        Some(ActivePresence::Local { .. })
    );
    let check = AutoInstallCheck {
        now_ms: chrono::Utc::now().timestamp_millis(),
        away_after_ms,
        any_agent_working: any_working,
        remote_controlled: crate::remote_screen::controlled_now(),
        server_call_active: crate::voice_agent::has_active_call(),
        local_client_active,
        using,
        since_ms,
        screen_off,
        app: AppActivity::from_report(&report),
    };
    if wait_reason(&check).is_some() {
        return;
    }
    let mut record = read_settled_record(&state.paths);
    record.last_auto_attempt = Some(AutoAttempt {
        version,
        at: now_iso(),
    });
    write_record(&state.paths, &record);
    let _ = start_install(state, "auto").await;
}

/// A running session whose agent is working (one waiting on the user is not: its question survives the restart).
fn any_agent_working(state: &AppState) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return true;
    };
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let Ok(sessions) = repository.list_sessions_with_lifecycle_state("running") else {
        return true;
    };
    let now = now_iso();
    sessions
        .iter()
        .any(|session| presentation_activity(session, &now) == "working")
}

#[cfg(test)]
mod tests {
    use super::*;

    const AWAY_AFTER: i64 = 15 * 60 * 1_000;
    const NOW: i64 = 1_700_000_000_000;

    fn away_check() -> AutoInstallCheck {
        AutoInstallCheck {
            now_ms: NOW,
            away_after_ms: AWAY_AFTER,
            any_agent_working: false,
            remote_controlled: false,
            server_call_active: false,
            local_client_active: false,
            using: Use::Away,
            since_ms: Some(NOW - 20 * 60 * 1_000),
            screen_off: false,
            app: AppActivity::default(),
        }
    }

    #[test]
    fn installs_when_away_and_nothing_active() {
        assert_eq!(wait_reason(&away_check()), None);
    }

    #[test]
    fn waits_when_computer_is_in_use() {
        let mut check = away_check();
        check.using = Use::InUse;
        assert_eq!(wait_reason(&check), Some(WaitReason::InUse));
    }

    #[test]
    fn waits_for_hard_live_activities_even_when_away_or_screen_off() {
        let mut base = away_check();
        base.screen_off = true;

        let mut working = base;
        working.any_agent_working = true;
        assert_eq!(wait_reason(&working), Some(WaitReason::AgentWorking));

        let mut typing = base;
        typing.app.typing = true;
        assert_eq!(wait_reason(&typing), Some(WaitReason::Typing));

        let mut server_call = base;
        server_call.server_call_active = true;
        assert_eq!(wait_reason(&server_call), Some(WaitReason::InCall));

        let mut app_call = base;
        app_call.app.in_call = true;
        assert_eq!(wait_reason(&app_call), Some(WaitReason::InCall));

        let mut dictating = base;
        dictating.app.dictating = true;
        assert_eq!(wait_reason(&dictating), Some(WaitReason::Dictating));

        let mut controlled = base;
        controlled.remote_controlled = true;
        assert_eq!(wait_reason(&controlled), Some(WaitReason::RemoteControl));

        let mut viewer = base;
        viewer.app.remote_control_open = true;
        assert_eq!(wait_reason(&viewer), Some(WaitReason::RemoteControl));
    }

    #[test]
    fn open_card_or_page_waits_while_awake_but_not_forever_or_when_locked() {
        let mut check = away_check();
        check.app.open_surface = true;
        // Away 20 minutes with screen on: someone may still be reading the page.
        assert_eq!(wait_reason(&check), Some(WaitReason::OpenSurface));

        // Screen locked or asleep: installs immediately.
        let mut locked = check;
        locked.screen_off = true;
        assert_eq!(wait_reason(&locked), None);

        // Screen stayed on, away for 2+ hours: does not wait forever.
        let mut overnight = check;
        overnight.since_ms = Some(NOW - OPEN_SURFACE_MAX_WAIT_MS);
        assert_eq!(wait_reason(&overnight), None);
    }

    #[test]
    fn not_sure_uses_app_idle_and_still_updates_when_left_alone() {
        let mut check = away_check();
        check.using = Use::NotSure;
        check.since_ms = None;

        // Recent local Ghostex interaction waits.
        let mut active = check;
        active.local_client_active = true;
        assert_eq!(wait_reason(&active), Some(WaitReason::InUse));

        // App interaction inside away_after_ms waits.
        let mut recent = check;
        recent.app.app_idle_ms = Some(5 * 60 * 1_000);
        assert_eq!(wait_reason(&recent), Some(WaitReason::InUse));

        // Open card or page waits until OPEN_SURFACE_MAX_WAIT_MS, then installs.
        let mut open = check;
        open.app.open_surface = true;
        open.app.app_idle_ms = Some(30 * 60 * 1_000);
        assert_eq!(wait_reason(&open), Some(WaitReason::OpenSurface));
        open.app.app_idle_ms = Some(OPEN_SURFACE_MAX_WAIT_MS);
        assert_eq!(wait_reason(&open), None);

        // No open surface and idle past away_after_ms installs.
        let mut idle = check;
        idle.app.app_idle_ms = Some(AWAY_AFTER);
        assert_eq!(wait_reason(&idle), None);

        // Older app that sends no idle or uptime fields still installs when unfocused & quiet.
        assert_eq!(wait_reason(&check), None);
    }
}
