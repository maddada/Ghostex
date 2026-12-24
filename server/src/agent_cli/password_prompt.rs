//! The password popup of an agent CLI update that needs sudo: a client shows a small card with one
//! masked field, sends the typed password here once, and gxserver runs the same steps the terminal
//! runs (password_runs.rs) with the password written to `sudo`'s standard input.
//!
//! CDXC:Updates 2026-12-22 DECISION: User: "instead of showing this terminal when I update … we just
//! show a small pop up saying that the sudo is needed and the sudo password will be directly passed
//! to the terminal on the linux machine since sudo is required to install the package update there.
//! Also we should mention how to not need to use sudo". Supersedes the part of CDXC:Updates
//! 2026-12-12 (password_runs.rs) where the password is typed only into a terminal. The terminal
//! stays for a computer whose Ghostex or sudo can't take the popup's password, for older clients and
//! for `ghostex agent-cli update`.
//!
//! CDXC:Updates 2026-12-22 DECISION: User, on the first popup: "the dialog itself is ugly and text is
//! repeating the word password twice and we need to simplify it please make it more friendly and
//! clear". Of three looks they picked the update card (the agent, its two versions, one field, one
//! button), and to say how to stop needing the password only after the update finishes. Supersedes
//! the reason, the "never saved" line and "Skip the password next time" in the asking popup.
//!
//! CDXC:Updates 2026-12-22 WHY: the password is never written anywhere. The route moves it out of
//! the request before anything else reads the request (`take_password`), gxserver's copies of it
//! (the request's bytes and the password itself) are wiped from memory when dropped (the HTTP
//! library's own read buffer can't be; it lasts until that memory is used again), it reaches sudo
//! on its standard input (never an argument or the environment, which other programs can read), and
//! `-k` keeps sudo from remembering it for a later command. Only sudo's and the package manager's
//! own output is kept, and sudo never prints what it read. Nothing is written to sudo unless sudo
//! is known to ask, or the package manager would read it instead.
//! SEE-ALSO: apps/desktop/src/app/window/agent_update_password_modal.rs (desktop and web),
//! apps/mobile/app/src/components/machines/AgentUpdatePasswordSheet.tsx (the phone).
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use zeroize::Zeroizing;

use super::catalog::CATALOG;
use super::endpoint::{append_output, read_state};
use super::password_runs;
use super::system_jobs::{name, plan_now};
use super::system_package::{self, SudoCheck};
use crate::paths::GxserverPaths;

/// How long a finished run can still be read (a phone that was away), then it is forgotten.
const KEEP_FINISHED: Duration = Duration::from_secs(30 * 60);
/// The output shown behind Show details: its last part.
const OUTPUT_LIMIT: usize = 32 * 1024;
/// Longer than any real password; a bigger one is a mistake, not a password.
const PASSWORD_LIMIT: usize = 1024;

const SUDO_ARTICLE: &str = "https://wiki.archlinux.org/title/Sudo";

/// The typed password, wiped from memory when dropped. No `Debug` that prints it.
pub(crate) struct Password(Zeroizing<String>);

struct Prompt {
    phase: &'static str,
    message: String,
    output: String,
    /// The version each agent ended on, by agent id, as the popup shows versions. The update is
    /// planned again when it starts, so it can be newer than the one `passwordPromptOpen` offered.
    versions: Map<String, Value>,
    ended: Option<Instant>,
}

impl Prompt {
    fn answer(&self, run: &str) -> Value {
        json!({
            "run": run,
            "phase": self.phase,
            "message": self.message,
            "output": self.output,
            "versions": self.versions,
        })
    }
}

static PROMPTS: LazyLock<Mutex<HashMap<String, Prompt>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn prompts() -> std::sync::MutexGuard<'static, HashMap<String, Prompt>> {
    PROMPTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Moves `password` out of a request's params, so no later reader of the request sees it.
pub(crate) fn take_password(body: &mut Value) -> Option<Password> {
    match body
        .get_mut("params")?
        .as_object_mut()?
        .remove("password")?
    {
        Value::String(password) => Some(Password(Zeroizing::new(password))),
        _ => None,
    }
}

