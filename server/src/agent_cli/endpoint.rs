use super::{
    catalog::{self, Definition, CATALOG},
    latest, mise, mise_keep, npm_age, path_setup, process, system_jobs,
    system_package::{self, PromptGrant},
    update_check,
};
use crate::{domain::DomainStateError, paths::GxserverPaths};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

#[derive(Clone)]
pub(super) struct Job {
    pub(super) state: Value,
    pub(super) progress: Value,
}

pub(super) static JOBS: LazyLock<Mutex<HashMap<(PathBuf, String), Job>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static PROBES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

#[crate::one_copy]
pub(crate) async fn dispatch(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    dispatch_with(paths, params, None).await
}

/// [`dispatch`] for a request that may open the password prompt here (`grant`, from
/// system_package/origin.rs): a Start of an agent CLI the system's package manager installed.
pub(crate) async fn dispatch_with(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
    grant: Option<PromptGrant>,
) -> Result<Value, DomainStateError> {
    let home = paths.agent_config_home_dir().to_path_buf();
    let action = params
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("read");
    if action == "list" {
        // `agentIds`: only these agents are read (Settings > Updates checks only the agents turned
        // on, items.rs `agent_items`); the others are never run.
        let only: Option<Vec<String>> =
            params.get("agentIds").and_then(Value::as_array).map(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            });
        return list(&home, only.as_deref()).await;
    }
    let agent_id = params
        .get("agentId")
        .and_then(Value::as_str)
        .ok_or_else(|| refused("Missing agent id."))?;
    let definition = CATALOG
        .iter()
        .find(|entry| entry.agent_id == agent_id)
        .ok_or_else(|| refused("Unknown agent CLI."))?;
    match action {
        "read" => read(definition, &home).await,
        "start" => start(definition, paths, params, grant).await,
        "addToPath" => add_to_path(definition, &home).await,
        _ => Err(refused("Unknown CLI action.")),
    }
}

/// One agent's state as the Agents page reads it: the copy a new terminal runs, its version, how it was
/// installed and the update command for it.
#[crate::one_copy]
pub(crate) async fn read_agent(home: &Path, agent_id: &str) -> Result<Value, DomainStateError> {
    let definition = CATALOG
        .iter()
        .find(|entry| entry.agent_id == agent_id)
        .ok_or_else(|| refused("Unknown agent CLI."))?;
    read(definition, home).await
}

/// The operation and command of `agent_id`'s last install or update when it failed, for Run in
/// terminal (server/src/shown_commands/installs.rs).
pub(crate) fn failed_job_command(home: &Path, agent_id: &str) -> Option<(String, String)> {
    let jobs = JOBS.lock().ok()?;
    let progress = &jobs
        .get(&(home.to_path_buf(), agent_id.to_string()))?
        .progress;
    crate::shown_commands::failed_agent_cli_job_id(agent_id, progress)?;
    Some((
        progress["operation"].as_str()?.to_string(),
        progress["command"].as_str()?.trim().to_string(),
    ))
}

/// Whether an install or update of `agent_id` is queued or running (the Agents page, the CLI, or another
/// session's Codex "Update now").
pub(crate) fn job_active(home: &Path, agent_id: &str) -> bool {
    JOBS.lock().ok().is_some_and(|jobs| {
        jobs.get(&(home.to_path_buf(), agent_id.to_string()))
            .is_some_and(|job| is_active(&job.progress))
    })
}

/// Updates an installed agent CLI with `method_id` (the method that installed it), the way `ghostex
/// agent-cli update` does, and waits for the job. `Err` carries the job's error and the end of its output.
pub(crate) async fn update_and_wait(
    paths: &GxserverPaths,
    agent_id: &str,
    method_id: &str,
) -> Result<Value, String> {
    run_and_wait(paths, agent_id, "update", method_id).await
}

/// Installs a missing agent CLI with the method Settings > Agents would pick (the first one this
/// computer can run) and waits for the job, for Install on a failed start's card.
pub(crate) async fn install_default_and_wait(
    paths: &GxserverPaths,
    agent_id: &str,
) -> Result<Value, String> {
    let state = read_agent(paths.agent_config_home_dir(), agent_id)
        .await
        .map_err(|error| error.message)?;
    if state["executablePath"].is_string() {
        return Ok(state);
    }
    let methods = state["methods"].as_array().cloned().unwrap_or_default();
    let method = methods
        .iter()
        .find(|method| {
            method["unavailableReason"].is_null()
                && method["command"]
                    .as_str()
                    .is_some_and(|command| !command.trim().is_empty())
        })
        .ok_or_else(|| {
            methods
                .first()
                .and_then(|method| method["unavailableReason"].as_str())
                .unwrap_or("Ghostex has no way to install this CLI on this computer.")
                .to_string()
        })?;
    let method_id = method["id"].as_str().unwrap_or_default().to_string();
    run_and_wait(paths, agent_id, "install", &method_id).await
}

