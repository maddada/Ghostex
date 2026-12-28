//! Running updates: one item, a few, or Update all. Each goes through the path its own Settings
//! row uses; tools go first (an npm-installed agent may need the new Node), then the rest a few at
//! a time, and the Ghostex app last, because it restarts the app (Q1364).
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt as _;
use serde_json::{json, Map, Value};

use super::items::{self, definition, Usage};
use super::store::{self, Outcome};
use crate::agent_cli::system_jobs::SystemOutcome;
use crate::agent_cli::system_package::PromptGrant;
use crate::server::AppState;

/// How many updates run at once after the tools.
const PARALLEL: usize = 3;
/// How long one helper or tool update may run before it counts as failed.
const JOB_WAIT: Duration = Duration::from_secs(20 * 60);
/// How long an update that stops sessions waits for them to go idle.
const IDLE_WAIT: Duration = Duration::from_secs(30 * 60);

fn failed(message: impl Into<String>) -> Outcome {
    Outcome {
        state: "failed",
        message: message.into(),
    }
}

/// Starts the updates of `ids` in the background and returns the ones it started (an id already
/// updating is left to its run). `grant`: the request may open the password prompt here, for the
/// agent CLIs the system's package manager installed (system_packages.rs).
pub(super) fn start(
    state: &AppState,
    ids: Vec<String>,
    source: &'static str,
    grant: Option<PromptGrant>,
) -> Vec<String> {
    let mut started: Vec<String> = Vec::new();
    for id in ids {
        if !started.contains(&id) && store::begin(&id, "Waiting…") {
            started.push(id);
        }
    }
    if started.is_empty() {
        return started;
    }
    let (app, rest): (Vec<String>, Vec<String>) =
        started.iter().cloned().partition(|id| id == "app");
    let (tools, others): (Vec<String>, Vec<String>) =
        rest.into_iter().partition(|id| id.starts_with("tool:"));
    let state = state.clone();
    tokio::spawn(async move {
        for id in tools {
            run(&state, &id, source).await;
        }
        // One password prompt for every system package (each package manager's together).
        let others = match grant {
            Some(grant) => {
                let system = items::system_package_agents(&others);
                if !system.is_empty() {
                    update_system_agents(&state, system.clone(), grant).await;
                }
                others
                    .into_iter()
                    .filter(|id| !system.contains(id))
                    .collect()
            }
            None => others,
        };
        futures_util::stream::iter(others)
            .for_each_concurrent(PARALLEL, |id| {
                let state = state.clone();
                async move { run(&state, &id, source).await }
            })
            .await;
        for id in app {
            run(&state, &id, source).await;
        }
    });
    started
}

#[crate::one_copy]
async fn run(state: &AppState, id: &str, source: &'static str) {
    store::set_phase(id, "Updating…");
    let result = if let Some(agent) = id.strip_prefix("agent:") {
        update_agent(state, id, agent).await
    } else if let Some(provider) = id.strip_prefix("helper:") {
        update_helper(state, provider).await
    } else if let Some(tool) = id.strip_prefix("tool:") {
        update_tool(state, tool).await
    } else if let Some(extension) = id.strip_prefix("extension:") {
        update_extension(state, extension).await
    } else if let Some(component) = id.strip_prefix(items::COMPONENT_ITEM_PREFIX) {
        update_component(component).await
    } else if id == items::EASY_CONNECT_ITEM {
        update_easy_connect(state).await
    } else if id == "app" {
        crate::app_update::request_app_update_install(state, source)
            .await
            .map(|_| ())
            .map_err(failed)
    } else {
        Err(failed("Ghostex doesn't know how to update this."))
    };
    let updated = result.is_ok();
    note_in_bell(state, id, result.as_ref().err()).await;
    store::finish(id, result.err());
    items::changed(id, updated);
}

/// A failed update of an agent CLI or of Ghostex in the bell (standing_still.rs). An agent that isn't
/// installed was an Install, which says so where it was clicked.
async fn note_in_bell(state: &AppState, id: &str, outcome: Option<&Outcome>) {
    use crate::notification_feed::standing_still::{update_failed, update_settled};
    let agent = id.strip_prefix("agent:");
    if agent.is_none() && id != "app" {
        return;
    }
    let Some(outcome) = outcome.filter(|outcome| outcome.state == "failed") else {
        // Ghostex's own update has only started here; app_update/record.rs says how it ended.
        if id != "app" {
            update_settled(state, id);
        }
        return;
    };
    let name = match agent {
        None => "Ghostex".to_string(),
        Some(agent) => {
            let home = state.paths.agent_config_home_dir().to_path_buf();
            let current = crate::agent_cli::endpoint::read_agent(&home, agent)
                .await
                .unwrap_or_default();
            if !current["executablePath"].is_string() {
                return;
            }
            current["name"].as_str().unwrap_or(agent).to_string()
        }
    };
    update_failed(
        state,
        id,
        &name,
        &outcome.message,
        agent.map(items::agent_icon),
    );
}

