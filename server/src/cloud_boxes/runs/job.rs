//! One command on a box, from the caller's words to its result: files up, the command, its output,
//! files back. A thread of its own does it, so nothing depends on the caller staying.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Component, Path};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use ghostex_gx_cloud::agentbox;
use ghostex_gx_cloud::run_files::holds_a_key;
use ghostex_gx_protocol::cloud_box::{CloudBoxState, CloudProviderId};

use super::published::GitHub;
use super::remote::{checksum, JobState, Remote};
use super::source::{self, Repo};
use super::store::{self, now_ms, Answer, Image, Run, RunBox, RunState};
use super::{boxes, hold::Hold, limits, project, project_ask, returned};
use crate::paths::GxserverPaths;
use crate::server::AppState;

const DEFAULT_MINUTES: u64 = 6 * 60;
const MAX_MINUTES: u64 = 12 * 60;
/// A command's text goes to the box inside one call.
const MAX_COMMAND_BYTES: usize = 30_000;
/// The log kept here; a command that prints more goes on, its output past this is dropped.
const MAX_LOG_BYTES: u64 = 256 * 1024 * 1024;
/// A command still running after this keeps its box awake by itself, with this computer or without.
const LONG_AFTER_MS: i64 = 15 * 1000;
/// How long at a time, when the caller didn't say how long it may take: a box this computer never
/// asks about again costs no more than that.
const AWAKE_MS: i64 = 60 * 60 * 1000;
/// How long a box may stay silent, past the command's own time, before the run counts as lost.
const SILENT: Duration = Duration::from_secs(3600);
/// How long a box that answers may say it still works, after it should have ended the command.
const OVERDUE: Duration = Duration::from_secs(120);

/// A run a thread works on now.
pub(super) struct Live {
    paths: GxserverPaths,
    run: Mutex<Run>,
    /// Why it should end, once someone asked.
    stop: Mutex<Option<String>>,
}

fn live_runs() -> &'static Mutex<HashMap<String, Arc<Live>>> {
    static LIVE: OnceLock<Mutex<HashMap<String, Arc<Live>>>> = OnceLock::new();
    LIVE.get_or_init(Default::default)
}

fn live(run_id: &str) -> Option<Arc<Live>> {
    live_runs()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(run_id)
        .cloned()
}

