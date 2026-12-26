//! The `run*` actions of `/api/cloudBoxes`.

use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ghostex_gx_cloud::boat::shell_quote;
use ghostex_gx_protocol::cloud_box::{
    CloudBoxesAction, CloudRunFolderParams, CloudRunKeepHereParams, CloudRunLimitParams,
    CloudRunProjectParams, CloudRunPurposeParams, CloudRunReadParams, CloudRunStartParams,
    CloudRunsParams, RunParams,
};
use serde_json::{json, Map, Value};

use super::super::params::{blocking, typed};
use super::store::{self, now_ms, Look, Run, RunState};
use super::{boxes, guide, hold::Hold, job, keep_here, limits, project, project_ask};
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::server::AppState;

/// The most of a log one answer carries.
const READ_BYTES: u64 = 256 * 1024;
const MAX_WAIT: Duration = Duration::from_secs(20);

pub(in crate::cloud_boxes) async fn dispatch(
    state: Arc<AppState>,
    action: CloudBoxesAction,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    // A folder can be marked before the boxes are turned on.
    if action != CloudBoxesAction::RunKeepHere && !crate::agentbox::cloud_boxes_enabled() {
        return Err(DomainStateError::bad_request(
            ghostex_settings_catalog::built_in_extensions::turned_off_message(
                ghostex_settings_catalog::built_in_extensions::CLOUD_BOXES,
            ),
        ));
    }
    let params = params.clone();
    let by_agent = matches!(
        crate::audit::Actor::current(),
        crate::audit::Actor::Session { .. } | crate::audit::Actor::Chief { .. }
    ) || crate::audit::token_file_names_session();
    let by_user = project::is_users_call();
    blocking(move || answer(&state, action, &params, by_agent, by_user)).await?
}

fn answer(
    state: &AppState,
    action: CloudBoxesAction,
    params: &Map<String, Value>,
    by_agent: bool,
    by_user: bool,
) -> Result<Value, DomainStateError> {
    let paths = &state.paths;
    let told = |message: String| DomainStateError::bad_request(message);
    match action {
        CloudBoxesAction::RunStart => {
            let request: CloudRunStartParams = typed(params)?;
            let look = request.look.map(|look| Look {
                url: look.url,
                size: look.size,
                wait_seconds: look.wait_seconds,
                steps: look.steps,
            });
            match &look {
                Some(look) => check_look(look).map_err(told)?,
                None if request.command.trim().is_empty() => {
                    return Err(told(
                        "Say what to run: `ghostex cloud run -- <command>`.".into(),
                    ))
                }
                None => {}
            }
            let run = job::begin(
                state,
                &request.cwd,
                Run {
                    command: request.command,
                    look,
                    get: request.get,
                    box_name: request.box_name.unwrap_or_default(),
                    provider: request.provider,
                    save: request.save,
                    max_minutes: request.max_minutes.unwrap_or(0),
                    ..Default::default()
                },
                by_user,
                request.with_uncommitted,
            )
            .map_err(told)?;
            Ok(json!({ "runId": run.id }))
        }
        CloudBoxesAction::RunRead => {
            let request: CloudRunReadParams = typed(params)?;
            read(paths, &request).map_err(told)
        }
        CloudBoxesAction::RunStop => {
            let request: RunParams = typed(params)?;
            job::stop(paths, &request.run_id, "stopped").map_err(told)?;
            Ok(json!({ "runId": request.run_id }))
        }
        CloudBoxesAction::Runs => {
            let request: CloudRunsParams = typed(params)?;
            list(paths, &request).map_err(told)
        }
        CloudBoxesAction::RunDrop => {
            let request: CloudRunsParams = typed(params)?;
            drop_boxes(paths, &request).map_err(told)
        }
        CloudBoxesAction::RunLimit => {
            let request: CloudRunLimitParams = typed(params)?;
            if let Some(usd) = request.usd {
                let by = match (request.raise, by_agent) {
                    (true, _) => limits::By::Owner,
                    (false, true) => limits::By::Agent,
                    (false, false) => limits::By::Own,
                };
                limits::set_daily_limit(paths, usd, by).map_err(told)?;
            }
            let limit = limits::Limit::read(paths);
            Ok(json!({
                "limitUsd": limit.today(),
                "keptUsd": limit.kept,
                "todayUsd": limits::spent_today(paths).map_err(told)?,
            }))
        }
        CloudBoxesAction::RunGuide => {
            let request: CloudRunFolderParams = typed(params)?;
            Ok(json!({ "text": guide::text(paths, &request.cwd) }))
        }
        CloudBoxesAction::RunProject => {
            let request: CloudRunProjectParams = typed(params)?;
            projects(paths, &request, by_user).map_err(told)
        }
        CloudBoxesAction::RunKeepHere => {
            let request: CloudRunKeepHereParams = typed(params)?;
            let folder = match (&request.project_id, request.cwd) {
                (Some(id), _) => super::super::project::read_home_project(state, id)?
                    .path
                    .ok_or_else(|| told("This project has no folder on this computer.".into()))?,
                (None, Some(cwd)) => cwd,
                (None, None) => return Err(told("Say which folder.".into())),
            };
            keep(paths, &folder, request.on, by_user).map_err(told)
        }
        CloudBoxesAction::RunPurpose => {
            let request: CloudRunPurposeParams = typed(params)?;
            let mut stored = super::super::store::read_provider(paths, &request.provider)?
                .ok_or_else(|| told(format!("{} isn't connected.", request.provider.label())))?;
            stored.row.purpose = clean_purpose(Some(&request.purpose));
            super::super::store::update_provider_row(paths, &stored.row)?;
            super::super::events::broadcast_scope(state, &["providers"]);
            Ok(json!({ "provider": stored.row }))
        }
        other => Err(told(format!(
            "\"{}\" is not a cloud run action.",
            other.as_str()
        ))),
    }
}

