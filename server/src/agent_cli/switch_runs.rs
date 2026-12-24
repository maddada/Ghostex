//! The switch of an agent CLI the system's package manager installed (pacman, apt, dnf) to the
//! agent's own installer in the home folder, so its updates stop needing the password. gxserver
//! opens a terminal on the agent's computer and types `ghostex agent-cli switch-install --run <id>`
//! there (shown_commands/terminal.rs); that command installs the new copy first, then removes the
//! package with sudo, where the user types the password one last time.
//!
//! CDXC:Updates 2026-12-12 DECISION: User, on the Live pages "Updating agents that need a password"
//! (D, "switch to a no-password install") and "Password updates: the final flow" ("Build it as
//! shown"): each pacman agent's card in Settings > Updates and Settings > Agents offers "Switch, no
//! more passwords", which says what it does before it runs; Ghostex never switches on its own. The
//! new copy goes in first, so the agent never disappears; then a terminal removes the package with
//! sudo. Closing that terminal stops the switch there: the new copy stays first, and the card says
//! the package manager's copy is still installed, with a Remove button. A success closes the
//! terminal after 3 seconds, like a password update (password_runs.rs).
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::catalog::{Definition, CATALOG};
use super::endpoint::read_state;
use super::system_jobs::name;
use super::system_package::{self, Manager};
use crate::paths::GxserverPaths;

/// How long a run waits for the command typed in its terminal to start before it counts as closed.
const START_WAIT: Duration = Duration::from_secs(90);
/// A run nobody finished is forgotten after this long.
const FORGET_AFTER: Duration = Duration::from_secs(6 * 60 * 60);

struct Run {
    agent_id: String,
    terminal: Option<(String, String)>,
    pid: Option<u32>,
    created: Instant,
}

static RUNS: LazyLock<Mutex<HashMap<String, Run>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn runs() -> std::sync::MutexGuard<'static, HashMap<String, Run>> {
    RUNS.lock().unwrap_or_else(|e| e.into_inner())
}

fn definition(agent_id: &str) -> Result<&'static Definition, String> {
    CATALOG
        .iter()
        .find(|entry| entry.agent_id == agent_id)
        .ok_or_else(|| format!("Ghostex doesn't know the agent {agent_id}."))
}

/// The agent's own copy in one of its installer's folders (`~/.local/bin/claude`), other than
/// `except`.
///
/// CDXC:Updates 2026-12-23 WHY: a link there back to the package manager's copy is not a copy of
/// the agent's own: counted as one, the switch would skip the installer and remove the only copy.
fn own_copy(definition: &Definition, home: &Path, except: Option<&Path>) -> Option<PathBuf> {
    let real = |path: &Path| std::fs::canonicalize(path).ok();
    let system = real(&Path::new("/usr/bin").join(&definition.binary));
    definition
        .install_dirs(home)
        .into_iter()
        .map(|folder| folder.join(&definition.binary))
        .find(|path| {
            path.is_file()
                && Some(path.as_path()) != except
                && (system.is_none() || real(path) != system)
        })
}

/// The system package that owns a copy of `binary` in the system's program folder, other than the
/// one in use. Blocking.
fn system_copy(binary: &str, in_use: Option<&Path>) -> Option<(Manager, String, String)> {
    let path = PathBuf::from("/usr/bin").join(binary);
    if !path.is_file() {
        return None;
    }
    if let Some(in_use) = in_use {
        let real = |path: &Path| std::fs::canonicalize(path).ok();
        if real(in_use).is_some() && real(in_use) == real(&path) {
            return None;
        }
    }
    let text = path.to_string_lossy().into_owned();
    let (manager, package) = system_package::system_owner(&text, binary)?;
    Some((manager, package, text))
}

/// "~/.local/bin" for a folder in the home folder.
fn shown_folder(folder: &Path, home: &Path) -> String {
    match folder.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.to_string_lossy()),
        Err(_) => folder.to_string_lossy().into_owned(),
    }
}

/// The switch's part of an agent's state (agent_cli/endpoint.rs `read_state`), Linux only:
/// `noPasswordSwitch` while the copy in use is the package manager's and the agent has its own
/// installer, and `systemCopyLeft` while the agent's own copy is installed beside the package
/// manager's (a switch stopped before the removal). Blocking.
pub(crate) fn state_fields(
    definition: &Definition,
    executable: &str,
    system: Option<(Manager, &str)>,
    home: &Path,
) -> Vec<(&'static str, Value)> {
    if !cfg!(target_os = "linux") || definition.native_install().is_none() {
        return Vec::new();
    }
    let executable = Path::new(executable);
    match system {
        Some((manager, package)) => match own_copy(definition, home, Some(executable)) {
            Some(copy) => vec![(
                "systemCopyLeft",
                json!({
                    "name": name(definition),
                    "manager": manager.id(),
                    "package": package,
                    "path": executable.to_string_lossy(),
                    "ownCopy": copy.to_string_lossy(),
                }),
            )],
            None => {
                let folder = definition
                    .install_dirs(home)
                    .first()
                    .map(|folder| shown_folder(folder, home))
                    .unwrap_or_else(|| "your home folder".to_string());
                vec![(
                    "noPasswordSwitch",
                    json!({
                        "name": name(definition),
                    "manager": manager.id(),
                        "package": package,
                        "installer": "Official installer",
                        "folder": folder,
                    }),
                )]
            }
        },
        None => match system_copy(&definition.binary, Some(executable)) {
            Some((manager, package, path)) => vec![(
                "systemCopyLeft",
                json!({
                    "name": name(definition),
                    "manager": manager.id(),
                    "package": package,
                    "path": path,
                    "ownCopy": executable.to_string_lossy(),
                }),
            )],
            None => Vec::new(),
        },
    }
}