/// The versions the popup shows, without the distribution's own packaging number (`2.1.355-1` is
/// 2.1.355), unless only that number changes.
pub(super) fn shown_versions(installed: Option<&str>, candidate: &str) -> (Option<String>, String) {
    let short = |version: &str| {
        let version = version
            .split_once(':')
            .filter(|(epoch, _)| epoch.bytes().all(|byte| byte.is_ascii_digit()))
            .map_or(version, |(_, rest)| rest);
        version
            .rsplit_once('-')
            .filter(|(_, release)| release.starts_with(|c: char| c.is_ascii_digit()))
            .map_or(version, |(upstream, _)| upstream)
            .to_string()
    };
    let to = short(candidate);
    match installed {
        Some(installed) if short(installed) == to => {
            (Some(installed.to_string()), candidate.to_string())
        }
        installed => (installed.map(short), to),
    }
}

/// The popup's three calls; `None` for every other action of the endpoint.
pub(crate) async fn dispatch(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
    password: Option<Password>,
) -> Option<Result<Value, String>> {
    match params.get("action").and_then(Value::as_str)? {
        "passwordPromptOpen" => Some(open(paths, &agent_ids(params)).await),
        "passwordPromptSubmit" => Some(submit(paths, params, password).await),
        "passwordPromptRead" => Some(run_id(params).and_then(|run| read(&run))),
        _ => None,
    }
}