impl Live {
    fn run(&self) -> Run {
        self.run
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn change(&self, change: impl FnOnce(&mut Run)) {
        let mut run = self
            .run
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        change(&mut run);
        let _ = store::save_run(&self.paths, &run);
    }

    fn say(&self, step: String) {
        self.change(|run| run.steps.push(step));
    }

    fn stop_reason(&self) -> Option<String> {
        self.stop
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn unless_stopped(&self) -> Answer<()> {
        self.stop_reason().map_or(Ok(()), Err)
    }
}

/// The run as it is now.
pub(super) fn read(paths: &GxserverPaths, run_id: &str) -> Answer<Run> {
    if let Some(live) = live(run_id) {
        return Ok(live.run());
    }
    store::run(paths, run_id)?.ok_or_else(|| {
        format!("There is no run {run_id}. `ghostex cloud runs` lists the latest ones.")
    })
}

/// Checks everything that can refuse a run, records the project as allowed when the user runs it
/// themselves (`by_user`; an agent's needs the yes that was saved, `project_ask.rs`) and starts it.
pub(super) fn begin(state: &AppState, cwd: &str, mut run: Run, by_user: bool) -> Answer<Run> {
    let paths = &state.paths;
    let with_agentbox = run.provider.as_ref().is_some_and(agentbox::is);
    if with_agentbox {
        project::agentbox_ready(paths, run.provider.as_ref())?;
        if run.save {
            return Err("--save doesn't work with AgentBox: its box stays as it is until it wasn't used for 45 minutes.".to_string());
        }
    } else if project::connected(paths).is_empty() {
        return Err(super::guide::NOT_CONNECTED.to_string());
    }
    let mut project = project::of_folder(cwd)?;
    if run.confirm_public && !by_user {
        return Err(
            "Nothing was sent: only the user from their own terminal can pass `--confirm-public` to override the unpublished-security check."
                .to_string(),
        );
    }
    let _ = project::check_upload_safety(&project, run.include_dirty, run.confirm_public)?;
    let look = run
        .look
        .iter()
        .flat_map(|look| look.url.iter().chain(&look.steps));
    if std::iter::once(&run.command)
        .chain(look)
        .any(|text| holds_a_key(text.as_bytes()))
    {
        return Err("Nothing was sent: the command holds what looks like a real key, and keys stay on this computer.".to_string());
    }
    if run.command.len() > MAX_COMMAND_BYTES {
        return Err(
            "The command is too long. Put it in a script in the project and run that.".to_string(),
        );
    }
    for path in &run.get {
        let path = Path::new(path);
        if path.as_os_str().is_empty()
            || !path
                .components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
        {
            return Err(
                "--get takes files and folders inside the folder you run this from.".to_string(),
            );
        }
    }
    run.box_name = match run.box_name.trim() {
        "" => "main".to_string(),
        name if name.len() <= 30 && name.chars().all(|c| c.is_alphanumeric() || c == '-') => {
            name.to_string()
        }
        _ => return Err("A box name is letters, numbers and dashes, at most 30.".to_string()),
    };
    run.worktree = project.worktree.to_string_lossy().into_owned();
    // Until the run is saved: two can't take one box, and no clean-up ends the box under it.
    let _hold = Hold::on(&run.worktree)?;
    if let Some(busy) = store::open_runs(paths)?.into_iter().find(|other| {
        other.worktree == run.worktree && other.box_name == run.box_name && !other.early
    }) {
        return Err(format!(
            "This box is busy with run {} (`{}`). Watch it with `ghostex cloud run --follow {}`, end it with `--stop {}`, or run this on a second box beside it with `--box <name>`.",
            busy.id,
            short(&busy.command),
            busy.id,
            busy.id
        ));
    }
    if with_agentbox {
        project = project::at_agentbox(paths, project, run.provider.as_ref())?;
    } else {
        super::super::spend::check_cap(state).map_err(|error| error.message)?;
        limits::check(paths, false)?;
    }
    if store::project(paths, &project.key)?.is_none() && !by_user {
        return Err(project_ask::no_yes(paths, &project.key));
    }
    store::allow_project(paths, &project.key, &project.name)?;
    run.id = format!("r{}", &uuid::Uuid::new_v4().simple().to_string()[..6]);
    run.project_key = project.key;
    run.project_name = project.name;
    run.folder = project.folder;
    run.planned = run.max_minutes != 0;
    run.max_minutes = match run.max_minutes {
        0 => DEFAULT_MINUTES,
        minutes => minutes.min(MAX_MINUTES),
    };
    run.started_ms = now_ms();
    store::save_run(paths, &run)?;
    spawn(paths, run.clone());
    Ok(run)
}

/// Makes the folder's box ready, with the project's files on it, before anyone asks for a command:
/// the user sent a new chat with Cloud Box picked, which is also their yes for the project
/// (`draft_cloud_box.rs`). A first command that comes meanwhile waits for it (`after_early`).
pub(crate) fn begin_early(
    state: &AppState,
    cwd: &str,
    provider: Option<CloudProviderId>,
) -> Answer<()> {
    let paths = &state.paths;
    let project = project::of_folder(cwd)?;
    // Refuse unpublished security work before recording project permission, while allowing
    // ordinary dirty checkouts to record the user's Cloud Box yes before refusing early upload.
    let _ = project::check_security_work_only(&project)?;
    if project::connected(paths).is_empty() {
        return Err(super::guide::NOT_CONNECTED.to_string());
    }
    if provider.as_ref().is_some_and(agentbox::is) {
        return Err("Sending the chat is no yes for AgentBox: it asks with a card.".to_string());
    }
    store::allow_project(paths, &project.key, &project.name)?;
    let _ = project::check_upload_safety(&project, false, false)?;
    super::super::spend::check_cap(state).map_err(|error| error.message)?;
    limits::check(paths, false)?;
    let mut run = Run {
        id: format!("r{}", &uuid::Uuid::new_v4().simple().to_string()[..6]),
        project_key: project.key,
        project_name: project.name,
        worktree: project.worktree.to_string_lossy().into_owned(),
        folder: project.folder,
        box_name: "main".to_string(),
        started_ms: now_ms(),
        early: true,
        ..Default::default()
    };
    let _hold = Hold::on(&run.worktree)?;
    let ours = |worktree: &str, name: &str| worktree == run.worktree && name == run.box_name;
    if store::open_runs(paths)?
        .iter()
        .any(|other| ours(&other.worktree, &other.box_name))
    {
        return Ok(());
    }
    // A folder that has its box keeps it, whichever service it is at.
    let has_box = store::live_boxes(paths)?
        .iter()
        .any(|row| ours(&row.worktree, &row.name) && !agentbox::is(&row.provider));
    run.provider = provider.filter(|_| !has_box);
    store::save_run(paths, &run)?;
    spawn(paths, run);
    Ok(())
}

/// Waits while the run's box is being made ready early.
fn after_early(live: &Live) -> Answer<()> {
    let run = live.run();
    let mut said = false;
    loop {
        let starting = live_runs()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
            .map(|other| other.run())
            .any(|other| {
                other.early && other.worktree == run.worktree && other.box_name == run.box_name
            });
        if !starting {
            return Ok(());
        }
        if !said {
            live.say("The box is already starting.".to_string());
            said = true;
        }
        live.unless_stopped()?;
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// The first line of a command, for a sentence.
pub(super) fn short(command: &str) -> String {
    let line = command.lines().next().unwrap_or_default();
    let cut: String = line.chars().take(80).collect();
    if cut.len() < command.len() {
        format!("{cut}…")
    } else {
        cut
    }
}

fn spawn(paths: &GxserverPaths, run: Run) {
    let id = run.id.clone();
    let live = Arc::new(Live {
        paths: paths.clone(),
        run: Mutex::new(run),
        stop: Mutex::new(None),
    });
    live_runs()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(id.clone(), live.clone());
    std::thread::spawn(move || {
        let worked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&live)));
        let problem = match worked {
            Ok(Ok(())) => None,
            Ok(Err(message)) => Some(message),
            Err(_) => Some("Ghostex had a problem with this run.".to_string()),
        };
        boxes::rest(&live.paths, &live.run());
        live.change(|run| {
            if let Some(problem) = problem {
                run.why = Some(problem);
            }
            run.ended_ms = Some(now_ms());
            run.state = RunState::Ended;
        });
        let ended_run = live.run();
        if !ended_run.early {
            notify_coordinators_cloud_run_ended(&live.paths, &ended_run);
        }
        live_runs()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&id);
    });
}

fn canonical_worktree_top(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(worktree) = project::worktree_of_folder(trimmed) {
        let top = std::fs::canonicalize(&worktree).unwrap_or(worktree);
        return Some(
            top.to_string_lossy()
                .trim_end_matches(['/', '\\'])
                .to_string(),
        );
    }
    let resolved = std::fs::canonicalize(trimmed)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| trimmed.to_string());
    let norm = resolved.trim().trim_end_matches(['/', '\\']).to_string();
    (!norm.is_empty()).then_some(norm)
}

/// The [`canonical_worktree_top`] of each folder that one notice looks at.
///
/// CDXC:Coordinators 2026-12-30 WHY:
/// Each lookup is several git processes, and every run that ended looked up the folder of every
/// thread of every open work item, mostly the same few folders: up to 16,000 git processes a minute
/// on a computer with many coordinators, bursts of seconds each. A notice asks once per folder, and
/// only for the items whose answer depends on it.
#[derive(Default)]
struct WorktreeTops(HashMap<String, Option<String>>);

impl WorktreeTops {
    fn of(&mut self, raw: &str) -> Option<String> {
        if let Some(known) = self.0.get(raw) {
            return known.clone();
        }
        let top = canonical_worktree_top(raw);
        self.0.insert(raw.to_string(), top.clone());
        top
    }
}

/// Returns `(canonical_worktree_top, recorded_worktree)` for a local thread.
///
/// `recorded_worktree` is `true` only when Ghostex recorded a worktree marker for the session
/// (`read_worktree_session_marker`), which scopes bare `--on cloud` waits strictly to that
/// worktree. A plain start folder (`cwd`) still matches directly (including subfolders and
/// symlinks), but leaves the project fallback enabled when the thread created its own worktree
/// manually.
fn thread_worktree_info(
    repo: &crate::domain::DomainRepository,
    thread_rows: &[serde_json::Value],
    wt: &crate::coordinators::WorkThread,
    tops: &mut WorktreeTops,
) -> Option<(String, bool)> {
    if !wt.server_id.is_empty() {
        return None;
    }
    if let Some(session) = repo
        .get_session(&wt.project_id, &wt.session_id)
        .ok()
        .flatten()
    {
        if let Some(marker) = crate::worktree_sessions::read_worktree_session_marker(&session) {
            return tops.of(&marker.path).map(|path| (path, true));
        }
        let cwd = session.get("cwd").and_then(|v| v.as_str())?;
        return tops.of(cwd).map(|path| (path, false));
    }
    thread_rows.iter().find_map(|row| {
        if row["projectId"].as_str() == Some(wt.project_id.as_str())
            && row["sessionId"].as_str() == Some(wt.session_id.as_str())
            && row["serverId"].as_str().unwrap_or("") == wt.server_id.as_str()
        {
            let raw = row["worktreePath"].as_str()?;
            let recorded = row
                .get("branch")
                .and_then(|v| v.as_str())
                .is_some_and(|b| !b.trim().is_empty());
            tops.of(raw).map(|path| (path, recorded))
        } else {
            None
        }
    })
}