/// The terminal's title: "Switch Claude".
pub(crate) fn title(agent_id: &str) -> String {
    format!(
        "Switch {}",
        definition(agent_id).map_or_else(|_| agent_id.to_string(), name)
    )
}

/// The terminal of an unfinished switch of `agent_id`, so a second click brings it back.
pub(crate) fn live_terminal(agent_id: &str) -> Option<(String, String)> {
    runs()
        .values()
        .filter(|run| run.agent_id == agent_id)
        .find_map(|run| run.terminal.clone())
}

/// Forgets the runs whose command ended without saying how or never started.
pub(crate) fn sweep() {
    runs().retain(|_, run| {
        run.created.elapsed() <= FORGET_AFTER
            && match run.pid {
                Some(pid) => Path::new(&format!("/proc/{pid}")).exists(),
                None => run.created.elapsed() <= START_WAIT,
            }
    });
}

/// A new switch of `agent_id` (before its terminal opens): the agent must have its own installer
/// and a package manager's copy to replace.
pub(crate) async fn register(paths: &GxserverPaths, agent_id: &str) -> Result<String, String> {
    sweep();
    let definition = definition(agent_id)?;
    let state = read_state(definition, paths.agent_config_home_dir())
        .await
        .map_err(|error| error.message)?;
    if !state["noPasswordSwitch"].is_object() && !state["systemCopyLeft"].is_object() {
        return Err(format!(
            "{} already updates without a password.",
            name(definition)
        ));
    }
    let run_id = uuid::Uuid::new_v4().simple().to_string();
    runs().insert(
        run_id.clone(),
        Run {
            agent_id: agent_id.to_string(),
            terminal: None,
            pid: None,
            created: Instant::now(),
        },
    );
    Ok(run_id)
}

pub(crate) fn attach_terminal(run_id: &str, project_id: &str, session_id: &str) {
    if let Some(run) = runs().get_mut(run_id) {
        run.terminal = Some((project_id.to_string(), session_id.to_string()));
    }
}

pub(crate) fn abandon(run_id: &str) {
    runs().remove(run_id);
}

/// `switchRunStart`: what the `ghostex` command in the terminal runs now, read again: the agent's
/// own installer when its copy isn't there yet, then the package's removal with sudo. `run_id` is
/// `None` for a `ghostex agent-cli switch-install` typed in a terminal of the user's own.
pub(crate) async fn start(
    paths: &GxserverPaths,
    run_id: Option<&str>,
    agent_id: &str,
    pid: Option<u32>,
) -> Result<Value, String> {
    sweep();
    let run_id = match run_id {
        Some(run_id) => {
            if !runs().contains_key(run_id) {
                return Err(
                    "This switch has ended. Start it again from Settings in Ghostex.".to_string(),
                );
            }
            run_id.to_string()
        }
        None => register(paths, agent_id).await?,
    };
    let agent_id = match runs().get_mut(&run_id) {
        Some(run) => {
            run.pid = pid.or(run.pid);
            run.agent_id.clone()
        }
        None => return Err("This switch has ended.".to_string()),
    };
    let definition = definition(&agent_id)?;
    let agent = name(definition);
    let state = read_state(definition, paths.agent_config_home_dir())
        .await
        .map_err(|error| error.message)?;
    let (target, install) = if let Some(left) = state["systemCopyLeft"].as_object() {
        (left.clone(), None)
    } else if let Some(offer) = state["noPasswordSwitch"].as_object() {
        let command = definition
            .native_install()
            .ok_or_else(|| format!("{agent} has no installer of its own here."))?;
        (
            offer.clone(),
            Some(json!({
                "command": command,
                "env": definition.native_env(),
                "summary": format!(
                    "Installing {agent} in {} with its official installer. That needs no password.",
                    offer.get("folder").and_then(Value::as_str).unwrap_or("your home folder")
                ),
            })),
        )
    } else {
        runs().remove(&run_id);
        crate::updates::items::agent_job_ended(&agent_id);
        return Ok(json!({
            "run": run_id,
            "done": format!("{agent} already updates without a password."),
        }));
    };
    let manager = target
        .get("manager")
        .and_then(Value::as_str)
        .and_then(Manager::parse)
        .ok_or_else(|| "Ghostex couldn't read which package manager installed it.".to_string())?;
    let package = target
        .get("package")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if install.is_none()
        && manager == Manager::Pacman
        && tokio::task::spawn_blocking(system_package::pacman_busy)
            .await
            .unwrap_or(false)
    {
        return Ok(json!({
            "run": run_id,
            "failed": "pacman is busy with another install. Try again once it finishes.",
        }));
    }
    let remove = system_package::remove_argv(manager, &package);
    Ok(json!({
        "run": run_id,
        "install": install,
        "remove": {
            "argv": remove,
            "shown": shown(&remove),
            "summary": format!(
                "Removing the {} copy, which needs your password one last time.",
                manager.id()
            ),
        },
        "validate": system_package::sudo_validate_argv(),
    }))
}

