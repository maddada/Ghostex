//! Settings > Accounts keeps Claude Swap (cswap) and Codex Swap (xswap) installed and current:
//! Install, installed and latest versions, and Update, Reinstall and Uninstall run here so every
//! client (desktop, web, a remote computer's Settings) gets the same answer.

use super::{claude_swap_build, claude_swap_switch, helpers, model::Provider};
use crate::managed_tools::probe_cache::{ProbeOutcome, ProgramProbeCache};
use crate::{domain::DomainStateError, managed_tools, server::AppState};
use serde_json::{json, Map, Value};
use std::{
    collections::BTreeMap,
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

const CODEX_SWAP_REPOSITORY: &str = "https://github.com/maddada/codex-swap";
const CODEX_SWAP_FORMULA: &str = "maddada/tap/codex-swap";
const CODEX_SWAP_INSTALL_SH: &str =
    "https://github.com/maddada/codex-swap/releases/latest/download/install.sh";
const CODEX_SWAP_INSTALL_PS1: &str =
    "https://github.com/maddada/codex-swap/releases/latest/download/install.ps1";
/// Written by codex-swap's `install.sh` beside the binary it installed.
const XSWAP_RECEIPT: &str = ".xswap-install-receipt.json";
const LATEST_TTL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Install,
    Update,
    Reinstall,
    Uninstall,
}
impl Action {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "install" => Some(Self::Install),
            "update" => Some(Self::Update),
            "reinstall" => Some(Self::Reinstall),
            "uninstall" => Some(Self::Uninstall),
            _ => None,
        }
    }
    fn id(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Update => "update",
            Self::Reinstall => "reinstall",
            Self::Uninstall => "uninstall",
        }
    }
}

/// What a job runs: a program with arguments, or an official installer one-liner in the shell.
enum Work {
    Program(PathBuf, Vec<String>),
    Script(String, BTreeMap<String, String>),
    /// Remove these files (a script install has no uninstaller).
    Remove(Vec<PathBuf>),
    /// Ghostex installs uv first, then runs `uv tool install claude-swap`.
    UvInstall,
    /// The Claude Swap claude_swap_build.rs names (Ghostex's checked wheel, or PyPI's release),
    /// installed by the tool that owns the install. On Windows an installed one is replaced (or
    /// uninstalled) only once nothing uses it (claude_swap_switch.rs); macOS and Linux replace
    /// files under a running cswap, so there it installs straight over it.
    Wanted(WheelInstaller, Action),
}

/// What installs the wanted Claude Swap: uv (`None`: Ghostex installs uv first, see
/// `InstallMethod::Uv`) or pipx.
enum WheelInstaller {
    Uv(Option<PathBuf>),
    Pipx(PathBuf),
}

/// How the helper on this computer was installed, read from where its executable lives.
enum InstallMethod {
    /// CDXC:AgentProviders 2026-12-19 FIX:
    /// User, of a Claude Swap card that said "unknown" and "Ghostex can't run this update from here": "let me upgrade claude swap easier". Ghostex had installed cswap with its own uv and that uv was gone (Settings > Integrations > Tools removes it and says cswap keeps working), so its own install looked unknown and could never update. `None` is a uv install whose uv is missing: each action installs uv first.
    Uv(Option<PathBuf>),
    Pipx(PathBuf),
    Homebrew(PathBuf),
    Cargo {
        cargo: PathBuf,
        root: PathBuf,
    },
    /// codex-swap's `install.sh`, recognised by its receipt beside the binary.
    Script {
        xswap: PathBuf,
        dir: PathBuf,
    },
    WindowsInstaller(PathBuf),
    Unknown,
}
impl InstallMethod {
    fn id(&self) -> &'static str {
        match self {
            Self::Uv(_) => "uv",
            Self::Pipx(_) => "pipx",
            Self::Homebrew(_) => "homebrew",
            Self::Cargo { .. } => "cargo",
            Self::Script { .. } => "script",
            Self::WindowsInstaller(_) => "windowsInstaller",
            Self::Unknown => "unknown",
        }
    }
    /// What performs `action` with the tool that owns the install.
    fn work(&self, action: Action) -> Option<Work> {
        let args = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        let verb = |action: Action| match action {
            Action::Update => "upgrade",
            Action::Reinstall => "reinstall",
            _ => "uninstall",
        };
        match (self, action) {
            (_, Action::Install) => None,
            // Running sessions hold the installed files open on Windows, so Uninstall waits too.
            (Self::Uv(Some(uv)), Action::Uninstall) if !cfg!(windows) => Some(Work::Program(
                uv.clone(),
                args(&["tool", "uninstall", "claude-swap"]),
            )),
            (Self::Pipx(pipx), Action::Uninstall) if !cfg!(windows) => Some(Work::Program(
                pipx.clone(),
                args(&["uninstall", "claude-swap"]),
            )),
            // `uv tool upgrade` keeps a tool on the source it came from, so an update always
            // installs the wanted Claude Swap over the installed one (PyPI's or a wheel).
            (Self::Uv(uv), action) => Some(Work::Wanted(WheelInstaller::Uv(uv.clone()), action)),
            (Self::Pipx(pipx), action) => {
                Some(Work::Wanted(WheelInstaller::Pipx(pipx.clone()), action))
            }
            (Self::Homebrew(brew), action) => Some(Work::Program(
                brew.clone(),
                args(&[verb(action), CODEX_SWAP_FORMULA]),
            )),
            (Self::Cargo { cargo, root }, Action::Update | Action::Reinstall) => {
                let mut list = args(&[
                    "install",
                    "--git",
                    CODEX_SWAP_REPOSITORY,
                    "--locked",
                    "--force",
                    "--root",
                ]);
                list.push(root.to_string_lossy().into_owned());
                Some(Work::Program(cargo.clone(), list))
            }
            (Self::Cargo { cargo, root }, Action::Uninstall) => {
                let mut list = args(&["uninstall", "codex-swap", "--root"]);
                list.push(root.to_string_lossy().into_owned());
                Some(Work::Program(cargo.clone(), list))
            }
            (Self::Script { dir, .. }, Action::Update | Action::Reinstall) => Some(Work::Script(
                format!("curl -fsSL {CODEX_SWAP_INSTALL_SH} | sh"),
                BTreeMap::from([(
                    "XSWAP_INSTALL_DIR".to_string(),
                    dir.to_string_lossy().into_owned(),
                )]),
            )),
            (Self::Script { xswap, dir }, Action::Uninstall) => {
                Some(Work::Remove(vec![xswap.clone(), dir.join(XSWAP_RECEIPT)]))
            }
            // xswap's own upgrade runs the official Windows installer into the same folder.
            (Self::WindowsInstaller(xswap), Action::Update | Action::Reinstall) => {
                Some(Work::Program(xswap.clone(), args(&["upgrade"])))
            }
            (Self::WindowsInstaller(_), Action::Uninstall) | (Self::Unknown, _) => None,
        }
    }
}

