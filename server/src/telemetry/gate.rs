/*
CDXC:Telemetry 2026-08-26:
The single opt-out chokepoint. Consulted at CAPTURE and again at FLUSH, so a
user who turns analytics off mid-run both stops producing events and discards
whatever is already queued — the queue is dropped, never drained on the way out.

There is deliberately exactly one of these functions in the whole codebase. A
second PostHog client, or an emitter that skips this call, is the bug class this
design exists to make impossible.
*/

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, OnceLock,
    },
    time::{Duration, Instant, SystemTime},
};

use serde_json::Value;

use crate::paths::GxserverPaths;

use super::taxonomy;

/// The cache is keyed on the settings file's MTIME, not on elapsed time: the
/// moment the app rewrites the file, the very next capture re-reads it, so
/// opting out takes effect immediately rather than after a timeout. This TTL is
/// only the ceiling for the degenerate case where the platform gives us no
/// mtime at all (and where the file is absent, so the answer is the default
/// anyway).
const SETTINGS_CACHE_TTL: Duration = Duration::from_secs(5);

pub const SETTINGS_FILE_NAME: &str = "native-sidebar-settings.json";
pub const ONBOARDING_STATE_FILE_NAME: &str = "gpui-first-run-onboarding-state.json";

/// The three outbound telemetry modes (Q29):
/// - `Full`: anonymous product telemetry plus weekly active count (default ON).
/// - `WeeklyCountOnly`: UI toggle OFF (`analyticsEnabled == false`, no hard opt-out).
///   All product telemetry is dropped and wiped; at most 1 minimal `install.weekly_count`
///   event is emitted per 7 active days.
/// - `Off`: hard opt-out (`DO_NOT_TRACK=1`, `GHOSTEX_TELEMETRY_DISABLED=1`,
///   `--no-analytics`, or remote SSH helper). Strictly 0 events ever.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TelemetryMode {
    Full,
    WeeklyCountOnly,
    Off,
}

impl TelemetryMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::WeeklyCountOnly => "weekly_count_only",
            Self::Off => "off",
        }
    }
}

/// Why telemetry is currently enabled, held, or disabled. Returned by the
/// read-only `/api/telemetryPreview` endpoint so Settings > About can explain
/// the exact state clearly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TelemetryStatusReason {
    Enabled,
    OnboardingPending,
    SettingsDisabled,
    EnvDisabled,
    ClientLaunchDisabled,
    RemoteHelper,
}

impl TelemetryStatusReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Enabled => "enabled",
            Self::OnboardingPending => "onboarding_pending",
            Self::SettingsDisabled => "settings_disabled",
            Self::EnvDisabled => "env_disabled",
            Self::ClientLaunchDisabled => "client_launch_disabled",
            Self::RemoteHelper => "remote_helper",
        }
    }
}

/*
CDXC:Telemetry 2026-08-27 (addendum v2, §3):
Everything this module reads out of the settings file, in ONE struct.

The `interface` profile property rides every event and comes from the same JSON
document the opt-out flag does. Giving it its
own reader would have meant a second `fs::metadata` + `read_to_string` on every
capture — literally doubling the syscall cost of the hottest path in telemetry
— so they are parsed during the read the gate was already doing and cached
behind the same mtime key. One stat per capture before this change; one stat per
capture after it.

`interface` is `Option` rather than defaulted: when the
settings file does not exist yet the honest answer is "unknown", and the addendum
is explicit that an unavailable profile field is OMITTED rather than guessed.
(The gate's own flag is different — it has a shipped default of ON, and a
missing file means the user has not opted out.)
*/
#[derive(Clone, Copy, Debug)]
pub struct SettingsProfile {
    pub analytics_enabled: bool,
    pub interface: Option<&'static str>,
}

struct SettingsCache {
    checked_at: Instant,
    modified_at: Option<SystemTime>,
    profile: SettingsProfile,
}

static SETTINGS_CACHE: OnceLock<Mutex<Option<SettingsCache>>> = OnceLock::new();
static ENVIRONMENT_OPT_OUT: OnceLock<bool> = OnceLock::new();
static INSTALL_ROLE_OPT_OUT: OnceLock<bool> = OnceLock::new();
static CLIENT_LAUNCH_OPT_OUT: AtomicBool = AtomicBool::new(false);
static ONBOARDING_RELEASED: AtomicBool = AtomicBool::new(false);