/// What a key is for, as one short line.
pub(in crate::cloud_boxes) fn clean_purpose(purpose: Option<&str>) -> Option<String> {
    let words = purpose?.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = words.replace('"', "'").chars().take(200).collect();
    (!short.is_empty()).then_some(short)
}

fn check_look(look: &Look) -> store::Answer<()> {
    let numbers = |text: &str, count: usize| {
        let parts: Vec<&str> = text.split(',').collect();
        parts.len() == count && parts.iter().all(|part| part.parse::<i32>().is_ok())
    };
    if let Some(url) = &look.url {
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err("--url takes an http address, such as http://localhost:3000.".to_string());
        }
    }
    if let Some(size) = &look.size {
        let sides: Vec<u32> = size
            .split('x')
            .filter_map(|side| side.parse().ok())
            .collect();
        if sides.len() != 2 || sides.iter().any(|side| !(200..=4000).contains(side)) {
            return Err("--size takes a width and a height, such as 1600x1000.".to_string());
        }
    }
    for step in &look.steps {
        let (what, rest) = step.split_once(':').unwrap_or((step, ""));
        let fine = match what {
            "click" | "double-click" | "right-click" | "move" => numbers(rest, 2),
            "scroll" => numbers(rest, 3),
            "drag" => numbers(rest, 4),
            "wait" => rest
                .parse::<f32>()
                .is_ok_and(|seconds| (0.0..=600.0).contains(&seconds)),
            "shot" => {
                !rest.is_empty()
                    && rest.len() <= 40
                    && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            }
            "type" | "key" => !rest.is_empty(),
            _ => false,
        };
        if !fine {
            return Err(format!(
                "`--{what} {rest}` isn't a step of `ghostex cloud look`. `ghostex cloud guide` shows them."
            ));
        }
    }
    Ok(())
}

/// The command a look runs on the box.
pub(super) fn look_command(root: &str, run_id: &str, look: &Look) -> String {
    let wait = look.wait_seconds.unwrap_or(60).clamp(1, 1800).to_string();
    let script = format!("{root}/run.sh");
    let mut words = vec![
        script.as_str(),
        "look",
        run_id,
        look.size.as_deref().unwrap_or("1600x1000"),
        wait.as_str(),
        look.url.as_deref().unwrap_or("-"),
    ];
    words.extend(look.steps.iter().map(String::as_str));
    let words: Vec<String> = words.iter().map(|word| shell_quote(word)).collect();
    format!("exec bash {}", words.join(" "))
}