fn install_method(home: &Path, provider: Provider, executable: &Path) -> InstallMethod {
    let resolved = executable
        .canonicalize()
        .unwrap_or_else(|_| executable.to_path_buf());
    let normalized = resolved.to_string_lossy().replace('\\', "/").to_lowercase();
    match provider {
        Provider::Claude => {
            let uv = helpers::executable(home, "uv");
            if normalized.contains("/uv/tools/claude-swap/") {
                return InstallMethod::Uv(uv);
            }
            if normalized.contains("/pipx/venvs/claude-swap/") {
                if let Some(pipx) = helpers::executable(home, "pipx") {
                    return InstallMethod::Pipx(pipx);
                }
            }
            // uv copies its tool shims on Windows instead of linking them, so ask uv where its tools live.
            if let Some(uv) = uv {
                let tool_dir = crate::platform::process::background_command(&uv)
                    .args(["tool", "dir"])
                    .stdin(Stdio::null())
                    .output()
                    .ok()
                    .filter(|output| output.status.success())
                    .map(|output| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()));
                if tool_dir.is_some_and(|dir| dir.join("claude-swap").is_dir()) {
                    return InstallMethod::Uv(Some(uv));
                }
            } else if claude_swap_switch::uv_wrote_launcher(home, executable) {
                return InstallMethod::Uv(None);
            }
            InstallMethod::Unknown
        }
        Provider::Grok => InstallMethod::Unknown,
        Provider::Codex => {
            if let Some(dir) = script_install_dir(&resolved) {
                return InstallMethod::Script {
                    xswap: resolved,
                    dir,
                };
            }
            let Some(root) = resolved
                .parent()
                .filter(|bin| bin.ends_with("bin"))
                .and_then(Path::parent)
            else {
                return windows_installer(&resolved);
            };
            if root
                .parent()
                .is_some_and(|path| path.ends_with("Cellar/codex-swap"))
                && root.join("INSTALL_RECEIPT.json").is_file()
            {
                if let Some(brew) = helpers::executable(home, "brew") {
                    return InstallMethod::Homebrew(brew);
                }
            }
            let cargo_registered = std::fs::read_to_string(root.join(".crates.toml"))
                .ok()
                .and_then(|contents| contents.parse::<toml_edit::DocumentMut>().ok())
                .is_some_and(|receipt| {
                    receipt
                        .get("v1")
                        .and_then(toml_edit::Item::as_table)
                        .is_some_and(|packages| {
                            packages.iter().any(|(package, binaries)| {
                                package.starts_with("codex-swap ")
                                    && binaries.as_array().is_some_and(|binaries| {
                                        binaries
                                            .iter()
                                            .any(|binary| binary.as_str() == Some("xswap"))
                                    })
                            })
                        })
                });
            if cargo_registered {
                if let Some(cargo) = helpers::executable(home, "cargo") {
                    return InstallMethod::Cargo {
                        cargo,
                        root: root.to_path_buf(),
                    };
                }
            }
            windows_installer(&resolved)
        }
    }
}

/// The folder of a script-installed xswap: its receipt sits beside the binary and records the
/// binary's hash, so a copy another installer wrote there later is not mistaken for it (the same
/// rule `xswap upgrade` applies).
fn script_install_dir(xswap: &Path) -> Option<PathBuf> {
    let dir = xswap.parent()?;
    let receipt: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join(XSWAP_RECEIPT)).ok()?).ok()?;
    if receipt["method"] != "script" {
        return None;
    }
    let recorded = receipt["sha256"].as_str()?.to_lowercase();
    (managed_tools::download::sha256_file(xswap).ok()? == recorded).then(|| dir.to_path_buf())
}

fn windows_installer(xswap: &Path) -> InstallMethod {
    if cfg!(windows)
        && xswap.parent().is_some_and(|dir| {
            dir.ends_with("Programs/codex-swap") || dir.ends_with("Programs\\codex-swap")
        })
    {
        InstallMethod::WindowsInstaller(xswap.to_path_buf())
    } else {
        InstallMethod::Unknown
    }
}

/// What the user can do about an install Ghostex can't update itself: the owning tool to bring
/// back, or how to remove this copy so Ghostex's own Install replaces it.
fn update_blocker(provider: Provider, executable: &Path) -> String {
    let name = helpers::tool_label(provider.helper());
    let resolved = executable
        .canonicalize()
        .unwrap_or_else(|_| executable.to_path_buf());
    let normalized = resolved.to_string_lossy().replace('\\', "/").to_lowercase();
    if provider == Provider::Claude {
        if normalized.contains("/pipx/venvs/claude-swap/") {
            return format!("{name} was installed with pipx, which isn't on this machine anymore. Install pipx again, then Update works here.");
        }
        if let Some(python) = pip_install_python(&resolved) {
            return format!("{name} was installed with pip, so Ghostex can't replace it. Run \"{}\" -m pip uninstall -y claude-swap in a terminal on this machine, then click Install next to {name} in Settings > Updates.", python.display());
        }
    }
    format!("Ghostex can't tell what installed the {name} at {}. Uninstall it with the tool you installed it with, then click Install next to {name} in Settings > Updates.", executable.display())
}

/// The Python whose pip installed the script `cswap`: the one its first line names, when its
/// package says pip wrote it.
fn pip_install_python(cswap: &Path) -> Option<PathBuf> {
    use std::io::Read as _;
    let mut head = Vec::new();
    std::fs::File::open(cswap)
        .ok()?
        .take(1024)
        .read_to_end(&mut head)
        .ok()?;
    let head = String::from_utf8_lossy(&head);
    let python = PathBuf::from(head.lines().next()?.strip_prefix("#!")?.trim());
    if !python.is_absolute() || !python.is_file() {
        return None;
    }
    let mut command = crate::platform::process::background_command(&python);
    command.args([
        "-c",
        "import importlib.metadata as m; print(m.distribution('claude-swap').read_text('INSTALLER') or '')",
    ]);
    let installer = crate::agent_hooks::probing::run_command_stdout_with_timeout(
        command,
        managed_tools::run::PROBE_TIMEOUT,
    )?;
    (installer.trim() == "pip").then_some(python)
}

