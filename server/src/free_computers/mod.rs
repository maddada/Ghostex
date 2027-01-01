//! Which computers are free for agents: whether somebody is using each one and since when, how
//! much room it has, and whether the user's rules let new work start there.
//!
//! Each gxserver watches its own computer in the background (`watch`), whether or not a Ghostex
//! window is open, and answers `/api/readComputerState` with its newest reading. The computer an
//! agent runs on asks its connected computers for theirs (`peers.rs`) and puts the rules on top
//! (`rules.rs`) for `ghostex computers`, `start-thread`, the Devices page and the phone.
//!
//! CDXC:FreeComputers 2026-12-23 DECISION:
//! User: "can u please write me live page about how we can have some sort of detector of when the user is actually using the machine or not which can be read by our tools basically so the agent knows which machines he can run work on? we need other stats too like ram/cpu/storage of each machine", then "Build it now". Privacy, as agreed on that page: only in use or away, since when, and the readings leave a computer, never the app, the film, the call or what is typed, nor why it counts as in use. Only the newest reading is kept, in memory, never on disk, and there is no history. It is read by the user's own connected computers with Agent access on, their agents and the paired phone. When a computer can't tell, it says so and agents treat that as in use.
//! SEE-ALSO: server/src/connected_computers/scope.rs and pairs.rs (the two lists that let another computer ask), packages/settings-catalog/src/pages/coordinators.rs, apps/desktop/src/app/window/settings_modal/tabs/remote/ (the Devices page).

#[cfg(target_os = "linux")]
#[path = "input_linux.rs"]
mod input;
#[cfg(target_os = "macos")]
#[path = "input_macos.rs"]
mod input;
#[cfg(windows)]
#[path = "input_windows.rs"]
mod input;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod input {
    use super::presence::{now_ms, Input, Look};
    pub(super) struct Watch;
    impl Watch {
        pub(super) fn new() -> Self {
            Self
        }
        pub(super) fn input(&mut self) -> Input {
            Input::Unknown
        }
        pub(super) fn look(&mut self, input: Input, _quiet: bool) -> Look {
            Look {
                input,
                hardware_at: None,
                watching_since: now_ms(),
                screen_off: false,
                busy: false,
            }
        }
    }
}
mod peers;
mod presence;
mod readings;
pub mod rules;
mod slow;
mod start;
pub mod view;

use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::domain::DomainRepository;
use crate::server::AppState;
use presence::{now_ms, Input, Look};
use rules::ComputerRules;

pub(crate) use peers::{answers, list_computer_states};
pub(crate) use presence::{drives_this_computer, note_agent_tool, note_native_tool, Use};
pub(crate) use slow::STARTED_FROM_COMPUTER_KEY;
pub use start::START_CHECK_PARAM;
pub(crate) use start::{
    check_create, mark_started_from, refusal_with, relay_refusal, say_own_rule, NOT_FREE_CODE,
};

/// This computer's own newest reading. Another computer may ask this one, and nothing more.
pub(crate) const READ_ENDPOINT: &str = "/api/readComputerState";
/// Every connected computer's reading with the rules applied, for this computer's own clients.
pub const LIST_ENDPOINT: &str = "/api/listComputerStates";
/// The Ghostex app says how long this Windows computer had no input, for a gxserver that can't
/// read it itself.
pub(crate) const REPORT_ENDPOINT: &str = "/api/reportComputerInput";

/// How often the input is looked at.
const INPUT_EVERY: Duration = Duration::from_secs(3);
/// Every this many looks the rest is read too: 15 seconds.
const LOOKS_PER_READING: u32 = 5;
/// The signs of use without input are only looked for once input has stopped this long.
const QUIET_AFTER_MS: i64 = 60_000;
/// The app reports every 15 seconds; an older report says nothing.
const APP_REPORT_VALID_MS: i64 = 50_000;

/// This computer now.
#[derive(Clone, Debug)]
pub(crate) struct Own {
    pub(crate) using: Use,
    pub(crate) since: Option<i64>,
    pub(crate) readings: readings::Readings,
    /// The display is asleep or locked: nobody is looking at what is on screen.
    pub(crate) screen_off: bool,
    /// Epoch milliseconds when this reading's full look ran.
    pub(crate) read_at: i64,
    /// The newest input that no agent made (epoch milliseconds).
    person_input_at: Option<i64>,
}

