//! The computer a worker leaves (crew.rs). It is looked at while it still works, its code goes
//! ahead, then it stops and is given away as a coordinator is (leaving.rs): with a key, so it is
//! never at work on two computers.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::Digest as _;

use super::code::{self, Here, Was};
use super::crew::{Job, Stopped, CAME_WITH_KEY, STAYS_KEY};
use super::ledger::{self, Move, Place};
use super::parcel::{self, Parcel};
use super::{durable, internal, leaving, now_ms, refuse, Key, Result};
use crate::accounts::launch::{bound_account, is_kept_apart, BoundAccount};
use crate::agents::object_field;
use crate::coordinators::{self, Allowed};
use crate::domain::DomainRepository;
use crate::joined_chat::computer::{self, Pack};
use crate::joined_chat::handed_over::Before;
use crate::joined_chat::{open_asks, switch};
use crate::server::{read_session_text, AppState, AskedWork, OwnWork};
use crate::session_chat_open_questions::KEPT_WITH_THE_CHAT;

/// What a worker's row says about how it works, which holds there too.
const MARKS: [&str; 4] = [
    coordinators::THREAD_MODELS_KEY,
    "markedHandovers",
    coordinators::READ_ONLY_THREAD_KEY,
    crate::agents::codex_lean::COORDINATOR_THREAD_KEY,
];
/// How long the commands of a stopped agent get to end.
const ENDS_WITHIN: Duration = Duration::from_secs(8);
/// How many workers are looked at together.
const LOOKS_AT_ONCE: usize = 4;
/// The folders a worker left or came with, by their path.
const FOLDERS: &str = "coordinatorCrewFolder:";

/// A worker with its code, as it travels.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Load {
    pub(super) chat: Pack,
    /// What the chat's row keeps about its questions and pages.
    pub(super) questions: Map<String, Value>,
    pub(super) marks: Map<String, Value>,
    pub(super) standing_role: Option<String>,
    /// What its agent may do without asking.
    pub(super) approval: Allowed,
    /// The account it is bound to, by its id, which is the same on every computer.
    pub(super) account: Option<BoundAccount>,
    /// The folder it works in: one of `places`, or the project's own when empty.
    pub(super) works_in: String,
    /// And the folder in that, such as `apps/web`.
    pub(super) below: String,
    /// Its worktree is its row's, made with the chat.
    pub(super) own_worktree: bool,
    pub(super) places: Vec<code::Place>,
    /// The commits of each of `places`, as git bundles in base64.
    pub(super) bundles: Vec<String>,
    /// What stays behind, for the worker.
    pub(super) left: Vec<String>,
    pub(super) stopped: Stopped,
    /// Its last words, which its coordinator may not have heard yet.
    pub(super) reply: Option<String>,
    /// What it told its coordinator and couldn't be sent yet.
    pub(super) unsent: Vec<Value>,
}

/// The code of a worker, before anything of it is read into a commit.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Code {
    pub(super) works_in: String,
    pub(super) below: String,
    pub(super) own_worktree: bool,
    pub(super) places: Vec<code::Place>,
    pub(super) left: Vec<String>,
}

/// What this computer knows of a folder a worker came with or left.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Known {
    /// How it was when its worker left. Gone once another one has it.
    pub(super) left: Option<Here>,
    /// Where it was on other computers.
    pub(super) was: Vec<Was>,
}

fn folder_key(path: &str) -> String {
    format!("{FOLDERS}{}", parcel::hash(path.as_bytes()))
}

pub(super) fn known(db: &Connection, path: &str) -> Result<Known> {
    let kept = coordinators::read_metadata(db, &folder_key(path))?;
    match kept.is_null() {
        true => Ok(Known::default()),
        false => serde_json::from_value(kept).map_err(internal),
    }
}

pub(super) fn know(db: &Connection, path: &str, known: &Known) -> Result<()> {
    coordinators::write_metadata(db, &folder_key(path), &json!(known))
}

