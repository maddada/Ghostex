//! The Cua driver notice of Freefall: when the driver installed on this computer (Trycua's
//! `cua-driver`, which the user's agents use to control apps and browsers) is behind the newest
//! official release, Freefall's panel, its Settings page and the phone recommend the update once,
//! with a button that runs it here. `cuaDriver` in the Freefall state carries the notice (null:
//! nothing to show); `/api/freefallCommand` takes `checkCuaDriver`, `updateCuaDriver` and
//! `dismissCuaDriver`.
//!
//! The update is Trycua's own installer from its official address, which refuses an archive that
//! doesn't match the release's SHA256SUMS. It counts as done only when the driver itself then
//! reports the new version. Nothing is downloaded before the user presses Update.
//!
//! CDXC:Freefall 2026-12-24 DECISION: User: "we need to make sure that if someone uses Freefall and they are on the older Cua driver, then we recommend them to update to the latest one (because there are updates that allow it to control the browsers much better)". The driver is updated on Linux and Windows too, unlike the managed tools list (CDXC:ManagedTools 2026-10-26), because it is already installed there and the user pressed Update; a missing driver is never offered.
//! CDXC:Freefall 2026-12-24 WHY: Trycua has published a new minor version almost every day, so "Not now until a newer version" alone would ask daily. After Not now, or an update made here, the notice also stays away for `QUIET_DAYS`. Patch releases never show it.
//! SEE-ALSO: server/src/managed_tools/desktop_control.rs (the macOS and Linux update script), apps/desktop/src/app/helpers/os_cli/cli_settings_actions.rs (the Windows install script; change both together), apps/desktop/src/app/freefall/cua_driver.rs, apps/desktop/src/app/window/settings_modal/tabs/freefall.rs, apps/mobile/app/src/remoteScreen/voice/freefallCuaDriver.tsx.

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::install::Client;
use crate::managed_tools::desktop_control;
use crate::managed_tools::tools::{self, ToolId};
use crate::managed_tools::{platform, run, Log, INSTALL_LOCK};
use crate::paths::GxserverPaths;

/// How long an answer about the installed and newest version is used.
const CHECK_TTL: Duration = Duration::from_secs(6 * 60 * 60);
/// How long the notice stays away after Not now or an update.
const QUIET_DAYS: i64 = 14;
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const LATEST_TIMEOUT: Duration = Duration::from_secs(20);
const UPDATE_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// How many of the installer's last lines a failure shows.
const FAILURE_LINES: usize = 6;
/// The first version with the rebuilt browser control (trycua/cua #9974).
const BETTER_BROWSER_CONTROL: &str = "0.85.0";

/// Runs the Windows installer the way the desktop's own install button does.
const WINDOWS_UPDATE: &str = concat!(
    "$ProgressPreference = 'SilentlyContinue'; ",
    "[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12; ",
    "$env:CUA_DRIVER_NO_CONNECT = '1'; ",
    "$PSDefaultParameterValues['Repair-CuaDriverStaleDaemon:AutoConfirm'] = $true; ",
    "$cuaScript = $null; ",
    "try { $cuaScript = Invoke-RestMethod -UseBasicParsing -TimeoutSec 15 -Uri 'https://cua.ai/driver/install.ps1' } catch { }; ",
    "if ($cuaScript) { Invoke-Expression $cuaScript } else { ",
    "Write-Host 'cua.ai did not answer, so the installer comes from GitHub (trycua/cua) instead.'; ",
    "$cuaRaw = 'https://raw.githubusercontent.com/trycua/cua/main/libs/cua-driver/scripts'; ",
    "$cuaDir = Join-Path ([IO.Path]::GetTempPath()) ('cua-driver-install-' + [Guid]::NewGuid().ToString('N')); ",
    "New-Item -ItemType Directory -Path $cuaDir -Force | Out-Null; ",
    "try { ",
    "Invoke-WebRequest -UseBasicParsing -Uri ($cuaRaw + '/install.ps1') -OutFile (Join-Path $cuaDir 'install.ps1'); ",
    "Invoke-WebRequest -UseBasicParsing -Uri ($cuaRaw + '/_install-common.psm1') -OutFile (Join-Path $cuaDir '_install-common.psm1'); ",
    "& (Join-Path $cuaDir 'install.ps1'); ",
    "if (-not $?) { throw 'The Cua Driver installer failed.' } ",
    "} finally { Remove-Item -LiteralPath $cuaDir -Recurse -Force -ErrorAction SilentlyContinue } }"
);
/// The installed version, then the driver's own answer about the newest one. The PATH is read
/// again, so a driver installed since this process started is found.
const WINDOWS_CHECK: &str = concat!(
    "$env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User'); ",
    "$cua = (Get-Command cua-driver -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source; ",
    "if ($cua) { & $cua --version; & $cua check-update --json }"
);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Versions {
    current: String,
    latest: String,
}

