//! The branch a chat last ran on, and the card above its chat box when the folder has moved to
//! another branch since: the `branchChange` key of every chat frame (`{ lastBranch, currentBranch }`
//! while the card shows), its Switch back and its close. The same key says which branch the chat's
//! folder is on now (`folderBranch`, `null` off a branch), which the chat's branch chip shows.
//!
//! CDXC:Git 2026-11-28 DECISION:
//! User (Q5385, from the chat features comparison, design picked on the conversation page: "Card
//! above the chat box"): when the project moved off the branch a chat last ran on, a card above the
//! chat box says so ("Branch changed: This chat last ran on X. The project is now on Y.") with
//! Switch back, and stays until the user switches back or closes it. gxserver remembers the branch
//! at the end of each turn (`runtimeSettings.lastTurnBranch`, `{ branch, folder, dismissedOn? }`)
//! and every frame compares it with the folder's HEAD, read from the file so a frame starts no git
//! process. Closing remembers the branch it was closed on, so the card stays away until the folder
//! moves again or the next turn ends; Switch back checks the old branch out in the session's own
//! folder, refused while another session of the project is working or the folder has uncommitted
//! changes. Clients from before it ignore the key.
//!
//! CDXC:Git 2026-11-30 DECISION:
//! User (issue #876, from a customer: "after a `git switch` made outside Ghostex, the chip kept
//! showing the old branch until I reopened the view"; the design the user chose: "The chip follows
//! gxserver's branch watch, so it updates when the branch changes outside Ghostex"): every frame's
//! `branchChange` carries `folderBranch`, and the branch watch (`start_branch_watch`) reads the
//! HEAD file of every open chat's folder once a second (one small file, no git process) and sends
//! the chat a frame when the branch moved. So the chip, and the Branch changed card, follow a
//! switch made in a terminal within a second or two. `folderBranch` rides inside
//! `branchChange` so clients from before it read the value as they did: no `lastBranch`, no card.
//!
//! CDXC:SessionChat 2026-12-03 SEE-ALSO: the card shows only while Settings > Chat > Branch changed
//! card (`chatBranchChangedCard`) is on, off by default; the user's words are on
//! `branch_changed_card` in packages/gx-chat-core/src/extras/composer_cards.rs. `branchChange`
//! still rides every frame for the branch chip.
//! SEE-ALSO: packages/gx-chat-core/src/extras/composer_cards.rs (the card),
//! packages/gx-chat-core/src/extras/where_pill.rs (the chip), server/src/server/worktree_ops/session_branch.rs (the chip's switch),
//! apps/desktop/src/app/native_chat/composer_cards.rs, apps/mobile/app/src/chat/native/cards/ComposerCards.tsx,
//! server/src/server/worktree_ops/folder_branch.rs (`switch_session_folder_back`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// The session's remembered branch in its runtime settings.
pub const LAST_TURN_BRANCH: &str = "lastTurnBranch";
/// The card's buttons, answered as `restartAgent` with these ids.
pub const ACTION_SWITCH_BACK: &str = "switchBackBranch";
pub const ACTION_DISMISS: &str = "dismissBranchChange";

/// What a session remembers.
#[derive(Clone, Debug, PartialEq)]
struct LastTurnBranch {
    branch: String,
    folder: String,
    /// The branch the folder was on when the user closed the card.
    dismissed_on: Option<String>,
}