/// The command-line flag that turns analytics off for one run of the desktop
/// app or gxserver. Both turn it into `GHOSTEX_TELEMETRY_DISABLED=1` before
/// any thread starts, so it rides the same environment opt-out below and every
/// child process inherits it.
pub const NO_ANALYTICS_FLAG: &str = "--no-analytics";
pub const TELEMETRY_DISABLED_ENV: &str = "GHOSTEX_TELEMETRY_DISABLED";

/*
CDXC:Telemetry 2026-11-13 DECISION (Q2799, PR #588):
The user keeps analytics on with no Settings switch ("I need analytics ... if
people start turning them off I'll be lost") and opts people out the way other
apps do: a launch option. `GHOSTEX_TELEMETRY_DISABLED=1`, `DO_NOT_TRACK=1` or
`--no-analytics` on the desktop app or gxserver.

gxserver is long-lived (a launchd job on macOS, shared by every client), so a
desktop started with the option may find one already running without it. The
desktop then sends `analytics.off` over the loopback event endpoint in place of
every ping, and this flag opts the daemon out until it exits. It only ever turns
analytics OFF; nothing a client sends can turn them back on.
*/
pub fn opt_out_until_exit() {
    if !CLIENT_LAUNCH_OPT_OUT.swap(true, Ordering::SeqCst) {
        super::debug_log(
            "a client launched with analytics off; analytics are off until gxserver exits"
                .to_string(),
        );
    }
    if let Some(telemetry) = super::queue::handle() {
        super::task::purge_on_opt_out(telemetry.paths());
    }
}

/// Lift the first-run onboarding hold once the user completes or skips onboarding.
pub fn mark_onboarding_released() {
    ONBOARDING_RELEASED.store(true, Ordering::SeqCst);
}

/// True when this process was started with the launch option, as either
/// environment variable or the flag (which `main` turned into the variable).
pub fn launch_option_opts_out() -> bool {
    env_is_truthy(TELEMETRY_DISABLED_ENV) || env_is_truthy("DO_NOT_TRACK")
}

fn settings_cache() -> &'static Mutex<Option<SettingsCache>> {
    SETTINGS_CACHE.get_or_init(|| Mutex::new(None))
}

/// Process-lifetime opt-outs. Environment variables cannot change under a
/// running process, so this is resolved once.
fn environment_opts_out() -> bool {
    *ENVIRONMENT_OPT_OUT.get_or_init(|| {
        if launch_option_opts_out() {
            return true;
        }
        /*
        An escape hatch for a launch environment that knows it is a helper but
        was not installed as one. The rule that actually covers remote SSH
        helpers is `install_role_opts_out` below: it is durable, so it does not
        depend on any particular start command remembering to export this.
        */
        analytics_role_is_remote()
    })
}

/*
The durable half of the remote rule: a file written once by
`gxserver setup --analytics-role remote`, read here instead of trusting every
launch route to carry an environment variable. See `telemetry::role`.

Cached for the process lifetime because it is immutable after install — nothing
converts a remote helper into a desktop install without reinstalling it.
*/
fn install_role_opts_out(paths: &GxserverPaths) -> bool {
    *INSTALL_ROLE_OPT_OUT.get_or_init(|| super::role::marker_is_remote(paths))
}

pub(super) fn env_is_truthy(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .map(|value| {
            let value = value.trim();
            value == "1" || value.eq_ignore_ascii_case("true")
        })
        .unwrap_or(false)
}

pub fn analytics_role_is_remote() -> bool {
    std::env::var("GHOSTEX_ANALYTICS_ROLE")
        .ok()
        .map(|value| value.trim().eq_ignore_ascii_case("remote"))
        .unwrap_or(false)
}