async fn usage(state: &AppState) -> Usage {
    let state = state.clone();
    tokio::task::spawn_blocking(move || Usage::read(&state))
        .await
        .unwrap_or_default()
}

/// The agent CLI's own update job (the Agents page's Update), then every running session of it
/// restarts into the same chat once idle (Q1363).
async fn update_agent(state: &AppState, id: &str, agent: &str) -> Result<(), Outcome> {
    let definition = definition(agent).ok_or_else(|| failed("Unknown agent CLI."))?;
    let home = state.paths.agent_config_home_dir().to_path_buf();
    let current = crate::agent_cli::endpoint::read_agent(&home, agent)
        .await
        .map_err(|error| failed(error.message))?;
    // Not installed here (Install in Updates' Not installed part): Settings > Agents' install.
    if !current["executablePath"].is_string() {
        return crate::agent_cli::endpoint::install_default_and_wait(&state.paths, agent)
            .await
            .map(|_| ())
            .map_err(failed);
    }
    let name = current["name"]
        .as_str()
        .unwrap_or(&definition.binary)
        .to_string();
    let method = current["detectedMethodId"]
        .as_str()
        .map(str::to_string)
        .or_else(|| definition.self_updater().map(|_| "self".to_string()))
        .ok_or_else(|| {
            failed(format!(
                "Ghostex can't tell how {name} was installed. Choose its install method in Settings > Agents and update it there."
            ))
        })?;
    if definition.update_stops_sessions {
        store::set_phase(id, &format!("Waiting for {name} to finish…"));
        let started = Instant::now();
        while usage(state).await.working(agent) {
            if started.elapsed() > IDLE_WAIT {
                return Err(failed(format!(
                    "{name} stayed busy for 30 minutes, so its update did not run. Try again when it's idle."
                )));
            }
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
        store::set_phase(id, "Updating…");
    }
    crate::agent_cli::endpoint::update_and_wait(&state.paths, agent, &method)
        .await
        .map_err(failed)?;
    restart_sessions(state, agent, &name).await;
    Ok(())
}

/// Every session of `agent` whose agent is running now restarts into the same chat once idle
/// (Q1363), a few at a time (`restart_when_idle`'s slots); see `Usage::live_sessions`.
async fn restart_sessions(state: &AppState, agent: &str, name: &str) {
    let reader = state.clone();
    let agent = agent.to_string();
    let live =
        tokio::task::spawn_blocking(move || Usage::read(&reader).live_sessions(&reader, &agent))
            .await
            .unwrap_or_default();
    for session in live {
        let state = state.clone();
        let name = name.to_string();
        tokio::spawn(async move {
            if let Err(reason) = crate::session_chat_agent_restart::restart_when_idle(
                &state,
                &session.project_id,
                &session.session_id,
                &name,
                "updatesRestart",
            )
            .await
            {
                eprintln!(
                    "gxserver: {name} was updated but a session stays on the old version: {reason}"
                );
            }
        });
    }
}

/// The agent CLIs `ids` names that the system's package manager installed, updated with one
/// password prompt (agent_cli/system_jobs.rs). Its updater never stops sessions, so it doesn't
/// wait for them to go idle; they restart on the new version once idle, as after any update.
async fn update_system_agents(state: &AppState, ids: Vec<String>, grant: PromptGrant) {
    for id in &ids {
        store::set_phase(id, "Updating…");
    }
    let agents: Vec<String> = ids
        .iter()
        .filter_map(|id| id.strip_prefix("agent:").map(str::to_string))
        .collect();
    let phase_ids = ids.clone();
    let phase = Arc::new(move |phase: &'static str| {
        for id in &phase_ids {
            store::set_phase(id, phase);
        }
    });
    let outcomes =
        crate::agent_cli::system_jobs::update_system_packages(&state.paths, &agents, grant, phase)
            .await;
    // Every row is re-read before its run ends, and all end before any session restart is awaited,
    // so no list in between serves a row from before the update with nothing running.
    let mut updated_agents = Vec::new();
    for (agent, outcome) in outcomes {
        let id = format!("agent:{agent}");
        let updated = matches!(outcome, SystemOutcome::Updated);
        items::changed(&id, updated);
        match outcome {
            SystemOutcome::Updated | SystemOutcome::UpToDate | SystemOutcome::Cancelled => {
                store::finish(&id, None)
            }
            SystemOutcome::Failed(message) => store::finish(&id, Some(failed(message))),
        }
        if updated {
            updated_agents.push(agent);
        }
    }
    for agent in updated_agents {
        let name = crate::sidebar_hud::default_agent_name(&agent)
            .map(str::to_string)
            .or_else(|| definition(&agent).map(|definition| definition.binary.clone()))
            .unwrap_or_else(|| agent.clone());
        restart_sessions(state, &agent, &name).await;
    }
}