impl LastTurnBranch {
    fn of(session: &Value) -> Option<Self> {
        let record = session.pointer("/runtimeSettings/lastTurnBranch")?;
        let text = |key: &str| {
            record
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        Some(Self {
            branch: text("branch")?,
            folder: text("folder")?,
            dismissed_on: text("dismissedOn"),
        })
    }

    fn to_value(&self) -> Value {
        let mut value = json!({ "branch": self.branch, "folder": self.folder });
        if let Some(dismissed_on) = &self.dismissed_on {
            value["dismissedOn"] = json!(dismissed_on);
        }
        value
    }

    /// The frame's value: the two branches while they differ and the card was not closed on the
    /// folder's branch now.
    fn frame_value_with(&self, current: Option<&str>) -> Value {
        match current {
            Some(current)
                if current != self.branch && self.dismissed_on.as_deref() != Some(current) =>
            {
                json!({ "lastBranch": self.branch, "currentBranch": current })
            }
            _ => json!({}),
        }
    }
}

/// What gxserver keeps about one chat between frames.
#[derive(Clone, Default)]
struct Watched {
    record: Option<LastTurnBranch>,
    /// The chat's folder, read with the record.
    folder: Option<String>,
}

/// Each session's record and folder, by `project\u{1f}session`, so a frame never reads the
/// database: loaded on a session's first frame and replaced on every write.
fn records() -> &'static Mutex<HashMap<String, Watched>> {
    static RECORDS: OnceLock<Mutex<HashMap<String, Watched>>> = OnceLock::new();
    RECORDS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn record_key(project_id: &str, session_id: &str) -> String {
    format!("{project_id}\u{1f}{session_id}")
}

/// Keeps `record` and the chat's `folder` (the one known before when `None`).
fn remember(
    project_id: &str,
    session_id: &str,
    record: Option<LastTurnBranch>,
    folder: Option<String>,
) {
    if let Ok(mut records) = records().lock() {
        let watched = records
            .entry(record_key(project_id, session_id))
            .or_default();
        if let Some(folder) = folder.or_else(|| record.as_ref().map(|record| record.folder.clone()))
        {
            watched.folder = Some(folder);
        }
        watched.record = record;
    }
}

/// The git folder holding `folder` (its `.git` directory, or the one a worktree's `.git` file
/// points at), searching up from `folder`.
fn git_dir(folder: &str) -> Option<PathBuf> {
    for dir in Path::new(folder).ancestors() {
        let dot_git = dir.join(".git");
        if dot_git.is_dir() {
            return Some(dot_git);
        }
        if let Ok(text) = std::fs::read_to_string(&dot_git) {
            let pointed = text.trim().strip_prefix("gitdir:")?.trim().to_string();
            let pointed = Path::new(&pointed);
            return Some(if pointed.is_absolute() {
                pointed.to_path_buf()
            } else {
                dir.join(pointed)
            });
        }
    }
    None
}

/// The checkout `folder` is in: the nearest folder above it (or itself) that holds `.git`, a
/// repository's own folder or one of its worktrees. Two chats share a checkout, and so a branch
/// and its files, exactly when this is the same for both (`shop` and `shop/docs` do; a worktree and
/// its repository do not). Symbolic links are followed, so one folder reached two ways is one.
pub(crate) fn checkout_root(folder: &str) -> Option<PathBuf> {
    let folder = std::fs::canonicalize(folder).unwrap_or_else(|_| PathBuf::from(folder));
    folder
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}

/// The chat was removed: gxserver keeps nothing about it.
pub(crate) fn forget(project_id: &str, session_id: &str) {
    if let Ok(mut records) = records().lock() {
        records.remove(&record_key(project_id, session_id));
    }
}

/// The branch checked out in `folder`, read from its HEAD file; `None` off a branch (a detached
/// HEAD) or outside a repository.
pub(crate) fn head_branch(folder: &str) -> Option<String> {
    let head = std::fs::read_to_string(git_dir(folder)?.join("HEAD")).ok()?;
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(str::trim)
        .filter(|branch| !branch.is_empty())
        .map(str::to_string)
}

/// The session's folder, as the where pill names it.
fn session_folder(repository: &DomainRepository<'_>, session: &Value) -> Option<String> {
    let project_id = session.get("projectId").and_then(Value::as_str)?;
    let project = repository.get_project(project_id).ok().flatten();
    crate::session_git_status::effective_session_git_cwd(session, project.as_ref())
}

/// Reads the `branchChange` value outside `SessionChatStream::emit_sequenced`'s emit lock
/// (CDXC:AgentScreenDetection 2026-08-24), avoiding SQLite or `.git/HEAD` reads while the emit
/// mutex is held and reading `HEAD` at most once when the record and session share a folder.
pub(crate) fn read_branch_change(project_id: &str, session_id: &str) -> Value {
    let key = record_key(project_id, session_id);
    let cached = records()
        .lock()
        .ok()
        .and_then(|records| records.get(&key).cloned());
    let watched = cached.unwrap_or_else(|| {
        let paths = crate::paths::get_gxserver_paths(None);
        let (record, folder) = open_gxserver_database(&paths)
            .ok()
            .and_then(|db| {
                let repository = DomainRepository::new(&db, "");
                let session = repository
                    .get_session(project_id, session_id)
                    .ok()
                    .flatten()?;
                Some((
                    LastTurnBranch::of(&session),
                    session_folder(&repository, &session),
                ))
            })
            .unwrap_or_default();
        remember(project_id, session_id, record.clone(), folder.clone());
        Watched { record, folder }
    });
    let folder_branch = watched.folder.as_deref().and_then(head_branch);
    let mut value = watched.record.as_ref().map_or_else(
        || json!({}),
        |record| {
            let current = if watched.folder.as_deref() == Some(record.folder.as_str()) {
                folder_branch.clone()
            } else {
                head_branch(&record.folder)
            };
            record.frame_value_with(current.as_deref())
        },
    );
    value["folderBranch"] = json!(folder_branch);
    value
}

/// The frame's `branchChange`, always present so a closed or settled card clears on every client.
pub(crate) fn insert_branch_change(
    frame: &mut Map<String, Value>,
    project_id: &str,
    session_id: &str,
) {
    frame.insert(
        "branchChange".to_string(),
        read_branch_change(project_id, session_id),
    );
}

/// The branch the chat's folder is on now (`Some(None)` off a branch), or `None` before the chat's
/// first frame learned its folder.
fn watched_folder_branch(project_id: &str, session_id: &str) -> Option<Option<String>> {
    let folder = records().lock().ok().and_then(|records| {
        records
            .get(&record_key(project_id, session_id))?
            .folder
            .clone()
    })?;
    Some(head_branch(&folder))
}

/// How often the folder of each open chat is checked for a branch move.
const WATCH_TICK: std::time::Duration = std::time::Duration::from_secs(1);

/// BLOCKING. The open chats (`project/session`, the followers' own keys) whose folder moved to
/// another branch since the pass before.
fn moved_chats(
    open: &[String],
    seen: &Mutex<HashMap<String, Option<String>>>,
) -> Vec<(String, String)> {
    let Ok(mut seen) = seen.lock() else {
        return Vec::new();
    };
    seen.retain(|key, _| open.contains(key));
    let mut moved = Vec::new();
    for key in open {
        let Some((project_id, session_id)) = key.split_once('/') else {
            continue;
        };
        let Some(branch) = watched_folder_branch(project_id, session_id) else {
            continue;
        };
        if seen
            .insert(key.clone(), branch.clone())
            .is_some_and(|before| before != branch)
        {
            moved.push((project_id.to_string(), session_id.to_string()));
        }
    }
    moved
}

/// The branch watch: once a second, every chat a client has open has its folder's HEAD file read
/// (one small file, no git process), and a chat whose folder moved to another branch is sent a
/// frame with its new `branchChange`. A chat nobody has open is not read.
pub(crate) fn start_branch_watch(state: std::sync::Arc<AppState>) {
    let seen = std::sync::Arc::new(Mutex::new(HashMap::new()));
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut clock = crate::ticks::steady_interval(WATCH_TICK);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = clock.tick() => {}
            }
            let open: Vec<String> = state
                .session_chat_followers
                .lock()
                .map(|followers| {
                    followers
                        .iter()
                        .filter(|(_, entry)| entry.subscribers > 0)
                        .map(|(key, _)| key.clone())
                        .collect()
                })
                .unwrap_or_default();
            if open.is_empty() {
                continue;
            }
            let seen = seen.clone();
            let moved = tokio::task::spawn_blocking(move || moved_chats(&open, &seen))
                .await
                .unwrap_or_default();
            for (project_id, session_id) in moved {
                crate::server::republish_session_chat(&state, &project_id, &session_id);
            }
        }
    });
}