/// `analyticsEnabled` from the shared sidebar settings file, plus the two
/// profile enums that live in the same document. Absent file, unparseable file,
/// or absent key all mean the shipped default for the flag: **on**. Only an
/// explicit `false` opts out, so a corrupt settings file never silently
/// disables a feature the user believes is running.
pub fn settings_profile(paths: &GxserverPaths) -> SettingsProfile {
    let settings_path = paths.app_config_dir.join(SETTINGS_FILE_NAME);
    let modified_at = std::fs::metadata(&settings_path)
        .ok()
        .and_then(|metadata| metadata.modified().ok());

    let mut cache = match settings_cache().lock() {
        Ok(cache) => cache,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some(entry) = cache.as_ref() {
        /*
        MTIME FIRST. A changed mtime always forces a re-read, so a user who
        flips the toggle off stops being counted at the next capture rather than
        at the end of some window. The elapsed-time arm below only covers the
        case where no mtime exists to compare — a missing settings file, or a
        filesystem that reports none — where re-reading a file that is not there
        every single capture would be pure syscall churn.
        */
        if modified_at.is_some() && entry.modified_at == modified_at {
            return entry.profile;
        }
        if modified_at.is_none()
            && entry.modified_at.is_none()
            && entry.checked_at.elapsed() < SETTINGS_CACHE_TTL
        {
            return entry.profile;
        }
    }

    let settings = crate::shared_settings_file::read_shared_settings(paths);
    let profile = SettingsProfile {
        analytics_enabled: settings
            .as_ref()
            .and_then(|settings| settings.get("analyticsEnabled").and_then(Value::as_bool))
            .unwrap_or(true),
        interface: read_settings_enum(
            settings.as_ref(),
            "preferredAgentInterface",
            taxonomy::INTERFACE_KINDS,
            "chat",
        ),
    };
    *cache = Some(SettingsCache {
        checked_at: Instant::now(),
        modified_at,
        profile,
    });
    profile
}

/*
`None` only when there is no settings document at all — that is the startup
race the addendum says to answer by omitting the property. Once the document
exists, an unknown or missing value normalizes to the shipped default, because
that default is what the app itself is rendering for the user at that moment;
reporting "unknown" there would understate a real, observable state.
*/
fn read_settings_enum(
    settings: Option<&Value>,
    key: &str,
    table: &'static [&'static str],
    default: &'static str,
) -> Option<&'static str> {
    let settings = settings?;
    Some(
        settings
            .get(key)
            .and_then(Value::as_str)
            .and_then(|value| taxonomy::match_enum(table, value))
            .unwrap_or(default),
    )
}

/// True when telemetry is hard-disabled by environment variable (`DO_NOT_TRACK=1`
/// or `GHOSTEX_TELEMETRY_DISABLED=1`), `--no-analytics` launch flag, or remote SSH
/// helper role. Hard opt-out emits strictly 0 events ever (not even weekly count).
pub fn is_hard_opted_out(paths: &GxserverPaths) -> bool {
    environment_opts_out()
        || CLIENT_LAUNCH_OPT_OUT.load(Ordering::SeqCst)
        || install_role_opts_out(paths)
}

/// Current 3-state telemetry mode (`full`, `weekly_count_only`, or `off`).
pub fn mode(paths: &GxserverPaths) -> TelemetryMode {
    if is_hard_opted_out(paths) {
        return TelemetryMode::Off;
    }
    if settings_profile(paths).analytics_enabled {
        TelemetryMode::Full
    } else {
        TelemetryMode::WeeklyCountOnly
    }
}

/// The one question every product capture and every flush asks.
pub fn is_enabled(paths: &GxserverPaths) -> bool {
    evaluate(paths).analytics_enabled
}

/// `is_enabled`, but handing back the profile enums the same cached read
/// produced, so the capture path never stats the settings file twice.
/// `analytics_enabled` here is the FULL gate answer (env + install role +
/// settings), not just the settings flag.
pub fn evaluate(paths: &GxserverPaths) -> SettingsProfile {
    /*
    Short-circuit before touching the filesystem, exactly as the original
    `!env && !role && settings_allow(..)` chain did: a process that is opted out
    by environment or by install role must not stat the settings file on every
    capture attempt for an answer it already knows.
    */
    if is_hard_opted_out(paths) {
        return SettingsProfile {
            analytics_enabled: false,
            interface: None,
        };
    }
    settings_profile(paths)
}

/// Exact reason why telemetry is active, held during first-run onboarding, or disabled.
pub fn status_reason(paths: &GxserverPaths) -> TelemetryStatusReason {
    if launch_option_opts_out() {
        return TelemetryStatusReason::EnvDisabled;
    }
    if analytics_role_is_remote() || install_role_opts_out(paths) {
        return TelemetryStatusReason::RemoteHelper;
    }
    if CLIENT_LAUNCH_OPT_OUT.load(Ordering::SeqCst) {
        return TelemetryStatusReason::ClientLaunchDisabled;
    }
    if !settings_profile(paths).analytics_enabled {
        return TelemetryStatusReason::SettingsDisabled;
    }
    if is_onboarding_held(paths) {
        return TelemetryStatusReason::OnboardingPending;
    }
    TelemetryStatusReason::Enabled
}