/// Why this worker stays, whatever its code is.
pub(super) fn why_it_stays(
    state: &AppState,
    db: &Connection,
    session: &Value,
    key: &Key,
) -> Option<String> {
    let runtime = object_field(session, "runtimeSettings");
    if runtime.get(STAYS_KEY) == Some(&Value::Bool(true)) {
        return Some("it is marked to stay on this computer".to_string());
    }
    if crate::presentation::effective_lifecycle_state(session) == "stopped" {
        return Some("it is closed".to_string());
    }
    if let Some(reason) = switch::keeps_its_agent(db, session) {
        return Some(plain(reason));
    }
    if crate::kept_commands::has_any(&key.0, &key.1) {
        return Some("a command it waits for runs on this computer".to_string());
    }
    if is_kept_apart(db, session).unwrap_or(true)
        || crate::accounts::apart::leaving::refuse(db, session).is_err()
    {
        return Some("its account keeps its chats apart".to_string());
    }
    if crate::gbots::chat_of(session).is_some() {
        return Some("it is a GBot's chat".to_string());
    }
    if !matches!(coordinators::read_coordinator(db, &key.0, &key.1), Ok(None)) {
        return Some("it leads workers of its own".to_string());
    }
    let helps = crate::agents::subworker_links::read_subworkers_of(db, key)
        .map_or(true, |all| all.iter().any(|link| link.closed_at.is_none()));
    if helps || crate::agents::lead_links::is_lead(db, &key.0, &key.1) {
        return Some("it has helpers of its own".to_string());
    }
    let progress = match coordinators::read_thread(db, &key.0, &key.1) {
        Ok(Some(thread)) => coordinators::ThreadProgress::of(&thread),
        // After its coordinator moves, its row here is gone and `remoteCoordinator` names where
        // its coordinator went (workers::let_go).
        Ok(None) if coordinators::remote_coordinator_of_session(session).is_some() => {
            coordinators::ThreadProgress {
                resolved: false,
                has_run: true,
            }
        }
        _ => return Some("it isn't a worker any more".to_string()),
    };
    // It counts as waiting too, and waits for nothing.
    if crate::session_self_heal::attention_detail(&key.0, &key.1).is_some() {
        return Some("it stopped unexpectedly and couldn't be restarted".to_string());
    }
    if coordinators::waits_for_users_approval(session, progress) {
        return Some("it waits for your approval".to_string());
    }
    if let Some(refusal) = open_asks::refusal(state, db, key) {
        return Some(plain(&refusal.message));
    }
    if let Err(refusal) = computer::not_going_back(key) {
        return Some(plain(&refusal.message));
    }
    None
}

/// A sentence as the part of one: "Paint stays here: …".
fn plain(sentence: &str) -> String {
    let sentence = sentence.trim().trim_end_matches('.');
    let mut letters = sentence.chars();
    match letters.next() {
        Some(first) if !sentence.starts_with("GBot") => {
            first.to_lowercase().chain(letters).collect()
        }
        _ => sentence.to_string(),
    }
}

/// The main checkout of the project a chat is in.
fn main_folder(project: &Value) -> Option<String> {
    let path = match project.get("worktree") {
        None | Some(Value::Null) => &project["path"],
        Some(worktree) => &worktree["parentProjectPath"],
    };
    let path = path.as_str()?.trim();
    (!path.is_empty()).then(|| path.to_string())
}

/// The open chats that work in `folder` too.
fn shared_with(db: &Connection, key: &Key, folder: &str) -> Result<Option<String>> {
    use rusqlite::OptionalExtension as _;
    db.query_row(
        "SELECT title FROM sessions WHERE cwd = ?1 AND lifecycleState != 'stopped' \
         AND NOT (projectId = ?2 AND sessionId = ?3) LIMIT 1",
        [folder, &key.0, &key.1],
        |row| row.get::<_, Option<String>>(0),
    )
    .optional()
    .map(|found| found.map(Option::unwrap_or_default))
    .map_err(internal)
}

