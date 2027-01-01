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
use crate::free_computers::{Own, Use};
#[cfg(any(windows, test))]
use crate::presentation::attention_state_with_local_lookups;
use crate::presentation::presentation_activity;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

const FIRST_PASS_DELAY: Duration = Duration::from_secs(3 * 60);
const PASS_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// A version the switch already tried to download is tried again only after this long.
/// An update that is already downloaded (`phase == "ready"`) is never held by this backoff.
const RETRY_SAME_VERSION_AFTER_MS: i64 = 6 * 60 * 60 * 1000;
/// An open Inbox card, Live page, question or pop-up holds an automatic update while the screen
/// stays awake, so someone reading without touching the mouse is not interrupted; after this long
/// with no input it stops waiting forever (a locked or sleeping screen never waits for it).
/// Freefall and an open Remote screen viewer window also yield once the screen has been locked or
/// asleep for this long.
const OPEN_SURFACE_MAX_WAIT_MS: i64 = 2 * 60 * 60 * 1000;
/// A computer-presence reading older than this (e.g. right after waking from sleep or unlocking
/// before a fresh look completes) is treated as `Use::NotSure`, never as `Use::Away` or screen-off.
const MAX_READING_AGE_MS: i64 = 30 * 1_000;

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
    freefall_active: bool,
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
            freefall_active: flag("freefallActive"),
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
    /// When the OS presence reading was taken (`None` when no reading exists). Readings older than
    /// [`MAX_READING_AGE_MS`] count as `Use::NotSure` with `screen_off = false`.
    reading_at_ms: Option<i64>,
    app: AppActivity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaitReason {
    AgentWorking,
    Typing,
    InCall,
    Freefall,
    Dictating,
    RemoteControl,
    InUse,
    OpenSurface,
}

/// Normalizes a raw `Own` reading against `now_ms`, downgrading stale readings (> 30 s) to
/// `Use::NotSure` so a timer firing immediately on wake from sleep never trusts pre-sleep state.
fn effective_presence(check: &AutoInstallCheck) -> (Use, Option<i64>, bool) {
    let stale = check
        .reading_at_ms
        .is_some_and(|at| check.now_ms.saturating_sub(at) > MAX_READING_AGE_MS);
    if stale {
        (Use::NotSure, None, false)
    } else {
        (check.using, check.since_ms, check.screen_off)
    }
}