/// Whether an activity change ended a turn, quietly or with its finished dot.
fn ended_turn(result: &Value) -> bool {
    let previous = result.get("previousActivity").and_then(Value::as_str);
    let next = result.pointer("/activity/activity").and_then(Value::as_str);
    crate::session_status::result_ended_turn(result)
        || (previous == Some("working") && next == Some("idle"))
}

/// Called beside the other turn-end observers: remembers the branch the turn ended on.
pub(crate) fn observe_turn_end(state: &AppState, params: &Map<String, Value>, result: &Value) {
    if !ended_turn(result) {
        return;
    }
    let id = |key: &str| {
        result
            .pointer(&format!("/session/{key}"))
            .and_then(Value::as_str)
            .or_else(|| params.get(key).and_then(Value::as_str))
            .map(str::to_string)
    };
    let (Some(project_id), Some(session_id)) = (id("projectId"), id("sessionId")) else {
        return;
    };
    let state = state.clone();
    std::thread::spawn(move || {
        if record_turn_end(&state, &project_id, &session_id) {
            crate::server::republish_session_chat(&state, &project_id, &session_id);
        }
    });
}

/// BLOCKING. `true` when the record changed.
fn record_turn_end(state: &AppState, project_id: &str, session_id: &str) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return false;
    };
    let previous = LastTurnBranch::of(&session);
    let folder = session_folder(&repository, &session);
    if let Some(folder) = folder.as_deref() {
        crate::session_git_status::note_turn_ended_for_path(folder);
    }
    let next = folder.as_deref().and_then(|folder| {
        head_branch(folder).map(|branch| LastTurnBranch {
            branch,
            folder: folder.to_string(),
            dismissed_on: None,
        })
    });
    if previous == next {
        remember(project_id, session_id, next, folder);
        return false;
    }
    if write(&repository, &session, next.as_ref()).is_err() {
        return false;
    }
    remember(project_id, session_id, next, folder);
    true
}