#[derive(Clone, Default)]
enum Update {
    #[default]
    Idle,
    Running {
        step: &'static str,
    },
    Done {
        version: String,
    },
    Failed {
        message: String,
        lines: Vec<String>,
    },
}

#[derive(Default)]
struct State {
    checked: Option<(Instant, Client)>,
    versions: Option<Versions>,
    update: Update,
}

static STATE: Mutex<State> = Mutex::new(State {
    checked: None,
    versions: None,
    update: Update::Idle,
});
/// One check at a time; a second caller waits and uses its answer.
static CHECKING: Mutex<()> = Mutex::new(());

fn state() -> MutexGuard<'static, State> {
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Not now, or an update made here: the version it was about, and when.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Quiet {
    version: String,
    at_ms: i64,
}

fn quiet_path(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join("freefall-cua-driver.json")
}

fn read_quiet(paths: &GxserverPaths) -> Option<Quiet> {
    let text = std::fs::read_to_string(quiet_path(paths)).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    Some(Quiet {
        version: value["version"].as_str()?.to_string(),
        at_ms: value["atMs"].as_i64()?,
    })
}

fn stay_quiet(paths: &GxserverPaths, version: &str) -> Result<(), String> {
    let path = quiet_path(paths);
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    let body = json!({ "version": version, "atMs": chrono::Utc::now().timestamp_millis() });
    std::fs::write(&path, body.to_string()).map_err(|error| error.to_string())
}

/// Whether the notice is due: a newer major or minor version, not one the user already said
/// Not now to, and not within `QUIET_DAYS` of that.
fn due(versions: &Versions, quiet: Option<&Quiet>, now_ms: i64) -> bool {
    let line = tools::minor_line;
    if line(&versions.latest) <= line(&versions.current) {
        return false;
    }
    quiet.is_none_or(|quiet| {
        line(&versions.latest) > line(&quiet.version)
            && now_ms - quiet.at_ms >= QUIET_DAYS * 24 * 60 * 60 * 1000
    })
}

/// `cuaDriver` in the Freefall state, from what the last check found; null when there is nothing
/// to say. Reads no program, so it is cheap enough for every state frame.
pub(super) fn view(paths: &GxserverPaths) -> Value {
    let (versions, update) = {
        let state = state();
        (state.versions.clone(), state.update.clone())
    };
    match update {
        Update::Running { step } => json!({
            "state": "updating",
            "step": step,
            "latest": versions.map(|versions| versions.latest),
        }),
        Update::Done { version } => json!({ "state": "updated", "current": version }),
        Update::Failed { message, lines } => json!({
            "state": "failed",
            "message": message,
            "lines": lines,
        }),
        Update::Idle => {
            let Some(versions) = versions else {
                return Value::Null;
            };
            let now_ms = chrono::Utc::now().timestamp_millis();
            if !due(&versions, read_quiet(paths).as_ref(), now_ms) {
                return Value::Null;
            }
            json!({
                "state": "available",
                "current": versions.current,
                "latest": versions.latest,
                "betterBrowserControl": tools::newer(BETTER_BROWSER_CONTROL, &versions.current)
                    && !tools::newer(BETTER_BROWSER_CONTROL, &versions.latest),
            })
        }
    }
}