/*
CDXC:Telemetry 2026-11-24 (privacy overhaul, Q19):
Hold all outbound PostHog flushes on brand-new installs until first-run
onboarding finishes or is skipped, so zero bytes leave the machine before the
user sees the onboarding disclosure and toggle.

Existing upgraded users are never broken: an install is treated as past
onboarding as soon as ANY of the following is true:
1. This process already observed `onboarding.step` `"completed"` or `"skipped"`.
2. `gpui-first-run-onboarding-state.json` records `firstLaunchSetupComplete: true`
   (or legacy `windowsFirstLaunchSetupComplete: true`).
3. `state.db` already holds a prior `lastHeartbeatAt` or `lastWeeklyCountAt` in
   `analytics.state.v1`.
4. No setup is under way and `state.db` contains at least one user-visible
   project the user has, not one Ghostex made.

CDXC:Telemetry 2026-12-20 DECISION:
User picked "Hold analytics until setup ends" (Q8 `hold`). Since 12.5.0 gxserver
makes the No project project at its first start, which counted as a project and
lifted the hold before setup opened, and setup itself adds projects (an imported
chat's, Main Hub). So No project never counts, and no project counts while setup
is under way: its saved step (`setupProgress`, which brings setup back at the
next launch) or, where that file is out of reach (gxserver in WSL), a `started`
seen by this process.
*/
pub fn is_onboarding_held(paths: &GxserverPaths) -> bool {
    is_onboarding_held_with_released(paths, ONBOARDING_RELEASED.load(Ordering::SeqCst))
}

pub(super) fn is_onboarding_held_with_released(
    paths: &GxserverPaths,
    released_in_memory: bool,
) -> bool {
    if released_in_memory {
        return false;
    }
    let setup = read_setup_state(paths);
    if setup.complete {
        return false;
    }
    if !paths.state_db_file.is_file() {
        return true;
    }
    let Ok(db) = rusqlite::Connection::open_with_flags(
        &paths.state_db_file,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) else {
        // Fail closed while waiting for a busy database so first-run bytes do
        // not leak; the next flush cycle re-checks.
        return true;
    };
    if super::state::read_last_heartbeat_at(&db).is_some()
        || super::state::read_last_weekly_count_at(&db).is_some()
    {
        return false;
    }
    if setup.in_progress || super::onboarding::started_in_this_process() {
        return true;
    }
    !db_has_user_projects(paths, &db)
}

/// What the desktop's first-run state file says about setup.
#[derive(Default)]
struct SetupState {
    complete: bool,
    in_progress: bool,
}

fn read_setup_state(paths: &GxserverPaths) -> SetupState {
    let path = paths.app_state_dir.join(ONBOARDING_STATE_FILE_NAME);
    let Some(state) = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return SetupState::default();
    };
    SetupState {
        complete: state
            .get("firstLaunchSetupComplete")
            .or_else(|| state.get("windowsFirstLaunchSetupComplete"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        in_progress: state
            .get("setupProgress")
            .is_some_and(|progress| !progress.is_null()),
    }
}

/// Whether the install has a user-visible project besides No project, which gxserver makes itself.
fn db_has_user_projects(paths: &GxserverPaths, db: &rusqlite::Connection) -> bool {
    let visible_project_paths = || -> rusqlite::Result<Vec<Option<String>>> {
        db.prepare(
            "SELECT path FROM projects
                WHERE COALESCE(isRecentProject, 0) <> 1
                  AND COALESCE(visibility, 'visible') <> 'hidden'
                  AND (systemKind IS NULL OR systemKind <> 'remoteAttachCarrier')",
        )?
        .query_map([], |row| row.get(0))?
        .collect()
    };
    visible_project_paths()
        .unwrap_or_default()
        .iter()
        .any(|path| {
            !path
                .as_deref()
                .is_some_and(|path| crate::no_project::is_no_project_path(paths, path))
        })
}