/// How Install sets up the helper on this computer: tooltip text, and why it cannot when so.
///
/// CDXC:AgentProviders 2026-11-17 DECISION:
/// User, of Install's description showing "1.0.0.post1+ghostex", uv and `curl -fsSL … | sh`: plain words for non-technical users, "no version strings or shell commands in the main UI", then the shared Install button's tooltip "plain words too (no versions, uv or curl)". The plan says where it comes from, that it's checked and that no password is needed; the commands stay in the job's output (Copy details).
fn install_plan(home: &Path, provider: Provider) -> (String, Option<String>) {
    match provider {
        Provider::Grok => (String::new(), Some(NO_HELPER.into())),
        Provider::Claude if claude_swap_build::pinned().is_some() => (
            "Downloads Claude Swap from GitHub, checks that it arrived intact and sets it up for you. No password needed.".to_string(),
            managed_tools::platform::arch()
                .is_none()
                .then(managed_tools::platform::unsupported_cpu_reason),
        ),
        Provider::Claude => {
            if helpers::executable(home, "uv").is_some() {
                ("Downloads Claude Swap and sets it up for you. No password needed.".into(), None)
            } else {
                (
                    "Downloads Claude Swap and what it needs to run, and sets it up for you. No password needed.".into(),
                    managed_tools::platform::arch()
                        .is_none()
                        .then(managed_tools::platform::unsupported_cpu_reason),
                )
            }
        }
        Provider::Codex if cfg!(windows) => (
            "Downloads Codex Swap from GitHub and sets it up in your user folder. No password needed.".to_string(),
            None,
        ),
        Provider::Codex => {
            let plan = "Downloads Codex Swap from GitHub, checks that it arrived intact and sets it up for you. No password needed.".to_string();
            let missing = managed_tools::system_tools::missing(home, &["curl", "ca-certificates"]);
            if missing.is_empty() || managed_tools::system_tools::can_install_in_background() {
                (plan, None)
            } else {
                (plan, Some("Codex Swap's installer needs two system tools this computer doesn't have yet. Add them with Install system tools in Settings > Integrations > Tools, then try again.".into()))
            }
        }
    }
}

/// The first Codex Swap that can add an account without its email (`xswap add --login --any-account`).
pub(crate) const CODEX_SWAP_ANY_ACCOUNT_VERSION: &str = "0.3.6";

static VERSIONS: LazyLock<ProgramProbeCache<PathBuf, String>> =
    LazyLock::new(ProgramProbeCache::new);

/// The installed helper's version, read again when its executable changed on disk or after a
/// failed/timed-out probe's retry pause (the accounts list asks on every read).
pub(crate) fn installed_helper_version(home: &Path, provider: Provider) -> Option<String> {
    let executable = helpers::executable(home, provider.helper())?;
    VERSIONS
        .get_or_probe_file(&executable, || match installed_version(&executable) {
            Some(version) => ProbeOutcome::Good(version),
            None => ProbeOutcome::Failed(None),
        })
        .value
}

/// Only the selected usage reader requires 0.3.10. Older helpers still list and launch accounts.
pub(super) fn supports_codex_usage_batch(home: &Path) -> bool {
    const MINIMUM: &str = "0.3.10";
    installed_helper_version(home, Provider::Codex)
        .is_some_and(|version| !managed_tools::tools::newer(MINIMUM, &version))
}

/// Codex Swap is installed but too old to add an account without asking for its email.
pub(crate) fn codex_swap_needs_update_to_add(home: &Path) -> bool {
    installed_helper_version(home, Provider::Codex).is_some_and(|version| {
        managed_tools::tools::newer(CODEX_SWAP_ANY_ACCOUNT_VERSION, &version)
    })
}

fn installed_version(executable: &Path) -> Option<String> {
    let mut command = crate::platform::process::background_command(executable);
    command.arg("--version");
    let stdout = crate::agent_hooks::probing::run_command_stdout_with_timeout(
        command,
        managed_tools::run::PROBE_TIMEOUT,
    )?;
    managed_tools::tools::version_in(&stdout)
}

static LATEST: Mutex<Option<HashMap<&'static str, (Instant, Result<String, String>)>>> =
    Mutex::new(None);