fn own() -> MutexGuard<'static, Option<Own>> {
    static OWN: OnceLock<Mutex<Option<Own>>> = OnceLock::new();
    OWN.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// This gxserver reads the input itself, so it takes no reports.
static READS_INPUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Whether the background `gx-computer-use` thread is running.
static WATCH_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Default)]
struct RefreshState {
    want_full: bool,
    completed_gen: u64,
}

fn refresh_signal() -> &'static (Mutex<RefreshState>, Condvar) {
    static SIGNAL: OnceLock<(Mutex<RefreshState>, Condvar)> = OnceLock::new();
    SIGNAL.get_or_init(|| (Mutex::new(RefreshState::default()), Condvar::new()))
}

struct AppReport {
    at: i64,
    look: Look,
}

fn app_report() -> MutexGuard<'static, Option<AppReport>> {
    static REPORT: OnceLock<Mutex<Option<AppReport>>> = OnceLock::new();
    REPORT
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn start(state: Arc<AppState>) {
    let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop = stopped.clone();
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let _ = shutdown.recv().await;
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let _ = std::thread::Builder::new()
        .name("gx-computer-use".to_string())
        .spawn(move || watch(&state, &stopped));
}

fn watch(state: &AppState, stopped: &std::sync::atomic::AtomicBool) {
    WATCH_RUNNING.store(true, std::sync::atomic::Ordering::Release);
    let mut watch = input::Watch::new();
    let mut reader = readings::Reader::default();
    let mut slowed = slow::Slowed::default();
    let mut looks = 0u32;
    let mut last: Option<Look> = None;
    let mut rules = saved_rules(state);
    let mut readings = readings::Readings::default();
    let mut read_at = now_ms();
    while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
        let requested_full = {
            let (lock, _) = refresh_signal();
            let mut signal = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::take(&mut signal.want_full)
        };
        let full = requested_full || looks.is_multiple_of(LOOKS_PER_READING);
        looks = looks.wrapping_add(1);
        let input = watch.input();
        READS_INPUT.store(
            input != Input::Unknown,
            std::sync::atomic::Ordering::Relaxed,
        );
        let now = now_ms();
        let look = if full {
            let quiet = match input {
                Input::At(at) => now - at >= QUIET_AFTER_MS,
                Input::NoneYet => true,
                Input::NoScreen(_) | Input::Unknown => false,
            };
            let mut look = watch.look(input, quiet);
            look.busy |= remote_screen_in_use();
            rules = saved_rules(state);
            readings = reader.read();
            read_at = now;
            look
        } else {
            // Between readings only the input is new.
            Look {
                input,
                ..last.unwrap_or_else(|| watch.look(input, false))
            }
        };
        last = Some(look);
        let look = match look.input {
            Input::Unknown => app_report()
                .as_ref()
                .filter(|report| now - report.at < APP_REPORT_VALID_MS)
                .map_or(look, |report| report.look),
            _ => look,
        };
        let (using, since, person_input_at) = {
            let mut tracker = presence::tracker();
            let (using, since) = tracker.look(look, now, rules.away_after_ms());
            (using, since, tracker.person_input(look))
        };
        *own() = Some(Own {
            using,
            since,
            readings: readings.clone(),
            screen_off: look.screen_off,
            read_at,
            person_input_at,
        });
        if full {
            slowed.tick(state, &rules, using);
            let (lock, condvar) = refresh_signal();
            let mut signal = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            signal.completed_gen = signal.completed_gen.wrapping_add(1);
            condvar.notify_all();
        }
        let (lock, condvar) = refresh_signal();
        let signal = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !signal.want_full {
            let _ = condvar.wait_timeout(signal, INPUT_EVERY);
        }
    }
    WATCH_RUNNING.store(false, std::sync::atomic::Ordering::Release);
}

/// Somebody controls this computer through Remote screen.
fn remote_screen_in_use() -> bool {
    crate::remote_screen::controlled_now()
}

pub(crate) fn saved_rules(state: &AppState) -> ComputerRules {
    crate::storage::open_gxserver_database(&state.paths)
        .ok()
        .and_then(|db| crate::coordinators::saved_computer_rules(&db).ok())
        .unwrap_or_default()
}