fn helper_params(operation: &str) -> Map<String, Value> {
    let mut params = Map::new();
    params.insert("operation".into(), json!(operation));
    params
}

/// Settings > Accounts' Update of Claude Swap or Codex Swap (its Install when it isn't installed
/// yet), followed until its job ends.
async fn update_helper(state: &AppState, provider: &str) -> Result<(), Outcome> {
    let status_state = state.clone();
    let status = tokio::task::spawn_blocking(move || {
        crate::accounts::endpoint::dispatch(&status_state, &helper_params("helperStatus"))
    })
    .await
    .map_err(|error| failed(error.to_string()))?
    .map_err(|error| failed(error.message))?;
    let installed = status["helperTools"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|tool| tool["provider"] == provider)
        .is_none_or(|tool| tool["installed"] == true);
    let mut params = helper_params("helperAction");
    params.insert("provider".into(), json!(provider));
    params.insert(
        "action".into(),
        json!(if installed { "update" } else { "install" }),
    );
    let run_state = state.clone();
    tokio::task::spawn_blocking(move || crate::accounts::endpoint::dispatch(&run_state, &params))
        .await
        .map_err(|error| failed(error.to_string()))?
        .map_err(|error| failed(error.message))?;
    let started = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let read_state = state.clone();
        let answer = tokio::task::spawn_blocking(move || {
            crate::accounts::endpoint::dispatch(&read_state, &helper_params("helperStatus"))
        })
        .await
        .map_err(|error| failed(error.to_string()))?
        .map_err(|error| failed(error.message))?;
        let job = answer["helperTools"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|tool| tool["provider"] == provider)
            .map(|tool| tool["job"].clone())
            .unwrap_or(Value::Null);
        match job["status"].as_str() {
            Some("complete") => return Ok(()),
            Some("failed") => {
                return Err(failed(
                    job["error"].as_str().unwrap_or("The update failed."),
                ))
            }
            _ if started.elapsed() > JOB_WAIT => {
                return Err(failed("The update did not finish within 20 minutes."))
            }
            _ => {}
        }
    }
}

/// Settings > Integrations' Update of a tool (cua-driver, SpaceO, Node, uv...), followed until its
/// job ends. SpaceO's own update restarts its daemon with the operator restart that waits for agents.
async fn update_tool(state: &AppState, tool: &str) -> Result<(), Outcome> {
    // A tool from the Not installed part (missing.rs) is installed, only on its own Install click.
    let mut read = Map::new();
    read.insert("action".into(), json!("read"));
    read.insert("tool".into(), json!(tool));
    let current = crate::managed_tools::endpoint::dispatch(&state.paths, &read)
        .await
        .map_err(|error| failed(error.message))?;
    let offers = |operation: &str| {
        current["actions"]
            .as_array()
            .is_some_and(|actions| actions.iter().any(|action| action == operation))
    };
    let operation = if !offers("update") && offers("install") {
        "install"
    } else {
        "update"
    };
    let mut params = Map::new();
    params.insert("action".into(), json!("start"));
    params.insert("tool".into(), json!(tool));
    params.insert("operation".into(), json!(operation));
    crate::managed_tools::endpoint::dispatch(&state.paths, &params)
        .await
        .map_err(|error| failed(error.message))?;
    let started = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let Some(job) = crate::managed_tools::jobs::get(tool) else {
            return Err(failed("The update job disappeared."));
        };
        if !job.active() {
            return match job.status {
                "succeeded" => Ok(()),
                _ => Err(failed(
                    job.error
                        .unwrap_or_else(|| "The update failed.".to_string()),
                )),
            };
        }
        if started.elapsed() > JOB_WAIT {
            return Err(failed("The update did not finish within 20 minutes."));
        }
    }
}