/// Where the worker's own work is, and why it can't go when it can't. Reads its whole history and
/// asks git, so not on a thread that serves requests.
fn code_of(
    db: &Connection,
    project: &Value,
    session: &Value,
    key: &Key,
) -> Result<std::result::Result<Code, String>> {
    let folder = project["path"].as_str().unwrap_or_default().to_string();
    let is_checkout = |path: &str| Path::new(path).join(".git").exists();
    let main = main_folder(project).filter(|main| is_checkout(main) && is_checkout(&folder));
    let Some(main) = main else {
        // No repository: nothing says what of the folder is its own.
        return Ok(Err("its project has no git repository".to_string()));
    };
    let real = |path: &str| std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
    let (folder, main) = (real(&folder), real(&main));
    let cwd = read_session_text(session, "cwd").map_or_else(|| folder.clone(), |cwd| real(&cwd));
    let Some(own) = code::root(&cwd) else {
        return Ok(Err("the folder it works in is gone".to_string()));
    };
    let runtime = object_field(session, "runtimeSettings");
    let came_with = runtime.get(CAME_WITH_KEY).cloned().unwrap_or_default();
    let came_with: Vec<PathBuf> = serde_json::from_value(came_with).unwrap_or_default();
    let repositories = repositories_in(&main);
    let asked = AskedWork {
        session,
        folder: &folder,
        main: &main,
        repositories: &repositories,
        came_with: &came_with,
    };
    let made = match crate::server::own_work(&asked) {
        Ok(made) => made,
        Err(why) => return Ok(Err(why)),
    };
    if let Some((root, file)) = made.open.first() {
        return Ok(Err(format!(
            "{file} in {} isn't committed and may be its work, and others use that folder too",
            code::name_of(root)
        )));
    }

    // A worktree that is a project of its own is the worker's own place.
    let is_shared = |root: &Path| {
        root == main
            || repositories.iter().any(|it| it == root)
            || (root == folder && project["worktree"].is_null())
    };
    let mut folders: Vec<PathBuf> = made.folders.iter().cloned().collect();
    folders.retain(|root| !is_shared(root) && (*root != folder || own == folder));
    if !is_shared(&own) && !folders.contains(&own) {
        folders.insert(0, own.clone());
    }
    let marker = crate::worktree_sessions::read_worktree_session_marker(session);
    let mut code = Code {
        own_worktree: marker.is_some(),
        ..Code::default()
    };
    for root in folders {
        if !root.is_dir() {
            continue;
        }
        let path = root.to_string_lossy().into_owned();
        if !code::is_of(&root, &main) {
            if let Err(why) = code::holds_more(&root) {
                return Ok(Err(why));
            }
            code.left.push(format!("{path}, of another repository"));
            continue;
        }
        let works_in = root == own;
        let place = match code::look(&root, works_in) {
            Ok(Some(place)) => place,
            Ok(None) => continue,
            Err(why) => return Ok(Err(why)),
        };
        if let Some(other) = shared_with(db, key, &path)? {
            return Ok(Err(format!("it shares its folder with “{other}”")));
        }
        if works_in {
            code.works_in = path.clone();
            // Inside a worktree of its own it goes on in the same folder of that.
            let below = cwd.strip_prefix(&own).unwrap_or(Path::new(""));
            code.below = below.to_string_lossy().replace('\\', "/");
        }
        code.places.push(code::Place {
            was: known(db, &path)?.was,
            ..place
        });
    }

    // Commits in a folder that others use: nobody can tell whose they are.
    let shared = [&folder, &main].into_iter().chain(&repositories);
    let mut shared: Vec<&PathBuf> = shared.chain(&made.visited).collect();
    shared.retain(|root| {
        !code
            .places
            .iter()
            .any(|place| Path::new(&place.path) == **root)
    });
    shared.sort();
    shared.dedup();
    let began = crate::server::chat_began(session);
    for root in shared {
        let its_branch = code::branch_of(root).is_some_and(|it| made.branches.contains(&it));
        let may_have_committed = made.committed_in.contains(root)
            || (made.committed_unnamed && (*root == own || made.visited.contains(root)));
        if !may_have_committed && !its_branch {
            continue;
        }
        match code::only_here(root, began, &code.places) {
            Ok(0) => {}
            Ok(_) => {
                return Ok(Err(format!(
                    "{} has new commits that aren't pushed and may be its work",
                    code::name_of(root)
                )))
            }
            Err(why) => return Ok(Err(why)),
        }
    }
    code.left.extend(left_behind(&code, &made, &main));
    Ok(Ok(code))
}