/// The newest published release: PyPI for claude-swap, the codex-swap `releases/latest` redirect
/// for xswap. Cached for six hours; `fresh` is the Settings "check again" click.
fn latest_version(provider: Provider, fresh: bool) -> Result<String, String> {
    let key = provider.helper();
    if let Some(pinned) = claude_swap_build::pinned().filter(|_| provider == Provider::Claude) {
        return Ok(pinned.to_string());
    }
    if !fresh {
        let cache = LATEST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, answer)) = cache.as_ref().and_then(|cache| cache.get(key)) {
            if at.elapsed() < LATEST_TTL {
                return answer.clone();
            }
        }
    }
    let answer = match provider {
        Provider::Claude => {
            managed_tools::download::get_json("https://pypi.org/pypi/claude-swap/json")
                .ok()
                .and_then(|value| {
                    value
                        .pointer("/info/version")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
        }
        Provider::Codex => managed_tools::download::latest_release_tag(&format!(
            "{CODEX_SWAP_REPOSITORY}/releases/latest"
        ))
        .ok()
        .and_then(|tag| managed_tools::tools::version_in(&tag)),
        Provider::Grok => None,
    }
    .ok_or_else(|| {
        "Couldn't reach the release server. Check your connection and try again.".to_string()
    });
    LATEST
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(key, (Instant::now(), answer.clone()));
    answer
}

fn job_key(provider: Provider) -> String {
    format!("accountHelper:{}", provider.helper())
}

/// The job as the Accounts page reads it (`AccountHelperTool.job`).
fn job_view(provider: Provider) -> Value {
    managed_tools::jobs::get(&job_key(provider)).map_or(Value::Null, |job| {
        let status = match job.status {
            "succeeded" => "complete",
            "failed" => "failed",
            _ => "running",
        };
        json!({"action":job.operation,"status":status,"output":job.output,"error":job.error,"finishedAt":job.finished_at})
    })
}

fn tool_view(home: &Path, provider: Provider, fresh: bool) -> Value {
    let job = job_view(provider);
    let running = job.get("status").and_then(Value::as_str) == Some("running");
    let (plan, blocker) = install_plan(home, provider);
    let Some(executable) = helpers::executable(home, provider.helper()) else {
        let actions: Vec<&str> = if blocker.is_none() {
            vec!["install"]
        } else {
            Vec::new()
        };
        // Settings > Accounts offers to add curl and the certificates in place of the detour the
        // reason names (tabs/accounts/helper_tools.rs `render_helper_setup_rows`).
        let needs_system_tools = blocker.is_some()
            && provider == Provider::Codex
            && !cfg!(windows)
            && !managed_tools::system_tools::missing(home, &["curl", "ca-certificates"]).is_empty();
        return json!({"provider":provider,"installed":false,"actions":actions,"installPlan":plan,"unavailableReason":blocker,"needsSystemTools":needs_system_tools,"job":job});
    };
    let method = install_method(home, provider, &executable);
    let pending = (provider == Provider::Claude)
        .then(claude_swap_switch::pending)
        .flatten();
    // A waiting switch offers nothing that would replace the files running sessions use.
    let actions: Vec<&str> = [Action::Update, Action::Reinstall, Action::Uninstall]
        .into_iter()
        .filter(|action| pending.is_none() && method.work(*action).is_some())
        .map(Action::id)
        .collect();
    let update_blocker = method
        .work(Action::Update)
        .is_none()
        .then(|| update_blocker(provider, &executable));
    // A running update replaces the binary under us; its version is read again once it finishes.
    let version = (!running).then(|| installed_version(&executable)).flatten();
    let latest = latest_version(provider, fresh);
    let update_available = match (&version, &latest) {
        // Any other version than the pinned build is one to replace (claude_swap_build.rs).
        (Some(current), Ok(latest)) if provider == Provider::Claude => {
            Some(claude_swap_build::outdated(current, latest))
        }
        (Some(current), Ok(latest)) => Some(managed_tools::tools::newer(latest, current)),
        _ => None,
    }
    .map(|available| available && pending.is_none());
    json!({
        "provider": provider,
        "installed": true,
        "path": executable,
        "installMethod": method.id(),
        "updateBlocker": update_blocker,
        "actions": actions,
        "installPlan": plan,
        "version": version,
        "latestVersion": latest.as_ref().ok(),
        "updateAvailable": update_available,
        "checkError": latest.err(),
        "job": job,
        "pendingSwitch": pending.map(|pending| json!({
            "action": pending.action,
            "message": claude_swap_switch::waiting_message(&pending),
        })),
    })
}

/// Grok's accounts are folders of Grok Build itself (grok_homes.rs), with no tool to install.
const NO_HELPER: &str = "Grok accounts need no extra tool.";

fn response(home: &Path, fresh: bool) -> Value {
    let tools: Vec<Value> = std::thread::scope(|scope| {
        let tasks: Vec<_> = [Provider::Claude, Provider::Codex]
            .into_iter()
            .map(|provider| {
                std::thread::Builder::new()
                    .name(format!("gx-helper-tool-{}", provider.id()))
                    .spawn_scoped(scope, move || tool_view(home, provider, fresh))
                    .inspect_err(|error| {
                        eprintln!(
                            "Could not start the {} helper tool thread: {error}",
                            provider.id()
                        );
                    })
            })
            .collect();
        tasks
            .into_iter()
            .filter_map(|task| task.ok()?.join().ok())
            .collect()
    });
    json!({"accounts":[],"helpers":[],"defaults":{"claude":{},"codex":{},"grok":{}},"defaultAccounts":{},"newSessionAccounts":{},"helperTools":tools})
}

/// CDXC:AgentProviders 2026-09-28 DECISION:
/// User: Settings > Accounts updates, reinstalls and uninstalls Claude Swap and Codex Swap with icon buttons and tooltips, and checks for their updates the way the Trycua row does.
/// Each action runs through the tool that owns the install (uv or pipx for cswap; Homebrew, Cargo with its original `--root`, codex-swap's `install.sh` or the Windows installer for xswap), read from where the executable lives, so an update replaces the copy Ghostex actually runs instead of adding a second one. An install Ghostex cannot place offers no actions rather than guessing a command. Uninstall removes only the program: saved logins and shared conversations stay.
///
/// CDXC:ManagedTools 2026-09-29 DECISION:
/// User: one click installs a missing helper. cswap installs with uv (Ghostex installs uv first when missing, and uv fetches the Python it needs); xswap installs with codex-swap's official `install.sh` on macOS and Linux (user decision 4A) and its `install.ps1` on Windows. Supersedes the copyable install command the Accounts page showed.
pub(crate) fn dispatch(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let home = state.paths.home_dir.clone();
    let operation = params
        .get("operation")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let fresh = params.get("fresh").and_then(Value::as_bool) == Some(true);
    match operation {
        "helperStatus" => Ok(response(&home, fresh)),
        "helperAction" => {
            let provider: Provider =
                serde_json::from_value(params.get("provider").cloned().unwrap_or_default())
                    .map_err(|_| DomainStateError::bad_request("Choose Claude or Codex."))?;
            if provider == Provider::Grok {
                return Err(DomainStateError::bad_request(NO_HELPER));
            }
            let action = params
                .get("action")
                .and_then(Value::as_str)
                .and_then(Action::parse)
                .ok_or_else(|| {
                    DomainStateError::bad_request("Choose install, update, reinstall or uninstall.")
                })?;
            let work = match (action, helpers::executable(&home, provider.helper())) {
                (Action::Install, Some(_)) => {
                    return Err(DomainStateError::bad_request("It's already installed."))
                }
                (Action::Install, None) => {
                    if let (_, Some(reason)) = install_plan(&home, provider) {
                        return Err(DomainStateError::bad_request(reason));
                    }
                    match provider {
                        Provider::Grok => return Err(DomainStateError::bad_request(NO_HELPER)),
                        Provider::Claude if claude_swap_build::pinned().is_some() => {
                            Work::Wanted(WheelInstaller::Uv(None), Action::Install)
                        }
                        Provider::Claude => Work::UvInstall,
                        Provider::Codex if cfg!(windows) => Work::Script(
                            format!("irm {CODEX_SWAP_INSTALL_PS1} | iex"),
                            BTreeMap::new(),
                        ),
                        Provider::Codex => Work::Script(
                            format!("curl -fsSL {CODEX_SWAP_INSTALL_SH} | sh"),
                            BTreeMap::new(),
                        ),
                    }
                }
                (_, None) => return Err(DomainStateError::bad_request("It isn't installed.")),
                (_, Some(_))
                    if provider == Provider::Claude && claude_swap_switch::pending().is_some() =>
                {
                    let message = claude_swap_switch::pending()
                        .map(|pending| claude_swap_switch::waiting_message(&pending))
                        .unwrap_or_default();
                    return Err(DomainStateError::bad_request(format!("{message}.")));
                }
                (_, Some(executable)) => install_method(&home, provider, &executable)
                    .work(action)
                    .ok_or_else(|| {
                        DomainStateError::bad_request(update_blocker(provider, &executable))
                    })?,
            };
            start_job(
                &tokio::runtime::Handle::current(),
                &home,
                provider,
                action,
                work,
            )
            .map_err(DomainStateError::bad_request)?;
            Ok(response(&home, false))
        }
        _ => Err(DomainStateError::bad_request(
            "Unknown account tool action.",
        )),
    }
}

fn start_job(
    runtime: &tokio::runtime::Handle,
    home: &Path,
    provider: Provider,
    action: Action,
    work: Work,
) -> Result<(), String> {
    let key = job_key(provider);
    managed_tools::jobs::begin(&key, action.id())?;
    let job_home = home.to_path_buf();
    runtime.spawn(async move {
        let _turn = managed_tools::INSTALL_LOCK.lock().await;
        managed_tools::jobs::set_status(&key, "running");
        let log = managed_tools::jobs::log_for(&key);
        let result = run_work(work, provider, &job_home, &log).await;
        if let Err(error) = &result {
            log.line(error);
        }
        managed_tools::jobs::finish(&key, &result);
    });
    Ok(())
}

/// Installs the Claude Swap Ghostex wants (claude_swap_build.rs) over the installed one, in the
/// background, as the Update button in Settings > Accounts would (`Ok` while one already runs).
/// `Err` says why Ghostex cannot place it.
pub(super) fn install_wanted_in_background(home: &Path) -> Result<(), String> {
    // A switch to it already waits for the installed one to be free.
    if claude_swap_switch::pending().is_some() {
        return Ok(());
    }
    let work = match helpers::executable(home, Provider::Claude.helper()) {
        None if claude_swap_build::pinned().is_some() => {
            Work::Wanted(WheelInstaller::Uv(None), Action::Install)
        }
        None => Work::UvInstall,
        Some(executable) => install_method(home, Provider::Claude, &executable)
            .work(Action::Update)
            .filter(|work| matches!(work, Work::Wanted(..)))
            .ok_or_else(|| update_blocker(Provider::Claude, &executable))?,
    };
    let runtime = tokio::runtime::Handle::try_current()
        .map_err(|_| "Ghostex could not start the install. Click Update next to Claude Swap in Settings > Accounts.".to_string())?;
    if managed_tools::jobs::get(&job_key(Provider::Claude)).is_some_and(|job| job.active()) {
        return Ok(());
    }
    start_job(&runtime, home, Provider::Claude, Action::Update, work)
}

/// Moves an installed cswap that is not the one Ghostex wants (`must_replace` in
/// claude_swap_build.rs), or on Windows no longer starts, to it in the background
/// (claude_swap_switch.rs asks once an hour, on every OS).
pub(super) fn update_outdated(home: &Path) {
    if claude_swap_switch::pending().is_some() {
        return;
    }
    let Some(executable) = helpers::executable(home, Provider::Claude.helper()) else {
        return;
    };
    let version = installed_version(&executable);
    if should_auto_replace_claude_swap(
        home,
        &executable,
        version.as_deref(),
        &PinProbeEnv::from_os(),
    ) {
        // An install Ghostex cannot place stays as it is; Settings > Accounts says so.
        let _ = install_wanted_in_background(home);
    }
}

/// Environment roots consulted without spawning any subprocess when locating a copied Windows
/// `uv`/`pipx` launcher's virtual environment.
#[derive(Default)]
struct PinProbeEnv {
    uv_tool_dir: Option<PathBuf>,
    xdg_data_home: Option<PathBuf>,
    appdata: Option<PathBuf>,
    local_appdata: Option<PathBuf>,
    pipx_local_venvs: Option<PathBuf>,
    pipx_home: Option<PathBuf>,
    pipx_bin_dir: Option<PathBuf>,
}

impl PinProbeEnv {
    fn from_os() -> Self {
        let env = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        Self {
            uv_tool_dir: env("UV_TOOL_DIR"),
            xdg_data_home: env("XDG_DATA_HOME"),
            appdata: env("APPDATA"),
            local_appdata: env("LOCALAPPDATA"),
            pipx_local_venvs: env("PIPX_LOCAL_VENVS"),
            pipx_home: env("PIPX_HOME"),
            pipx_bin_dir: env("PIPX_BIN_DIR"),
        }
    }
}

/// Whether the hourly background check should replace the installed `cswap` at `executable`.
///
/// Leaves an install carrying `cswap-pin` alone only when its version is known and at least
/// `claude_swap_build::MIN_PIN_KEEP_VERSION` (1.9.0), so the hourly check does not swap a current
/// pinned install for our bare wheel and break the user's pin. Older installs (where `cswap-pin`
/// was injected manually) and broken installs (`version == None`, e.g. on Windows) are still
/// replaced as before. Settings > Accounts keeps its manual Update button; note that an upstream
/// pinned install left alone here runs without #448 and #711.
fn should_auto_replace_claude_swap(
    home: &Path,
    executable: &Path,
    version: Option<&str>,
    env: &PinProbeEnv,
) -> bool {
    let replace = match version {
        Some(version) => claude_swap_build::must_replace(version),
        None => cfg!(windows) && claude_swap_build::pinned().is_some(),
    };
    if !replace {
        return false;
    }
    let keep_pinned = version.is_some_and(claude_swap_build::meets_pin_keep_floor)
        && claude_swap_has_pin(home, executable, env);
    !keep_pinned
}

/// Pure-filesystem check (never starts `cswap`, `uv`, `pipx`, or `python`) for whether the tool
/// virtual environment backing `executable` has `cswap-pin` installed. Any unreadable folder
/// returns `false`, so the hourly check behaves as before.
fn claude_swap_has_pin(home: &Path, executable: &Path, env: &PinProbeEnv) -> bool {
    let resolved = executable
        .canonicalize()
        .unwrap_or_else(|_| executable.to_path_buf());
    if let Some(venv) = direct_venv_root(&resolved) {
        return venv_has_cswap_pin(&venv);
    }

    let exec_keys = [
        raw_path_key(executable),
        normalized_path_key(executable),
        normalized_path_key(&resolved),
    ];
    let uv_venvs = [
        env.uv_tool_dir.clone(),
        env.xdg_data_home
            .as_ref()
            .map(|data| data.join("uv").join("tools")),
        env.appdata
            .as_ref()
            .map(|data| data.join("uv").join("data").join("tools")),
        env.appdata
            .as_ref()
            .map(|data| data.join("uv").join("tools")),
        Some(home.join(".local").join("share").join("uv").join("tools")),
    ];
    for tools_dir in uv_venvs.into_iter().flatten() {
        let venv = tools_dir.join("claude-swap");
        let launchers = claude_swap_switch::receipt_launchers(&venv);
        if launchers.iter().any(|launcher| {
            exec_keys.contains(&raw_path_key(launcher))
                || exec_keys.contains(&normalized_path_key(launcher))
        }) {
            return venv_has_cswap_pin(&venv);
        }
    }

    let exec_name = executable
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let in_pipx_bin = executable.parent().is_some_and(|parent| {
        let parent_key = normalized_path_key(parent);
        [
            env.pipx_bin_dir.clone(),
            Some(home.join(".local").join("bin")),
        ]
        .into_iter()
        .flatten()
        .any(|dir| normalized_path_key(&dir) == parent_key)
    });
    if in_pipx_bin && !exec_name.is_empty() {
        let pipx_venvs = [
            env.pipx_local_venvs.clone(),
            env.pipx_home.as_ref().map(|root| root.join("venvs")),
            env.xdg_data_home
                .as_ref()
                .map(|data| data.join("pipx").join("venvs")),
            env.local_appdata
                .as_ref()
                .map(|data| data.join("pipx").join("pipx").join("venvs")),
            Some(home.join("pipx").join("venvs")),
            Some(home.join(".local").join("pipx").join("venvs")),
            Some(home.join(".local").join("share").join("pipx").join("venvs")),
        ];
        for venvs_dir in pipx_venvs.into_iter().flatten() {
            let venv = venvs_dir.join("claude-swap");
            if pipx_metadata_owns_app(&venv, &exec_name) {
                return venv_has_cswap_pin(&venv);
            }
        }
    }
    false
}

/// Path key without `canonicalize`, so a receipt containing backslashes or an uncanonicalized
/// symlink prefix (such as `/var` vs `/private/var` on macOS) still matches cleanly.
fn raw_path_key(path: &Path) -> String {
    let mut text = path.to_string_lossy().replace('\\', "/");
    if let Some(stripped) = text.strip_prefix("//?/") {
        text = stripped.to_string();
    }
    text.to_lowercase()
}

/// Normalized path key matching `claude_swap_switch::uv_wrote_launcher` across POSIX and Windows
/// separators and optional Windows verbatim prefixes (`\\?\`).
fn normalized_path_key(path: &Path) -> String {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    raw_path_key(&resolved)
}

/// If `resolved` lives inside a Python tool venv (`<venv>/bin/cswap` or `<venv>/Scripts/cswap.exe`),
/// returns `<venv>`. Checks for a venv marker (`pyvenv.cfg`, `uv-receipt.toml`, or
/// `pipx_metadata.json`) so system directories such as `/usr/local` are never treated as a venv.
fn direct_venv_root(resolved: &Path) -> Option<PathBuf> {
    let parent = resolved.parent()?;
    let parent_name = parent.file_name()?.to_str()?;
    if !parent_name.eq_ignore_ascii_case("bin") && !parent_name.eq_ignore_ascii_case("scripts") {
        return None;
    }
    let venv = parent.parent()?;
    let is_venv = venv.join("pyvenv.cfg").is_file()
        || venv.join("uv-receipt.toml").is_file()
        || venv.join("pipx_metadata.json").is_file();
    is_venv.then(|| venv.to_path_buf())
}

/// Whether a `pipx` venv's `pipx_metadata.json` lists `exec_name` (e.g. `cswap` or `cswap.exe`)
/// among its installed apps. Unreadable or invalid metadata returns `false`.
fn pipx_metadata_owns_app(venv: &Path, exec_name: &str) -> bool {
    let Ok(raw) = std::fs::read_to_string(venv.join("pipx_metadata.json")) else {
        return false;
    };
    let Ok(meta) = serde_json::from_str::<Value>(&raw) else {
        return false;
    };
    meta.pointer("/main_package/apps")
        .and_then(Value::as_array)
        .is_some_and(|apps| {
            apps.iter()
                .filter_map(Value::as_str)
                .any(|app| app.eq_ignore_ascii_case(exec_name))
        })
}

/// Checks POSIX (`lib/python*/site-packages`, `lib64/python*/site-packages`) and Windows
/// (`Lib/site-packages`) inside `venv` for `cswap_pin` or `cswap_pin-*.dist-info` / `.egg-info`.
/// Any unreadable folder returns `false`.
fn venv_has_cswap_pin(venv: &Path) -> bool {
    let mut site_dirs = vec![
        venv.join("Lib").join("site-packages"),
        venv.join("lib").join("site-packages"),
    ];
    for lib_name in ["lib", "lib64"] {
        if let Ok(entries) = std::fs::read_dir(venv.join(lib_name)) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.starts_with("python") {
                    site_dirs.push(entry.path().join("site-packages"));
                }
            }
        }
    }
    site_dirs.into_iter().any(|dir| {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        entries.flatten().any(|entry| {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            name == "cswap_pin"
                || (name.starts_with("cswap_pin-")
                    && (name.ends_with(".dist-info") || name.ends_with(".egg-info")))
        })
    })
}

