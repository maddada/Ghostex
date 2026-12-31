//! `/api/readSessionWhere`: where one agent session runs, for the where pill at the left of the
//! chat box's pill strip (packages/gx-chat-core/src/extras/where_pill.rs).
//!
//! Read on the machine that runs the session, so every client sees the same facts: the project
//! (the parent's name for a worktree), the folder, this machine or the box the session runs in
//! (a Cloud Box or an agentbox), the worktree, the branch with its lines changed against the
//! default branch, its pull request, how far it is ahead of and behind its upstream, how many files
//! have uncommitted changes, the agent's account and the terminal backend that keeps the session.
//! The machine's own name (`location.computer`, its host name, the one phones and other computers
//! pair with) comes with it; a client that saved its own name for that machine shows that instead.
//!
//! Unlike `/api/readSessionDetails` it does not depend on the Session details extension, and it is
//! cheap: the branch and lines changed come from the Session details panel's own cache
//! (`session_details::read_changes`), the rest from a short cache of three git reads.
//!
//! CDXC:SessionChat 2026-11-17 DECISION:
//! User, from the where pill mockups (Q3781 to Q3785): a two-part pill at the left end of the pill strip always shows the project, the machine and the branch; hovering shows a card with the project, machine, Cloud Box, branch, worktree, pull request, counts, folder, agent and terminal; a click opens the same details with Copy branch and Open folder. Ahead and behind and the changed-file count are new per session reads, made here.
//! SEE-ALSO: packages/gx-chat-core/src/extras/where_pill.rs (what the pill shows), apps/desktop/src/app/native_chat/where_pill.rs (the drawing).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};
use crate::storage::open_gxserver_database;

/// How long the ahead, behind and changed-file counts are reused for one folder.
const COUNTS_FRESH_FOR: Duration = Duration::from_secs(20);

fn failure(code: &'static str, message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code,
        message: message.into(),
    }
}

fn text_param(params: &Map<String, Value>, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

fn text(value: &Value, pointer: &str) -> Option<String> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// `/api/readSessionWhere {projectId, sessionId, counts?}`. With `counts: false` no git runs: `git`
/// has only its branch, read from HEAD, and `countsLeftOut`.
pub(crate) async fn handle_read_session_where_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let outcome = async {
        let params = read_domain_rpc_params(body)?;
        let (project_id, session_id) = (
            text_param(&params, "projectId"),
            text_param(&params, "sessionId"),
        );
        if project_id.is_empty() || session_id.is_empty() {
            return Err(failure(
                "invalidParams",
                "readSessionWhere requires projectId and sessionId.",
            ));
        }
        let state = state.clone();
        let ask = if params.get("look") == Some(&Value::Bool(true)) {
            Ask::Look
        } else if params.get("counts") == Some(&Value::Bool(false)) {
            Ask::NoCounts
        } else {
            Ask::Poll
        };
        tokio::task::spawn_blocking(move || read_where(&state, &project_id, &session_id, ask))
            .await
            .map_err(|error| failure("internalError", error.to_string()))?
    }
    .await;
    match outcome {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

/// Who asks for the where line's facts, which says how its changed files and lines are read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// `counts: false`: they aren't on screen, so git isn't started.
    NoCounts,
    /// Asks again and again, so the kept lines do while new ones are read.
    Poll,
    /// `look: true`: somebody opened the card. It asks this once, so it waits for the new lines, and
    /// `git.fresh` says whether they came in time.
    Look,
}

fn read_where(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    ask: Ask,
) -> Result<Value, DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| {
        failure(
            "internalError",
            format!("SQLite gxserver state error: {error}"),
        )
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| failure("notFound", "The session no longer exists."))?;
    let project = repository.get_project(project_id)?;
    let parent = project
        .as_ref()
        .and_then(|project| text(project, "/worktree/parentProjectId"))
        .and_then(|parent_id| repository.get_project(&parent_id).ok().flatten());
    drop(db);

    let agent = crate::session_chat_follower::session_chat_display_agent_for_session(&session);
    let folder = crate::session_git_status::effective_session_git_cwd(&session, project.as_ref());
    let environment = crate::session_details::read_environment(
        &session,
        project.as_ref(),
        folder.as_deref(),
        &state.paths.home_dir,
        agent.as_deref(),
    );
    let worktree = environment["worktree"] == Value::Bool(true);
    // Main Hub's sessions are named Ghostex AI, its name since 2026-11-27 (session_details/environment.rs).
    let main_hub = environment["mainHub"] == Value::Bool(true);
    let project_name = if main_hub {
        Some("Ghostex AI".to_string())
    } else {
        project.as_ref().and_then(|project| text(project, "/name"))
    };
    let parent_name = parent.as_ref().and_then(|parent| text(parent, "/name"));
    let git = folder.as_deref().and_then(|folder| {
        let without_counts = || {
            crate::session_git_status::git_stamp::resolve_repo_layout(Path::new(folder))?;
            let branch = crate::session_branch_change::head_branch(folder);
            Some(json!({ "branch": branch, "countsLeftOut": true }))
        };
        if ask == Ask::NoCounts {
            return without_counts();
        }
        let mut git = if ask == Ask::Look {
            let (git, fresh) = crate::session_details::read_changes_now(folder);
            let Some(mut git) = git else {
                if fresh {
                    return None;
                }
                // A first read that takes too long: the branch is known, and the rest is asked again.
                let mut git = without_counts()?;
                git["fresh"] = json!(false);
                return Some(git);
            };
            git["fresh"] = json!(fresh);
            git
        } else {
            crate::session_details::read_changes(folder)?
        };
        // The kept answer may be from before a `git switch` (it is handed out while a new one is
        // read): the branch is the HEAD file's, which costs one small read.
        if let Some(branch) = crate::session_branch_change::head_branch(folder) {
            git["branch"] = json!(branch);
        }
        let counts = read_counts(folder, git["branch"].as_str().unwrap_or_default());
        if let (Some(git), Some(counts)) = (git.as_object_mut(), counts.as_object()) {
            git.extend(counts.clone());
        }
        Some(git)
    });
    // CDXC:SessionChat 2026-11-18 DECISION:
    // User: "i have email hidden but ur showing it here pls fix" (the where pill's Agent row showed
    // the account's email under Settings > Accounts > Hide account emails). With it on, the account
    // and its email leave this machine masked the way every other account surface masks them, so
    // the raw email never reaches the desktop card or the phone, which has no such setting.
    let hide_emails = crate::session_chat_notice::account_emails_hidden();
    Ok(json!({
        // A worktree shows under its parent's name; its own folder is the worktree's name.
        "project": parent_name.clone().or(project_name),
        "mainHub": main_hub,
        "folder": folder,
        "folderLabel": environment["folderLabel"],
        "location": location(&session),
        "worktree": worktree.then(|| json!({
            "name": folder
                .as_deref()
                .and_then(|folder| Path::new(folder).file_name())
                .map(|name| name.to_string_lossy().to_string()),
            "parentProject": parent_name,
        })),
        // The branch chip opens a branch picker (`/api/sessionBranch`,
        // server/worktree_ops/session_branch.rs); a client only offers it when this says so, so
        // a gxserver from before it keeps a chip that only shows.
        "branchSwitch": git.is_some() && crate::server::session_branch::session_can_switch_branch(&session),
        "git": git,
        "agent": agent,
        "account": account_text(&environment["account"], hide_emails),
        "accountEmail": account_text(&environment["accountEmail"], hide_emails),
        "terminal": terminal_backend(&session),
    }))
}