/// The repositories inside the project at `main` besides its own.
fn repositories_in(main: &Path) -> Vec<PathBuf> {
    let set = crate::multi_repo::multi_repo_set(&main.to_string_lossy());
    let all = set.iter().flat_map(|set| &set.repos);
    all.filter_map(|repository| std::fs::canonicalize(&repository.path).ok())
        .filter(|path| path != main)
        .collect()
}

/// What of the worker's work doesn't go along, in words for it.
fn left_behind(code: &Code, made: &OwnWork, main: &Path) -> Vec<String> {
    let mut left = Vec::new();
    for place in &code.places {
        left.extend(place.left_out.iter().cloned());
        match code::stashes(place) {
            0 => {}
            count => left.push(format!("{count} git stash(es) made on {}", place.branch)),
        }
    }
    let branches = code::other_branches(main, made.branches.iter(), &code.places);
    left.extend(branches.iter().map(|branch| format!("the branch {branch}")));
    for root in &made.named {
        // One with nothing in it that isn't merged has nothing to miss.
        if !matches!(code::look(root, false), Ok(None)) {
            left.push(format!("{}, which you only named", root.display()));
        }
    }
    let visited = made.visited.iter();
    left.extend(visited.map(|root| format!("{}, where you worked too", root.display())));
    if !made.uncommitted.is_empty() {
        let mut files: Vec<String> = made.uncommitted.clone();
        let more = files.len().saturating_sub(code::NAMED_AT_MOST);
        files.truncate(code::NAMED_AT_MOST);
        if more > 0 {
            files.push(format!("{more} more"));
        }
        left.push(format!(
            "in the project's own folder, not committed: {}",
            files.join(", ")
        ));
    }
    left
}

/// The commands it has running in the background.
async fn jobs(session: &Value) -> Vec<Job> {
    let session = session.clone();
    let read = tokio::task::spawn_blocking(move || {
        let agent = crate::session_chat_composer::session_chat_composer_agent_id(&session);
        let tasks = match agent.as_deref() {
            Some("claude" | "openclaude") => {
                crate::session_chat_claude_fleet::read_claude_background_tasks(&session, u64::MAX)
                    .unwrap_or_default()
            }
            Some("codex") => crate::session_details::read_codex_running_background_tasks(&session),
            _ => Vec::new(),
        };
        let job = |task: crate::session_chat_terminal_activity::SessionChatBackgroundTask| Job {
            id: task.id,
            title: task.title,
            command: task.command,
            said: task.latest_activity,
            by_itself: false,
        };
        tasks.into_iter().map(job).collect()
    });
    read.await.unwrap_or_default()
}

async fn in_the_middle_of(session: &Value) -> Stopped {
    if crate::presentation::effective_lifecycle_state(session) != "running" {
        return Stopped::default();
    }
    Stopped {
        turn: switch::is_working(session).await,
        jobs: jobs(session).await,
    }
}