#[crate::one_copy]
async fn run_and_wait(
    paths: &GxserverPaths,
    agent_id: &str,
    operation: &str,
    method_id: &str,
) -> Result<Value, String> {
    let mut params = Map::new();
    params.insert("action".into(), json!("start"));
    params.insert("agentId".into(), json!(agent_id));
    params.insert("operation".into(), json!(operation));
    params.insert("methodId".into(), json!(method_id));
    let started = dispatch(paths, &params)
        .await
        .map_err(|error| error.message)?;
    let job_id = started["job"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let deadline = std::time::Instant::now() + Duration::from_secs(20 * 60);
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let state = read_agent(paths.agent_config_home_dir(), agent_id)
            .await
            .map_err(|error| error.message)?;
        let job = &state["job"];
        if job["id"].as_str() != Some(job_id.as_str()) {
            return Err(format!("The {operation} job disappeared."));
        }
        match job["status"].as_str() {
            Some("succeeded") => return Ok(state),
            Some("failed") => {
                let output = job["output"].as_str().unwrap_or_default().trim();
                let tail: Vec<&str> = output.lines().rev().take(12).collect();
                let tail = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
                let failed = format!("The {operation} failed.");
                let reason = job["error"].as_str().unwrap_or(&failed);
                let mise_summary = mise::error_summary(output).filter(|summary| {
                    summary
                        .lines()
                        .next()
                        .is_some_and(|first| !tail.contains(first))
                });
                return Err(match (mise_summary, tail.is_empty()) {
                    (Some(summary), true) => format!("{reason}\n{summary}"),
                    (Some(summary), false) => format!("{reason}\n{summary}\n{tail}"),
                    (None, true) => reason.to_string(),
                    (None, false) => format!("{reason}\n{tail}"),
                });
            }
            _ if std::time::Instant::now() > deadline => {
                return Err(format!("The {operation} did not finish within 20 minutes."))
            }
            _ => {}
        }
    }
}

/// Every catalog agent's state (or only `only`'s) in one reply, for the Agents page, `ghostex
/// agent-cli status` and Settings > Updates.
async fn list(home: &Path, only: Option<&[String]>) -> Result<Value, DomainStateError> {
    let states = futures_util::future::join_all(
        CATALOG
            .iter()
            .filter(|definition| {
                only.is_none_or(|ids| ids.iter().any(|id| *id == definition.agent_id))
            })
            .map(|definition| read(definition, home)),
    )
    .await;
    let agents = states.into_iter().collect::<Result<Vec<_>, _>>()?;
    Ok(json!({ "agents": agents }))
}

/// How long an install or update waits for its turn behind another one before it fails.
pub(super) const QUEUE_WAIT: Duration = Duration::from_secs(15 * 60);

pub(super) fn is_active(progress: &Value) -> bool {
    matches!(progress["status"].as_str(), Some("queued" | "running"))
}

#[crate::one_copy]
async fn read(definition: &'static Definition, home: &Path) -> Result<Value, DomainStateError> {
    // A password update whose terminal was closed puts its row back first.
    super::password_runs::sweep(home);
    let key = (home.to_path_buf(), definition.agent_id.clone());
    let previous = JOBS.lock().map_err(error)?.get(&key).cloned();
    if let Some(job) = &previous {
        if is_active(&job.progress) {
            let mut state = job.state.clone();
            state["job"] = job.progress.clone();
            if let Some(name) = crate::sidebar_hud::default_agent_name(&definition.agent_id) {
                state["name"] = json!(name);
            }
            return Ok(state);
        }
    }
    let mut state = read_state(definition, home).await?;
    if let Some(job) = previous {
        state["job"] = job.progress;
        // Run in terminal beside a failed install (server/src/shown_commands/installs.rs).
        if let Some(id) =
            crate::shown_commands::failed_agent_cli_job_id(&definition.agent_id, &state["job"])
        {
            state["job"]["runInTerminal"] = json!(id);
        }
    }
    // CDXC:RemoteMachines 2026-10-26 WHY: the phone's machine screen lists agents by this answer
    // alone, so it carries the built-in agent's display name.
    if let Some(name) = crate::sidebar_hud::default_agent_name(&definition.agent_id) {
        state["name"] = json!(name);
    }
    Ok(state)
}