/// An account text field, masked by `mask_account_text` when Hide account emails is on.
fn account_text(value: &Value, hide_emails: bool) -> Value {
    match value.as_str() {
        Some(text) if hide_emails => json!(ghostex_gx_core::mask_account_text(text)),
        _ => value.clone(),
    }
}

/// `{kind, label, computer}`: `cloudBox` with its provider for a session on a Cloud Box's own
/// gxserver, `box` with its provider for an agentbox session, else `local`, the machine that
/// answered. `computer` is that machine's own name in every case.
fn location(session: &Value) -> Value {
    let computer = crate::connected_computers::this_computer_name();
    use ghostex_gx_protocol::cloud_box::{SessionCloudBoxRuntime, CLOUD_BOX_RUNTIME_SETTINGS_KEY};
    let cloud_box = session
        .get("runtimeSettings")
        .and_then(|settings| settings.get(CLOUD_BOX_RUNTIME_SETTINGS_KEY))
        .filter(|record| record.get("pending").and_then(Value::as_bool) != Some(true))
        .and_then(|record| serde_json::from_value::<SessionCloudBoxRuntime>(record.clone()).ok())
        .filter(|runtime| !runtime.box_id.is_empty());
    if let Some(runtime) = cloud_box {
        return json!({
            "kind": "cloudBox",
            "label": runtime.provider.label(),
            "computer": computer,
        });
    }
    match crate::agentbox::session_agentbox(session) {
        Some(agentbox) => json!({
            "kind": "box",
            "label": crate::agentbox::provider_label(&agentbox.provider),
            "computer": computer,
        }),
        None => json!({"kind": "local", "computer": computer}),
    }
}

/// The program that keeps the session's terminal (`zmx`, `tmux`, `zellij`, `wmx`), or `None` when
/// none does.
fn terminal_backend(session: &Value) -> Option<String> {
    crate::server::read_session_persistence_provider(session)
        .map(|provider| provider.trim().to_ascii_lowercase())
        .filter(|provider| !provider.is_empty() && provider != "off")
}

struct Counts {
    at: Instant,
    value: Value,
}

fn counts_cache() -> &'static Mutex<HashMap<String, Counts>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Counts>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