/// Whether the desktop is on Windows, where the driver is a Windows program (this gxserver may
/// be the Linux one in WSL).
fn on_windows(client: Client) -> bool {
    client == Client::Windows
}

/// Windows PowerShell 5.1, which every Windows has: by its fixed place from WSL.
fn powershell() -> PathBuf {
    if cfg!(windows) {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        return PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    }
    PathBuf::from("/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe")
}

const POWERSHELL_ARGS: [&str; 6] = [
    "-NoLogo",
    "-NoProfile",
    "-NonInteractive",
    "-ExecutionPolicy",
    "Bypass",
    "-Command",
];

fn output(program: PathBuf, args: &[&str], timeout: Duration) -> Option<String> {
    let mut command: Command = crate::platform::process::background_command(&program);
    command.args(args).env("PATH", run::job_path(&[]));
    run::output_within(command, timeout)
        .ok()
        .map(|output| output.stdout)
}

/// The installed driver's version and the newest official one, asked of the driver itself.
/// `None` when it isn't installed or doesn't answer.
fn versions(paths: &GxserverPaths, client: Client) -> Option<Versions> {
    let (version, latest) = if on_windows(client) {
        let mut args = POWERSHELL_ARGS.to_vec();
        args.push(WINDOWS_CHECK);
        let text = output(powershell(), &args, VERSION_TIMEOUT + LATEST_TIMEOUT)?;
        let (version, json) = text.split_at(text.find('{')?);
        (version.to_string(), json.to_string())
    } else {
        let driver = desktop_control::trycua_executable(&paths.home_dir)?;
        (
            output(driver.clone(), &["--version"], VERSION_TIMEOUT)?,
            output(driver, &["check-update", "--json"], LATEST_TIMEOUT)?,
        )
    };
    let latest = desktop_control::json_object(&latest)?
        .get("latest_version")?
        .as_str()?
        .to_string();
    Some(Versions {
        current: tools::version_in(&version)?,
        latest,
    })
}

/// Whether the last answer is too old for `client`. The phone's requests name this gxserver's own
/// platform, so in WSL they use what the Windows desktop's check found.
fn stale(client: Client) -> bool {
    if !on_windows(client) && platform::is_wsl() {
        return false;
    }
    match &state().checked {
        Some((at, checked)) => at.elapsed() >= CHECK_TTL || *checked != client,
        None => true,
    }
}

/// Reads both versions again when the last answer is old. Blocking (up to ~25 seconds offline);
/// true when it read them.
pub(super) fn check(paths: &GxserverPaths, client: Client) -> bool {
    if !stale(client) {
        return false;
    }
    let _turn = CHECKING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !stale(client) {
        return false;
    }
    let found = versions(paths, client);
    let mut state = state();
    state.versions = found;
    state.checked = Some((Instant::now(), client));
    true
}

/// Not now, and the button that closes a finished update's result.
pub(super) fn dismiss(paths: &GxserverPaths) -> Result<(), String> {
    let latest = {
        let mut state = state();
        if matches!(state.update, Update::Running { .. }) {
            return Ok(());
        }
        let done = matches!(state.update, Update::Done { .. });
        state.update = Update::Idle;
        // A finished update already keeps itself quiet.
        (!done)
            .then(|| {
                state
                    .versions
                    .as_ref()
                    .map(|versions| versions.latest.clone())
            })
            .flatten()
    };
    match latest {
        Some(latest) => stay_quiet(paths, &latest),
        None => Ok(()),
    }
}

/// The steps an update shows, in order.
const STEPS: [&str; 5] = [
    "Getting ready",
    "Downloading",
    "Checking the download",
    "Installing",
    "Checking the new version",
];

/// What the installer is doing, from a line it printed: both official installers (install.sh and
/// install.ps1) start each step's line with `==> `.
fn step_of(line: &str) -> Option<&'static str> {
    let line = line.trim().strip_prefix("==> ")?;
    let step = match line.split_whitespace().next()? {
        "downloading" => 1,
        "verified" => 2,
        "extracting" | "installing" | "installed" => 3,
        _ => return None,
    };
    Some(STEPS[step])
}

