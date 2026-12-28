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

/// Wakes any v2 coordinator whose open work item was waiting on this cloud run (`--on cloud:<id>`
/// or `--on cloud`) or whose open item's thread worktree matches `run.worktree` when the run failed
/// (CDXC:Coordinators 2026-12-27 WK-2).
fn notify_coordinators_cloud_run_ended(paths: &GxserverPaths, run: &Run) {
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        return;
    };
    let v2_keys = crate::coordinators::v2_coordinator_keys(&db);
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
    let norm_run_wt = run.worktree.trim().trim_end_matches('/');
    let repo = crate::domain::DomainRepository::new(&db, "");
    let mut woke_any = false;
    let mut delivered_projects: std::collections::HashMap<String, bool> =
        std::collections::HashMap::new();
    for coord_key in v2_keys {
        let Ok(items) = crate::coordinators::list_work_items(&db, &coord_key) else {
            continue;
        };
        let thread_rows = crate::coordinators::cached_thread_rows(&coord_key);
        let project_matches_run = repo
            .get_project(&coord_key.0)
            .ok()
            .flatten()
            .and_then(|p| p.get("path").and_then(|v| v.as_str()).map(str::to_string))
            .and_then(|path| project::of_folder(&path).ok())
            .is_some_and(|proj| !run.project_key.is_empty() && proj.key == run.project_key);
        let mut matched_items: Vec<String> = Vec::new();
        let mut any_explicit_wait = false;
        let mut any_bare_wait = false;
        for item in &items {
            if item.dropped_at.is_some() || item.finished_at.is_some() || item.status == "finished"
            {
                continue;
            }
            let explicit_id_wait = item.waits.iter().any(|w| {
                crate::coordinators::parse_targeted_external_wait(&w.on)
                    .is_some_and(|(kind, tid, _)| kind == "cloud" && tid == run.id)
            });
            let worktree_match = !norm_run_wt.is_empty()
                && item.threads.iter().any(|wt| {
                    thread_rows.iter().any(|row| {
                        row["projectId"].as_str() == Some(wt.project_id.as_str())
                            && row["sessionId"].as_str() == Some(wt.session_id.as_str())
                            && row["worktreePath"]
                                .as_str()
                                .map(|p| p.trim().trim_end_matches('/'))
                                == Some(norm_run_wt)
                    })
                });
            let has_bare_cloud_wait = item
                .waits
                .iter()
                .any(|w| crate::coordinators::wait_event(&w.on) == Some("cloud"));
            let bare_cloud_wait = has_bare_cloud_wait && (worktree_match || project_matches_run);
            if explicit_id_wait {
                any_explicit_wait = true;
            }
            if bare_cloud_wait {
                any_bare_wait = true;
            }
            if explicit_id_wait || bare_cloud_wait || (failed && worktree_match) {
                matched_items.push(format!("{} (\"{}\")", item.reference(), item.title));
            }
        }
        if any_explicit_wait || any_bare_wait {
            let entry = delivered_projects
                .entry(coord_key.0.clone())
                .or_insert(false);
            *entry |= any_bare_wait;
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
            &db,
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
    for (project_id, clear_bare) in delivered_projects {
        let _ =
            crate::coordinators::record_cloud_run_delivered(&db, &project_id, &run.id, clear_bare);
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
        let files =
            scope.spawn(|| source::collect(Path::new(&run.worktree), &kept, run.confirm_public));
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