/// One worker as it is now. Nothing stops.
pub(super) async fn look(state: &Arc<AppState>, key: Key) -> Result<Value> {
    let worker = state.clone();
    let wanted = key.clone();
    let (mut look, session) = switch::blocking(move || {
        let db = switch::open(&worker)?;
        if ledger::open_move(&db, &wanted)?.is_some_and(|row| !row.is_over(now_ms())) {
            return Err(ledger::under_way());
        }
        let (project, session) = parcel::row(&db, &worker.metadata.server_id, &wanted)?;
        let mut stays = why_it_stays(&worker, &db, &session, &wanted);
        let mut code = Code::default();
        if stays.is_none() {
            match code_of(&db, &project, &session, &wanted)? {
                Ok(found) => code = found,
                Err(why) => stays = Some(why),
            }
        }
        let chat = Pack::about(&db, &project, &session);
        let look = json!({
            "projectId": wanted.0,
            "sessionId": wanted.1,
            "title": read_session_text(&session, "title").unwrap_or_default(),
            "stays": stays.or_else(|| chat.as_ref().err().map(|error| plain(&error.message))),
            "chat": chat.ok(),
            "approval": Allowed::of_chat(&db, &project, &session)?,
            "account": bound_account(&db, &project, &session)?,
            "code": code,
        });
        Ok((look, session))
    })
    .await?;
    let stopped = in_the_middle_of(&session).await;
    look["works"] = json!(stopped.turn);
    look["ends"] = json!(stopped.ends());
    Ok(look)
}

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn parse_iso_ms(value: Option<&Value>) -> Option<i64> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
        .map(|at| at.timestamp_millis())
}

/// Whether a worker is working now or ran at or after `cutoff_ms`.
fn ran_since(row: &Value, cutoff_ms: i64) -> bool {
    if row["runtimeSettings"]["agentActivity"]["activity"].as_str() == Some("working") {
        return true;
    }
    let last = [
        parse_iso_ms(row.get("lastActiveAt")),
        parse_iso_ms(row.pointer("/runtimeSettings/agentActivity/lastChangedAt")),
    ]
    .into_iter()
    .flatten()
    .max()
    .or_else(|| parse_iso_ms(row.get("updatedAt")))
    .or_else(|| parse_iso_ms(row.get("createdAt")));
    last.is_some_and(|at| at >= cutoff_ms)
}

/// The open workers on this computer of the coordinator `coordinator`, for the window.
/// When `since_days` is set, filters to workers that are working now or ran in the past
/// `since_days` days before reading transcripts or git state.
pub(super) async fn look_at_all(
    state: &Arc<AppState>,
    coordinator: Key,
    since_days: Option<u32>,
) -> Result<Vec<Value>> {
    let worker = state.clone();
    let cutoff =
        since_days.map(|days| now_ms().saturating_sub(i64::from(days).saturating_mul(DAY_MS)));
    let open = switch::blocking(move || {
        let db = switch::open(&worker)?;
        let open = coordinators::list_open_threads_for(&db, &coordinator.0, &coordinator.1)?;
        let repository = DomainRepository::new(&db, &worker.metadata.server_id);
        let mut keys = Vec::new();
        for thread in open {
            let key = thread.key();
            let row = repository.get_session(&key.0, &key.1)?;
            // A closed one has nothing left to do anywhere.
            keys.extend(
                row.filter(|row| crate::presentation::effective_lifecycle_state(row) != "stopped")
                    .filter(|row| cutoff.is_none_or(|cutoff| ran_since(row, cutoff)))
                    .map(|_| key),
            );
        }
        Ok(keys)
    })
    .await?;
    // A worker's history can be hundreds of megabytes, so a few at a time.
    use futures_util::{StreamExt as _, TryStreamExt as _};
    let looks = open.into_iter().map(|key| look(state, key));
    futures_util::stream::iter(looks)
        .buffered(LOOKS_AT_ONCE)
        .try_collect()
        .await
}

/// Its commits as they are now, while it still works: the other computer has most of it when the
/// worker stops, so it stands still for a moment only. `have` are commits that computer has.
pub(super) fn ahead(
    state: &AppState,
    db: &Connection,
    key: &Key,
    have: &[String],
) -> Result<Value> {
    let (project, session) = parcel::row(db, &state.metadata.server_id, key)?;
    let mut code = code_of(db, &project, &session, key)?.map_err(refuse)?;
    let bundles = read_code(&mut code, have)?;
    Ok(json!({ "places": code.places, "bundles": bundles }))
}