/// The extension's catalog install, as Settings > Extensions' Update runs it without a new
/// approval: an update that asks for more (a background process, a remote website) is refused by
/// the registry and left for the user to approve there.
/// How long a component download and install may take.
const COMPONENT_WAIT: Duration = Duration::from_secs(15 * 60);

/// Installs the newer component this release sealed (Collab), the way its own Settings
/// card does, and waits for it.
async fn update_component(component: &str) -> Result<(), Outcome> {
    let started = Instant::now();
    match component {
        "collab" => {
            use crate::collab_shim::install;
            let Some(app_state) = crate::collab_shim::sidecar::app_state() else {
                return Err(failed("Collab isn't ready yet. Try again in a moment."));
            };
            install::start_update(app_state).map_err(failed)?;
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let item = install::item();
                match item["phase"].as_str() {
                    Some("downloading" | "installing") => {
                        if let Some(done) = item["doneBytes"].as_f64() {
                            let total = item["totalBytes"].as_f64().unwrap_or(0.0);
                            if total > 0.0 {
                                store::set_phase(
                                    &format!("{}collab", items::COMPONENT_ITEM_PREFIX),
                                    &format!(
                                        "Downloading\u{2026} {}%",
                                        ((done / total) * 100.0).floor()
                                    ),
                                );
                            }
                        }
                    }
                    Some("failed") => {
                        return Err(failed(
                            item["error"]
                                .as_str()
                                .unwrap_or("The Collab update failed."),
                        ))
                    }
                    _ if install::update_available().is_none() => return Ok(()),
                    _ => {}
                }
                if started.elapsed() > COMPONENT_WAIT {
                    return Err(failed("The Collab update took too long."));
                }
            }
        }
        "storage" => {
            use crate::storage_extension::install;
            install::start_update().map_err(failed)?;
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let item = install::item();
                match item["phase"].as_str() {
                    Some("failed") => {
                        return Err(failed(
                            item["error"]
                                .as_str()
                                .unwrap_or("The Storage update failed."),
                        ))
                    }
                    Some("downloading" | "installing") => {}
                    _ if install::update_available().is_none() => return Ok(()),
                    _ => {}
                }
                if started.elapsed() > COMPONENT_WAIT {
                    return Err(failed("The Storage update took too long."));
                }
            }
        }
        _ => Err(failed("Ghostex doesn't know how to update this.")),
    }
}

/// Settings > Devices's Install of the Easy Connect helper when it is missing, else its Update
/// (server/src/tailcat/install.rs), followed until it ends.
async fn update_easy_connect(state: &AppState) -> Result<(), Outcome> {
    use crate::tailcat::install;
    let paths = state.paths.clone();
    let runtime = state.tailcat_runtime.clone();
    let missing = {
        let paths = paths.clone();
        tokio::task::spawn_blocking(move || {
            crate::tailcat::resolve_host_tailcat_binary(&paths).is_none()
        })
        .await
        .unwrap_or(true)
    };
    // An install or update that already runs (started in Settings > Devices) is followed below.
    if missing {
        install::start_installation(paths, runtime);
    } else {
        let _ = install::start_update(paths, runtime);
    }
    let started = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let status = install::installation_status();
        if !status.running {
            return match status.error {
                Some(error) => Err(failed(error)),
                None => Ok(()),
            };
        }
        if let Some(progress) = status.progress.as_deref() {
            store::set_phase(items::EASY_CONNECT_ITEM, progress);
        }
        if started.elapsed() > JOB_WAIT {
            return Err(failed(
                "The Easy Connect helper's update did not finish within 20 minutes.",
            ));
        }
    }
}

async fn update_extension(state: &AppState, extension: &str) -> Result<(), Outcome> {
    let registry = state.extension_registry.clone();
    let id = extension.to_string();
    let result = tokio::task::spawn_blocking(move || registry.install_from_catalog(&id, None))
        .await
        .map_err(|error| failed(error.to_string()))?;
    match result {
        Ok(_) => Ok(()),
        Err(error) if error.message.contains("approve") => Err(Outcome {
            state: "needsYou",
            message: error.message,
        }),
        Err(error) => Err(failed(error.message)),
    }
}