/// Wakes any v2 coordinator whose open work item was waiting on this cloud run (`--on cloud:<id>`
/// or `--on cloud`) or whose open item's thread worktree matches `run.worktree` when the run failed
/// (CDXC:Coordinators 2026-12-27 WK-2).
fn notify_coordinators_cloud_run_ended(paths: &GxserverPaths, run: &Run) {
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        return;
    };
    notify_coordinators_cloud_run_ended_in_db(&db, run, crate::coordinators::cached_thread_rows);
}

fn notify_coordinators_cloud_run_ended_in_db(
    db: &rusqlite::Connection,
    run: &Run,
    thread_rows_for: impl Fn(&crate::coordinators::SessionKey) -> Vec<serde_json::Value>,
) {
    let v2_keys = crate::coordinators::v2_coordinator_keys(db);
    if v2_keys.is_empty() {
        return;
    }
    let failed = run.why.is_some() || run.exit_code.is_some_and(|code| code != 0);
    let status_line = if let Some(why) = run.why.as_deref() {
        format!("failed ({why})")
    } else if let Some(code) = run.exit_code {
        if code == 0 {
            "finished (exit 0)".to_string()
        } else {
            format!("failed (exit {code})")
        }
    } else {
        "ended".to_string()
    };
    let mut tops = WorktreeTops::default();
    let repo = crate::domain::DomainRepository::new(db, "");
    let mut woke_any = false;
    let mut explicit_projects: std::collections::HashSet<String> = std::collections::HashSet::new();
    for coord_key in v2_keys {
        let Ok(items) = crate::coordinators::list_work_items(db, &coord_key) else {
            continue;
        };
        let thread_rows = thread_rows_for(&coord_key);
        let project_match = std::cell::OnceCell::new();
        let project_matches_run = || {
            *project_match.get_or_init(|| {
                repo.get_project(&coord_key.0)
                    .ok()
                    .flatten()
                    .and_then(|p| p.get("path").and_then(|v| v.as_str()).map(str::to_string))
                    .and_then(|path| project::of_folder(&path).ok())
                    .is_some_and(|proj| !run.project_key.is_empty() && proj.key == run.project_key)
            })
        };
        let mut matched_items: Vec<String> = Vec::new();
        for item in &items {
            if item.dropped_at.is_some() || item.finished_at.is_some() || item.status == "finished"
            {
                continue;
            }
            let explicit_id_wait = item.waits.iter().any(|w| {
                w.over.is_empty()
                    && crate::coordinators::parse_targeted_external_wait(&w.on)
                        .is_some_and(|(kind, tid, _)| kind == "cloud" && tid == run.id)
            });
            let has_open_bare_cloud_wait = item.waits.iter().any(|w| {
                w.over.is_empty() && crate::coordinators::wait_event(&w.on) == Some("cloud")
            });
            let mut item_has_recorded_worktree = false;
            let mut worktree_match = false;
            // Where the threads work only matters to a bare wait and to a run that failed.
            let asks_where = has_open_bare_cloud_wait || failed;
            for wt in item.threads.iter().filter(|_| asks_where) {
                if !wt.server_id.is_empty() {
                    item_has_recorded_worktree = true;
                    continue;
                }
                if let Some((wt_top, recorded_worktree)) =
                    thread_worktree_info(&repo, &thread_rows, wt, &mut tops)
                {
                    if recorded_worktree {
                        item_has_recorded_worktree = true;
                    }
                    if tops.of(&run.worktree).as_deref() == Some(wt_top.as_str()) {
                        worktree_match = true;
                    }
                }
            }
            // Match bare `--on cloud` by the item's own worktree; fall back to the project when
            // none of the item's threads has a Ghostex-recorded worktree marker (so plain-cwd
            // threads that create their own worktree still wake, while dedicated worktree threads
            // stay isolated from unrelated runs).
            let bare_cloud_wait = has_open_bare_cloud_wait
                && (worktree_match || (!item_has_recorded_worktree && project_matches_run()));
            if explicit_id_wait || bare_cloud_wait {
                let _ = crate::coordinators::settle_cloud_wait_on_item(
                    db,
                    &coord_key,
                    item.number,
                    &run.id,
                    bare_cloud_wait,
                );
            }
            if explicit_id_wait {
                explicit_projects.insert(coord_key.0.clone());
            }
            if explicit_id_wait || bare_cloud_wait || (failed && worktree_match) {
                matched_items.push(format!("{} (\"{}\")", item.reference(), item.title));
            }
        }
        if matched_items.is_empty() {
            continue;
        }
        let cmd_preview = short(&run.command);
        let message = format!(
            "Ghostex cloud run {} {status_line} for {} (`{cmd_preview}`). Check the run result and continue, retry, or update the item.",
            run.id,
            matched_items.join(", "),
        );
        crate::server::enqueue_active_send(
            db,
            crate::server::PendingActiveSend {
                target: coord_key.clone(),
                remote_server_id: None,
                message,
                request_id: format!("cloud-run-ended:{}:{}", coord_key.1, run.id),
                scope_sync: None,
            },
        );
        woke_any = true;
    }
    for project_id in explicit_projects {
        let _ = crate::coordinators::record_cloud_run_delivered(db, &project_id, &run.id);
    }
    if woke_any {
        crate::coordinators::thread_card_changed();
    }
}

/// Takes up the runs a restart of gxserver left behind.
pub(super) fn resume_open(paths: &GxserverPaths) {
    for mut run in store::open_runs(paths).unwrap_or_default() {
        if live(&run.id).is_some() {
            continue;
        }
        if run.state == RunState::Preparing && run.launched {
            run.state = RunState::Running;
        }
        if run.state == RunState::Preparing {
            boxes::rest(paths, &run);
            run.state = RunState::Ended;
            run.ended_ms = Some(now_ms());
            run.why = Some("Ghostex restarted before the command began. Run it again.".to_string());
            let _ = store::save_run(paths, &run);
            if !run.early {
                notify_coordinators_cloud_run_ended(paths, &run);
            }
        } else {
            spawn(paths, run);
        }
    }
}