/// The command line as the terminal shows it: program names without their folders, no `env`.
fn shown(argv: &[String]) -> String {
    argv.iter()
        .filter(|arg| !arg.ends_with("/env") && !arg.starts_with("DEBIAN_FRONTEND="))
        .map(|arg| {
            if arg.starts_with('/') {
                Path::new(arg)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| arg.clone())
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `switchRunInstalled`: the agent's own installer ended with `code`; whether its copy is there.
pub(crate) async fn installed(
    paths: &GxserverPaths,
    run_id: &str,
    code: i64,
) -> Result<Value, String> {
    let Some(agent_id) = runs().get(run_id).map(|run| run.agent_id.clone()) else {
        return Err("This switch has ended.".to_string());
    };
    let definition = definition(&agent_id)?;
    let agent = name(definition);
    let home = paths.agent_config_home_dir();
    let Some(copy) = own_copy(definition, home, None) else {
        let why = if code == 0 {
            format!("{agent}'s installer ended without installing it")
        } else {
            format!("{agent}'s installer stopped with an error")
        };
        return Ok(json!({
            "ok": false,
            "message": format!("{why}, so nothing changed. The old copy is still in use."),
        }));
    };
    crate::updates::items::agent_job_ended(&agent_id);
    let version = read_state(definition, home)
        .await
        .ok()
        .filter(|state| state["executablePath"].as_str() == Some(&*copy.to_string_lossy()))
        .and_then(|state| state["version"].as_str().map(str::to_string));
    let folder = copy
        .parent()
        .map(|folder| shown_folder(folder, home))
        .unwrap_or_default();
    Ok(json!({
        "ok": true,
        "message": match version {
            Some(version) => format!("{agent} {version} is installed in {folder}."),
            None => format!("{agent} is installed in {folder}."),
        },
    }))
}

/// How a switch ended, for the `ghostex` command to print and for the terminal to close.
pub(crate) struct Ended {
    pub(crate) answer: Value,
    pub(crate) close: Option<(String, String)>,
}

/// `switchRunEnded`: `step` is `password` (sudo didn't take it) or `remove` (the package manager
/// ended with `code`, `output` its last lines). A failure keeps the run, so Enter tries again.
pub(crate) async fn ended(
    paths: &GxserverPaths,
    run_id: &str,
    step: &str,
    code: i64,
    output: &str,
) -> Result<Ended, String> {
    let Some((agent_id, terminal)) = runs()
        .get(run_id)
        .map(|run| (run.agent_id.clone(), run.terminal.clone()))
    else {
        return Err("This switch has ended.".to_string());
    };
    let definition = definition(&agent_id)?;
    let agent = name(definition);
    crate::updates::items::agent_job_ended(&agent_id);
    if step == "password" {
        let reason = if code == 1 {
            "The password wasn't accepted, so the old copy is still installed."
        } else {
            "sudo didn't run, so the old copy is still installed."
        };
        return Ok(Ended {
            answer: json!({ "ok": false, "message": reason }),
            close: None,
        });
    }
    let state = read_state(definition, paths.agent_config_home_dir())
        .await
        .map_err(|error| error.message)?;
    let left = state["systemCopyLeft"].is_object() || state["noPasswordSwitch"].is_object();
    if !left && state["executablePath"].is_string() {
        runs().remove(run_id);
        return Ok(Ended {
            answer: json!({
                "ok": true,
                "message": format!("{agent} now updates with one click, with no password."),
                "closing": terminal.is_some(),
            }),
            close: terminal,
        });
    }
    let last = output
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or_default();
    let mut message = if code == 0 {
        format!("The old copy of {agent} is still installed.")
    } else {
        format!("The old copy of {agent} couldn't be removed, so it is still installed.")
    };
    if code != 0 && !last.is_empty() {
        message.push_str(&format!("\n{last}"));
    }
    Ok(Ended {
        answer: json!({ "ok": false, "message": message }),
        close: None,
    })
}
