//! Update of an agent CLI the system's package manager installed (system_package/): its method on
//! the Agents page, its job, and what a request that may not open the password prompt sees.
//!
//! CDXC:Updates 2026-12-03 DECISION: User, Q2 on the Live page ("all three"): pacman, apt and dnf
//! in the first build, apt and dnf shipped without a run on a real Debian, Ubuntu or Fedora
//! computer and kept as careful as pacman (the package name from the manager's own database, a
//! strict name pattern, no shell, signature checks on, offered only when nothing else must change;
//! otherwise the command and Run in terminal). User, on the phone (Q5751, "Nothing more"): no
//! phone code; the phone shows the reason line and Run in terminal this method carries.
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use super::catalog::{Definition, Method, CATALOG};
use super::endpoint::{
    append_output, error, finish, is_active, read_state, refused, set_job_status, Job, JOBS,
    QUEUE_WAIT,
};
use super::system_package::{self, Manager, Plan, PromptGrant, RootOutcome};
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;

/// A failed update's line when no password prompt can open here (no polkit agent: an SSH-only
/// computer). Update would fail the same way, so the row offers the command instead.
const NO_PROMPT: &str = "No password prompt opened on this computer, so nothing was installed. Update again to type the password in a terminal instead.";

/// How one agent's system-package update ended.
pub(crate) enum SystemOutcome {
    Updated,
    /// Nothing newer to install by the time it ran.
    UpToDate,
    /// The prompt was cancelled or nobody answered it: nothing ran and nothing failed.
    Cancelled,
    Failed(String),
}

/// The Agents page's method for `plan`: Update for a request that may open the prompt here
/// (`present_for_request`), else why not and what asks for the password: the popup
/// (password_prompt.rs), or Run in terminal on an older phone or desktop, which read this as it is.
pub(super) fn method(plan: &Plan, agent_id: &str) -> Method {
    let id = plan.manager.id();
    let mut method = Method::new(
        id,
        id,
        plan.command.clone(),
        plan.plan_line().unwrap_or_default(),
    );
    if let Some(refusal) = &plan.refusal {
        method.unavailable_reason = Some(refusal.clone());
    } else if plan.candidate.is_some() {
        method.unavailable_reason = Some(format!(
            "Needs the password on {}, asked for before it updates.",
            crate::connected_computers::this_computer_name()
        ));
        method.run_in_terminal = Some(format!(
            "{}{agent_id}",
            crate::shown_commands::AGENT_SYSTEM_UPDATE
        ));
    }
    method
}

pub(super) fn name(definition: &Definition) -> String {
    crate::sidebar_hud::default_agent_name(&definition.agent_id)
        .unwrap_or(&definition.binary)
        .to_string()
}

pub(super) async fn plan_now(definition: &Definition, state: &Value) -> Result<Plan, String> {
    let executable = state["executablePath"]
        .as_str()
        .ok_or("This CLI isn't installed anymore. Refresh its status.")?
        .to_string();
    let binary = definition.binary.clone();
    tokio::task::spawn_blocking(move || system_package::plan_for(&executable, &binary))
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| {
            "Ghostex can no longer tell which package installed this CLI. Refresh its status."
                .to_string()
        })
}

/// Settings > Agents' Update (`agentCliMaintenance` start) of such a CLI: refused without the
/// grant, with the command to run on this computer instead.
pub(super) async fn start(
    definition: &'static Definition,
    paths: &GxserverPaths,
    mut state: Value,
    grant: Option<PromptGrant>,
) -> Result<Value, DomainStateError> {
    let plan = plan_now(definition, &state).await.map_err(refused)?;
    if let Some(refusal) = &plan.refusal {
        return Err(refused(refusal));
    }
    if plan.candidate.is_none() {
        return Err(refused(format!("{} is up to date.", name(definition))));
    }
    let Some(grant) = grant else {
        return Err(refused(format!(
            "Updating {} needs the password on {}. Update it in Ghostex on that computer, or run {} there.",
            name(definition),
            crate::connected_computers::this_computer_name(),
            plan.command
        )));
    };
    let key = (
        paths.agent_config_home_dir().to_path_buf(),
        definition.agent_id.clone(),
    );
    state["job"] = begin_job(&key, &state, &plan).map_err(error)?;
    let paths = paths.clone();
    tokio::spawn(async move {
        run(&paths, vec![(definition, plan)], grant, Arc::new(|_| {})).await;
    });
    Ok(state)
}