/// Decides whether an automatic Ghostex update must wait for a later pass.
///
/// CDXC:RemoteMachines 2026-12-29 WHY:
/// GitHub #3258: "Keep this machine up to date" / Settings > Updates Auto-update used to check
/// only `any_agent_working`, and only before the download started, so on macOS and Windows it
/// closed and relaunched Ghostex while the user was reading an Inbox card or Live page or came
/// back mid-download. It now reuses `free_computers::fresh_own_now()` (the same in-use / away
/// detector as `ghostex computers`, refreshed immediately so wake-from-sleep readings are never
/// stale) plus the app's own live state, checked both before starting a download (`phase ==
/// "available"`) and again right before restarting once the download finishes (`phase == "ready"`,
/// while the app holds before relaunch). It never restarts while an agent works, text is typed, a
/// voice call or dictation runs, or someone controls this computer via Remote screen. Freefall and
/// an open Remote screen viewer window wait while the screen stays awake (and while locked/asleep
/// for less than 2 hours) and yield once the screen has been locked or asleep for
/// `OPEN_SURFACE_MAX_WAIT_MS` (2 hours); on a machine whose display never sleeps or locks, leaving
/// either open continues to hold automatic updates. An open card, Live page, question or pop-up
/// waits while the screen is awake, up to 2 hours, and installs immediately once the screen is
/// locked or asleep. When OS input cannot be read
/// (`Use::NotSure`, or a reading older than 30 s), the check falls back to Ghostex's own
/// interaction clock (`appIdleMs` / `appUptimeMs` / `local_client_active`) and the same 2-hour cap
/// so those machines still receive updates once left idle. Manual updates (`start_install(state,
/// "request")`) never call this gate and go at once.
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
    if check.remote_controlled {
        return Some(WaitReason::RemoteControl);
    }
    let (using, since_ms, screen_off) = effective_presence(check);
    let locked_long_enough = using == Use::Away
        && screen_off
        && since_ms
            .map(|since| check.now_ms.saturating_sub(since))
            .is_some_and(|ms| ms >= OPEN_SURFACE_MAX_WAIT_MS);
    if check.app.remote_control_open && !locked_long_enough {
        return Some(WaitReason::RemoteControl);
    }
    if check.app.freefall_active && !locked_long_enough {
        return Some(WaitReason::Freefall);
    }
    match using {
        Use::InUse => Some(WaitReason::InUse),
        Use::Away => {
            if screen_off || !check.app.open_surface {
                return None;
            }
            let away_for = since_ms.map(|since| check.now_ms.saturating_sub(since));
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

/// Whether `phase` is eligible for an automatic pass, and whether `last_auto_attempt` backoff
/// applies (`phase == "ready"` is already downloaded and never waits six hours).
fn auto_pass_phase_eligible(
    phase: &str,
    version: &str,
    last_attempt: Option<&AutoAttempt>,
) -> bool {
    match phase {
        "ready" => true,
        "available" => !last_attempt.is_some_and(|attempt| {
            attempt.version == version
                && age_ms(&attempt.at).is_some_and(|age| age < RETRY_SAME_VERSION_AFTER_MS)
        }),
        _ => false,
    }
}

fn check_from_snapshot(
    state: &AppState,
    away_after_ms: i64,
    any_agent_working: bool,
    own: Option<&Own>,
    report: &Map<String, Value>,
) -> AutoInstallCheck {
    let (using, since_ms, screen_off, reading_at_ms) = match own {
        Some(own) => (own.using, own.since, own.screen_off, Some(own.read_at)),
        None => (Use::NotSure, None, false, None),
    };
    let local_client_active = matches!(
        state.client_presence.active_source(),
        Some(ActivePresence::Local { .. })
    );
    AutoInstallCheck {
        now_ms: chrono::Utc::now().timestamp_millis(),
        away_after_ms,
        any_agent_working,
        remote_controlled: crate::remote_screen::controlled_now(),
        server_call_active: crate::voice_agent::has_active_call(),
        local_client_active,
        using,
        since_ms,
        screen_off,
        reading_at_ms,
        app: AppActivity::from_report(report),
    }
}

/// CDXC:RemoteMachines 2026-10-16 WHY:
/// The update restarts the app and gxserver but not the zmx sessions, so agents keep running through it; the switch still waits for a moment when nobody is using the computer and no agent is working, because the app's windows close and reopen under the user and a turn that is streaming would lose its live view for those seconds. A version whose download failed is retried after six hours, not every pass; an update already downloaded (`ready`) waits until you're away and restarts without waiting six hours.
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
    if !supported || !auto_pass_phase_eligible(phase, &version, record.last_auto_attempt.as_ref()) {
        return;
    }
    let busy_state = state.clone();
    let (any_working, away_after_ms, own) = tokio::task::spawn_blocking(move || {
        (
            any_agent_working(&busy_state),
            crate::free_computers::away_after_ms(&busy_state),
            crate::free_computers::fresh_own_now(),
        )
    })
    .await
    .unwrap_or((true, 15 * 60_000, None));
    // Re-read the app's live state after the blocking presence look so typing, a call, or an open
    // card that started during the fresh look is caught right before restarting.
    let report = match ask_app(state, "status").await {
        AppAnswer::Report(fresh) => fresh,
        _ => return,
    };
    let fresh_phase = report
        .get("phase")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if report.get("supported").and_then(Value::as_bool) != Some(true)
        || !auto_pass_phase_eligible(fresh_phase, &version, record.last_auto_attempt.as_ref())
    {
        return;
    }
    let check = check_from_snapshot(state, away_after_ms, any_working, own.as_ref(), &report);
    if wait_reason(&check).is_some() {
        return;
    }
    if fresh_phase == "available" {
        let mut record = read_settled_record(&state.paths);
        record.last_auto_attempt = Some(AutoAttempt {
            version,
            at: now_iso(),
        });
        write_record(&state.paths, &record);
    }
    let _ = start_install(state, "auto").await;
}

/// Whether `session` holds an automatic Ghostex update on native Windows, where replacing the app
/// folder ends `wmx.exe` and every open terminal or agent:
/// - any working agent,
/// - any agent waiting for an answer from the user (approval, prompt, question, connector card;
///   not a plain finished-turn badge),
/// - any open plain terminal (no agent, because Windows cannot tell whether a foreground command
///   is running inside it; see `zmx/foreground_job.rs`).
/// Idle agent chats do not hold the update: they stay in the list and resume when written to.
#[cfg(any(windows, test))]
fn windows_session_holds_auto_update(session: &Value, now: &str) -> bool {
    let activity = presentation_activity(session, now);
    if activity == "working" {
        return true;
    }
    if activity == "attention"
        && attention_state_with_local_lookups(session, now, false)
            .get("kind")
            .and_then(Value::as_str)
            != Some("finished")
    {
        return true;
    }
    session
        .get("agentId")
        .and_then(Value::as_str)
        .is_none_or(|id| id.trim().is_empty() || id == "terminal")
}

/// A running session whose agent is working (on macOS/Linux/WSL one waiting on the user is not:
/// its question survives the restart; on native Windows an update ends `wmx.exe`, so waiting
/// agents and open plain terminals also hold the automatic update).
fn any_agent_working(state: &AppState) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return true;
    };
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let Ok(sessions) = repository.list_sessions_with_lifecycle_state("running") else {
        return true;
    };
    let now = now_iso();
    #[cfg(windows)]
    {
        sessions
            .iter()
            .any(|session| windows_session_holds_auto_update(session, &now))
    }
    #[cfg(not(windows))]
    {
        sessions
            .iter()
            .any(|session| presentation_activity(session, &now) == "working")
    }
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
            reading_at_ms: Some(NOW - 2_000),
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
        base.since_ms = Some(NOW - OPEN_SURFACE_MAX_WAIT_MS - 60_000);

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
    }

    #[test]
    fn freefall_and_remote_viewer_wait_until_locked_for_two_hours() {
        let mut freefall = away_check();
        freefall.app.freefall_active = true;
        // Awake and away: still waits.
        assert_eq!(wait_reason(&freefall), Some(WaitReason::Freefall));
        // Locked for 20 minutes: still waits.
        freefall.screen_off = true;
        assert_eq!(wait_reason(&freefall), Some(WaitReason::Freefall));
        // Locked for 2+ hours: no longer blocks updates forever.
        freefall.since_ms = Some(NOW - OPEN_SURFACE_MAX_WAIT_MS);
        assert_eq!(wait_reason(&freefall), None);

        let mut viewer = away_check();
        viewer.app.remote_control_open = true;
        assert_eq!(wait_reason(&viewer), Some(WaitReason::RemoteControl));
        viewer.screen_off = true;
        assert_eq!(wait_reason(&viewer), Some(WaitReason::RemoteControl));
        viewer.since_ms = Some(NOW - OPEN_SURFACE_MAX_WAIT_MS);
        assert_eq!(wait_reason(&viewer), None);
    }

    #[test]
    fn stale_presence_reading_counts_as_not_sure() {
        let mut check = away_check();
        check.screen_off = true;
        // Reading is 45 s old (e.g. just woke from sleep before fresh look): must not trust
        // pre-sleep screen_off/Away when Ghostex saw recent activity or an open surface.
        check.reading_at_ms = Some(NOW - 45_000);
        check.app.open_surface = true;
        check.app.app_idle_ms = Some(5 * 60 * 1_000);
        assert_eq!(wait_reason(&check), Some(WaitReason::InUse));

        check.app.app_idle_ms = Some(30 * 60 * 1_000);
        assert_eq!(wait_reason(&check), Some(WaitReason::OpenSurface));
    }

    #[test]
    fn ready_phase_is_not_held_back_by_six_hour_download_backoff() {
        let recent = AutoAttempt {
            version: "15.1.0".to_string(),
            at: now_iso(),
        };
        assert!(!auto_pass_phase_eligible(
            "available",
            "15.1.0",
            Some(&recent)
        ));
        assert!(auto_pass_phase_eligible("ready", "15.1.0", Some(&recent)));
        assert!(!auto_pass_phase_eligible("downloading", "15.1.0", None));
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

    /// Drives a fake renderer over `state.event_hub`, answering `appUpdate` commands with
    /// `responder` and recording every received `(op, auto)` pair.
    async fn spawn_fake_renderer<F>(
        state: &Arc<AppState>,
        mut responder: F,
    ) -> (
        Arc<std::sync::Mutex<Vec<(String, Option<bool>)>>>,
        tokio::task::JoinHandle<()>,
    )
    where
        F: FnMut(&str, Option<bool>) -> serde_json::Value + Send + 'static,
    {
        let (tx, mut rx) = state.event_hub.client_channel();
        state
            .event_hub
            .register_renderer_client("fake-app", tx)
            .await;
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen_task = seen.clone();
        let hub = state.event_hub.clone();
        let handle = tokio::spawn(async move {
            while let Some(event) = rx.recv().await {
                if event.get("type").and_then(Value::as_str) != Some("rendererCommand") {
                    continue;
                }
                let Some(cmd) = event.get("command") else {
                    continue;
                };
                if cmd.get("action").and_then(Value::as_str) != Some("appUpdate") {
                    continue;
                }
                let command_id = cmd
                    .get("commandId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let payload = cmd.get("payload");
                let op = payload
                    .and_then(|p| p.get("op"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let auto = payload.and_then(|p| p.get("auto")).and_then(Value::as_bool);
                seen_task.lock().unwrap().push((op.clone(), auto));
                let report = responder(&op, auto);
                let mut reply = Map::new();
                reply.insert(
                    "type".to_string(),
                    serde_json::json!("rendererCommandResult"),
                );
                reply.insert("commandId".to_string(), serde_json::json!(command_id));
                reply.insert("ok".to_string(), serde_json::json!(true));
                reply.insert(
                    "result".to_string(),
                    serde_json::json!({ "ok": true, "appUpdate": report }),
                );
                hub.handle_renderer_command_result(&reply).await;
            }
        });
        (seen, handle)
    }

    fn test_state_with_auto_on() -> (tempfile::TempDir, Arc<AppState>) {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        std::fs::create_dir_all(&paths.app_config_dir).expect("config dir");
        let state = crate::server::tests::helpers::test_app_state_for(paths, "S9a");
        let mut record = read_settled_record(&state.paths);
        record.auto_update = true;
        write_record(&state.paths, &record);
        (temp, state)
    }

    #[tokio::test]
    async fn ready_back_in_use_waits_and_ready_away_restarts_without_six_hour_backoff() {
        let (_temp, state) = test_state_with_auto_on();
        let phase = Arc::new(std::sync::Mutex::new(("available", 20 * 60 * 1_000u64)));
        let phase_task = phase.clone();
        let (seen, handle) = spawn_fake_renderer(&state, move |op, auto| {
            let mut guard = phase_task.lock().unwrap();
            let (current_phase, idle_ms) = *guard;
            match op {
                "status" => serde_json::json!({
                    "supported": true,
                    "phase": current_phase,
                    "availableVersion": "15.1.0",
                    "appIdleMs": idle_ms,
                }),
                "install" if auto == Some(true) && current_phase == "available" => {
                    guard.0 = "downloading";
                    serde_json::json!({
                        "accepted": true,
                        "autoHold": true,
                        "supported": true,
                        "phase": "downloading",
                        "availableVersion": "15.1.0",
                    })
                }
                "install" => {
                    guard.0 = "installing";
                    serde_json::json!({
                        "accepted": true,
                        "supported": true,
                        "phase": "installing",
                        "availableVersion": "15.1.0",
                    })
                }
                _ => serde_json::json!({}),
            }
        })
        .await;

        // Pass 1: away + available -> starts auto download with autoHold, no pending_install yet.
        run_pass(&state).await;
        let record = read_settled_record(&state.paths);
        assert!(
            record.pending_install.is_none(),
            "auto download must not set pending_install"
        );
        assert!(record.last_auto_attempt.is_some());
        assert!(seen
            .lock()
            .unwrap()
            .iter()
            .any(|(op, auto)| op == "install" && *auto == Some(true)));

        // Download finishes, user came back meanwhile (idle 5 s): ready + in use must wait.
        seen.lock().unwrap().clear();
        *phase.lock().unwrap() = ("ready", 5_000);
        run_pass(&state).await;
        assert!(
            !seen.lock().unwrap().iter().any(|(op, _)| op == "install"),
            "ready + back in use must not restart"
        );
        assert!(read_settled_record(&state.paths).pending_install.is_none());

        // User goes away again (idle 20 min): ready restarts right away despite recent last_auto_attempt.
        *phase.lock().unwrap() = ("ready", 20 * 60 * 1_000);
        run_pass(&state).await;
        assert!(
            seen.lock()
                .unwrap()
                .iter()
                .any(|(op, auto)| op == "install" && *auto == Some(true)),
            "ready + away must restart"
        );
        let record = read_settled_record(&state.paths);
        assert_eq!(
            record.pending_install.as_ref().map(|p| p.source.as_str()),
            Some("auto")
        );
        handle.abort();
    }

    #[tokio::test]
    async fn held_ready_update_installs_immediately_on_manual_request() {
        let (_temp, state) = test_state_with_auto_on();
        let (seen, handle) = spawn_fake_renderer(&state, |op, auto| match op {
            "status" => serde_json::json!({
                "supported": true,
                "phase": "ready",
                "availableVersion": "15.1.0",
                "appIdleMs": 1_000,
                "openSurface": true,
            }),
            "install" => {
                assert_ne!(auto, Some(true), "manual request must not pass auto=true");
                serde_json::json!({
                    "accepted": true,
                    "supported": true,
                    "phase": "installing",
                    "availableVersion": "15.1.0",
                })
            }
            _ => serde_json::json!({}),
        })
        .await;

        let result = start_install(&state, "request").await;
        assert!(
            result.is_ok(),
            "manual Update now must succeed while held and in use"
        );
        assert!(seen
            .lock()
            .unwrap()
            .iter()
            .any(|(op, auto)| op == "install" && auto.is_none()));
        assert_eq!(
            read_settled_record(&state.paths)
                .pending_install
                .as_ref()
                .map(|p| p.source.as_str()),
            Some("request")
        );
        handle.abort();
    }

    #[tokio::test]
    async fn older_app_without_auto_hold_records_pending_install_as_before() {
        let (_temp, state) = test_state_with_auto_on();
        let (_seen, handle) = spawn_fake_renderer(&state, |op, _auto| match op {
            "status" => serde_json::json!({
                "supported": true,
                "phase": "available",
                "availableVersion": "15.1.0",
            }),
            "install" => serde_json::json!({
                "accepted": true,
                "supported": true,
                "phase": "checking",
                "availableVersion": "15.1.0",
            }),
            _ => serde_json::json!({}),
        })
        .await;

        run_pass(&state).await;
        assert_eq!(
            read_settled_record(&state.paths)
                .pending_install
                .as_ref()
                .map(|p| p.source.as_str()),
            Some("auto")
        );
        handle.abort();
    }

    #[test]
    fn windows_holds_for_working_or_waiting_agents_and_open_terminals_not_idle_agents() {
        let now = "2026-12-30T08:00:00Z";
        let working_agent = serde_json::json!({
            "id": "S1",
            "agentId": "claude",
            "lifecycleState": "running",
            "runtimeSettings": {
                "agentActivity": { "activity": "working", "lastChangedAt": now }
            }
        });
        let waiting_agent = serde_json::json!({
            "id": "S2",
            "agentId": "claude",
            "lifecycleState": "running",
            "runtimeSettings": {
                "agentActivity": {
                    "activity": "attention",
                    "attentionSource": "approval",
                    "lastChangedAt": now
                }
            }
        });
        let finished_agent = serde_json::json!({
            "id": "S3",
            "agentId": "claude",
            "lifecycleState": "running",
            "runtimeSettings": {
                "agentActivity": {
                    "activity": "attention",
                    "attentionSource": "turnComplete",
                    "lastChangedAt": now
                }
            }
        });
        let idle_agent = serde_json::json!({
            "id": "S4",
            "agentId": "claude",
            "lifecycleState": "running",
            "runtimeSettings": {
                "agentActivity": { "activity": "idle", "lastChangedAt": now }
            }
        });
        let imported_idle_agent = serde_json::json!({
            "id": "S5",
            "kind": "terminal",
            "agentId": "claude",
            "lifecycleState": "running",
            "runtimeSettings": {
                "agentActivity": { "activity": "idle", "lastChangedAt": now }
            }
        });
        let plain_terminal = serde_json::json!({
            "id": "T1",
            "kind": "terminal",
            "lifecycleState": "running",
        });

        assert!(windows_session_holds_auto_update(&working_agent, now));
        assert!(windows_session_holds_auto_update(&waiting_agent, now));
        assert!(!windows_session_holds_auto_update(&finished_agent, now));
        assert!(!windows_session_holds_auto_update(&idle_agent, now));
        assert!(!windows_session_holds_auto_update(
            &imported_idle_agent,
            now
        ));
        assert!(windows_session_holds_auto_update(&plain_terminal, now));
    }
}