/// True when the step changed. Steps only go forward.
fn set_step(step: &'static str) -> bool {
    let place = |step: &str| STEPS.iter().position(|known| *known == step);
    let mut state = state();
    match &mut state.update {
        Update::Running { step: current } if place(step) > place(current) => {
            *current = step;
            true
        }
        _ => false,
    }
}

/// Starts the update the user pressed, on its own thread. `on_change` runs at each new step and
/// when it ends.
pub(super) fn start(
    paths: &GxserverPaths,
    client: Client,
    on_change: impl Fn() + Send + Sync + 'static,
) -> Result<(), String> {
    let client = match (&state().checked, platform::is_wsl()) {
        (Some((_, checked)), true) => *checked,
        _ => client,
    };
    let target = {
        let mut state = state();
        if matches!(state.update, Update::Running { .. }) {
            return Ok(());
        }
        let target = state
            .versions
            .as_ref()
            .map(|versions| versions.latest.clone())
            .ok_or("There is no Cua driver update to install.")?;
        state.update = Update::Running { step: STEPS[0] };
        target
    };
    let paths = paths.clone();
    let on_change: OnChange = Arc::new(on_change);
    std::thread::Builder::new()
        .name("freefall-cua-driver".to_string())
        .spawn(move || {
            let outcome = run_update(&paths, client, &target, on_change.clone());
            if let Update::Done { version } = &outcome {
                let _ = stay_quiet(&paths, version);
            }
            state().update = outcome;
            on_change();
        })
        .map(|_| ())
        .map_err(|error| {
            state().update = Update::Idle;
            format!("Couldn't start the update: {error}")
        })
}

type OnChange = Arc<dyn Fn() + Send + Sync>;

fn run_update(paths: &GxserverPaths, client: Client, target: &str, on_change: OnChange) -> Update {
    let _turn = INSTALL_LOCK.blocking_lock();
    let printed = Arc::new(Mutex::new(String::new()));
    let sink = printed.clone();
    let step_changed = on_change.clone();
    let log = Log::new(move |chunk| {
        if chunk.lines().rev().find_map(step_of).is_some_and(set_step) {
            step_changed();
        }
        if let Ok(mut printed) = sink.lock() {
            printed.push_str(&chunk);
        }
    });
    let result = if on_windows(client) {
        let mut args = POWERSHELL_ARGS.to_vec();
        args.push(WINDOWS_UPDATE);
        run::run(powershell(), &args, &[], &[], &log, UPDATE_TIMEOUT)
    } else {
        desktop_control::run_operation(ToolId::Trycua, "update", &paths.home_dir, &log)
    };
    if set_step(STEPS[4]) {
        on_change();
    }
    let found = versions(paths, client);
    let installed = found.as_ref().map(|versions| versions.current.clone());
    {
        let mut state = state();
        // A driver that stopped answering keeps what Try again needs: the version to get.
        if found.is_some() {
            state.versions = found;
        }
        state.checked = Some((Instant::now(), client));
    }
    // The installer's own exit is not proof: the driver has to say it is the new version.
    match installed {
        Some(installed) if result.is_ok() && !tools::newer(target, &installed) => {
            Update::Done { version: installed }
        }
        installed => {
            let printed = printed.lock().map(|text| text.clone()).unwrap_or_default();
            let lines: Vec<String> = printed
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect();
            let last = lines[lines.len().saturating_sub(FAILURE_LINES)..].to_vec();
            match (result.is_ok(), installed) {
                (true, Some(installed)) => Update::Failed {
                    message: format!(
                        "The installer finished, but the driver still says {installed}."
                    ),
                    // Another copy comes first on the PATH, one this installer doesn't replace.
                    lines: desktop_control::trycua_executable(&paths.home_dir)
                        .filter(|_| !on_windows(client))
                        .map_or(last, |driver| {
                            vec![format!("The driver in use is {}.", driver.display())]
                        }),
                },
                _ => Update::Failed {
                    message: "The installer stopped before it finished.".to_string(),
                    lines: last,
                },
            }
        }
    }
}