fn work(live: &Live) -> Answer<()> {
    let paths = &live.paths;
    let run = live.run();
    if run.early {
        return fill(live).map(|_| ());
    }
    let (row, remote) = if run.state == RunState::Preparing {
        after_early(live)?;
        prepare(live)?
    } else {
        let row = store::live_boxes(paths)?
            .into_iter()
            .find(|row| Some(&row.id) == run.box_id.as_ref())
            .ok_or("The box is gone.")?;
        let remote = boxes::remote(paths, &row)?;
        (row, remote)
    };
    if live.run().state != RunState::Fetching {
        follow(live, &row, &remote)?;
        live.change(|run| run.state = RunState::Fetching);
    }
    let run = live.run();
    if run.why.is_none() && (run.look.is_some() || !run.get.is_empty()) {
        fetch(live, &run, &remote)?;
    }
    if run.save && run.exit_code == Some(0) {
        save(live, &run, &row, &remote);
    } else if run.save {
        live.say("The box wasn't saved, since the command didn't succeed.".to_string());
    }
    Ok(())
}

/// Gets the box ready and the project's files on it.
fn fill(live: &Live) -> Answer<(RunBox, Remote)> {
    let paths = &live.paths;
    let run = live.run();
    // Re-enforce upload safety right before collecting files so edits made after `begin` cannot
    // sneak embargoed work, security-boundary changes, or dirty shared-main edits into the upload.
    let current_project = project::of_folder(&run.worktree)?;
    let dirty =
        project::check_upload_safety(&current_project, run.include_dirty, run.confirm_public)?;
    if !dirty.is_empty() {
        live.say(format!(
            "Uploading {} uncommitted file{}: {}.",
            dirty.len(),
            if dirty.len() == 1 { "" } else { "s" },
            some_of(&dirty)
        ));
    }
    let kept = kept_files(paths, &run.worktree);
    let (ready, files) = std::thread::scope(|scope| {
        let files = scope.spawn(|| {
            source::collect(
                Path::new(&run.worktree),
                &kept,
                run.confirm_public,
                &GitHub::default(),
            )
        });
        let ready = boxes::ready(paths, &run, &|step| live.say(step));
        (ready, files.join())
    });
    let (mut row, remote) = ready?;
    live.change(|run| {
        run.box_id = Some(row.id.clone());
        run.provider = Some(row.provider.clone());
    });
    row = store::change_box(paths, &row.id, |row| {
        if !matches!(row.uses.last(), Some((_, None))) {
            row.uses.push((now_ms(), None));
        }
    })?;
    let files = files.map_err(|_| "Ghostex couldn't read the project's files.".to_string())??;
    live.unless_stopped()?;
    let sent = send(&remote, &row, &files.repos)?;
    let bytes: usize = sent.iter().map(|(_, _, bytes)| bytes).sum();
    row = store::change_box(paths, &row.id, |row| {
        for (folder, have, _) in sent {
            row.have.insert(folder, have);
        }
    })?;
    if bytes > 0 {
        live.say(format!("Sent {} of files.", size_text(bytes)));
    }
    if !files.left_out.is_empty() {
        live.say(format!(
            "Stayed on this computer: {}.",
            some_of(&files.left_out)
        ));
    }
    if std::fs::read_to_string(Path::new(&run.worktree).join(".gitattributes"))
        .is_ok_and(|text| text.contains("filter=lfs"))
    {
        live.say("Files in Git LFS are only placeholders on the box.".to_string());
    }
    Ok((row, remote))
}

/// Gets the box ready and the files on it, and starts the command.
fn prepare(live: &Live) -> Answer<(RunBox, Remote)> {
    let (row, remote) = fill(live)?;
    let run = live.run();
    live.unless_stopped()?;
    live.change(|run| run.launched = true);
    let seconds = run.max_minutes * 60;
    match &run.look {
        None => remote.start(&run.id, &run.folder, seconds, &run.command, None)?,
        Some(look) => remote.start(
            &run.id,
            &run.folder,
            seconds,
            &super::endpoint::look_command(&remote.root, &run.id, look),
            Some(run.command.as_str()).filter(|command| !command.is_empty()),
        )?,
    }
    // Whoever stops it from here on tells the box; one who came before this only left word.
    live.change(|run| run.state = RunState::Running);
    if live.stop_reason().is_some() {
        remote.stop(&run.id)?;
    }
    Ok((row, remote))
}

/// Where a worktree's files are collected; kept between runs so only changes are read again.
pub(super) fn kept_files(paths: &GxserverPaths, worktree: &str) -> std::path::PathBuf {
    let name = checksum(worktree.as_bytes())[..16].to_string();
    store::root_dir(paths).join("trees").join(name)
}