async fn add_to_path(
    definition: &'static Definition,
    home: &Path,
) -> Result<Value, DomainStateError> {
    let state = read_state(definition, home).await?;
    let Some(directory) = state["pathDirectory"].as_str().map(PathBuf::from) else {
        return Ok(state);
    };
    let owned_home = home.to_path_buf();
    tokio::task::spawn_blocking(move || path_setup::ensure_on_path(&directory, &owned_home))
        .await
        .map_err(error)?
        .map_err(error)?;
    read(definition, home).await
}

#[crate::one_copy]
async fn start(
    definition: &'static Definition,
    paths: &GxserverPaths,
    params: &Map<String, Value>,
    grant: Option<PromptGrant>,
) -> Result<Value, DomainStateError> {
    let home = paths.agent_config_home_dir();
    let key = (home.to_path_buf(), definition.agent_id.clone());
    if JOBS
        .lock()
        .map_err(error)?
        .get(&key)
        .is_some_and(|job| is_active(&job.progress))
    {
        return Err(refused("This CLI is already being installed or updated."));
    }
    let mut state = read_state(definition, home).await?;
    let operation = params
        .get("operation")
        .and_then(Value::as_str)
        .ok_or_else(|| refused("Missing install/update operation."))?;
    let installed = state["executablePath"].is_string();
    if operation != if installed { "update" } else { "install" } {
        return Err(refused(
            "CLI installation changed. Refresh its status before continuing.",
        ));
    }
    let method_id = params
        .get("methodId")
        .and_then(Value::as_str)
        .ok_or_else(|| refused("Choose an installation method."))?;
    if installed
        && state["systemPackage"]["manager"] == method_id
        && system_package::Manager::parse(method_id).is_some()
    {
        return system_jobs::start(definition, paths, state, grant).await;
    }
    if method_id == "manual" {
        return Err(refused(format!(
            "Another tool (mise, Scoop, Nix or the system's package manager) manages {} at {}, so Ghostex does not update it. Update it with that tool.",
            definition.binary,
            state["executablePath"].as_str().unwrap_or_default()
        )));
    }
    let method = state["methods"]
        .as_array()
        .and_then(|methods| methods.iter().find(|method| method["id"] == method_id))
        .ok_or_else(|| refused("Unsupported installation method."))?;
    if let Some(reason) = method["unavailableReason"]
        .as_str()
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
    {
        return Err(refused(reason));
    }
    if installed {
        if let Some(detected) = state["detectedMethodId"].as_str() {
            if method_id != detected {
                return Err(refused(
                    "Use the detected installation method to update this CLI.",
                ));
            }
        }
    }
    let script = method["command"]
        .as_str()
        .map(str::trim)
        .filter(|command| !command.is_empty())
        .ok_or_else(|| refused("Ghostex has no command to run for this installation method."))?
        .to_string();
    // Run a CLI's own updater (`agy update`, `copilot update`, ...) through the resolved
    // executable path so it works even when its install folder isn't on PATH and targets the exact
    // copy Ghostex detected (macOS, Linux and Windows `.exe` / `.cmd` / `.ps1`).
    let script = if installed && matches!(method_id, "native" | "self") {
        match state["executablePath"].as_str() {
            Some(executable) => super::launch_path::rewrite_program(&script, |program| {
                (program == definition.binary)
                    .then(|| super::launch_path::direct_program(executable))
            }),
            None => script,
        }
    } else {
        script
    };
    let mut env = if method_id == "native" || method_id == "self" {
        definition.native_env()
    } else {
        BTreeMap::new()
    };
    let prerequisite = method["prerequisite"].as_str().map(str::to_string);
    let system_tools: Vec<String> = method["systemTools"]
        .as_array()
        .map(|tools| {
            tools
                .iter()
                .filter_map(|tool| tool.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    // An npm CLI Ghostex installed with its own Node.js updates through that same npm.
    let managed_node = state["executablePath"]
        .as_str()
        .is_some_and(|path| Path::new(path).starts_with(crate::managed_tools::paths::node_dir()));
    let id = uuid::Uuid::new_v4().to_string();
    /*
    CDXC:Onboarding 2026-12-15 DECISION:
    User (Q1590, "Explain it and let them continue" and "do b also"): check for a connection before downloading. An install asked for while the computer is offline fails at once with a plain reason and `offline: true`, without queueing or running its script, so setup can offer "Set up agents later". Older clients ignore the extra field.
    */
    if installing_offline(operation) {
        let progress = json!({"id":id,"operation":operation,"command":script,"status":"failed",
            "output":"","offline":true,"error":offline_reason(definition)});
        JOBS.lock().map_err(error)?.insert(
            key.clone(),
            Job {
                state: state.clone(),
                progress: progress.clone(),
            },
        );
        state["job"] = progress;
        return Ok(state);
    }
    let progress =
        json!({"id":id,"operation":operation,"command":script,"status":"queued","output":""});
    {
        let mut jobs = JOBS.lock().map_err(error)?;
        jobs.insert(
            key.clone(),
            Job {
                state: state.clone(),
                progress: progress.clone(),
            },
        );
    }
    state["job"] = progress;
    let home = home.to_path_buf();
    let paths = paths.clone();
    let installing = operation == "install";
    let mise_update = !installing && method_id == "mise";
    tokio::spawn(async move {
        /*
        CDXC:AgentProviders 2026-09-28 WHY:
        Installs and updates run one at a time (installers can share an npm prefix, the user PATH and the shell profile), but a second request waits in the queue instead of being refused, so onboarding can install Claude, Codex, Cursor and Grok from one pass. The queue is shared with the tools Ghostex installs itself (managed_tools::INSTALL_LOCK).
        */
        /*
        CDXC:Updates 2026-11-07 FIX:
        User: "open code isn't updating pls fix" (OpenCode sat at "Waiting…" in the top bar's Updates list).
        WHY: a job waiting for its turn behind an install that never ends stayed "queued" forever, and the row with it, even after the Updates run that started it gave up at 20 minutes. It now fails with a plain reason after 15 minutes in the queue, before that run's own limit.
        */
        let turn =
            tokio::time::timeout(QUEUE_WAIT, crate::managed_tools::INSTALL_LOCK.lock()).await;
        let Ok(_turn) = turn else {
            if let Ok(mut jobs) = JOBS.lock() {
                if let Some(job) = jobs.get_mut(&key) {
                    job.progress["status"] = json!("failed");
                    job.progress["error"] = json!(
                        "Another install or update kept Ghostex busy for 15 minutes, so this one did not start. Try again once it finishes."
                    );
                }
            }
            return;
        };
        set_job_status(&key, "running");
        // The version this update replaces, kept while sessions run from it (mise_keep.rs).
        let before = if mise_update {
            let (binary, home) = (definition.binary.clone(), home.clone());
            tokio::task::spawn_blocking(move || mise_keep::current_install(&binary, &home))
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        let log = crate::managed_tools::Log::new({
            let key = key.clone();
            move |chunk| append_output(&key, &chunk)
        });
        let prepared = prepare_prerequisite(
            prerequisite.as_deref(),
            &system_tools,
            managed_node,
            &home,
            &log,
        )
        .await;
        let result = match prepared {
            Ok(prefix) => {
                if !prefix.is_empty() {
                    env.insert(
                        "PATH".into(),
                        crate::managed_tools::run::job_path(&prefix)
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
                process::run(&script, &home, &env, Duration::from_secs(900), {
                    let key = key.clone();
                    move |chunk| append_output(&key, &chunk)
                })
                .await
            }
            Err(error) => Err(error),
        };
        let result = match result {
            Ok(()) => finish(definition, &home, &key).await,
            Err(error) => Err(error),
        };
        if mise_update && result.is_ok() {
            mise_keep::after_update(&definition.binary, before, &home).await;
        }
        let notice = match &result {
            Ok(verified) if !installing => update_notice(definition, verified, &key),
            _ => None,
        };
        if result.is_ok() && installing {
            install_chat_hooks(definition, &paths, &key).await;
        }
        if let Ok(mut jobs) = JOBS.lock() {
            if let Some(job) = jobs.get_mut(&key) {
                job.progress["status"] = json!(if result.is_ok() {
                    "succeeded"
                } else {
                    "failed"
                });
                if let Some(notice) = notice {
                    job.progress["notice"] = json!(notice);
                }
                if let Err(error) = result {
                    let output = job.progress["output"].as_str().unwrap_or_default();
                    if installing && failed_offline(&error, output) {
                        job.progress["offline"] = json!(true);
                        job.progress["error"] = json!(offline_reason(definition));
                    } else {
                        job.progress["error"] = json!(error);
                    }
                }
            }
        }
        // Settings > Updates reads this agent again (only this one) at its next list.
        crate::updates::items::agent_job_ended(&definition.agent_id);
    });
    Ok(state)
}

fn installing_offline(operation: &str) -> bool {
    operation == "install" && crate::network_status::is_offline()
}

/// The plain sentence a download that can't reach the internet shows instead of curl's exit code.
fn offline_reason(definition: &Definition) -> String {
    let name = crate::sidebar_hud::default_agent_name(&definition.agent_id)
        .unwrap_or(definition.binary.as_str());
    format!("Can't download {name}: this computer seems to be offline.")
}

/// A failed install that could not reach the internet: the computer is offline now, curl gave up
/// on the host (exit 6 or 7), or the output says so. The raw output stays in the job's `output`.
fn failed_offline(error: &str, output: &str) -> bool {
    if crate::network_status::is_offline() {
        return true;
    }
    let exit_code = ["exit status: 6.", "exit status: 7."]
        .iter()
        .any(|code| error.contains(code));
    exit_code
        || [
            "curl: (6)",
            "curl: (7)",
            "Could not resolve host",
            "Failed to connect",
        ]
        .iter()
        .any(|text| output.contains(text) || error.contains(text))
}

/// Installs what the chosen method needs first and returns the folders to put first on its PATH.
async fn prepare_prerequisite(
    prerequisite: Option<&str>,
    system_tools: &[String],
    managed_node: bool,
    home: &Path,
    log: &crate::managed_tools::Log,
) -> Result<Vec<PathBuf>, String> {
    if managed_node {
        return Ok(vec![crate::managed_tools::paths::node_bin_dir()]);
    }
    match prerequisite {
        Some("node") => crate::managed_tools::ensure_npm(home, log).await,
        Some("mise") => crate::managed_tools::ensure_mise(home, log).await,
        Some("homebrew") => crate::managed_tools::ensure_homebrew(home, log)
            .await
            .map(|brew| brew.parent().map(Path::to_path_buf).into_iter().collect()),
        Some("systemTools") => {
            let wanted: &'static [&'static str] = if system_tools.is_empty() {
                &["curl", "ca-certificates"]
            } else {
                &["curl", "ca-certificates", "unzip", "git"]
            };
            crate::managed_tools::ensure_system_tools(home, wanted, log)
                .await
                .map(|()| Vec::new())
        }
        _ => Ok(Vec::new()),
    }
}

/// Re-checks the CLI after its installer exited successfully, and puts its folder on PATH when the
/// installer did not (see `path_setup::ensure_on_path`).
pub(super) async fn finish(
    definition: &'static Definition,
    home: &Path,
    key: &(PathBuf, String),
) -> Result<Value, String> {
    let mut verified = read_state_with(definition, home, VERSION_TIMEOUT_AFTER_INSTALL)
        .await
        .map_err(|error| error.message)?;
    if !verified["executablePath"].is_string() {
        return Err("The installer exited successfully, but the CLI is still missing. Check the installation docs, then refresh.".to_string());
    }
    if let Some(directory) = verified["pathDirectory"].as_str().map(PathBuf::from) {
        let owned_home = home.to_path_buf();
        let outcome = tokio::task::spawn_blocking(move || {
            path_setup::ensure_on_path(&directory, &owned_home)
        })
        .await
        .map_err(|error| error.to_string())?;
        match outcome {
            Ok(Some(message)) => append_output(key, &format!("\n{message}\n")),
            Ok(None) => {}
            Err(message) => append_output(key, &format!("\n{message}\n")),
        }
        verified = read_state_with(definition, home, VERSION_TIMEOUT_AFTER_INSTALL)
            .await
            .map_err(|error| error.message)?;
    }
    if let Some(reason) = verified["versionError"].as_str() {
        return Err(format!(
            "The installer finished, but the CLI version check failed: {reason}"
        ));
    }
    Ok(verified)
}

/// CDXC:AgentProviders 2026-10-17 WHY:
/// An updater that exits 0 without installing anything newer (mise holding a release back, or a mise plugin that pins Hermes to its commit) used to end in "CLI command completed", which read as up to date. A finished update that still leaves a newer release says so, and what to do next.
fn update_notice(
    definition: &Definition,
    verified: &Value,
    key: &(PathBuf, String),
) -> Option<String> {
    let output = JOBS
        .lock()
        .ok()
        .and_then(|jobs| jobs.get(key).map(|job| job.progress["output"].clone()))
        .and_then(|output| output.as_str().map(str::to_string))
        .unwrap_or_default();
    if verified["updateAvailable"] != true {
        return None;
    }
    if let Some(message) = verified["updateHeldBack"]
        .as_str()
        .map(str::to_string)
        .or_else(|| mise::held_back_message(&output, None))
    {
        return Some(message);
    }
    let newer = match (
        verified["latestVersion"].as_str(),
        verified["updateSummary"].as_str(),
    ) {
        (Some(latest), _) => format!(" ({latest})"),
        (None, Some(summary)) => format!(" ({})", summary.trim_end_matches('.')),
        (None, None) => String::new(),
    };
    let next = if verified["detectedMethodId"] == "mise" {
        format!(
            " mise decides which version it installs here, so check how your mise installs {} (its plugin or settings).",
            definition.binary
        )
    } else {
        " Check the command output for what stopped it.".to_string()
    };
    Some(format!(
        "The update finished, but {} still reports a newer version{newer}.{next}",
        definition.binary
    ))
}

/// CDXC:AgentHooks 2026-10-07 DECISION:
/// User: "if user has chat as the default interface and he installs a cli through ghostex then please install the hooks automatically also at the same time". The view is the agent's own Default view when it is Chat or Terminal, else the Default Agent View, which means Chat when unset (the 2026-09-30 rule in gx-core's `PreferredInterfaceSettings::resolve`). A hook install that fails is reported in the job output; the CLI install still succeeded and the Agents page keeps offering the hook.
async fn install_chat_hooks(
    definition: &'static Definition,
    paths: &GxserverPaths,
    key: &(PathBuf, String),
) {
    let agent_id = definition.agent_id.clone();
    let paths = paths.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let settings = crate::session_lifecycle::read_sidebar_settings(&paths);
        use ghostex_settings_catalog::agents_in_terminal;
        let interface = |value: Option<&str>| {
            value
                .filter(|value| matches!(*value, "chat" | "terminal"))
                .map(str::to_string)
        };
        let saved = settings.as_ref().and_then(Value::as_object);
        let chat = interface(
            saved
                .and_then(agents_in_terminal::view_overrides)
                .and_then(|overrides| overrides.get(&agent_id))
                .and_then(Value::as_str),
        )
        .or_else(|| interface(saved.and_then(agents_in_terminal::default_view)))
        .is_none_or(|view| view == "chat");
        // Claude, Codex and OpenCode need no hook while Use agent hooks is off (agent_hooks/hook_free.rs).
        if !chat || crate::agent_hooks::hook_free::hook_free(&paths, &agent_id) {
            return Ok(false);
        }
        let mut params = Map::new();
        params.insert("agentIds".into(), json!([agent_id]));
        let result = crate::agent_hooks::install_agent_hooks(&paths, &params)?;
        // A config Ghostex refused to rewrite is a failure, with its reason.
        match result["refusedAgents"][0]["error"].as_str() {
            Some(error) => Err(crate::domain::DomainStateError::corrupt_state(
                error.to_string(),
            )),
            None => Ok(true),
        }
    })
    .await;
    match outcome {
        Ok(Ok(true)) => append_output(
            key,
            "\nInstalled Ghostex's hooks so this agent works in Chat View.\n",
        ),
        Ok(Ok(false)) => {}
        Ok(Err(error)) => append_output(
            key,
            &format!(
                "\nCould not install Ghostex's hooks for Chat View: {}\n",
                error.message
            ),
        ),
        Err(error) => append_output(
            key,
            &format!("\nCould not install Ghostex's hooks for Chat View: {error}\n"),
        ),
    }
}

pub(super) fn set_job_status(key: &(PathBuf, String), status: &str) {
    if let Ok(mut jobs) = JOBS.lock() {
        if let Some(job) = jobs.get_mut(key) {
            job.progress["status"] = json!(status);
        }
    }
}

pub(super) fn append_output(key: &(PathBuf, String), chunk: &str) {
    if let Ok(mut jobs) = JOBS.lock() {
        if let Some(job) = jobs.get_mut(key) {
            let mut output = job.progress["output"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            output.push_str(chunk);
            if output.len() > 64 * 1024 {
                let mut start = output.len() - 64 * 1024;
                while !output.is_char_boundary(start) {
                    start += 1;
                }
                output.drain(..start);
            }
            job.progress["output"] = json!(output);
        }
    }
}

pub(super) async fn read_state(
    definition: &'static Definition,
    home: &Path,
) -> Result<Value, DomainStateError> {
    read_state_with(definition, home, VERSION_TIMEOUT).await
}

/// A version check normally answers in well under a second; the first start of a freshly installed binary on
/// Windows waits for the antivirus scan (Cursor's Node launcher took longer than 5 s in a clean VM).
const VERSION_TIMEOUT: Duration = Duration::from_secs(15);
const VERSION_TIMEOUT_AFTER_INSTALL: Duration = Duration::from_secs(60);

#[crate::one_copy]
async fn read_state_with(
    definition: &'static Definition,
    home: &Path,
    version_timeout: Duration,
) -> Result<Value, DomainStateError> {
    let _permit = PROBES.acquire().await.map_err(error)?;
    let owned_home = home.to_path_buf();
    let (executable, methods, detected_method, path_directory, mise_tool, system, switch) =
        tokio::task::spawn_blocking(move || {
            crate::agent_hooks::probing::refresh_cli_environment(&owned_home);
            let install_dirs = definition.install_dirs(&owned_home);
            let executable = process::resolve_agent(&definition.binary, &install_dirs, &owned_home);
            let mise = mise::installation(definition, executable.as_deref(), &owned_home);
            let executable = mise
                .as_ref()
                .map(|installation| installation.executable.clone())
                .or(executable);
            let mut methods = catalog::methods(
                definition,
                executable.as_deref(),
                &owned_home,
                mise.as_ref(),
            );
            let detected = if mise.as_ref().is_some_and(|installation| {
                installation.tool.is_some()
                    || (installation.runtime.is_some()
                        && methods.iter().any(|method| {
                            method.id == "mise" && method.command.starts_with("mise exec ")
                        }))
            }) {
                Some("mise".to_string())
            } else {
                executable
                    .as_deref()
                    .and_then(|path| catalog::detected_method(path, definition))
            };
            // CDXC:AgentProviders 2026-10-28 WHY:
            // DeepSeek Harness offers only mise, so a copy someone installed with a global npm install was detected as npm with no npm method to update it, and the update was refused. A detected method Ghostex does not offer updates through the CLI's own updater when it has one (`dsh-tui update`).
            let detected = match detected {
                Some(method)
                    if method != "manual"
                        && definition.self_updater().is_some()
                        && !methods.iter().any(|offered| offered.id == method) =>
                {
                    None
                }
                detected => detected,
            };
            // An installation Ghostex cannot place updates through the CLI's own updater.
            let detected = detected.or_else(|| {
                let updater = definition.self_updater().filter(|_| executable.is_some())?;
                if methods
                    .iter()
                    .any(|method| method.id == "native" && method.command == updater)
                {
                    return Some("native".to_string());
                }
                methods.push(catalog::self_method(definition)?);
                Some("self".to_string())
            });
            // An agent CLI the system's package manager installed updates through that manager.
            let system = (detected.as_deref() == Some("manual"))
                .then(|| {
                    executable
                        .as_deref()
                        .and_then(|path| system_package::plan_for(path, &definition.binary))
                })
                .flatten();
            let detected = match &system {
                Some(plan) => {
                    methods.push(system_jobs::method(plan, &definition.agent_id));
                    Some(plan.manager.id().to_string())
                }
                None => detected,
            };
            let mise_tool = mise
                .as_ref()
                .and_then(|installation| installation.tool.clone());
            // Only a folder the agent's own installer uses is offered for PATH, never an arbitrary one.
            let path_directory = executable
                .as_deref()
                .and_then(|path| Path::new(path).parent())
                .filter(|directory| {
                    install_dirs
                        .iter()
                        .any(|known| same_directory(known, directory))
                })
                .filter(|directory| !path_setup::on_path(directory, &owned_home))
                .map(Path::to_path_buf);
            // The switch to the agent's own installer (switch_runs.rs).
            let switch = executable
                .as_deref()
                .map(|path| {
                    super::switch_runs::state_fields(
                        definition,
                        path,
                        system
                            .as_ref()
                            .map(|plan| (plan.manager, plan.package.as_str())),
                        &owned_home,
                    )
                })
                .unwrap_or_default();
            (
                executable,
                methods,
                detected,
                path_directory,
                mise_tool,
                system,
                switch,
            )
        })
        .await
        .map_err(error)?;
    let mut state =
        json!({"agentId":definition.agent_id,"platform":std::env::consts::OS,"methods":methods});
    // Windows only: hides the Developer Mode notice (server/src/platform/symlinks.rs).
    if let Ok(Some(can_create_symlinks)) =
        tokio::task::spawn_blocking(crate::platform::symlinks::windows_can_create_symlinks).await
    {
        state["canCreateSymlinks"] = json!(can_create_symlinks);
    }
    let Some(path) = executable else {
        return Ok(state);
    };
    state["executablePath"] = json!(path);
    if let Some(method) = &detected_method {
        state["detectedMethodId"] = json!(method);
    }
    if let Some(directory) = path_directory {
        state["pathDirectory"] = json!(directory.to_string_lossy());
    }
    if let Some(plan) = &system {
        state["systemPackage"] = plan.json();
    }
    for (key, value) in switch {
        state[key] = value;
    }
    let output = Arc::new(Mutex::new(String::new()));
    let capture = output.clone();
    let args = definition
        .version_args
        .clone()
        .unwrap_or_else(|| vec!["--version".into()]);
    let is_grok = definition.agent_id == "grok";
    let (version, latest_version) = tokio::join!(
        process::run_executable(&path, &args, home, version_timeout, move |chunk| {
            if let Ok(mut output) = capture.lock() {
                if output.len() < 4096 {
                    output.push_str(&chunk);
                }
            }
        }),
        async {
            // The package manager, not the CLI's own release feed, says what is newer here.
            if system.is_some() || is_grok {
                None
            } else {
                latest::latest(definition).await
            }
        },
    );
    match version {
        Ok(()) => {
            let text = output.lock().map_err(error)?.clone();
            let lines = || text.lines().map(str::trim);
            // A CLI may print a warning first, and a folder's name in it can hold digits too.
            if let Some(line) = lines()
                .find(|line| latest::version_in(line).is_some())
                .or_else(|| lines().find(|line| line.chars().any(|ch| ch.is_ascii_digit())))
            {
                state["version"] = json!(line.chars().take(160).collect::<String>());
                // A new agy version is when its model list is read again (Q5210).
                if definition.agent_id == "antigravity" {
                    crate::agent_model_catalog::note_agy_version(line);
                } else {
                    crate::agent_model_reads::note_cli_version(&definition.agent_id, line);
                }
            }
        }
        Err(reason) => state["versionError"] = json!(reason),
    }
    if let Some(plan) = &system {
        state["updateAvailable"] = json!(plan.candidate.is_some());
        if let Some(candidate) = &plan.candidate {
            state["latestVersion"] = json!(candidate);
        }
        return Ok(state);
    }
    let latest_version = if is_grok {
        match state["version"].as_str() {
            Some(installed) => {
                latest::grok_latest(definition, installed, detected_method.as_deref()).await
            }
            None => None,
        }
    } else {
        latest_version
    };
    if let Some(latest_version) = latest_version {
        let current = state["version"].as_str().and_then(latest::version_in);
        state["updateAvailable"] = json!(current
            .as_deref()
            .is_some_and(|current| latest::is_newer(&latest_version, current)));
        state["latestVersion"] = json!(latest_version);
    }
    if let Some(version) = state["version"].as_str().map(str::to_string) {
        match update_check::status(definition, &path, &version, home) {
            Some(update_check::Status::Ready(outcome)) => {
                if let Some(available) = outcome.available {
                    state["updateAvailable"] = json!(available);
                }
                if let Some(summary) = outcome.summary {
                    state["updateSummary"] = json!(summary);
                }
            }
            Some(update_check::Status::Checking) => state["updateChecking"] = json!(true),
            None => {}
        }
    }
    // mise's minimum_release_age only holds back releases with a publish date, the ones `latestVersion` reads.
    if let (true, Some("mise"), Some(tool), Some(latest)) = (
        state["updateAvailable"] == true,
        detected_method.as_deref(),
        &mise_tool,
        state["latestVersion"].as_str().map(str::to_string),
    ) {
        match mise::held_back(tool, &latest, home).await {
            Some(mise::HeldBack {
                message,
                installable: None,
            }) => state["updateHeldBack"] = json!(message),
            Some(mise::HeldBack {
                message,
                installable: Some(version),
            }) => {
                state["updateNote"] = json!(message);
                state["updateInstallable"] = json!(version);
            }
            None => {}
        }
    }
    // An update that runs `npm install -g` (directly, or with mise's Node.js) obeys npm's min-release-age.
    let npm = detected_method.as_deref().and_then(|detected| {
        let command = state["methods"]
            .as_array()?
            .iter()
            .find(|method| method["id"] == detected)?["command"]
            .as_str()?;
        let (npm, _) = command.split_once(" install -g ")?;
        npm.ends_with("npm").then(|| npm.to_string())
    });
    if let (true, None, Some(npm), Some(package), Some(installed), Some(latest)) = (
        state["updateAvailable"] == true,
        state["updateHeldBack"].as_str(),
        npm,
        definition.npm_package.as_deref(),
        state["version"].as_str().and_then(latest::version_in),
        state["latestVersion"].as_str().map(str::to_string),
    ) {
        match npm_age::held_back(&npm, package, &installed, &latest, home).await {
            Some(mise::HeldBack {
                message,
                installable: None,
            }) => state["updateHeldBack"] = json!(message),
            Some(mise::HeldBack {
                message,
                installable: Some(version),
            }) => {
                state["updateNote"] = json!(message);
                state["updateInstallable"] = json!(version);
            }
            None => {}
        }
    }
    Ok(state)
}

fn same_directory(left: &Path, right: &Path) -> bool {
    let key = |path: &Path| {
        let text = path.to_string_lossy();
        let text = text.trim_end_matches(['\\', '/']).to_string();
        if cfg!(windows) {
            text.to_lowercase()
        } else {
            text
        }
    };
    key(left) == key(right)
}

/// CDXC:AgentProviders 2026-10-16 WHY:
/// Every answer here used the 500-mapped `invalidParams` code, so a refused request (a busy job, an unavailable method, a stale page) logged as a server failure and a real one could not be told apart (GitHub #243). A request the user can correct is `badRequest` (400); only Ghostex's own failures stay 500.
pub(super) fn refused(message: impl std::fmt::Display) -> DomainStateError {
    DomainStateError {
        code: "badRequest",
        message: message.to_string(),
    }
}

pub(super) fn error(message: impl std::fmt::Display) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: message.to_string(),
    }
}
