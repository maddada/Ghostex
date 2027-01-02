//! Updates of agent CLIs the system's package manager installed that need the password: the steps
//! the password popup runs in gxserver (password_prompt.rs) and a terminal on this computer runs
//! where the user types the password into sudo. The terminal serves older clients, `ghostex
//! shown-command open`, and a computer whose sudo can't take the popup's password. gxserver
//! opens the terminal and types `ghostex agent-cli password-update --run <id>` there
//! (shown_commands/terminal.rs); that command asks this module for the steps, runs `sudo -v` and
//! then the package manager with sudo in its own terminal, and reports each step, so the rows show
//! "Waiting for password", "Updating…" and the result. A `ghostex agent-cli update` of such a CLI
//! typed in any terminal runs the same steps without a Ghostex terminal to close.
//!
//! CDXC:Updates 2026-12-12 DECISION: User, on the Live pages "Updating agents that need a password"
//! (A, "terminal on that computer, already asking for the password") and "Password updates: the
//! final flow" ("Build it as shown"), superseded on 2026-12-22 by the password popup
//! (password_prompt.rs) wherever the popup can be shown: an update that needs the password opens a terminal on the
//! computer that has the agent (another computer's through Ghostex, the phone's too) with the update
//! already running, so sudo is waiting for the password; the user types it into sudo, and Ghostex never
//! reads, types or keeps what is typed in that terminal. Update all opens one terminal per computer for all
//! of its password updates. On success Ghostex checks the versions and closes the terminal after 3
//! seconds; on failure it stays open with the reason and Enter tries again; closing it before the
//! end puts the rows back to Update, with no error. At the computer itself the system prompt
//! (system_package/origin.rs) stays. For these updates this supersedes CDXC:Updates 2026-11-25
//! (shown_commands/terminal.rs), where Run in terminal types the command and leaves Enter to the user.
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::catalog::{Definition, CATALOG};
use super::endpoint::{is_active, read_state, Job, JOBS};
use super::password_prompt::shown_versions;
use super::system_jobs::{end_job, name, plan_now, verify, SystemOutcome};
use super::system_package::{self, Manager, Plan};
use crate::paths::GxserverPaths;

/// How long the terminal stays after a successful update, so its last lines can be read.
pub(crate) const CLOSE_AFTER: Duration = Duration::from_secs(3);
/// How long a run waits for the command typed in its terminal to start before it counts as closed.
const START_WAIT: Duration = Duration::from_secs(90);
/// A run nobody finished is forgotten after this long.
const FORGET_AFTER: Duration = Duration::from_secs(6 * 60 * 60);

const WRONG_PASSWORD: &str = "The password wasn't accepted, so nothing was installed.";