/// [`saved_rules`] with what a coordinator's Control panel has instead.
pub(crate) fn rules_for(state: &AppState, coordinator: Option<&(String, String)>) -> ComputerRules {
    let mut rules = saved_rules(state);
    let own = coordinator.and_then(|key| {
        let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
        crate::coordinators::control::computer_rules(&db, key).ok()
    });
    rules.by_id.extend(own.into_iter().flatten());
    rules
}

/// How many sessions run here.
fn running_sessions(state: &AppState) -> Option<usize> {
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    let sessions = DomainRepository::new(&db, state.metadata.server_id.as_str())
        .running_sessions()
        .ok()?;
    Some(
        sessions
            .iter()
            .filter(|session| crate::presentation::effective_lifecycle_state(session) == "running")
            .count(),
    )
}

/// The newest reading of this computer, as it leaves it.
fn own_reading(state: &AppState) -> Value {
    let Some(own) = own().clone() else {
        return json!({ "state": Use::NotSure.word(), "ageMs": 0 });
    };
    let mut reading = own.readings.to_json();
    reading["state"] = json!(own.using.word());
    reading["since"] = json!(own.since);
    reading["running"] = json!(running_sessions(state));
    reading["wakeAddresses"] = json!(crate::agent_controls::wake::own_addresses());
    reading["ageMs"] = json!((now_ms() - own.read_at).max(0));
    reading
}

pub(crate) fn own_now() -> Option<Own> {
    own().clone()
}

/// Requests an immediate full presence look (input, lock/sleep, busy) from the watch thread and
/// waits briefly for it, so a check right after wake or lid-open does not act on a stale reading.
pub(crate) fn fresh_own_now() -> Option<Own> {
    if !WATCH_RUNNING.load(std::sync::atomic::Ordering::Acquire) {
        return own_now();
    }
    const WAIT_LIMIT: Duration = Duration::from_secs(2);
    let (lock, condvar) = refresh_signal();
    let deadline = Instant::now() + WAIT_LIMIT;
    let mut signal = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let target = signal.completed_gen.wrapping_add(1);
    signal.want_full = true;
    condvar.notify_all();
    while signal.completed_gen != target {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        let (next, timed_out) = condvar
            .wait_timeout(signal, remaining)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        signal = next;
        if timed_out.timed_out() {
            break;
        }
    }
    drop(signal);
    own_now()
}

/// How long without input counts as away on this computer (from Settings > Coordinators).
pub(crate) fn away_after_ms(state: &AppState) -> i64 {
    saved_rules(state).away_after_ms()
}

/// Somebody typed or moved the pointer here after `since_ms` (not an agent). `false` too when this
/// computer's input can't be read.
pub(crate) fn person_input_after(since_ms: u64) -> bool {
    own()
        .as_ref()
        .and_then(|own| own.person_input_at)
        .is_some_and(|at| u64::try_from(at).is_ok_and(|at| at > since_ms))
}

/// `/api/readComputerState`.
pub(crate) fn read_endpoint_value(state: &AppState) -> Value {
    json!({
        "serverId": state.metadata.server_id,
        "name": crate::connected_computers::this_computer_name(),
        "reading": own_reading(state),
    })
}

/// `/api/reportComputerInput` `{ idleMs, screenOff, fullScreen }`.
pub(crate) fn report_endpoint_value(params: &Map<String, Value>) -> Value {
    let flag = |key: &str| params.get(key).and_then(Value::as_bool) == Some(true);
    let Some(idle) = params.get("idleMs").and_then(Value::as_u64) else {
        return json!({ "taken": false });
    };
    if READS_INPUT.load(std::sync::atomic::Ordering::Relaxed) {
        return json!({ "taken": false });
    }
    let now = now_ms();
    let mut report = app_report();
    let watching_since = report
        .as_ref()
        .filter(|last| now - last.at < APP_REPORT_VALID_MS)
        .map_or(now, |last| last.look.watching_since);
    *report = Some(AppReport {
        at: now,
        look: Look {
            input: Input::At(now - i64::try_from(idle).unwrap_or(i64::MAX / 2)),
            hardware_at: None,
            watching_since,
            screen_off: flag("screenOff"),
            busy: flag("fullScreen"),
        },
    });
    json!({ "taken": true })
}