/// Puts what isn't committed into one more commit of each folder, and answers the bundles.
fn read_code(code: &mut Code, have: &[String]) -> Result<Vec<String>> {
    for place in &mut code.places {
        code::take(place).map_err(refuse)?;
    }
    let bundles = code::bundles(&code.places, have).map_err(refuse)?;
    Ok(bundles.iter().map(|bundle| BASE64.encode(bundle)).collect())
}

/// Stops the worker and answers all of it. It is told where it wakes up, there or here.
pub(super) async fn pack(
    state: &Arc<AppState>,
    key: Key,
    names: (String, String),
    have: Vec<String>,
) -> Result<Value> {
    leaving::end_earlier(state, &key).await?;
    let quiet = computer::quiet(&key).await?;
    computer::settled(&key, &quiet).await;
    let (worker, wanted) = (state.clone(), key.clone());
    let session = switch::blocking(move || {
        let db = switch::open(&worker)?;
        let (project, session) = parcel::row(&db, &worker.metadata.server_id, &wanted)?;
        if let Some(why) = why_it_stays(&worker, &db, &session, &wanted) {
            return Err(refuse(why));
        }
        // Before anything stops: most of what keeps one here is found now.
        match code_of(&db, &project, &session, &wanted)? {
            Ok(_) => Ok(session),
            Err(why) => Err(refuse(why)),
        }
    })
    .await?;
    let mut stopped = in_the_middle_of(&session).await;
    let reply = crate::server::shown_elsewhere(state, &key).await.reply;
    let reply = reply.map(|(_, words)| words);
    let before = Before::of(&session).await;
    // On the disk before its turn ends, so nobody takes that for its end, and a computer that goes
    // off right here still knows what to tell it.
    let (worker, wanted, to) = (state.clone(), key.clone(), names.1.clone());
    let counts = json!({ ledger::WORKER: true, "stopped": stopped });
    let found = switch::blocking(move || {
        durable::write(&*switch::open(&worker)?, |step| {
            let now = now_ms();
            let server_id = &worker.metadata.server_id;
            let until = now + leaving::HOLD_MS;
            let found = ledger::pack(step, server_id, &wanted, &to, now, until)?;
            ledger::is_a_workers(step, &found.id, &counts)?;
            ledger::known(step, &found.id)
        })
    })
    .await?;
    let still = async {
        switch::stop_for_move(state, &session, true).await?;
        let left = jobs(&session).await;
        for job in &mut stopped.jobs {
            job.by_itself = !left.iter().any(|it| it.id == job.id);
        }
        computer::stand_still(state, &key, &session, quiet).await
    };
    let still = match still.await {
        Ok(still) => still,
        Err(error) => {
            leaving::end(state, &found.id).await?;
            return Err(error);
        }
    };
    leaving::hold_still(state, &found.id, still);
    let (worker, row) = (state.clone(), found.clone());
    let wrapped = switch::blocking(move || {
        let db = switch::open(&worker)?;
        computer::bring_back(&worker, &db, &row.key, before)?;
        wrap(&worker, &db, &row, names, (stopped, reply), &have)
    })
    .await;
    match wrapped {
        Ok(parcel) => Ok(json!({ "moveId": found.id, "pack": parcel })),
        Err(error) => {
            leaving::end(state, &found.id).await?;
            Err(error)
        }
    }
}