struct Run {
    agent_ids: Vec<String>,
    /// The Ghostex terminal it runs in (`projectId`, `sessionId`), closed after a success.
    terminal: Option<(String, String)>,
    /// The `ghostex` command running it, once it started.
    pid: Option<u32>,
    created: Instant,
    /// What the last start planned, by agent, for the end's check.
    plans: Vec<(String, Plan)>,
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

/// "Claude and Codex", "Claude, Codex and Gemini".
pub(super) fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The terminal's title for `agent_ids`: "Update Claude and Codex (password needed)", so the
/// terminal that waits for sudo is easy to tell apart in the sidebar.
pub(crate) fn title(agent_ids: &[String]) -> String {
    let names: Vec<String> = agent_ids
        .iter()
        .map(|id| definition(id).map_or_else(|_| id.clone(), name))
        .collect();
    format!("Update {} (password needed)", joined(&names))
}

/// The terminal of an unfinished run that updates every one of `agent_ids`, so a second click
/// (Retry, or the row while it waits) brings it back instead of opening another.
pub(crate) fn live_terminal(agent_ids: &[String]) -> Option<(String, String)> {
    runs()
        .values()
        .filter(|run| agent_ids.iter().all(|id| run.agent_ids.contains(id)))
        .find_map(|run| run.terminal.clone())
}

/// Marks `agent_id` as waiting for the password in run `run_id`: its row says so at once.
fn mark_waiting(home: &std::path::Path, run_id: &str, agent_id: &str, state: &Value, plan: &Plan) {
    let key = (home.to_path_buf(), agent_id.to_string());
    let Ok(mut jobs) = JOBS.lock() else {
        return;
    };
    let progress = json!({
        "id": uuid::Uuid::new_v4().to_string(),
        "operation": "update",
        "command": plan.command,
        "status": "queued",
        "output": "",
        "waitingForPassword": true,
        "passwordRun": run_id,
    });
    jobs.insert(
        key,
        Job {
            state: state.clone(),
            progress,
        },
    );
}

/// Whether `agent_id` has an install or update running that isn't run `run_id`'s.
fn busy_elsewhere(home: &std::path::Path, run_id: &str, agent_id: &str) -> bool {
    JOBS.lock().ok().is_some_and(|jobs| {
        jobs.get(&(home.to_path_buf(), agent_id.to_string()))
            .is_some_and(|job| {
                is_active(&job.progress) && job.progress["passwordRun"].as_str() != Some(run_id)
            })
    })
}

/// A new run for `agent_ids` (shown_commands/terminal.rs, before its terminal opens): every one
/// must have an update its package manager can install; their rows wait for the password.
pub(crate) async fn register(
    paths: &GxserverPaths,
    agent_ids: &[String],
) -> Result<String, String> {
    let run_id = uuid::Uuid::new_v4().simple().to_string();
    register_as(paths, &run_id, agent_ids).await?;
    Ok(run_id)
}

/// [`register`] under an id the caller made (the password popup's, password_prompt.rs).
pub(super) async fn register_as(
    paths: &GxserverPaths,
    run_id: &str,
    agent_ids: &[String],
) -> Result<(), String> {
    let run_id = run_id.to_string();
    sweep(paths.agent_config_home_dir());
    if agent_ids.is_empty() {
        return Err("There is no agent to update.".to_string());
    }
    let home = paths.agent_config_home_dir().to_path_buf();
    let mut ready = Vec::new();
    for agent_id in agent_ids {
        let definition = definition(agent_id)?;
        let state = read_state(definition, &home)
            .await
            .map_err(|error| error.message)?;
        let plan = plan_now(definition, &state).await?;
        if let Some(refusal) = plan.refusal.clone() {
            return Err(refusal);
        }
        if plan.candidate.is_none() {
            return Err(format!("{} is up to date.", name(definition)));
        }
        if busy_elsewhere(&home, &run_id, agent_id) {
            return Err(format!(
                "{} is already being installed or updated.",
                name(definition)
            ));
        }
        ready.push((agent_id.clone(), state, plan));
    }
    for (agent_id, state, plan) in &ready {
        mark_waiting(&home, &run_id, agent_id, state, plan);
        crate::updates::items::agent_job_ended(agent_id);
    }
    runs().insert(
        run_id,
        Run {
            agent_ids: agent_ids.to_vec(),
            terminal: None,
            pid: None,
            created: Instant::now(),
            plans: Vec::new(),
        },
    );
    Ok(())
}

/// The terminal run `run_id` was typed into.
pub(crate) fn attach_terminal(run_id: &str, project_id: &str, session_id: &str) {
    if let Some(run) = runs().get_mut(run_id) {
        run.terminal = Some((project_id.to_string(), session_id.to_string()));
    }
}

/// Ends run `run_id` before anything ran (its terminal couldn't open): the rows go back.
pub(crate) fn abandon(paths: &GxserverPaths, run_id: &str) {
    if let Some(run) = runs().remove(run_id) {
        cancel_jobs(paths.agent_config_home_dir(), run_id, &run.agent_ids);
    }
}

fn cancel_jobs(home: &std::path::Path, run_id: &str, agent_ids: &[String]) {
    let home = home.to_path_buf();
    let Ok(mut jobs) = JOBS.lock() else {
        return;
    };
    for agent_id in agent_ids {
        let key = (home.clone(), agent_id.clone());
        if jobs.get(&key).is_some_and(|job| {
            is_active(&job.progress) && job.progress["passwordRun"].as_str() == Some(run_id)
        }) {
            jobs.remove(&key);
            crate::updates::items::agent_job_ended(agent_id);
        }
    }
}

/// Forgets the runs whose command ended without saying how (its terminal was closed, or Ctrl+C) or
/// never started: their rows go back to Update, as if nothing ran.
pub(crate) fn sweep(home: &std::path::Path) {
    let ended: Vec<(String, Vec<String>)> = {
        let mut runs = runs();
        let gone: Vec<String> = runs
            .iter()
            .filter(|(_, run)| {
                run.created.elapsed() > FORGET_AFTER
                    || match run.pid {
                        Some(pid) => !std::path::Path::new(&format!("/proc/{pid}")).exists(),
                        None => run.created.elapsed() > START_WAIT,
                    }
            })
            .map(|(id, _)| id.clone())
            .collect();
        gone.into_iter()
            .filter_map(|id| runs.remove(&id).map(|run| (id, run.agent_ids)))
            .collect()
    };
    for (run_id, agent_ids) in ended {
        cancel_jobs(home, &run_id, &agent_ids);
    }
}

/// `passwordRunStart`: the steps the `ghostex` command in the terminal runs now, read again from
/// the package manager just before (the click may have been a while ago). `run_id` is `None` for a
/// `ghostex agent-cli update` typed in a terminal of the user's own, which makes its own run.
#[crate::one_copy]
pub(crate) async fn start(
    paths: &GxserverPaths,
    run_id: Option<&str>,
    agent_ids: &[String],
    pid: Option<u32>,
) -> Result<Value, String> {
    sweep(paths.agent_config_home_dir());
    let home = paths.agent_config_home_dir().to_path_buf();
    let run_id = match run_id {
        Some(run_id) => {
            if !runs().contains_key(run_id) {
                return Err(
                    "This update has ended. Start it again from Updates in Ghostex.".to_string(),
                );
            }
            run_id.to_string()
        }
        None => register(paths, agent_ids).await?,
    };
    let agent_ids = match runs().get_mut(&run_id) {
        Some(run) => {
            run.pid = pid.or(run.pid);
            run.agent_ids.clone()
        }
        None => return Err("This update has ended.".to_string()),
    };
    let mut lines: Vec<String> = Vec::new();
    let mut versions = serde_json::Map::new();
    let mut ready: Vec<(&'static Definition, Value, Plan)> = Vec::new();
    for agent_id in &agent_ids {
        let definition = definition(agent_id)?;
        let key = (home.clone(), agent_id.clone());
        let state = match read_state(definition, &home).await {
            Ok(state) => state,
            Err(error) => {
                lines.push(format!("{}: {}", name(definition), error.message));
                end_job(&key, &SystemOutcome::Failed(error.message), false);
                continue;
            }
        };
        let plan = match plan_now(definition, &state).await {
            Ok(plan) => plan,
            Err(message) => {
                lines.push(format!("{}: {message}", name(definition)));
                end_job(&key, &SystemOutcome::Failed(message), false);
                continue;
            }
        };
        let fresh = tokio::task::spawn_blocking(move || system_package::plan_again(&plan))
            .await
            .map_err(|error| error.to_string())?;
        if fresh.ready() {
            mark_waiting(&home, &run_id, agent_id, &state, &fresh);
            ready.push((definition, state, fresh));
        } else if fresh.refusal.is_none() && fresh.candidate.is_none() {
            lines.push(format!("{} is already up to date.", name(definition)));
            if let Some(installed) = &fresh.installed {
                versions.insert(agent_id.clone(), json!(shown_versions(None, installed).1));
            }
            end_job(&key, &SystemOutcome::UpToDate, false);
        } else {
            let reason = fresh.refusal.clone().unwrap_or_else(|| {
                format!("Ghostex couldn't read {}'s update again.", fresh.package)
            });
            lines.push(format!("{}: {reason}", name(definition)));
            end_job(&key, &SystemOutcome::Failed(reason), false);
        }
        crate::updates::items::agent_job_ended(agent_id);
    }
    if ready
        .iter()
        .any(|(_, _, plan)| plan.manager == Manager::Pacman)
        && tokio::task::spawn_blocking(system_package::pacman_busy)
            .await
            .unwrap_or(false)
    {
        let reason = "pacman is busy with another install. Try again once it finishes.";
        for (definition, _, _) in &ready {
            let key = (home.clone(), definition.agent_id.clone());
            end_job(&key, &SystemOutcome::Failed(reason.to_string()), false);
            crate::updates::items::agent_job_ended(&definition.agent_id);
        }
        return Ok(json!({ "run": run_id, "lines": lines, "steps": [], "failed": reason }));
    }
    let mut managers: Vec<Manager> = Vec::new();
    for (_, _, plan) in &ready {
        if !managers.contains(&plan.manager) {
            managers.push(plan.manager);
        }
    }
    let mut steps = Vec::new();
    for manager in managers {
        let group: Vec<&(&'static Definition, Value, Plan)> = ready
            .iter()
            .filter(|(_, _, plan)| plan.manager == manager)
            .collect();
        let plans: Vec<Plan> = group.iter().map(|(_, _, plan)| plan.clone()).collect();
        let Some(argv) = system_package::sudo_argv(&plans) else {
            continue;
        };
        let names: Vec<String> = group
            .iter()
            .map(|(definition, _, plan)| {
                format!(
                    "{} {}",
                    name(definition),
                    plan.candidate.as_deref().unwrap_or_default()
                )
            })
            .collect();
        steps.push(json!({
            "argv": argv,
            "shown": shown(&argv),
            "summary": format!("Updating {} with {}.", joined(&names), manager.id()),
        }));
    }
    if let Some(run) = runs().get_mut(&run_id) {
        run.plans = ready
            .into_iter()
            .map(|(definition, _, plan)| (definition.agent_id.clone(), plan))
            .collect();
    }
    Ok(json!({
        "run": run_id,
        "lines": lines,
        "versions": versions,
        "steps": steps,
        "validate": system_package::sudo_validate_argv(),
    }))
}

/// The command line as the terminal shows it: program names without their folders.
fn shown(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| {
            if arg.starts_with('/') && !arg.contains("://") {
                std::path::Path::new(arg)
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

/// `passwordRunPhase`: the password was accepted and the package manager runs.
pub(crate) fn updating(paths: &GxserverPaths, run_id: &str) {
    let Some(agent_ids) = runs().get(run_id).map(|run| run.agent_ids.clone()) else {
        return;
    };
    let home = paths.agent_config_home_dir().to_path_buf();
    if let Ok(mut jobs) = JOBS.lock() {
        for agent_id in &agent_ids {
            if let Some(job) = jobs.get_mut(&(home.clone(), agent_id.clone())) {
                if job.progress["passwordRun"].as_str() == Some(run_id) && is_active(&job.progress)
                {
                    job.progress["status"] = json!("running");
                    job.progress["waitingForPassword"] = json!(false);
                }
            }
        }
    }
}

/// How a run ended, for the `ghostex` command to print and for the terminal to close.
pub(crate) struct Ended {
    pub(crate) answer: Value,
    /// The terminal to close after [`CLOSE_AFTER`] (a success in a Ghostex terminal).
    pub(crate) close: Option<(String, String)>,
}

/// `passwordRunEnded`: `step` is `password` (sudo didn't take the password) or `install` (the
/// package manager ended with `code`, `output` its last lines). The versions are read again; a
/// failure keeps the run, so Enter in the terminal starts it again.
pub(crate) async fn ended(
    paths: &GxserverPaths,
    run_id: &str,
    step: &str,
    code: i64,
    output: &str,
) -> Result<Ended, String> {
    let home = paths.agent_config_home_dir().to_path_buf();
    let Some((plans, terminal)) = runs()
        .get(run_id)
        .map(|run| (run.plans.clone(), run.terminal.clone()))
    else {
        return Err("This update has ended.".to_string());
    };
    let fail_all = |reason: &str| {
        for (agent_id, _) in &plans {
            let key = (home.clone(), agent_id.clone());
            end_job(&key, &SystemOutcome::Failed(reason.to_string()), false);
            crate::updates::items::agent_job_ended(agent_id);
        }
    };
    if step == "password" {
        let reason = if code == 1 {
            WRONG_PASSWORD.to_string()
        } else {
            "sudo didn't run, so nothing was installed.".to_string()
        };
        fail_all(&reason);
        return Ok(Ended {
            answer: json!({ "ok": false, "message": reason }),
            close: None,
        });
    }
    let failure = (code != 0).then(|| {
        let manager = plans
            .first()
            .map_or(Manager::Pacman, |(_, plan)| plan.manager);
        let all: Vec<Plan> = plans.iter().map(|(_, plan)| plan.clone()).collect();
        system_package::failure(manager, &all, output)
    });
    let mut installed = Vec::new();
    let mut versions = serde_json::Map::new();
    let mut failed = Vec::new();
    for (agent_id, plan) in &plans {
        let definition = definition(agent_id)?;
        let key = (home.clone(), agent_id.clone());
        let outcome = match verify(definition, &home, &key, plan).await {
            SystemOutcome::Updated => SystemOutcome::Updated,
            SystemOutcome::Failed(message) => {
                SystemOutcome::Failed(failure.clone().unwrap_or(message))
            }
            other => other,
        };
        match &outcome {
            SystemOutcome::Updated => {
                let version = plan.candidate.as_deref().unwrap_or_default();
                installed.push(format!("{} {version}", name(definition)));
                let (_, shown) = shown_versions(plan.installed.as_deref(), version);
                versions.insert(agent_id.clone(), json!(shown));
            }
            SystemOutcome::Failed(message) => {
                failed.push(format!("{}: {message}", name(definition)))
            }
            _ => {}
        }
        end_job(&key, &outcome, false);
        crate::updates::items::agent_job_ended(agent_id);
    }
    if failed.is_empty() {
        runs().remove(run_id);
        let message = match installed.len() {
            0 => "Nothing needed an update.".to_string(),
            1 => format!("{} is installed.", installed[0]),
            _ => format!("{} are installed.", joined(&installed)),
        };
        return Ok(Ended {
            answer: json!({
                "ok": true,
                "message": message,
                "versions": versions,
                "closing": terminal.is_some(),
            }),
            close: terminal,
        });
    }
    // One reason for the whole install (the package manager failed) is said once.
    let mut message = match &failure {
        Some(reason) => reason.clone(),
        None => failed.join("\n"),
    };
    if !installed.is_empty() {
        message = format!("{} installed.\n{message}", joined(&installed));
    }
    Ok(Ended {
        answer: json!({ "ok": false, "message": message }),
        close: None,
    })
}

/// The agent ids of an `agentSystemUpdate:` command id (`claude` or `claude,codex`).
pub(crate) fn agent_ids_of(list: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for id in list.split(',').map(str::trim).filter(|id| !id.is_empty()) {
        if !ids.iter().any(|known| known == id) {
            ids.push(id.to_string());
        }
    }
    ids
}