fn agent_ids(params: &Map<String, Value>) -> Vec<String> {
    let list: Vec<&str> = params
        .get("agentIds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    password_runs::agent_ids_of(&list.join(","))
}

fn run_id(params: &Map<String, Value>) -> Result<String, String> {
    params
        .get("run")
        .and_then(Value::as_str)
        .and_then(|run| uuid::Uuid::parse_str(run).ok())
        .map(|run| run.simple().to_string())
        .ok_or_else(|| "Missing update id.".to_string())
}

/// What the popup says before anything runs: the agents with their versions, the computer, and
/// whether sudo may let this through without a password (`tryWithout`). `title`, `reason` and `skip`
/// are read only by phones and desktops from before the update card. `terminal: true`
/// means this computer can't take the password from the popup, so the client opens the terminal.
async fn open(paths: &GxserverPaths, ids: &[String]) -> Result<Value, String> {
    if ids.is_empty() {
        return Err("There is no agent to update.".to_string());
    }
    let home = paths.agent_config_home_dir().to_path_buf();
    let mut agents = Vec::new();
    let mut names = Vec::new();
    let mut managers: Vec<&'static str> = Vec::new();
    let mut own_installer = Vec::new();
    let mut links = Vec::new();
    for id in ids {
        let definition = CATALOG
            .iter()
            .find(|entry| entry.agent_id == *id)
            .ok_or_else(|| format!("Ghostex doesn't know the agent {id}."))?;
        let state = read_state(definition, &home)
            .await
            .map_err(|error| error.message)?;
        let plan = plan_now(definition, &state).await?;
        if let Some(refusal) = plan.refusal {
            return Err(refusal);
        }
        let Some(candidate) = plan.candidate else {
            // Update all: one that is already up to date is left out, the others still ask.
            continue;
        };
        let shown = name(definition);
        if !managers.contains(&plan.manager.id()) {
            managers.push(plan.manager.id());
        }
        if definition.native_install().is_some() {
            own_installer.push(shown.clone());
            if let Some(url) = definition.docs_url.as_deref() {
                links.push(json!({ "label": format!("Install guide for {shown}"), "url": url }));
            }
        }
        let (from, to) = shown_versions(plan.installed.as_deref(), &candidate);
        let mut agent = json!({
            "id": id, "name": shown, "version": candidate, "from": from, "to": to,
        });
        // "Set it up" on the finished popup: the switch Settings > Agents offers (switch_runs.rs).
        if let Some(switch) = state["noPasswordSwitch"].as_object() {
            agent["switch"] = json!({ "manager": switch["manager"], "folder": switch["folder"] });
        }
        agents.push(agent);
        names.push(shown);
    }
    if agents.is_empty() {
        return Err(format!(
            "{} up to date.",
            if ids.len() == 1 { "It is" } else { "They are" }
        ));
    }
    let computer = crate::connected_computers::this_computer_name();
    let check = tokio::task::spawn_blocking(system_package::sudo_check)
        .await
        .map_err(|error| error.to_string())?;
    links.push(json!({ "label": "About sudo rules", "url": SUDO_ARTICLE }));
    let who = password_runs::joined(&names);
    Ok(json!({
        "run": uuid::Uuid::new_v4().simple().to_string(),
        "computer": computer,
        "title": format!("Password needed to update {who}"),
        "reason": reason(&names, &managers, &computer),
        "agents": agents,
        "tryWithout": check == SudoCheck::MayNotAsk,
        "terminal": check == SudoCheck::Missing,
        "skip": { "text": skip_text(&own_installer, &computer), "links": links },
    }))
}

/// "Claude was installed with pacman, so updating it needs sudo on m7-arch."
fn reason(names: &[String], managers: &[&str], computer: &str) -> String {
    let (was, it) = if names.len() == 1 {
        ("was", "it")
    } else {
        ("were", "them")
    };
    format!(
        "{} {was} installed with {}, so updating {it} needs sudo on {computer}.",
        password_runs::joined(names),
        managers.join(" and "),
    )
}

/// How to stop needing the password. A sudo rule is named with what it costs: a rule that lets the
/// package manager run without a password lets every program of the user install as root.
fn skip_text(own_installer: &[String], computer: &str) -> String {
    let rule = format!(
        "A sudo rule can skip it too, but then any program you run on {computer} can install packages without asking."
    );
    if own_installer.is_empty() {
        return rule;
    }
    let it = if own_installer.len() == 1 {
        "it"
    } else {
        "them"
    };
    format!(
        "Install {} in your home folder instead. On your computer, Settings > Agents does {it} for you with \"Switch, no more passwords\". {rule}",
        password_runs::joined(own_installer),
    )
}

fn read(run: &str) -> Result<Value, String> {
    prompts()
        .get(run)
        .map(|prompt| prompt.answer(run))
        .ok_or_else(|| "Ghostex on that computer restarted, so it can't say how the update ended. Check the version in Updates.".to_string())
}

/// Starts the update and answers at once; the popup reads how it goes with `passwordPromptRead`. A
/// request sent twice (its answer was lost on the way) finds the run it started.
async fn submit(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
    password: Option<Password>,
) -> Result<Value, String> {
    let run = run_id(params)?;
    if let Some(Password(password)) = &password {
        if password.is_empty()
            || password.len() > PASSWORD_LIMIT
            || password.contains(['\n', '\r', '\0'])
        {
            return Err("Type the password again.".to_string());
        }
    }
    let ids = agent_ids(params);
    {
        let mut prompts = prompts();
        prompts.retain(|_, prompt| prompt.ended.is_none_or(|at| at.elapsed() < KEEP_FINISHED));
        if let Some(prompt) = prompts.get(&run).filter(|prompt| prompt.ended.is_none()) {
            return Ok(prompt.answer(&run));
        }
        prompts.insert(
            run.clone(),
            Prompt {
                phase: "checking",
                message: String::new(),
                output: String::new(),
                versions: Map::new(),
                ended: None,
            },
        );
    }
    let (paths, task_run) = (paths.clone(), run.clone());
    tokio::spawn(async move {
        let (phase, message) = update(&paths, &task_run, &ids, password).await;
        if let Some(prompt) = prompts().get_mut(&task_run) {
            prompt.phase = phase;
            prompt.message = message;
            prompt.ended = Some(Instant::now());
        }
        for id in &ids {
            crate::updates::items::agent_job_ended(id);
        }
    });
    read(&run)
}

fn set_phase(run: &str, phase: &'static str) {
    if let Some(prompt) = prompts().get_mut(run) {
        prompt.phase = phase;
    }
}

fn add_versions(run: &str, answer: &Value) {
    if let (Some(prompt), Some(versions)) = (prompts().get_mut(run), answer["versions"].as_object())
    {
        prompt.versions.extend(versions.clone());
    }
}

/// The popup's last phase and words when sudo didn't run the package manager.
fn refusal_answer(outcome: system_package::SudoOutcome) -> (&'static str, String) {
    use system_package::SudoOutcome;
    match outcome {
        SudoOutcome::AsksForPassword => ("password", String::new()),
        SudoOutcome::WrongPassword => ("wrongPassword", "That didn't work. Try again.".to_string()),
        SudoOutcome::NeedsTerminal => ("terminal", String::new()),
        SudoOutcome::Refused(message) => ("failed", message),
        SudoOutcome::Ran { output, .. } => ("failed", output),
    }
}

/// The whole update, ending in the popup's last phase and its words.
async fn update(
    paths: &GxserverPaths,
    run: &str,
    ids: &[String],
    password: Option<Password>,
) -> (&'static str, String) {
    // First, because planning the update can take a minute (pacman downloads its package lists) and
    // a mistyped password should be said at once.
    let mut password = password.map(|Password(password)| password);
    if let Some(typed) = password.take() {
        let checked = tokio::task::spawn_blocking(move || {
            let refusal = system_package::check_password(&typed);
            (typed, refusal)
        })
        .await;
        match checked {
            Ok((typed, None)) => password = Some(typed),
            Ok((_, Some(refusal))) => return refusal_answer(refusal),
            Err(error) => return ("failed", error.to_string()),
        }
        set_phase(run, "updating");
    }
    if let Err(message) = password_runs::register_as(paths, run, ids).await {
        return ("failed", message);
    }
    if password.is_some() {
        // Updates shows it as updating from here, not as waiting for the password.
        password_runs::updating(paths, run);
        for id in ids {
            crate::updates::items::agent_job_ended(id);
        }
    }
    // gxserver itself runs the steps, so the run lives as long as this process.
    let started = password_runs::start(paths, Some(run), &[], Some(std::process::id())).await;
    let started = match started {
        Ok(started) => started,
        Err(message) => {
            password_runs::abandon(paths, run);
            return ("failed", message);
        }
    };
    if let Some(failed) = started["failed"].as_str() {
        password_runs::abandon(paths, run);
        return ("failed", failed.to_string());
    }
    add_versions(run, &started);
    let steps: Vec<Vec<String>> = started["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|step| {
            step["argv"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .collect();
    let lines: Vec<&str> = started["lines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if steps.is_empty() {
        password_runs::abandon(paths, run);
        return ("succeeded", lines.join("\n"));
    }
    let home = paths.agent_config_home_dir().to_path_buf();
    let (task_paths, task_run) = (paths.clone(), run.to_string());
    let keys: Vec<_> = ids.iter().map(|id| (home.clone(), id.clone())).collect();
    let outcome = tokio::task::spawn_blocking(move || {
        let log_run = task_run.clone();
        let log: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |chunk: &str| {
            for key in &keys {
                append_output(key, chunk);
            }
            if let Some(prompt) = prompts().get_mut(&log_run) {
                prompt.output.push_str(chunk);
                if prompt.output.len() > OUTPUT_LIMIT {
                    let mut start = prompt.output.len() - OUTPUT_LIMIT;
                    while !prompt.output.is_char_boundary(start) {
                        start += 1;
                    }
                    prompt.output.drain(..start);
                }
            }
        });
        system_package::run_with_sudo(
            &steps,
            password.as_ref().map(|password| password.as_str()),
            log,
            || {
                password_runs::updating(&task_paths, &task_run);
                set_phase(&task_run, "updating");
            },
        )
    })
    .await;
    let (code, output) = match outcome {
        Ok(system_package::SudoOutcome::Ran { code, output }) => (code, output),
        Ok(refusal) => {
            password_runs::abandon(paths, run);
            return refusal_answer(refusal);
        }
        Err(error) => {
            password_runs::abandon(paths, run);
            return ("failed", error.to_string());
        }
    };
    let ended = password_runs::ended(paths, run, "install", code, &output).await;
    // Nobody presses Enter on this run: Update in the popup starts a new one.
    password_runs::abandon(paths, run);
    match ended {
        Ok(ended) => {
            let message = ended.answer["message"].as_str().unwrap_or_default();
            if ended.answer["ok"] == true {
                add_versions(run, &ended.answer);
                ("succeeded", message.to_string())
            } else {
                ("failed", message.to_string())
            }
        }
        Err(message) => ("failed", message),
    }
}

#[cfg(test)]
#[path = "password_prompt_tests.rs"]
mod tests;
