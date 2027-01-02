//! The `run*` actions of `/api/cloudBoxes`.

use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ghostex_gx_cloud::boat::shell_quote;
use ghostex_gx_protocol::cloud_box::{
    CloudBoxesAction, CloudRunBox, CloudRunFolderParams, CloudRunLimitParams,
    CloudRunProjectParams, CloudRunPurposeParams, CloudRunReadParams, CloudRunStartParams,
    CloudRunsParams, RunParams,
};
use serde_json::{json, Map, Value};

use super::super::params::{blocking, typed};
use super::store::{self, now_ms, Look, Run, RunState};
use super::{boxes, guide, hold::Hold, job, limits, project, project_ask};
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
    if !crate::agentbox::cloud_boxes_enabled() {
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
            if request.confirm_public && (!by_user || by_agent) {
                return Err(told(
                    "Nothing was sent: only the user from their own terminal can pass `--confirm-public` to override the unpublished-security check."
                        .into(),
                ));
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
                    include_dirty: request.include_dirty,
                    confirm_public: request.confirm_public,
                    ..Default::default()
                },
                by_user,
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
    let (today, now) = (limits::today_ms(), now_ms());
    let boxes: Vec<CloudRunBox> = store::live_boxes(paths)?
        .iter()
        .map(|row| {
            let run = open
                .iter()
                .find(|run| run.worktree == row.worktree && run.box_name == row.name && !run.early);
            CloudRunBox {
                id: row.id.clone(),
                name: row.name.clone(),
                provider: row.provider.clone(),
                label: row.label(),
                usd_per_hour: row.size.usd_per_hour,
                project: row.project_name.clone(),
                worktree: row.worktree.clone(),
                state: boxes::state_at(row, run.is_some(), now),
                sleeps_at_ms: boxes::sleeps_at_ms(row),
                today_usd: limits::box_cost(row, today, now),
                run_id: run.map(|run| run.id.clone()),
                last_used_ms: row.last_used_ms(),
            }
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

/// Whether a request to delete means this box: one by its id, one by its name in the worktree, or all
/// of the worktree.
fn to_drop(row: &store::RunBox, worktree: &std::path::Path, request: &CloudRunsParams) -> bool {
    let named = |wanted: &Option<String>, name: &str| wanted.as_ref().is_none_or(|it| it == name);
    std::path::Path::new(&row.worktree) == worktree
        && named(&request.box_id, &row.id)
        && named(&request.box_name, &row.name)
}

/// Deletes the worktree's boxes, or the one named.
fn drop_boxes(paths: &GxserverPaths, request: &CloudRunsParams) -> store::Answer<Value> {
    let worktree = match &request.box_id {
        Some(id) => (store::live_boxes(paths)?.into_iter())
            .find(|row| row.id == *id)
            .map(|row| std::path::PathBuf::from(row.worktree))
            .ok_or("This box is gone.")?,
        None => project::of_folder(request.cwd.as_deref().unwrap_or_default())?.worktree,
    };
    let _hold = Hold::on(&worktree.to_string_lossy())?;
    let open = store::open_runs(paths)?;
    let mut dropped = Vec::new();
    for row in store::live_boxes(paths)? {
        if !to_drop(&row, &worktree, request) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use ghostex_gx_protocol::cloud_box::CloudProviderId;

    fn row(id: &str, name: &str, worktree: &str) -> store::RunBox {
        store::RunBox {
            id: id.into(),
            project_key: String::new(),
            project_name: "Cake shop".into(),
            worktree: worktree.into(),
            name: name.into(),
            size: ghostex_gx_cloud::run_box::run_sizes(&CloudProviderId::Instabox, false)[0],
            provider: CloudProviderId::Instabox,
            provider_box_id: "m-1".into(),
            root: String::new(),
            have: Default::default(),
            created_ms: 0,
            deleted_ms: None,
            uses: Vec::new(),
            awake_since_ms: 0,
            awake_until_ms: 0,
        }
    }

    #[test]
    fn one_box_of_a_project_is_deleted_by_its_id() {
        let boxes = [
            row("run-1", "main", "/shop"),
            row("run-2", "tests", "/shop"),
            row("run-3", "main", "/blog"),
        ];
        let dropped = |request: CloudRunsParams| {
            let shop = std::path::Path::new("/shop");
            (boxes.iter())
                .filter(|row| to_drop(row, shop, &request))
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>()
        };
        let by_id = CloudRunsParams {
            box_id: Some("run-2".into()),
            ..CloudRunsParams::default()
        };
        assert_eq!(dropped(by_id), ["run-2"]);
        let by_name = CloudRunsParams {
            box_name: Some("main".into()),
            ..CloudRunsParams::default()
        };
        assert_eq!(dropped(by_name), ["run-1"]);
        assert_eq!(dropped(CloudRunsParams::default()), ["run-1", "run-2"]);
    }
}