/// Updates `agent_ids` (Settings > Updates, Update all) with one password prompt per package
/// manager, and waits for the end. `phase` gets "Asking for password…" while the prompt waits and
/// "Updating…" once it was answered.
pub(crate) async fn update_system_packages(
    paths: &GxserverPaths,
    agent_ids: &[String],
    grant: PromptGrant,
    phase: Arc<dyn Fn(&'static str) + Send + Sync>,
) -> Vec<(String, SystemOutcome)> {
    let home = paths.agent_config_home_dir().to_path_buf();
    let mut outcomes = Vec::new();
    let mut entries = Vec::new();
    for agent_id in agent_ids {
        let failed = |message: String| (agent_id.clone(), SystemOutcome::Failed(message));
        let Some(definition) = CATALOG.iter().find(|entry| entry.agent_id == *agent_id) else {
            outcomes.push(failed("Unknown agent CLI.".to_string()));
            continue;
        };
        let key = (home.clone(), agent_id.clone());
        if JOBS
            .lock()
            .ok()
            .is_some_and(|jobs| jobs.get(&key).is_some_and(|job| is_active(&job.progress)))
        {
            outcomes.push(failed(
                "This CLI is already being installed or updated.".to_string(),
            ));
            continue;
        }
        let state = match read_state(definition, &home).await {
            Ok(state) => state,
            Err(error) => {
                outcomes.push(failed(error.message));
                continue;
            }
        };
        let plan = match plan_now(definition, &state).await {
            Ok(plan) => plan,
            Err(message) => {
                outcomes.push(failed(message));
                continue;
            }
        };
        if let Some(refusal) = plan.refusal.clone() {
            outcomes.push(failed(refusal));
        } else if plan.candidate.is_none() {
            outcomes.push((agent_id.clone(), SystemOutcome::UpToDate));
        } else {
            match begin_job(&key, &state, &plan) {
                Ok(_) => entries.push((definition, plan)),
                Err(message) => outcomes.push(failed(message)),
            }
        }
    }
    outcomes.extend(run(paths, entries, grant, phase).await);
    outcomes
}

/// Queues the job the Agents page and the Updates row follow.
pub(super) fn begin_job(
    key: &(PathBuf, String),
    state: &Value,
    plan: &Plan,
) -> Result<Value, String> {
    let progress = json!({
        "id": uuid::Uuid::new_v4().to_string(),
        "operation": "update",
        "command": plan.command,
        "status": "queued",
        "output": "",
    });
    let mut jobs = JOBS.lock().map_err(|error| error.to_string())?;
    if jobs.get(key).is_some_and(|job| is_active(&job.progress)) {
        return Err("This CLI is already being installed or updated.".to_string());
    }
    jobs.insert(
        key.clone(),
        Job {
            state: state.clone(),
            progress: progress.clone(),
        },
    );
    Ok(progress)
}

/// Runs the queued jobs of `entries`, one password prompt for each package manager's packages.
#[crate::one_copy]
async fn run(
    paths: &GxserverPaths,
    entries: Vec<(&'static Definition, Plan)>,
    grant: PromptGrant,
    phase: Arc<dyn Fn(&'static str) + Send + Sync>,
) -> Vec<(String, SystemOutcome)> {
    let home = paths.agent_config_home_dir().to_path_buf();
    let key = |definition: &Definition| (home.clone(), definition.agent_id.clone());
    if entries.is_empty() {
        return Vec::new();
    }
    let mut outcomes = Vec::new();
    let turn = tokio::time::timeout(QUEUE_WAIT, crate::managed_tools::INSTALL_LOCK.lock()).await;
    let Ok(_turn) = turn else {
        let message = "Another install or update kept Ghostex busy for 15 minutes, so this one did not start. Try again once it finishes.";
        for (definition, _) in &entries {
            end_job(
                &key(definition),
                &SystemOutcome::Failed(message.to_string()),
                false,
            );
            outcomes.push((
                definition.agent_id.clone(),
                SystemOutcome::Failed(message.to_string()),
            ));
        }
        return outcomes;
    };
    // Each update is read again now, just before its prompt: the turn may have come long after
    // the click, and the root step installs only what this fresh read names.
    let mut fresh = Vec::new();
    for (definition, plan) in entries {
        let earlier = plan.clone();
        let again = tokio::task::spawn_blocking(move || system_package::plan_again(&earlier))
            .await
            .map_err(|error| error.to_string());
        let outcome = match again {
            Ok(again) if again.ready() => {
                fresh.push((definition, again));
                continue;
            }
            Ok(again) if again.refusal.is_none() && again.candidate.is_none() => {
                SystemOutcome::UpToDate
            }
            Ok(again) => SystemOutcome::Failed(again.refusal.unwrap_or_else(|| {
                format!("Ghostex couldn't read {}'s update again.", again.package)
            })),
            Err(message) => SystemOutcome::Failed(message),
        };
        let key = key(definition);
        end_job(&key, &outcome, false);
        crate::updates::items::agent_job_ended(&definition.agent_id);
        outcomes.push((definition.agent_id.clone(), outcome));
    }
    let entries = fresh;
    let mut managers: Vec<Manager> = Vec::new();
    for (_, plan) in &entries {
        if !managers.contains(&plan.manager) {
            managers.push(plan.manager);
        }
    }
    for manager in managers {
        let group: Vec<&(&'static Definition, Plan)> = entries
            .iter()
            .filter(|(_, plan)| plan.manager == manager)
            .collect();
        let keys: Vec<(PathBuf, String)> = group
            .iter()
            .map(|(definition, _)| key(definition))
            .collect();
        for key in &keys {
            set_job_status(key, "running");
        }
        let plans: Vec<Plan> = group.iter().map(|(_, plan)| plan.clone()).collect();
        let names: Vec<(String, String)> = group
            .iter()
            .map(|(definition, plan)| {
                let shown = name(definition);
                let shown = if shown.eq_ignore_ascii_case(&plan.package) {
                    shown
                } else {
                    format!("{shown} ({})", plan.package)
                };
                (shown, plan.candidate.clone().unwrap_or_default())
            })
            .collect();
        let log_keys = keys.clone();
        let log: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |chunk: &str| {
            for key in &log_keys {
                append_output(key, chunk);
            }
        });
        phase("Asking for password…");
        let answered = phase.clone();
        let root = tokio::task::spawn_blocking(move || {
            system_package::run_root(&plans, &names, grant, log, || answered("Updating…"))
        })
        .await
        .unwrap_or_else(|error| RootOutcome::Failed(error.to_string()));
        for (definition, plan) in group {
            let key = key(definition);
            let (outcome, no_prompt) = match &root {
                RootOutcome::Installed => (verify(definition, &home, &key, plan).await, false),
                RootOutcome::Cancelled => (SystemOutcome::Cancelled, false),
                RootOutcome::NoPrompt => (SystemOutcome::Failed(NO_PROMPT.to_string()), true),
                // apt configures each package on its own: one that failed leaves the others
                // installed, and those are updated.
                RootOutcome::Failed(message) => match verify(definition, &home, &key, plan).await {
                    SystemOutcome::Updated => (SystemOutcome::Updated, false),
                    _ => (SystemOutcome::Failed(message.clone()), false),
                },
            };
            end_job(&key, &outcome, no_prompt);
            crate::updates::items::agent_job_ended(&definition.agent_id);
            outcomes.push((definition.agent_id.clone(), outcome));
        }
    }
    outcomes
}

/// Reads the CLI again after the package manager ran: the package must be the version it was
/// asked for.
pub(super) async fn verify(
    definition: &'static Definition,
    home: &std::path::Path,
    key: &(PathBuf, String),
    plan: &Plan,
) -> SystemOutcome {
    match finish(definition, home, key).await {
        Ok(verified) => {
            let installed = verified["systemPackage"]["installed"].as_str();
            if installed == plan.candidate.as_deref() {
                SystemOutcome::Updated
            } else {
                SystemOutcome::Failed(format!(
                    "{} finished, but {} is still {}.",
                    plan.manager.id(),
                    plan.package,
                    installed.unwrap_or("not the new version")
                ))
            }
        }
        Err(message) => SystemOutcome::Failed(message),
    }
}

/// Ends a job: a cancelled one goes as if it never ran.
pub(super) fn end_job(key: &(PathBuf, String), outcome: &SystemOutcome, no_prompt: bool) {
    let Ok(mut jobs) = JOBS.lock() else {
        return;
    };
    match outcome {
        SystemOutcome::Cancelled => {
            jobs.remove(key);
        }
        SystemOutcome::Updated | SystemOutcome::UpToDate => {
            if let Some(job) = jobs.get_mut(key) {
                job.progress["status"] = json!("succeeded");
            }
        }
        SystemOutcome::Failed(message) => {
            if let Some(job) = jobs.get_mut(key) {
                job.progress["status"] = json!("failed");
                job.progress["error"] = json!(message);
                // The line already says why; the raw output stays in the job for the Agents page.
                job.progress["plainError"] = json!(true);
                if no_prompt {
                    job.progress["noPasswordPromptAt"] = json!(now_seconds());
                }
            }
        }
    }
}

/// Whether `answer` (one agent's state, or `{agents}`) has a system-package update Update could
/// run, which only a request that may open the prompt sees as one.
pub(crate) fn wants_grant(answer: &Value) -> bool {
    states(answer).any(ready)
}

/// Clears the "needs the password" reason of such an update's method for a request that may open
/// the prompt here (the Ghostex app on this computer, someone at it).
pub(crate) fn present_for_request(answer: &mut Value, grant: Option<PromptGrant>) {
    if grant.is_none() {
        return;
    }
    let states: Vec<&mut Value> = match answer.get_mut("agents").and_then(Value::as_array_mut) {
        Some(agents) => agents.iter_mut().collect(),
        None => vec![answer],
    };
    for state in states {
        if !ready(state) {
            continue;
        }
        let manager = state["systemPackage"]["manager"].clone();
        for method in state["methods"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .filter(|method| method["id"] == manager)
        {
            if let Some(method) = method.as_object_mut() {
                method.remove("unavailableReason");
                method.remove("runInTerminal");
            }
        }
    }
}

fn states(answer: &Value) -> impl Iterator<Item = &Value> {
    let agents = answer["agents"].as_array();
    agents
        .into_iter()
        .flatten()
        .chain(agents.is_none().then_some(answer))
}

/// An update with nothing against it, on a computer where the prompt didn't just fail to open.
fn ready(state: &Value) -> bool {
    let package = &state["systemPackage"];
    package.is_object()
        && package["refusal"].is_null()
        && package["candidate"].is_string()
        && !no_prompt_lately(&state["job"])
}

/// How long Update stays off after no password prompt could open (no authentication agent
/// running): long enough to use Run in terminal, short enough that a restarted agent brings it back.
const NO_PROMPT_FOR: u64 = 10 * 60;

/// Whether `job` (an agent's) ended because no password prompt could open, in the last
/// [`NO_PROMPT_FOR`] seconds.
pub(crate) fn no_prompt_lately(job: &Value) -> bool {
    job["noPasswordPromptAt"]
        .as_u64()
        .is_some_and(|at| now_seconds().saturating_sub(at) < NO_PROMPT_FOR)
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}