async fn run_work(
    work: Work,
    provider: Provider,
    home: &Path,
    log: &managed_tools::Log,
) -> Result<(), String> {
    let timeout = Duration::from_secs(20 * 60);
    let work = match work {
        // A uv install whose uv is gone: bring uv back, then do what its uv would have done.
        Work::Wanted(WheelInstaller::Uv(None), action) if action != Action::Install => {
            let uv = managed_tools::ensure_uv(home, log).await?;
            InstallMethod::Uv(Some(uv))
                .work(action)
                .ok_or("Claude Swap can't be changed right now.")?
        }
        work => work,
    };
    let installs_into_local_bin = matches!(
        &work,
        Work::UvInstall
            | Work::Wanted(
                WheelInstaller::Uv(_),
                Action::Install | Action::Update | Action::Reinstall
            )
    ) || matches!(&work, Work::Script(script, env) if script.contains("install.sh") && !env.contains_key("XSWAP_INSTALL_DIR"));
    match work {
        Work::UvInstall => {
            let uv = managed_tools::ensure_uv(home, log).await?;
            let owned_log = log.clone();
            tokio::task::spawn_blocking(move || {
                let _install_lock = claude_swap_switch::hold_install_lock();
                managed_tools::run::run(
                    &uv,
                    &["tool", "install", "claude-swap"],
                    &[],
                    &[],
                    &owned_log,
                    timeout,
                )
            })
            .await
            .map_err(|error| error.to_string())??;
        }
        Work::Wanted(WheelInstaller::Uv(None), _) => {
            // Nothing is installed, so nothing can be in use: install straight into place.
            let uv = managed_tools::ensure_uv(home, log).await?;
            let owned_log = log.clone();
            tokio::task::spawn_blocking(move || {
                let spec = claude_swap_build::install_spec(&owned_log)?;
                let _install_lock = claude_swap_switch::hold_install_lock();
                managed_tools::run::run(
                    &uv,
                    &claude_swap_build::uv_install_args(&spec),
                    &[],
                    &[],
                    &owned_log,
                    timeout,
                )
            })
            .await
            .map_err(|error| error.to_string())??;
        }
        // macOS and Linux replace files under a running cswap: install straight over it.
        Work::Wanted(installer, action) if !cfg!(windows) => {
            let owned_log = log.clone();
            tokio::task::spawn_blocking(move || {
                let spec = claude_swap_build::install_spec(&owned_log)?;
                let (program, args) = match &installer {
                    WheelInstaller::Uv(uv) => {
                        let mut args = claude_swap_build::uv_install_args(&spec);
                        if action == Action::Reinstall {
                            args.insert(3, "--reinstall");
                        }
                        (uv.clone().unwrap_or_default(), args)
                    }
                    WheelInstaller::Pipx(pipx) => {
                        (pipx.clone(), vec!["install", "--force", spec.as_str()])
                    }
                };
                managed_tools::run::run(&program, &args, &[], &[], &owned_log, timeout)
            })
            .await
            .map_err(|error| error.to_string())??;
        }
        Work::Wanted(installer, action) => {
            let (program, owner) = match installer {
                WheelInstaller::Uv(uv) => (uv.unwrap_or_default(), claude_swap_switch::Owner::Uv),
                WheelInstaller::Pipx(pipx) => (pipx, claude_swap_switch::Owner::Pipx),
            };
            // The side-by-side copy is installed with uv, also next to a pipx install.
            let uv = match (owner, action) {
                (claude_swap_switch::Owner::Uv, _) | (_, Action::Uninstall) => program.clone(),
                _ => managed_tools::ensure_uv(home, log).await?,
            };
            let owned_log = log.clone();
            let owned_home = home.to_path_buf();
            tokio::task::spawn_blocking(move || {
                // `--force` replaces a cswap installed from PyPI under the same name.
                claude_swap_switch::replace(
                    action.id(),
                    owner,
                    &program,
                    &uv,
                    &owned_home,
                    &owned_log,
                )
            })
            .await
            .map_err(|error| error.to_string())??;
        }
        Work::Program(program, args) => {
            let owned_log = log.clone();
            tokio::task::spawn_blocking(move || {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                managed_tools::run::run(
                    &program,
                    &args,
                    &[
                        ("HOMEBREW_NO_ENV_HINTS", "1".as_ref()),
                        ("NONINTERACTIVE", "1".as_ref()),
                    ],
                    &[],
                    &owned_log,
                    timeout,
                )
            })
            .await
            .map_err(|error| error.to_string())??;
        }
        Work::Script(script, env) => {
            if script.starts_with("curl ") {
                managed_tools::ensure_system_tools(home, &["curl", "ca-certificates"], log).await?;
            }
            crate::agent_cli::process::run(&script, home, &env, timeout, log.sink()).await?;
        }
        Work::Remove(files) => {
            for file in files {
                if file.exists() {
                    std::fs::remove_file(&file)
                        .map_err(|error| format!("Could not remove {}: {error}", file.display()))?;
                }
            }
            log.line(&format!("Removed {}.", provider.helper()));
        }
    }
    if installs_into_local_bin {
        let local_bin = home.join(".local").join("bin");
        if let Ok(Some(message)) = crate::agent_cli::path_setup::ensure_on_path(&local_bin, home) {
            log.line(&message);
        }
    }
    crate::agent_hooks::probing::refresh_cli_environment(home);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How each button runs for a uv-installed cswap: Update and Reinstall install the wanted
    /// Claude Swap (claude_swap_build.rs) over it, through the side-by-side switch on Windows.
    #[test]
    fn a_uv_install_is_moved_to_the_wanted_claude_swap() {
        // Its uv is gone: the same buttons, which install uv first.
        for action in [Action::Update, Action::Reinstall, Action::Uninstall] {
            assert!(matches!(
                InstallMethod::Uv(None).work(action),
                Some(Work::Wanted(WheelInstaller::Uv(None), a)) if a == action
            ));
        }
        let uv = InstallMethod::Uv(Some(PathBuf::from("/bin/uv")));
        for action in [Action::Update, Action::Reinstall] {
            assert!(matches!(
                uv.work(action),
                Some(Work::Wanted(WheelInstaller::Uv(Some(_)), a)) if a == action
            ));
        }
        let pipx = InstallMethod::Pipx(PathBuf::from("/bin/pipx"));
        assert!(matches!(
            pipx.work(Action::Update),
            Some(Work::Wanted(WheelInstaller::Pipx(_), Action::Update))
        ));
        // Running sessions hold cswap's files open only on Windows, so only there does
        // Uninstall wait for the switch.
        let uninstall = uv.work(Action::Uninstall);
        if cfg!(windows) {
            assert!(matches!(
                uninstall,
                Some(Work::Wanted(_, Action::Uninstall))
            ));
        } else {
            assert!(
                matches!(uninstall, Some(Work::Program(_, args)) if args == ["tool", "uninstall", "claude-swap"])
            );
        }
        assert!(uv.work(Action::Install).is_none());
    }

    fn write_uv_receipt(venv: &Path, launcher: &str) {
        let escaped = launcher.replace('\\', "\\\\");
        std::fs::write(
            venv.join("uv-receipt.toml"),
            format!(
                "[tool]\nentrypoints = [{{ name = \"cswap\", install-path = \"{escaped}\" }}]\n"
            ),
        )
        .unwrap();
    }

    fn write_pipx_metadata(venv: &Path, app: &str) {
        std::fs::write(
            venv.join("pipx_metadata.json"),
            serde_json::json!({ "main_package": { "apps": [app] } }).to_string(),
        )
        .unwrap();
    }

    #[test]
    fn hourly_check_skips_uv_install_with_cswap_pin_and_replaces_without_it() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let venv = home.join(".local/share/uv/tools/claude-swap");
        let bin = venv.join("bin");
        let site = venv.join("lib/python3.13/site-packages");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&site).unwrap();
        std::fs::write(venv.join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
        let real_bin = bin.join("cswap");
        std::fs::write(&real_bin, "#!/bin/sh\n").unwrap();
        let local_bin = home.join(".local/bin");
        std::fs::create_dir_all(&local_bin).unwrap();
        let shim = local_bin.join("cswap");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real_bin, &shim).unwrap();
        #[cfg(not(unix))]
        let shim = real_bin.clone();

        let env = PinProbeEnv::default();
        // Without cswap-pin: hourly check replaces upstream 1.9.0 with Ghostex's build.
        assert!(should_auto_replace_claude_swap(
            home,
            &shim,
            Some("1.9.0"),
            &env
        ));

        let without_pin_none = should_auto_replace_claude_swap(home, &shim, None, &env);

        // With cswap-pin installed in site-packages: hourly check leaves known >= 1.9.0 alone,
        // still replaces older versions (1.0.0.post2+ghostex, 1.8.0), and treats version == None
        // the same as without the pin (repairs broken Windows installs).
        std::fs::create_dir_all(site.join("cswap_pin")).unwrap();
        assert!(!should_auto_replace_claude_swap(
            home,
            &shim,
            Some("1.9.0"),
            &env
        ));
        assert!(!should_auto_replace_claude_swap(
            home,
            &shim,
            Some("1.10.0"),
            &env
        ));
        assert!(should_auto_replace_claude_swap(
            home,
            &shim,
            Some("1.0.0.post2+ghostex"),
            &env
        ));
        assert!(should_auto_replace_claude_swap(
            home,
            &shim,
            Some("1.8.0"),
            &env
        ));
        assert_eq!(
            should_auto_replace_claude_swap(home, &shim, None, &env),
            without_pin_none
        );
    }

    #[test]
    fn hourly_check_skips_pipx_install_with_cswap_pin_and_replaces_without_it() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let venv = home.join(".local/share/pipx/venvs/claude-swap");
        let bin = venv.join("bin");
        let site = venv.join("lib/python3.12/site-packages");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&site).unwrap();
        write_pipx_metadata(&venv, "cswap");
        let real_bin = bin.join("cswap");
        std::fs::write(&real_bin, "#!/bin/sh\n").unwrap();
        let local_bin = home.join(".local/bin");
        std::fs::create_dir_all(&local_bin).unwrap();
        let shim = local_bin.join("cswap");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real_bin, &shim).unwrap();
        #[cfg(not(unix))]
        let shim = real_bin.clone();

        let env = PinProbeEnv::default();
        assert!(should_auto_replace_claude_swap(
            home,
            &shim,
            Some("1.9.0"),
            &env
        ));

        std::fs::create_dir_all(site.join("cswap_pin-0.1.447.dist-info")).unwrap();
        assert!(!should_auto_replace_claude_swap(
            home,
            &shim,
            Some("1.9.0"),
            &env
        ));
    }

    #[test]
    fn hourly_check_handles_windows_uv_and_pipx_paths_with_and_without_pin() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("Users/tester");
        let local_bin = home.join(".local/bin");
        let appdata = dir.path().join("Users/tester/AppData/Roaming");
        let local_appdata = dir.path().join("Users/tester/AppData/Local");
        std::fs::create_dir_all(&local_bin).unwrap();
        let shim = local_bin.join("cswap.exe");
        std::fs::write(&shim, b"MZ").unwrap();

        // 1. Windows uv layout: copied cswap.exe shim + AppData\Roaming\uv\tools\claude-swap\Lib\site-packages
        //    with Windows backslashes in uv-receipt.toml.
        let uv_venv = appdata.join("uv/tools/claude-swap");
        let uv_site = uv_venv.join("Lib/site-packages");
        std::fs::create_dir_all(&uv_site).unwrap();
        let backslash_shim = shim.to_string_lossy().replace('/', "\\");
        write_uv_receipt(&uv_venv, &backslash_shim);

        let uv_env = PinProbeEnv {
            appdata: Some(appdata.clone()),
            ..PinProbeEnv::default()
        };
        assert!(should_auto_replace_claude_swap(
            &home,
            &shim,
            Some("1.9.0"),
            &uv_env
        ));
        std::fs::create_dir_all(uv_site.join("cswap_pin")).unwrap();
        assert!(!should_auto_replace_claude_swap(
            &home,
            &shim,
            Some("1.9.0"),
            &uv_env
        ));

        // 2. Direct Windows Scripts\cswap.exe inside a venv.
        let scripts_bin = uv_venv.join("Scripts/cswap.exe");
        std::fs::create_dir_all(scripts_bin.parent().unwrap()).unwrap();
        std::fs::write(&scripts_bin, b"MZ").unwrap();
        assert!(!should_auto_replace_claude_swap(
            &home,
            &scripts_bin,
            Some("1.9.0"),
            &PinProbeEnv::default()
        ));

        // 3. Windows pipx layout: copied cswap.exe shim + AppData\Local\pipx\pipx\venvs\claude-swap\Lib\site-packages.
        let pipx_venv = local_appdata.join("pipx/pipx/venvs/claude-swap");
        let pipx_site = pipx_venv.join("Lib/site-packages");
        std::fs::create_dir_all(&pipx_site).unwrap();
        write_pipx_metadata(&pipx_venv, "cswap.exe");

        let pipx_env = PinProbeEnv {
            local_appdata: Some(local_appdata.clone()),
            ..PinProbeEnv::default()
        };
        assert!(should_auto_replace_claude_swap(
            &home,
            &shim,
            Some("1.9.0"),
            &pipx_env
        ));
        std::fs::create_dir_all(pipx_site.join("cswap_pin-0.1.447.dist-info")).unwrap();
        assert!(!should_auto_replace_claude_swap(
            &home,
            &shim,
            Some("1.9.0"),
            &pipx_env
        ));
    }

    #[test]
    fn hourly_check_behaves_as_today_when_install_folder_is_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();

        // Non-directory site-packages (ENOTDIR on every OS, including root/Windows) and corrupt
        // receipt/metadata must fall back to replacing as today.
        let uv_broken = home.join("broken-uv/uv/tools/claude-swap");
        std::fs::create_dir_all(uv_broken.join("bin")).unwrap();
        std::fs::create_dir_all(uv_broken.join("lib/python3.13")).unwrap();
        std::fs::write(uv_broken.join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
        std::fs::write(uv_broken.join("lib/python3.13/site-packages"), "not a dir").unwrap();
        let uv_broken_exec = uv_broken.join("bin/cswap");
        std::fs::write(&uv_broken_exec, "#!/bin/sh\n").unwrap();
        assert!(should_auto_replace_claude_swap(
            home,
            &uv_broken_exec,
            Some("1.9.0"),
            &PinProbeEnv::default()
        ));

        let pipx_broken = home.join("broken-pipx/pipx/venvs/claude-swap");
        std::fs::create_dir_all(pipx_broken.join("bin")).unwrap();
        std::fs::write(pipx_broken.join("pipx_metadata.json"), "{invalid json").unwrap();
        std::fs::write(pipx_broken.join("Lib"), "not a dir").unwrap();
        let pipx_broken_exec = pipx_broken.join("bin/cswap");
        std::fs::write(&pipx_broken_exec, "#!/bin/sh\n").unwrap();
        assert!(should_auto_replace_claude_swap(
            home,
            &pipx_broken_exec,
            Some("1.9.0"),
            &PinProbeEnv::default()
        ));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            // Unreadable uv site-packages: falls back to replacing as today.
            let uv_venv = home.join(".local/share/uv/tools/claude-swap");
            let uv_bin = uv_venv.join("bin");
            let uv_site = uv_venv.join("lib/python3.13/site-packages");
            std::fs::create_dir_all(&uv_bin).unwrap();
            std::fs::create_dir_all(uv_site.join("cswap_pin")).unwrap();
            std::fs::write(uv_venv.join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
            let uv_exec = uv_bin.join("cswap");
            std::fs::write(&uv_exec, "#!/bin/sh\n").unwrap();

            // Unreadable pipx site-packages: falls back to replacing as today.
            let pipx_venv = home.join(".local/share/pipx/venvs/claude-swap");
            let pipx_bin = pipx_venv.join("bin");
            let pipx_site = pipx_venv.join("lib/python3.13/site-packages");
            std::fs::create_dir_all(&pipx_bin).unwrap();
            std::fs::create_dir_all(pipx_site.join("cswap_pin")).unwrap();
            write_pipx_metadata(&pipx_venv, "cswap");
            let pipx_exec = pipx_bin.join("cswap");
            std::fs::write(&pipx_exec, "#!/bin/sh\n").unwrap();

            let env = PinProbeEnv::default();
            assert!(!should_auto_replace_claude_swap(
                home,
                &uv_exec,
                Some("1.9.0"),
                &env
            ));
            assert!(!should_auto_replace_claude_swap(
                home,
                &pipx_exec,
                Some("1.9.0"),
                &env
            ));

            std::fs::set_permissions(&uv_site, std::fs::Permissions::from_mode(0o000)).unwrap();
            std::fs::set_permissions(&pipx_site, std::fs::Permissions::from_mode(0o000)).unwrap();
            let os_enforced = std::fs::read_dir(&uv_site).is_err();
            let uv_unreadable =
                should_auto_replace_claude_swap(home, &uv_exec, Some("1.9.0"), &env);
            let pipx_unreadable =
                should_auto_replace_claude_swap(home, &pipx_exec, Some("1.9.0"), &env);
            std::fs::set_permissions(&uv_site, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::set_permissions(&pipx_site, std::fs::Permissions::from_mode(0o755)).unwrap();

            if os_enforced {
                assert!(
                    uv_unreadable,
                    "unreadable uv site-packages must fall back to replacing"
                );
                assert!(
                    pipx_unreadable,
                    "unreadable pipx site-packages must fall back to replacing"
                );
            }
        }
    }
}