/// A run's news since the caller last asked, waiting for some when there is none.
fn read(paths: &GxserverPaths, request: &CloudRunReadParams) -> store::Answer<Value> {
    let wait = Duration::from_millis(request.wait_ms.unwrap_or(0)).min(MAX_WAIT);
    let log = store::run_dir(paths, &request.run_id).join("log");
    let began = Instant::now();
    loop {
        let run = job::read(paths, &request.run_id)?;
        let size = std::fs::metadata(&log).map_or(0, |log| log.len());
        let from = match request.tail_bytes {
            Some(tail) => size.saturating_sub(tail),
            None => request.offset.unwrap_or(0),
        };
        let known = request.steps.unwrap_or(0) as usize;
        let ended = run.state == RunState::Ended;
        if size <= from && run.steps.len() <= known && !ended && began.elapsed() < wait {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        let (text, offset) = read_log(&log, from, ended || began.elapsed() >= wait)
            .map_err(|error| format!("Couldn't read the output in {}: {error}", log.display()))?;
        let row = run.box_id.as_ref().and_then(|id| {
            store::boxes(paths, limits::today_ms())
                .ok()?
                .into_iter()
                .find(|row| row.id == *id)
        });
        let price = (row.as_ref())
            .and_then(|row| ghostex_gx_cloud::agentbox::place(&row.provider))
            .map(|place| place.price());
        return Ok(json!({
            "runId": run.id,
            "state": run.state,
            "command": run.command,
            "look": run.look.is_some(),
            "steps": run.steps.iter().skip(known).collect::<Vec<_>>(),
            "stepCount": run.steps.len(),
            "text": text,
            "offset": offset,
            "done": ended && offset >= size,
            "exitCode": run.exit_code,
            "why": run.why,
            "worktree": run.worktree,
            "folder": run.folder,
            "files": run.files,
            "filesDir": store::run_dir(paths, &run.id).join("files"),
            "logPath": log,
            "logCut": run.log_cut,
            "seconds": (run.ended_ms.unwrap_or_else(now_ms) - run.started_ms) / 1000,
            "box": row.as_ref().map(|row| row.label()),
            "runUsd": row.map(|row| {
                let hours = (run.ended_ms.unwrap_or_else(now_ms) - run.started_ms) as f64 / 3_600_000.0;
                hours * row.size.usd_per_hour
            }),
            "price": price,
            "todayUsd": limits::spent_today(paths)?,
            "limitUsd": limits::daily_limit(paths),
        }));
    }
}

/// Text from `from` on, never ending inside a character unless `all`.
fn read_log(log: &std::path::Path, from: u64, all: bool) -> std::io::Result<(String, u64)> {
    let mut bytes = Vec::new();
    match std::fs::File::open(log) {
        // The command hasn't begun.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        file => {
            let mut file = file?;
            file.seek(SeekFrom::Start(from))?;
            file.take(READ_BYTES).read_to_end(&mut bytes)?;
        }
    }
    if let Err(error) = std::str::from_utf8(&bytes) {
        if error.error_len().is_none() && (!all || error.valid_up_to() > 0) {
            bytes.truncate(error.valid_up_to());
        }
    }
    let offset = from + bytes.len() as u64;
    Ok((String::from_utf8_lossy(&bytes).into_owned(), offset))
}

fn list(paths: &GxserverPaths, request: &CloudRunsParams) -> store::Answer<Value> {
    let open = store::open_runs(paths)?;
    let boxes: Vec<Value> = store::live_boxes(paths)?
        .iter()
        .map(|row| {
            let run = open
                .iter()
                .find(|run| run.worktree == row.worktree && run.box_name == row.name && !run.early);
            json!({
                "id": row.id,
                "name": row.name,
                "provider": row.provider,
                "label": row.label(),
                "usdPerHour": row.size.usd_per_hour,
                "project": row.project_name,
                "worktree": row.worktree,
                "runId": run.map(|run| &run.id),
                "lastUsedMs": row.last_used_ms(),
            })
        })
        .collect();
    let runs: Vec<Value> = store::runs(paths, request.limit.unwrap_or(15).clamp(1, 200) as i64)?
        .iter()
        .filter(|run| !run.early)
        .map(|run| {
            json!({
                "runId": run.id,
                "state": run.state,
                "command": if run.look.is_some() { format!("look {}", job::short(&run.command)) } else { job::short(&run.command) },
                "project": run.project_name,
                "worktree": run.worktree,
                "box": run.box_name,
                "exitCode": run.exit_code,
                "why": run.why,
                "startedMs": run.started_ms,
                "seconds": (run.ended_ms.unwrap_or_else(now_ms) - run.started_ms) / 1000,
            })
        })
        .collect();
    Ok(json!({
        "boxes": boxes,
        "runs": runs,
        "todayUsd": limits::spent_today(paths)?,
        "limitUsd": limits::daily_limit(paths),
    }))
}