/// Reads the stopped worker and keeps it on the disk.
pub(super) fn wrap(
    state: &AppState,
    db: &Connection,
    found: &Move,
    (from, to): (String, String),
    (stopped, reply): (Stopped, Option<String>),
    have: &[String],
) -> Result<Parcel> {
    let server_id = state.metadata.server_id.as_str();
    let (project, session) = parcel::row(db, server_id, &found.key)?;
    let mut code = code_of(db, &project, &session, &found.key)?.map_err(refuse)?;
    let folders: Vec<&Path> = (code.places.iter())
        .map(|place| Path::new(&place.path))
        .collect();
    let since = std::time::Instant::now();
    while let Some(name) = code::still_works_in(&folders) {
        if since.elapsed() > ENDS_WITHIN {
            return Err(refuse(format!(
                "a command still works in its folder: {name}"
            )));
        }
        std::thread::sleep(Duration::from_millis(400));
    }
    drop(folders);
    let bundles = read_code(&mut code, have)?;
    let runtime = object_field(&session, "runtimeSettings");
    let only = |names: &[&str]| {
        let mut kept = runtime.clone();
        kept.retain(|name, _| names.contains(&name.as_str()));
        kept
    };
    let chat = computer::pack_of(
        state,
        db,
        &found.key,
        from.clone(),
        to.clone(),
        found.id.clone(),
    )?;
    let queue = crate::session_chat_queue::read_snapshot(db, &found.key.0, &found.key.1)?.queue;
    let role = crate::agents::standing_role::read_standing_role(db, &found.key.0, &found.key.1);
    let load = Load {
        questions: only(&KEPT_WITH_THE_CHAT),
        marks: only(&MARKS),
        standing_role: role.map(|record| record.role),
        approval: Allowed::of_chat(db, &project, &session)?,
        account: bound_account(db, &project, &session)?,
        works_in: code.works_in,
        below: code.below,
        own_worktree: code.own_worktree,
        left: code.left,
        places: code.places,
        bundles,
        stopped,
        reply,
        unsent: crate::server::unsent_words_of(db, &found.key),
        chat,
    };
    let counts = json!({
        ledger::WORKER: true,
        "stopped": load.stopped,
        "messages": load.chat.queue.len(),
        "pages": load.chat.asks.pages.len(),
        "reminders": load.chat.asks.reminders(),
        "folders": load.places.len(),
    });
    let here = Place {
        server_id: server_id.to_string(),
        project_id: found.key.0.clone(),
        session_id: found.key.1.clone(),
        computer: from,
    };
    let mut parcel = Parcel {
        move_id: found.id.clone(),
        key_hash: found.secret_hash.clone(),
        seal: seal(state, db, &found.key, None, &load.places)?,
        counts,
        queued: queue.into_iter().map(|prompt| prompt.id).collect(),
        typed: crate::session_chat_queue::read_session_chat_draft_content(
            db,
            &found.key.0,
            &found.key.1,
        )?,
        line: found.line.clone(),
        from: here.to_value(),
        to_name: to,
        ..Parcel::default()
    };
    parcel.fill_worker(&load)?;
    parcel::save(&parcel::file(state, &found.id)?, &parcel)?;
    durable::write(db, |step| {
        ledger::seal(step, &found.id, &parcel.seal, &parcel.counts)
    })?;
    Ok(parcel)
}

/// Its chat as a coordinator's is sealed, and the state of git of each of its folders.
pub(super) fn seal(
    state: &AppState,
    db: &Connection,
    key: &Key,
    queued: Option<&[String]>,
    places: &[code::Place],
) -> Result<String> {
    let mut seal = sha2::Sha256::new();
    seal.update(parcel::seal(state, db, key, queued)?);
    for place in places {
        seal.update(json!([place.path, place.branch, place.head, place.tree]).to_string());
    }
    Ok(hex::encode(seal.finalize()))
}

/// Whether its folders are still exactly what was packed: asked right before the key leaves.
pub(super) fn code_is_unchanged(load: &Load) -> Result<()> {
    match load.places.iter().find(|place| !code::is_unchanged(place)) {
        Some(_) => Err(ledger::changed_meanwhile()),
        None => Ok(()),
    }
}

/// Keeps what is handed over of each folder: when the worker comes back, one that is still exactly
/// that goes on, and any other is left alone.
pub(super) fn remember_what_leaves(db: &Connection, load: &Load) -> Result<()> {
    for place in &load.places {
        let known = Known {
            left: Some(Here::left_behind(place)),
            was: place.was.clone(),
        };
        know(db, &place.path, &known)?;
    }
    Ok(())
}