fn size_text(bytes: usize) -> String {
    match bytes {
        0..=999_999 => format!("{} KB", bytes.div_ceil(1000)),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

fn some_of(names: &[String]) -> String {
    let shown = names.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
    match names.len().saturating_sub(8) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

type Sent = (String, Vec<String>, usize);

/// Puts every repository's files on the box: the project first, its submodules side by side after.
fn send(remote: &Remote, row: &RunBox, repos: &[Repo]) -> Answer<Vec<Sent>> {
    let Some((first, rest)) = repos.split_first() else {
        return Ok(Vec::new());
    };
    let mut sent = vec![send_repo(remote, row, first)?];
    for group in rest.chunks(6) {
        let answers: Vec<_> = std::thread::scope(|scope| {
            let threads: Vec<_> = group
                .iter()
                .map(|repo| scope.spawn(move || send_repo(remote, row, repo)))
                .collect();
            threads
                .into_iter()
                .map(|thread| {
                    thread
                        .join()
                        .unwrap_or_else(|_| Err("Sending a submodule failed.".to_string()))
                })
                .collect()
        });
        for answer in answers {
            sent.push(answer?);
        }
    }
    Ok(sent)
}

/// `have` of a repository is the pushed commit the box got by itself (empty when it can't) and the
/// last files it was sent.
fn send_repo(remote: &Remote, row: &RunBox, repo: &Repo) -> Answer<Sent> {
    let had = row.have.get(&repo.folder);
    let (old_base, old_files) = match had.map(Vec::as_slice) {
        Some([base, files]) => (Some(base.as_str()), Some(files.clone())),
        _ => (None, None),
    };
    let base = match &repo.base {
        Some(base) if old_base == Some(&base.commit) => Some(base.commit.clone()),
        // A box that couldn't read the project's address before can't now.
        Some(base) if old_base != Some("") => base
            .address
            .as_ref()
            .filter(|address| remote.base(&repo.folder, address, &base.commit))
            .map(|_| base.commit.clone()),
        _ => None,
    };
    let mut bytes = 0;
    if old_files.as_ref() != Some(&repo.commit) {
        let have: Vec<String> = base.iter().cloned().chain(old_files).collect();
        let pack = repo.pack(&have)?;
        bytes = pack.len();
        remote.push(&format!("in/{}", repo.commit), &pack)?;
    }
    remote
        .take(&repo.folder, &repo.commit, base.as_deref())
        .map_err(|error| {
            format!("{error}\nIf this stays, `ghostex cloud drop` deletes the box and the next run starts a fresh one.")
        })?;
    Ok((
        repo.folder.clone(),
        vec![base.unwrap_or_default(), repo.commit.clone()],
        bytes,
    ))
}

/// The box's folder in the output, as the folder on this computer: file names an agent can open.
struct LocalNames {
    from: Vec<u8>,
    to: Vec<u8>,
    held: Vec<u8>,
}

impl LocalNames {
    /// `bytes` with the names replaced. Keeps the start of a name that isn't complete yet.
    fn feed(&mut self, bytes: &[u8], last: bool) -> Vec<u8> {
        let mut text = std::mem::take(&mut self.held);
        text.extend_from_slice(bytes);
        let mut out = Vec::with_capacity(text.len());
        let mut at = 0;
        while at < text.len() {
            let rest = &text[at..];
            if rest.starts_with(&self.from) {
                out.extend_from_slice(&self.to);
                at += self.from.len();
            } else if !last && rest.len() < self.from.len() && self.from.starts_with(rest) {
                self.held = rest.to_vec();
                break;
            } else {
                out.push(text[at]);
                at += 1;
            }
        }
        out
    }
}

fn follow(live: &Live, row: &RunBox, remote: &Remote) -> Answer<()> {
    let run = live.run();
    let dir = store::run_dir(&live.paths, &run.id);
    std::fs::create_dir_all(&dir).map_err(|error| format!("Couldn't keep the output: {error}"))?;
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("log"))
        .map_err(|error| format!("Couldn't keep the output: {error}"))?;
    let mut names = LocalNames {
        from: format!("{}/work", remote.root).into_bytes(),
        to: run.worktree.clone().into_bytes(),
        held: Vec::new(),
    };
    let (mut seen, mut failures) = (run.seen, 0_u64);
    let latest_end_ms = run.started_ms + (run.max_minutes as i64 + 10) * 60_000;
    let (mut awake_until, mut ask_again) = (row.awake_until_ms, 0);
    let mut silent_since = None;
    // What runs in the box can change what it answers, so this side ends by itself too.
    let mut overdue_since = None;
    loop {
        let asked = std::time::Instant::now();
        let followed = match remote.follow(&run.id, seen, 15) {
            Ok(followed) => followed,
            Err(error) => {
                failures += 1;
                let since = *silent_since.get_or_insert_with(std::time::Instant::now);
                match remote.ops.get(&remote.target) {
                    Ok(None) => {
                        return Err("The box is gone. Run the command again to start a new one."
                            .to_string())
                    }
                    // Its time awake was over before this computer came back; the command waits
                    // where it was.
                    Ok(Some(machine)) if machine.state != CloudBoxState::Running => {
                        let _ = remote.ops.resume(&remote.target, &machine.state);
                    }
                    _ => {}
                }
                if now_ms() > latest_end_ms && since.elapsed() > SILENT {
                    return Err(format!("The box stopped answering: {error}"));
                }
                // This computer may be offline; the command goes on without it.
                std::thread::sleep(Duration::from_secs((failures * 2).min(30)));
                continue;
            }
        };
        failures = 0;
        silent_since = None;
        seen += followed.bytes.len() as u64;
        let whole = seen >= followed.size;
        let over = whole && !matches!(followed.state, JobState::Running);
        let text = names.feed(&followed.bytes, over);
        if !text.is_empty() && !live.run().log_cut {
            let lost = if log.metadata().is_ok_and(|log| log.len() >= MAX_LOG_BYTES) {
                Some(
                    "It printed more than Ghostex keeps, so the rest of its output isn't here."
                        .to_string(),
                )
            } else {
                log.write_all(&text).err().map(|error| {
                    format!("This computer couldn't save all of its output ({error}), so the rest of it isn't here.")
                })
            };
            if let Some(lost) = lost {
                live.change(|run| {
                    run.log_cut = true;
                    run.steps.push(lost);
                });
            }
        }
        let held = names.held.len() as u64;
        if !followed.bytes.is_empty() {
            live.change(|run| run.seen = seen - held);
        }
        match followed.state {
            JobState::Ended { code, why } if whole => {
                live.change(|run| {
                    run.exit_code = Some(code);
                    run.why = match why.as_str() {
                        "ended" => None,
                        "stopped" => Some(live.stop_reason().unwrap_or(why)),
                        _ => Some(why),
                    };
                });
                return Ok(());
            }
            JobState::Gone if whole => {
                if let Some(reason) = live.stop_reason() {
                    live.change(|run| run.why = Some(reason));
                    return Ok(());
                }
                return Err(
                    "The command is gone: the box restarted, or it never began. Run it again."
                        .to_string(),
                );
            }
            // The one who asked couldn't reach the box.
            JobState::Running if live.stop_reason().is_some() => {
                let _ = remote.stop(&run.id);
            }
            _ => {}
        }
        let now = now_ms();
        let late = now > latest_end_ms && matches!(followed.state, JobState::Running);
        if live.stop_reason().is_some() || late {
            let since = *overdue_since.get_or_insert_with(std::time::Instant::now);
            if since.elapsed() > OVERDUE {
                let why = live.stop_reason().unwrap_or("late".to_string());
                live.change(|run| run.why = Some(why));
                return Ok(());
            }
        }
        if followed.bytes.is_empty() && asked.elapsed() < Duration::from_millis(200) {
            std::thread::sleep(Duration::from_millis(500));
        }
        let until = if run.planned {
            latest_end_ms
        } else {
            latest_end_ms.min(now + AWAKE_MS)
        };
        if now - run.started_ms > LONG_AFTER_MS
            && now > ask_again
            && awake_until < until
            && (run.planned || awake_until - now < AWAKE_MS / 2)
        {
            if boxes::keep_awake(&live.paths, row, Some(until)) {
                awake_until = until;
            }
            ask_again = now + 60_000;
        }
    }
}

/// Brings the asked files (or a look's pictures) to this computer, into the run's own folder. The
/// caller's own process puts them where it wants them, with the caller's own rights.
fn fetch(live: &Live, run: &Run, remote: &Remote) -> Answer<()> {
    let dir = store::run_dir(&live.paths, &run.id);
    let into = dir.join("files");
    std::fs::create_dir_all(&into).map_err(|error| error.to_string())?;
    let packed = dir.join("files.tgz");
    let (some, missing) = remote.files(&run.id, &run.folder, &run.get, &packed)?;
    let mut files = Vec::new();
    if some {
        let shots = ["shots".to_string()];
        let wanted = if run.look.is_some() {
            &shots[..]
        } else {
            &run.get[..]
        };
        let unpacked = returned::unpack(&packed, &into, wanted);
        let _ = std::fs::remove_file(&packed);
        let (asked, others) = unpacked?;
        files = asked;
        if others > 0 {
            live.say(format!(
                "Left out {others} files and folders that weren't asked for or can't come back."
            ));
        }
    }
    if !missing.is_empty() {
        live.say(format!("Not on the box: {}.", some_of(&missing)));
    }
    if run.look.is_some() {
        // Where agents keep the images they show, so a picture can be linked from a reply as it is.
        let images = live.paths.app_data_dir.join("i");
        std::fs::create_dir_all(&images).map_err(|error| error.to_string())?;
        for file in &mut files {
            let name = file.rsplit('/').next().unwrap_or(file.as_str());
            let picture = images.join(format!("cloud-{}-{name}", run.id));
            // A copy: the two folders may be on different disks.
            std::fs::copy(into.join(&*file), &picture)
                .map_err(|error| format!("Couldn't save the picture {name}: {error}"))?;
            *file = picture.to_string_lossy().into_owned();
        }
    }
    live.change(|run| run.files = files);
    Ok(())
}

/// Saves the box as the project's starting point, in place of the last one at this service.
fn save(live: &Live, run: &Run, row: &RunBox, remote: &Remote) {
    live.say("Saving the box as this project's starting point.".to_string());
    let saved = (|| -> Answer<Image> {
        let id = format!("run{}", &uuid::Uuid::new_v4().simple().to_string()[..9]);
        let mut snapshot = remote.ops.create_snapshot(
            &remote.target,
            &id,
            &format!("{} for cloud runs", run.project_name),
            &super::super::time::now_iso(),
        )?;
        let id = snapshot.provider_snapshot_id.clone();
        let began = std::time::Instant::now();
        while snapshot.status != "ready" {
            if snapshot.status == "failed" || began.elapsed() > Duration::from_secs(900) {
                return Err(snapshot
                    .error
                    .unwrap_or_else(|| "it didn't finish".to_string()));
            }
            std::thread::sleep(Duration::from_secs(3));
            snapshot = remote.ops.get_snapshot(&id)?.ok_or("the service lost it")?;
        }
        let have = store::live_boxes(&live.paths)?
            .into_iter()
            .find(|found| found.id == row.id)
            .map(|found| found.have)
            .unwrap_or_default();
        Ok(Image {
            id,
            root: row.root.clone(),
            have,
            saved_at_ms: now_ms(),
        })
    })();
    match saved {
        Ok(image) => {
            let mut allowed = match store::project(&live.paths, &run.project_key) {
                Ok(Some(allowed)) => allowed,
                _ => return,
            };
            let old = allowed
                .images
                .insert(row.provider.as_str().to_string(), image);
            if store::save_project(&live.paths, &allowed).is_ok() {
                if let Some(old) = old {
                    let _ = remote.ops.delete_snapshot(&old.id);
                }
                live.say("Saved. New boxes for this project start from it.".to_string());
            }
        }
        Err(error) => live.say(format!("The box wasn't saved: {error}.")),
    }
}

/// Ends a run. `reason` is what its caller reads.
pub(super) fn stop(paths: &GxserverPaths, run_id: &str, reason: &str) -> Answer<()> {
    let Some(live) = live(run_id) else {
        return read(paths, run_id).map(|_| ());
    };
    *live
        .stop
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(reason.to_string());
    // Read after the word is left, so a command that begins now is stopped by one of the two.
    let run = live.run();
    if run.state == RunState::Running {
        let row = store::live_boxes(paths)?
            .into_iter()
            .find(|row| Some(&row.id) == run.box_id.as_ref())
            .ok_or("The box is gone.")?;
        boxes::remote(paths, &row)?.stop(run_id)?;
    }
    Ok(())
}

#[cfg(test)]
mod cloud_wait_tests {
    use super::*;
    use crate::coordinators::{
        list_work_items, mark_coordinator_v2, work_value, write_work_item, SessionKey, WorkItem,
        WorkThread, WorkWait,
    };
    use serde_json::json;
    use std::process::Command;

    fn run_git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("git command");
        assert!(
            status.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&status.stderr)
        );
    }

    fn pending_send_message(
        db: &rusqlite::Connection,
        session_id: &str,
        run_id: &str,
    ) -> Option<String> {
        let key = format!("coordinatorActiveSend:cloud-run-ended:{session_id}:{run_id}");
        let raw: String = db
            .query_row(
                "SELECT value FROM metadata WHERE key = ?1",
                rusqlite::params![key],
                |row| row.get(0),
            )
            .ok()?;
        let parsed: serde_json::Value = serde_json::from_str(&raw).ok()?;
        parsed
            .get("send")
            .and_then(|s| s.get("message"))
            .and_then(|m| m.as_str())
            .map(str::to_string)
    }

    fn ended_run(id: &str, project_key: &str, worktree: &Path) -> Run {
        Run {
            id: id.to_string(),
            project_key: project_key.to_string(),
            project_name: "demo".to_string(),
            worktree: worktree.to_string_lossy().into_owned(),
            box_name: "main".to_string(),
            command: "cargo test".to_string(),
            state: RunState::Ended,
            exit_code: Some(0),
            ..Run::default()
        }
    }

    fn insert_session(
        db: &rusqlite::Connection,
        session_id: &str,
        cwd: &Path,
        worktree_marker: Option<(&str, &Path)>,
    ) {
        let runtime_settings = match worktree_marker {
            Some((branch, wt_path)) => json!({
                "worktreeSession": {
                    "branch": branch,
                    "createdAt": "2026-12-28T00:00:00Z",
                    "initialTitle": session_id,
                    "path": wt_path.to_string_lossy(),
                }
            }),
            None => json!({}),
        };
        db.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, cwd, lifecycleState, \
             providerStateJson, zmxName, runtimeSettingsJson, createdAt, updatedAt) \
             VALUES ('P1', ?1, 'agent', ?1, ?2, 'running', '{}', ?3, ?4, 'x', 'x')",
            rusqlite::params![
                session_id,
                cwd.to_string_lossy().as_ref(),
                format!("z-{session_id}"),
                runtime_settings.to_string(),
            ],
        )
        .unwrap();
    }

    #[test]
    fn bare_cloud_wait_matches_item_worktree_and_never_wakes_unrelated_items_or_repeats() {
        let temp = tempfile::tempdir().expect("tempdir");
        let main_repo = temp.path().join("repo");
        std::fs::create_dir_all(&main_repo).unwrap();
        run_git(&main_repo, &["init", "-b", "main"]);
        run_git(&main_repo, &["config", "user.email", "test@example.com"]);
        run_git(&main_repo, &["config", "user.name", "Test"]);
        std::fs::write(main_repo.join("README.md"), "hello\n").unwrap();
        run_git(&main_repo, &["add", "README.md"]);
        run_git(&main_repo, &["commit", "-m", "init"]);

        let wt_a = temp.path().join("wt-a");
        let wt_b = temp.path().join("wt-b");
        let wt_c = temp.path().join("wt-c");
        run_git(
            &main_repo,
            &["worktree", "add", "-b", "branch-a", wt_a.to_str().unwrap()],
        );
        run_git(
            &main_repo,
            &["worktree", "add", "-b", "branch-b", wt_b.to_str().unwrap()],
        );
        run_git(
            &main_repo,
            &["worktree", "add", "-b", "branch-c", wt_c.to_str().unwrap()],
        );
        let wt_b_sub = wt_b.join("packages").join("sub");
        std::fs::create_dir_all(&wt_b_sub).unwrap();

        // One notice asks git about a folder once: the answer stands though git could not give it
        // a second time.
        let mut tops = WorktreeTops::default();
        let sub = wt_b_sub.to_string_lossy();
        let first = tops.of(&sub);
        assert_eq!(first, canonical_worktree_top(wt_b.to_str().unwrap()));
        std::fs::rename(wt_b.join(".git"), wt_b.join(".git-away")).unwrap();
        assert_eq!(tops.of(&sub), first);
        assert_ne!(canonical_worktree_top(&sub), first);
        std::fs::rename(wt_b.join(".git-away"), wt_b.join(".git")).unwrap();

        let proj = project::of_folder(main_repo.to_str().unwrap()).expect("project info");
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        crate::storage::run_gxserver_migrations(&mut db).unwrap();
        db.execute(
            "INSERT INTO projects (projectId, name, path, createdAt, updatedAt) VALUES ('P1', 'Demo', ?1, 'x', 'x')",
            rusqlite::params![main_repo.to_string_lossy().as_ref()],
        )
        .unwrap();

        insert_session(&db, "TA_CW", &wt_a, Some(("branch-a", &wt_a)));
        insert_session(&db, "TB_CW", &wt_b, Some(("branch-b", &wt_b)));
        insert_session(&db, "TMAIN_CW", &main_repo, None);
        insert_session(&db, "TSUB_CW", &wt_b_sub, None);

        let coord: SessionKey = ("P1".into(), "G_CLOUD_WAIT_TEST".into());
        mark_coordinator_v2(&db, &coord).unwrap();

        let now = chrono::Utc::now().to_rfc3339();
        let make_bare_wait = || WorkWait {
            on: "cloud".into(),
            until: String::new(),
            since: now.clone(),
            every: String::new(),
            over: String::new(),
        };
        write_work_item(
            &db,
            &coord,
            &WorkItem {
                number: 1,
                title: "Item A".into(),
                status: "waiting".into(),
                threads: vec![WorkThread {
                    server_id: String::new(),
                    project_id: "P1".into(),
                    session_id: "TA_CW".into(),
                }],
                waits: vec![make_bare_wait()],
                ..WorkItem::default()
            },
        )
        .unwrap();
        write_work_item(
            &db,
            &coord,
            &WorkItem {
                number: 2,
                title: "Item B".into(),
                status: "waiting".into(),
                threads: vec![WorkThread {
                    server_id: String::new(),
                    project_id: "P1".into(),
                    session_id: "TB_CW".into(),
                }],
                waits: vec![make_bare_wait()],
                ..WorkItem::default()
            },
        )
        .unwrap();

        // Mirrors panel.rs: marker threads have `branch` + `worktreePath`, plain-cwd threads have
        // `worktreePath` = `cwd` without `branch`.
        let thread_rows = vec![
            json!({
                "projectId": "P1",
                "sessionId": "TA_CW",
                "branch": "branch-a",
                "worktreePath": wt_a.to_string_lossy(),
            }),
            json!({
                "projectId": "P1",
                "sessionId": "TB_CW",
                "branch": "branch-b",
                "worktreePath": wt_b.to_string_lossy(),
            }),
            json!({
                "projectId": "P1",
                "sessionId": "TMAIN_CW",
                "worktreePath": main_repo.to_string_lossy(),
            }),
            json!({
                "projectId": "P1",
                "sessionId": "TSUB_CW",
                "worktreePath": wt_b_sub.to_string_lossy(),
            }),
        ];

        // 1. A run from a third worktree in the same repo must not wake or settle W1 or W2.
        let run_c = ended_run("run-c-1", &proj.key, &wt_c);
        notify_coordinators_cloud_run_ended_in_db(&db, &run_c, |_| thread_rows.clone());
        assert!(
            pending_send_message(&db, &coord.1, "run-c-1").is_none(),
            "third worktree run should not wake coordinator"
        );
        let after_c = list_work_items(&db, &coord).unwrap();
        assert!(after_c.iter().all(|it| it.waits[0].over.is_empty()));

        // 2. A run from worktree A wakes and settles ONLY W1; W2 stays open.
        let run_a1 = ended_run("run-a-1", &proj.key, &wt_a);
        notify_coordinators_cloud_run_ended_in_db(&db, &run_a1, |_| thread_rows.clone());
        let wake_a1 = pending_send_message(&db, &coord.1, "run-a-1")
            .expect("worktree A run should wake coordinator for W1");
        assert!(wake_a1.contains("W1"), "expected W1 in wake: {wake_a1}");
        assert!(!wake_a1.contains("W2"), "W2 must not be in wake: {wake_a1}");

        let after_a1 = list_work_items(&db, &coord).unwrap();
        let w1 = after_a1.iter().find(|it| it.number == 1).unwrap();
        let w2 = after_a1.iter().find(|it| it.number == 2).unwrap();
        assert_eq!(w1.waits[0].over, "run-a-1");
        assert!(w2.waits[0].over.is_empty());

        // Work evaluation reports W1's wait closed and W2's wait still open, and no bare project
        // delivery was written.
        let payload = work_value(
            &thread_rows,
            &after_a1,
            true,
            chrono::Utc::now(),
            None,
            Some(&coord),
        );
        let rows = payload["items"].as_array().unwrap();
        let w1_row = rows.iter().find(|r| r["ref"] == "W1").unwrap();
        let w2_row = rows.iter().find(|r| r["ref"] == "W2").unwrap();
        assert_eq!(w1_row["waits"][0]["open"], false);
        assert_eq!(w1_row["waits"][0]["delivered"], "run-a-1");
        assert_eq!(w2_row["waits"][0]["open"], true);
        let deliveries_raw: Option<String> = db
            .query_row(
                "SELECT value FROM metadata WHERE key = 'coordinatorDeliveries'",
                [],
                |row| row.get(0),
            )
            .ok();
        assert!(
            deliveries_raw
                .as_deref()
                .is_none_or(|raw| !raw.contains("\"cloud\"")),
            "must not persist project-wide bare cloud delivery: {deliveries_raw:?}"
        );

        // 3. A second run from worktree A must NOT wake W1 again because its wait is already over.
        let run_a2 = ended_run("run-a-2", &proj.key, &wt_a);
        notify_coordinators_cloud_run_ended_in_db(&db, &run_a2, |_| thread_rows.clone());
        assert!(
            pending_send_message(&db, &coord.1, "run-a-2").is_none(),
            "settled bare wait must not wake coordinator on later runs"
        );

        // 4. A thread whose start folder is the main checkout (no Ghostex worktree marker) keeps
        // the project fallback so a run from another worktree it created still wakes it, while W2
        // (recorded worktree B) stays untouched.
        write_work_item(
            &db,
            &coord,
            &WorkItem {
                number: 3,
                title: "Item Main Cwd".into(),
                status: "waiting".into(),
                threads: vec![WorkThread {
                    server_id: String::new(),
                    project_id: "P1".into(),
                    session_id: "TMAIN_CW".into(),
                }],
                waits: vec![make_bare_wait()],
                ..WorkItem::default()
            },
        )
        .unwrap();
        let run_c2 = ended_run("run-c-2", &proj.key, &wt_c);
        notify_coordinators_cloud_run_ended_in_db(&db, &run_c2, |_| thread_rows.clone());
        let wake_c2 = pending_send_message(&db, &coord.1, "run-c-2")
            .expect("plain-cwd main-checkout thread should fall back to project match");
        assert!(wake_c2.contains("W3"), "expected W3 in wake: {wake_c2}");
        assert!(
            !wake_c2.contains("W2"),
            "W2 must remain isolated: {wake_c2}"
        );
        let after_c2 = list_work_items(&db, &coord).unwrap();
        let w2 = after_c2.iter().find(|it| it.number == 2).unwrap();
        let w3 = after_c2.iter().find(|it| it.number == 3).unwrap();
        assert!(w2.waits[0].over.is_empty());
        assert_eq!(w3.waits[0].over, "run-c-2");

        // 5. A thread whose start folder is a subfolder below worktree B matches worktree B
        // directly (canonical top-level resolution) — verified both by a failed run without waits
        // (which only wakes on direct worktree match) and by settling a bare wait.
        write_work_item(
            &db,
            &coord,
            &WorkItem {
                number: 4,
                title: "Item Subfolder No Wait".into(),
                status: "moving".into(),
                threads: vec![WorkThread {
                    server_id: String::new(),
                    project_id: "P1".into(),
                    session_id: "TSUB_CW".into(),
                }],
                waits: Vec::new(),
                ..WorkItem::default()
            },
        )
        .unwrap();
        write_work_item(
            &db,
            &coord,
            &WorkItem {
                number: 5,
                title: "Item Subfolder Bare Wait".into(),
                status: "waiting".into(),
                threads: vec![WorkThread {
                    server_id: String::new(),
                    project_id: "P1".into(),
                    session_id: "TSUB_CW".into(),
                }],
                waits: vec![make_bare_wait()],
                ..WorkItem::default()
            },
        )
        .unwrap();
        #[cfg(unix)]
        {
            let wt_b_link = temp.path().join("wt-b-link");
            std::os::unix::fs::symlink(&wt_b, &wt_b_link).unwrap();
            insert_session(&db, "TLINK_CW", &wt_b_link, Some(("branch-b", &wt_b_link)));
            write_work_item(
                &db,
                &coord,
                &WorkItem {
                    number: 6,
                    title: "Item Symlink Marker".into(),
                    status: "waiting".into(),
                    threads: vec![WorkThread {
                        server_id: String::new(),
                        project_id: "P1".into(),
                        session_id: "TLINK_CW".into(),
                    }],
                    waits: vec![make_bare_wait()],
                    ..WorkItem::default()
                },
            )
            .unwrap();
        }
        let mut run_b_fail = ended_run("run-b-fail", &proj.key, &wt_b);
        run_b_fail.exit_code = Some(1);
        notify_coordinators_cloud_run_ended_in_db(&db, &run_b_fail, |_| thread_rows.clone());
        let wake_b = pending_send_message(&db, &coord.1, "run-b-fail")
            .expect("worktree B run should wake W2, W4 (subfolder), and W5");
        assert!(wake_b.contains("W2"), "expected W2 in wake: {wake_b}");
        assert!(
            wake_b.contains("W4"),
            "subfolder cwd should match worktree directly on failed run: {wake_b}"
        );
        assert!(wake_b.contains("W5"), "expected W5 in wake: {wake_b}");
        let after_b = list_work_items(&db, &coord).unwrap();
        assert_eq!(
            after_b.iter().find(|it| it.number == 5).unwrap().waits[0].over,
            "run-b-fail"
        );
        #[cfg(unix)]
        {
            assert!(
                wake_b.contains("W6"),
                "symlinked worktree marker should match canonical worktree: {wake_b}"
            );
            assert_eq!(
                after_b.iter().find(|it| it.number == 6).unwrap().waits[0].over,
                "run-b-fail"
            );
        }
    }
}