/// BLOCKING. The user switched this chat's folder from its branch chip
/// (server/src/server/worktree_ops/session_branch.rs): the move is their own, so the Branch changed
/// card stays away from this chat while the folder is on the branch they picked, as if they had
/// closed it there.
pub(crate) fn note_switched(state: &AppState, project_id: &str, session_id: &str) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return;
    };
    let Some(mut record) = LastTurnBranch::of(&session) else {
        return;
    };
    crate::session_git_status::invalidate_git_caches_for_path(&record.folder, true);
    record.dismissed_on = head_branch(&record.folder);
    if write(&repository, &session, Some(&record)).is_ok() {
        remember(project_id, session_id, Some(record), None);
    }
}

fn write(
    repository: &DomainRepository<'_>,
    session: &Value,
    record: Option<&LastTurnBranch>,
) -> Result<Value, DomainStateError> {
    let mut runtime = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    match record {
        Some(record) => runtime.insert(LAST_TURN_BRANCH.to_string(), record.to_value()),
        None => runtime.remove(LAST_TURN_BRANCH),
    };
    crate::accounts::endpoint::update_session_members(
        repository,
        session,
        &runtime,
        &[LAST_TURN_BRANCH],
    )
}

fn invalid(message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code: "invalidState",
        message: message.into(),
    }
}

/// The session's record and its folder's branch now, read for an answer.
fn read_target(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(String, String, Value, LastTurnBranch), DomainStateError> {
    let target =
        crate::session_chat_send::resolve_session_chat_send_target(state, params, "branchChange")?;
    let db = open_gxserver_database(&state.paths).map_err(|error| invalid(error.to_string()))?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repository
        .get_session(&target.project_id, &target.session_id)?
        .ok_or_else(|| invalid("This chat no longer exists."))?;
    let record = LastTurnBranch::of(&session)
        .ok_or_else(|| invalid("This chat has no branch to go back to."))?;
    Ok((target.project_id, target.session_id, session, record))
}

/// The card's close: it stays away while the folder is on the branch it was closed on.
pub(crate) async fn answer_dismiss(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let state_for_task = state.clone();
    let params = params.clone();
    let (project_id, session_id) = tokio::task::spawn_blocking(move || {
        let state = state_for_task;
        let (project_id, session_id, session, mut record) = read_target(&state, &params)?;
        record.dismissed_on = head_branch(&record.folder);
        let db =
            open_gxserver_database(&state.paths).map_err(|error| invalid(error.to_string()))?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        write(&repository, &session, Some(&record))?;
        remember(&project_id, &session_id, Some(record), None);
        Ok::<_, DomainStateError>((project_id, session_id))
    })
    .await
    .map_err(|error| invalid(error.to_string()))??;
    crate::server::republish_session_chat(state, &project_id, &session_id);
    Ok(())
}

/// Switch back: checks the branch this chat last ran on out in its folder again.
pub(crate) async fn answer_switch_back(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let state_for_task = state.clone();
    let params = params.clone();
    let (project_id, session_id, record) = tokio::task::spawn_blocking(move || {
        let (project_id, session_id, _, record) = read_target(&state_for_task, &params)?;
        Ok::<_, DomainStateError>((project_id, session_id, record))
    })
    .await
    .map_err(|error| invalid(error.to_string()))??;
    let switched = crate::server::folder_branch::switch_session_folder_back(
        state,
        &project_id,
        &session_id,
        &record.folder,
        &record.branch,
    )
    .await;
    crate::server::republish_session_chat(state, &project_id, &session_id);
    switched
}