/// `{upstream, ahead, behind, changedFiles}` for the checkout at `cwd`: commits ahead of and behind
/// its upstream (`null` without one), and the files `git status` lists. Blocking; reused for
/// [`COUNTS_FRESH_FOR`] while the folder stays on `branch`, whose upstream the counts are against,
/// and past that for as long as nothing changed where a folder watch can tell ([`kept_counts`]).
///
/// CDXC:Git 2026-12-30 WHY:
/// GitHub #3524: several chats of one project on screen ask in the same moment (they start together,
/// and wake together when their window is uncovered), all found nothing kept yet, and each ran its
/// own `git status`. One reads now and the others take its answer.
fn read_counts(cwd: &str, branch: &str) -> Value {
    let key = format!("{cwd}\u{1f}{branch}");
    if let Some(recent) = recent_counts(&key) {
        return recent;
    }
    let reading = counts_lock(&key);
    let _turn = reading
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(recent) = recent_counts(&key) {
        return recent;
    }
    kept_counts(cwd, &key, || {
        let value = probe_counts(cwd);
        if let Ok(mut cache) = counts_cache().lock() {
            if cache.len() > 64 {
                cache.clear();
            }
            cache.insert(
                key.clone(),
                Counts {
                    // From the end of the read, so the chats that waited for it take its answer
                    // however long it took.
                    at: Instant::now(),
                    value: value.clone(),
                },
            );
        }
        value
    })
}

/// The counts read less than [`COUNTS_FRESH_FOR`] ago.
fn recent_counts(key: &str) -> Option<Value> {
    let cache = counts_cache().lock().ok()?;
    let recent = cache.get(key)?;
    (recent.at.elapsed() < COUNTS_FRESH_FOR).then(|| recent.value.clone())
}

/// Held while `key`'s counts are read.
fn counts_lock(key: &str) -> Arc<Mutex<()>> {
    static READING: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut reading = READING
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // Locks nobody holds or waits on are dropped, so the map stays as small as the reads running.
    reading.retain(|_, lock| Arc::strong_count(lock) > 1);
    reading.entry(key.to_string()).or_default().clone()
}

/// The counts of `key`'s last `probe`, or a new one once something in the folder or its Git folders
/// changed (`platform::folder_watch`).
///
/// CDXC:Git 2026-12-30 WHY:
/// GitHub #3524 (macOS, a repository with about 180,000 files): the where pill asks every 30
/// seconds, later than [`COUNTS_FRESH_FOR`], so its `git status` ran again on every ask whether or
/// not anything had changed, seconds of processor time each. The lines changed beside it were kept
/// by a watch already (`session_details/changes.rs`).
#[cfg(any(windows, target_os = "macos"))]
fn kept_counts(cwd: &str, key: &str, probe: impl FnOnce() -> Value) -> Value {
    use crate::platform::folder_watch::{ChangeGatedCache, GitFolders, Look, MAX_WATCH_START_WAIT};
    static KEPT: OnceLock<ChangeGatedCache<Value>> = OnceLock::new();
    let kept = KEPT.get_or_init(|| ChangeGatedCache::named("sessionWhere"));
    // `look_watched`: a folder too big to watch keeps an answer for 30 seconds, as long as the pill
    // waits between two asks, so its counts could get a minute old. They are read each time there.
    let ticket = match kept.look_watched(key, Path::new(cwd), GitFolders::WithSharedRefs) {
        Look::Kept(value) => return value,
        Look::Read(ticket) => Some(ticket),
        Look::Start(claim) => claim.start_within(MAX_WATCH_START_WAIT),
        Look::Starting => None,
    };
    let value = probe();
    // A read that failed or ran out of time is asked again: no changed files, or an upstream
    // without the commits ahead of it.
    let whole = !value["changedFiles"].is_null()
        && (value["upstream"].is_null() || !value["ahead"].is_null());
    if let Some(ticket) = ticket.filter(|_| whole) {
        kept.remember(key, ticket, value.clone());
    }
    value
}

/// Linux has no folder watch: every ask past [`COUNTS_FRESH_FOR`] reads.
#[cfg(not(any(windows, target_os = "macos")))]
fn kept_counts(_cwd: &str, _key: &str, probe: impl FnOnce() -> Value) -> Value {
    probe()
}

/// The three git reads behind [`read_counts`].
fn probe_counts(cwd: &str) -> Value {
    let git = |args: &[&str]| crate::session_git_status::run_git_probe_command(cwd, args);
    let upstream = git(&[
        "rev-parse",
        "--abbrev-ref",
        "--symbolic-full-name",
        "@{upstream}",
    ])
    .map(|upstream| upstream.trim().to_string())
    .filter(|upstream| !upstream.is_empty());
    let (ahead, behind) = upstream
        .as_ref()
        .and_then(|_| git(&["rev-list", "--left-right", "--count", "HEAD...@{upstream}"]))
        .and_then(|counts| {
            let mut parts = counts.split_whitespace().map(|n| n.parse::<u64>().ok());
            Some((parts.next()??, parts.next()??))
        })
        .map_or((Value::Null, Value::Null), |(ahead, behind)| {
            (json!(ahead), json!(behind))
        });
    let changed_files = git(&[
        "status",
        "--porcelain=v1",
        "--untracked-files=normal",
        "--ignore-submodules=dirty",
    ])
    .map_or(Value::Null, |status| {
        json!(status
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count())
    });
    json!({
        "upstream": upstream,
        "ahead": ahead,
        "behind": behind,
        "changedFiles": changed_files,
    })
}