/// Deletes the worktree's boxes, or the one named.
fn drop_boxes(paths: &GxserverPaths, request: &CloudRunsParams) -> store::Answer<Value> {
    let cwd = request.cwd.as_deref().unwrap_or_default();
    let worktree = project::of_folder(cwd)?.worktree;
    let _hold = Hold::on(&worktree.to_string_lossy())?;
    let open = store::open_runs(paths)?;
    let mut dropped = Vec::new();
    for row in store::live_boxes(paths)? {
        if std::path::Path::new(&row.worktree) != worktree
            || request
                .box_name
                .as_ref()
                .is_some_and(|name| *name != row.name)
        {
            continue;
        }
        if let Some(run) = open
            .iter()
            .find(|run| run.worktree == row.worktree && run.box_name == row.name)
        {
            return Err(format!(
                "Box {} still works on run {}. End it first: `ghostex cloud run --stop {}`.",
                row.name, run.id, run.id
            ));
        }
        boxes::drop_box(paths, &row)?;
        dropped.push(row.name);
    }
    Ok(json!({ "dropped": dropped }))
}

/// Turns the mark of `folder` on or off, or only reads it.
fn keep(
    paths: &GxserverPaths,
    folder: &str,
    on: Option<bool>,
    by_user: bool,
) -> store::Answer<Value> {
    let folder = std::path::Path::new(folder);
    if on == Some(false) && !by_user {
        return Err("Only the user can let this folder go to a Cloud Box again: in Settings › Projects › Cloud box, or with `ghostex cloud keep-here --off` in their own terminal.".to_string());
    }
    if let Some(on) = on {
        let marked = keep_here::mark(paths, folder, on)?;
        let boxes: Vec<String> = store::live_boxes(paths)?
            .into_iter()
            .filter(|row| {
                std::fs::canonicalize(&row.worktree).is_ok_and(|worktree| worktree == marked)
            })
            .map(|row| row.name)
            .collect();
        let kept_by = keep_here::kept_by(paths, &marked)?;
        return Ok(json!({
            "folder": keep_here::shown(&marked),
            "keepHere": kept_by.is_some(),
            "keptBy": kept_by.as_deref().map(keep_here::shown),
            "boxes": boxes,
        }));
    }
    let kept_by = keep_here::kept_by(paths, folder)?;
    Ok(json!({
        "keepHere": kept_by.is_some(),
        "keptBy": kept_by.as_deref().map(keep_here::shown),
    }))
}

fn projects(
    paths: &GxserverPaths,
    request: &CloudRunProjectParams,
    by_user: bool,
) -> store::Answer<Value> {
    if let Some(allowed) = request.allowed {
        let project = project::of_folder(request.cwd.as_deref().unwrap_or_default())?;
        if allowed {
            if store::project(paths, &project.key)?.is_none() {
                if !by_user {
                    return Err(project_ask::no_yes(paths, &project.key));
                }
                store::allow_project(paths, &project.key, &project.name)?;
            }
        } else {
            if let Some(row) = store::project(paths, &project.key)? {
                for (provider, image) in row.images {
                    let provider =
                        ghostex_gx_protocol::cloud_box::CloudProviderId::from_wire(&provider);
                    if let Ok(ops) = super::super::ops::Ops::for_provider(paths, &provider) {
                        let _ = ops.delete_snapshot(&image.id);
                    }
                }
            }
            store::forget_project(paths, &project.key)?;
        }
    }
    let rows: Vec<Value> = store::projects(paths)?
        .iter()
        .map(|row| {
            json!({
                "name": row.name,
                "folder": row.key,
                "allowedAtMs": row.allowed_at_ms,
                "savedAt": row.images.keys().collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({ "projects": rows }))
}
