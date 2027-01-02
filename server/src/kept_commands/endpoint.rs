//! What `ghostex wait --wake-me`, `list` and `cancel <id>` ask of gxserver, on the endpoint of the
//! ordinary `ghostex wait` (coordinators/task_wait.rs), which only a session's own token reaches.

use serde_json::{json, Map, Value};

use super::store::{self, Kept, Process, StopBy};
use super::{folder, now_ms, watch};
use crate::coordinators::task_wait::MAX_SECONDS;
use crate::domain::{DomainRepository, DomainStateError};
use crate::paths::GxserverPaths;

/// Commands one chat may have running at once.
pub(crate) const MOST_PER_CHAT: usize = 5;

fn bad(why: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(why.into())
}

/// Answers the operations of kept commands; `None` for the ordinary wait's.
pub(crate) fn handle(
    paths: &GxserverPaths,
    repository: &DomainRepository<'_>,
    (project_id, session_id): &(String, String),
    params: &Map<String, Value>,
) -> Result<Option<Value>, DomainStateError> {
    let word = |name: &str| {
        params
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
    };
    let db = repository.db;
    let id = word("id");
    let own = || {
        store::of_session(project_id, session_id)
            .into_iter()
            .find(|kept| kept.id == id)
            .ok_or_else(|| {
                bad(format!(
                    "No command of this chat is running as {id}. `ghostex wait list` has them."
                ))
            })
    };
    if matches!(word("op"), "keep" | "keepStarted") && watch::is_quitting() {
        return Err(bad("Ghostex is being quit. Nothing was started."));
    }
    let answer = match word("op") {
        "keep" => keep(paths, repository, (project_id, session_id), params)?,
        "keepStarted" => {
            let kept = own()?;
            if kept.runner.is_some() {
                return Err(bad("This command already has a runner."));
            }
            let runner = params
                .get("runner")
                .and_then(Value::as_u64)
                .and_then(|pid| u32::try_from(pid).ok())
                .and_then(|pid| runner_of(pid, &kept.id));
            let Some(runner) = runner else {
                if store::forget(db, &kept.id)? {
                    let _ = std::fs::remove_dir_all(folder(paths, &kept.id));
                }
                // A container or a sandbox with processes of its own.
                return Err(bad(format!(
                    "Ghostex can't see the processes this agent starts, so it can't look after the command. Nothing was started. {INSTEAD}"
                )));
            };
            if !store::set_runner(db, &kept.id, runner)? {
                return Err(bad("This command was stopped before it started."));
            }
            watch::look_again();
            json!({ "until": crate::network_status::local_clock(kept.until_ms) })
        }
        // It could not be started, and `ghostex wait` has said so.
        "keepForget" => {
            let kept = own()?;
            if kept.runner.is_some() {
                // Keep tracking the runner until it exits. The CLI already reports the failure.
                store::stop(db, &kept.id, store::StopBy::Agent)?;
            } else if store::forget(db, &kept.id)? {
                let _ = std::fs::remove_dir_all(folder(paths, &kept.id));
            } else {
                return Err(bad("The command changed while it was starting."));
            }
            watch::look_again();
            json!({ "forgotten": true })
        }
        "keepList" => json!({
            "commands": store::of_session(project_id, session_id)
                .iter()
                .filter(|kept| kept.runner.is_some())
                .map(|kept| json!({
                    "id": kept.id,
                    "reason": kept.reason,
                    "until": crate::network_status::local_clock(kept.until_ms),
                    "stopping": kept.stop.is_some(),
                    "output": folder(paths, &kept.id).join(super::OUTPUT_FILE),
                }))
                .collect::<Vec<_>>(),
        }),
        "keepCancel" => {
            let kept = own()?;
            json!({ "stopped": store::stop(db, &kept.id, StopBy::Agent)? })
        }
        _ => return Ok(None),
    };
    Ok(Some(answer))
}

/// What an agent does instead where a command can't be kept.
pub(super) const INSTEAD: &str =
    "Run it in your own background tool instead (a coordinator's worker: as `ghostex wait --for <duration> \"<reason>\" -- <command>`, without --wake-me).";

/// The process `pid` when it is the runner of `id`: nothing else is ever signalled for it.
fn runner_of(pid: u32, id: &str) -> Option<Process> {
    let runner = Process::of(pid)?;
    let arguments = process_arguments(pid)?;
    (super::is_runner_arguments(&arguments)
        && arguments.get(2).is_some_and(|named| named == id)
        && runner.is_there())
    .then_some(runner)
}

#[cfg(unix)]
fn process_arguments(pid: u32) -> Option<Vec<String>> {
    crate::accounts::process_arguments(i64::from(pid))
}

#[cfg(not(unix))]
fn process_arguments(_pid: u32) -> Option<Vec<String>> {
    None
}

fn keep(
    paths: &GxserverPaths,
    repository: &DomainRepository<'_>,
    (project_id, session_id): (&str, &str),
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    if cfg!(windows) {
        return Err(bad(format!(
            "--wake-me isn't available on Windows yet. {INSTEAD}"
        )));
    }
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| bad("Session closed."))?;
    // A terminal without an agent has nobody to wake.
    let has_agent = session["agentId"]
        .as_str()
        .is_some_and(|agent| !agent.trim().is_empty());
    if !has_agent
        || crate::presentation::effective_lifecycle_state(&session) != "running"
        || crate::coordinators::held_by_restart(&session)
    {
        return Err(bad("Run this from a running agent chat on this computer."));
    }
    // It may only look at things, and nobody watches what a command does after its turn.
    if crate::coordinators::is_read_only_thread(session["runtimeSettings"].as_object()) {
        return Err(bad(format!(
            "A read-only thread leaves no command running. {INSTEAD}"
        )));
    }
    let reason = params
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let seconds = params.get("seconds").and_then(Value::as_u64).unwrap_or(0);
    if !(1..=MAX_SECONDS).contains(&seconds)
        || reason.is_empty()
        || reason.chars().count() > 120
        || reason.chars().any(char::is_control)
    {
        return Err(bad(
            "Give a short reason (1 to 120 characters) and a duration of at most 8 hours.",
        ));
    }
    let started_at_ms = now_ms();
    let kept = Kept {
        id: format!("wait-{}", &uuid::Uuid::new_v4().simple().to_string()[..10]),
        project_id: project_id.to_string(),
        session_id: session_id.to_string(),
        bot_id: session
            .pointer("/runtimeSettings/gbot/botId")
            .and_then(Value::as_str)
            .map(str::to_owned),
        reason: reason.to_string(),
        runner: None,
        stop: None,
        started_at_ms,
        until_ms: started_at_ms + seconds as i64 * 1000,
    };
    let (id, folder) = (kept.id.clone(), folder(paths, &kept.id));
    store::add(repository.db, kept, MOST_PER_CHAT)?;
    if let Err(error) = make_folder(&folder) {
        store::forget(repository.db, &id)?;
        return Err(bad(format!(
            "Could not make {} for the output: {error}",
            folder.display()
        )));
    }
    watch::look_again();
    Ok(json!({ "id": id, "folder": folder, "output": folder.join(super::OUTPUT_FILE) }))
}

fn make_folder(folder: &std::path::Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}
