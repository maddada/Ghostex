use super::*;

/*
CDXC:Worktrees 2026-11-16 DECISION:
User (Q3520 to Q3526, from Brewed Bytes on Discord: "Select any branch from folder/machine
selector"): the new chat bar's last part for This folder is a branch menu, not only a label. It lists
Recent (the branches this folder was on lately, from git's own checkout history), Local and Remote
(remote branches with no local copy yet), with a search that also offers to create the typed name
from the current branch. A pick checks the branch out in the project's own folder right away (Q3521),
so the bar always says the branch the folder is really on. Before it does:
- another session of the project that is working right now blocks the switch, because its files would
  change mid-turn; the bar offers a new worktree from that branch instead (Q3523);
- uncommitted changes ask first: switch and take them along (git carries them, or refuses on a clash
  with its own reason), start a new worktree from that branch, or cancel (Q3522).
Idle sessions of the project are not asked: they find the new branch on their next turn.
Since 2026-11-30 "working in the folder" is read by checkout across every project (`working_in_checkout` below), and the switch is `git switch` (`run_switch`).
SEE-ALSO: packages/gx-chat-core/src/menus/draft_worktree.rs (`folder_branch_menu`, the prompt),
apps/desktop/src/app/native_chat/draft_project_picker.rs, apps/mobile/app/src/chat/native/composer/WorktreeTray.tsx.
*/

/// How many branches the Recent section lists, the current one included.
const RECENT_LIMIT: usize = 5;
/// How far back the checkout history is read.
const REFLOG_DEPTH: &str = "400";

/// "2h ago", "yesterday", "3d ago" for a time `seconds` before now.
fn ago(seconds: i64) -> String {
    let minutes = seconds / 60;
    let hours = minutes / 60;
    let days = hours / 24;
    if minutes < 1 {
        "just now".to_string()
    } else if hours < 1 {
        format!("{minutes}m ago")
    } else if days < 1 {
        format!("{hours}h ago")
    } else if days < 2 {
        "yesterday".to_string()
    } else {
        format!("{days}d ago")
    }
}

/// The branches named by `git reflog`'s checkout lines (`HEAD@{<unix>}\tcheckout: moving from A to
/// B`), newest first, each with when the folder last moved onto it (the source of the newest move
/// counts at that move's time too, so the branch just left is listed).
pub(crate) fn parse_checkout_history(stdout: &str) -> Vec<(String, i64)> {
    let mut seen: Vec<(String, i64)> = Vec::new();
    let mut push = |name: &str, at: i64| {
        let name = name.trim();
        if !name.is_empty() && !seen.iter().any(|(known, _)| known == name) {
            seen.push((name.to_string(), at));
        }
    };
    for line in stdout.lines() {
        let Some((selector, subject)) = line.split_once('\t') else {
            continue;
        };
        let Some(moving) = subject.strip_prefix("checkout: moving from ") else {
            continue;
        };
        let Some((from, to)) = moving.rsplit_once(" to ") else {
            continue;
        };
        let at = selector
            .rsplit_once('{')
            .and_then(|(_, rest)| rest.strip_suffix('}'))
            .and_then(|stamp| stamp.parse::<i64>().ok())
            .unwrap_or(0);
        push(to, at);
        push(from, at);
    }
    seen
}

/// `[{name, ago}]`: the local branches this folder was on lately, newest first, the current one
/// included (its `ago` is empty). Read for the tray's Recent section.
pub(crate) fn recent_branches(path: &str, branches: &Value, current: Option<&str>) -> Value {
    let local: Vec<&str> = branches
        .as_array()
        .into_iter()
        .flatten()
        .filter(|branch| branch.get("remote").and_then(Value::as_bool) != Some(true))
        .filter_map(|branch| branch.get("name").and_then(Value::as_str))
        .collect();
    let history = crate::worktree_sessions::run_worktree_git(
        path,
        &[
            "reflog",
            "show",
            "--date=unix",
            "--format=%gd%x09%gs",
            "-n",
            REFLOG_DEPTH,
            "HEAD",
        ],
        crate::worktree_sessions::WORKTREE_GIT_COMMAND_TIMEOUT,
    )
    .unwrap_or_default();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0);
    let mut rows = Vec::new();
    if let Some(current) = current.filter(|current| local.contains(current)) {
        rows.push(json!({ "name": current, "ago": "" }));
    }
    for (name, at) in parse_checkout_history(&history) {
        if rows.len() >= RECENT_LIMIT {
            break;
        }
        if Some(name.as_str()) == current || !local.contains(&name.as_str()) {
            continue;
        }
        let when = if at > 0 { ago(now - at) } else { String::new() };
        rows.push(json!({ "name": name, "ago": when }));
    }
    Value::Array(rows)
}

/// Uncommitted changes to tracked files in `path` (new untracked files ride along harmlessly and
/// are not counted).
pub(super) fn changed_files(path: &str) -> usize {
    crate::worktree_sessions::run_worktree_git(
        path,
        &["status", "--porcelain", "--untracked-files=no"],
        crate::worktree_sessions::WORKTREE_GIT_COMMAND_TIMEOUT,
    )
    .map(|stdout| {
        stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count()
    })
    .unwrap_or(0)
}

/// Who is working in a checkout right now.
pub(super) enum Working {
    /// The chat that asks.
    Own,
    /// Another chat, by its title.
    Other(String),
}

/// BLOCKING. Whether a chat is working in the checkout `folder` is in, the asking chat first.
///
/// CDXC:Git 2026-11-30 WHY:
/// A branch switch changes the files of the whole checkout, so the guard is about the checkout, not a project or a folder path: with `shop` and `shop/docs` both added as projects, a switch from the `shop/docs` chat moved the checkout under a working `shop` chat (review of PR #934). Every project's chats are looked at and each one's folder is resolved to its checkout (`session_branch_change::checkout_root`). The new chat's switch used to block on any working chat of the project, also one in a worktree of its own that the switch never touches; it uses this check too.
pub(super) fn working_in_checkout(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    folder: &str,
) -> Option<Working> {
    let checkout = crate::session_branch_change::checkout_root(folder)?;
    let db = open_gxserver_database(&state.paths).ok()?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let projects = repository.list_projects().ok()?;
    let sessions = repository.list_sessions(None).ok()?;
    let now = now_iso();
    let text = |value: &Value, key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    let mut other = None;
    for session in &sessions {
        if crate::presentation::presentation_activity(session, &now) != "working" {
            continue;
        }
        let owner = text(session, "projectId");
        let project = projects
            .iter()
            .find(|project| text(project, "projectId") == owner);
        let same_checkout = crate::session_git_status::effective_session_git_cwd(session, project)
            .and_then(|cwd| crate::session_branch_change::checkout_root(&cwd))
            .is_some_and(|root| root == checkout);
        if !same_checkout {
            continue;
        }
        if owner == project_id && text(session, "sessionId") == session_id {
            return Some(Working::Own);
        }
        if other.is_none() {
            let title = text(session, "title");
            other = Some(if title.is_empty() {
                "Another chat".to_string()
            } else {
                title
            });
        }
    }
    other.map(Working::Other)
}

/// The same check off the async workers.
pub(super) async fn working_now(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    folder: &str,
) -> Option<Working> {
    let (state, project_id, session_id, folder) = (
        state.clone(),
        project_id.to_string(),
        session_id.to_string(),
        folder.to_string(),
    );
    tokio::task::spawn_blocking(move || {
        working_in_checkout(&state, &project_id, &session_id, &folder)
    })
    .await
    .ok()
    .flatten()
}

/// git's own reason for a refused switch, without its `hint:` lines: they tell a terminal user
/// which option or setting to try ("See 'git help check-ref-format'", "Disable this message
/// with ..."), which is no use on a card (review of PR #943).
pub(super) fn git_refusal(result: &Value, fallback: &str) -> String {
    let reason = operation_failure_message(result, fallback);
    let kept: Vec<&str> = reason
        .lines()
        .filter(|line| !line.trim_start().starts_with("hint:"))
        .collect();
    let kept = kept.join("\n").trim().to_string();
    if kept.is_empty() {
        fallback.to_string()
    } else {
        kept
    }
}

/// BLOCKING. Whether `reference` (`refs/heads/x`, `refs/remotes/origin/x`) exists in `folder`.
fn ref_exists(folder: &str, reference: &str) -> bool {
    crate::worktree_sessions::worktree_git_succeeds(
        folder,
        &["show-ref", "--verify", "--quiet", reference],
        crate::worktree_sessions::WORKTREE_GIT_COMMAND_TIMEOUT,
    )
}

/// Runs the switch and says how it went: `{state: "done", branch}` only when the folder's HEAD
/// is on the asked branch afterwards, else `{state: "failed", branch, message}` with git's reason.
pub(super) async fn run_switch(
    projects: &[Value],
    folder: &str,
    switch: &FolderSwitch,
) -> std::result::Result<Value, ProjectWorktreeOperationError> {
    let local = switch.local_name();
    let failed =
        |message: String| json!({ "state": "failed", "branch": switch.name, "message": message });
    // A remote row whose local branch does not exist yet is switched to by its full name
    // (`git switch --track origin/docs`), so a branch two remotes have can be picked. When the
    // local branch is there after all (the list was a moment old), the pick lands on it. A remote
    // row must name a branch of a remote: `--track` on a local branch's name would make a new
    // branch tracking that local one (review of PR #943).
    let track = if switch.remote && !switch.create {
        let (path, remote, name) = (
            folder.to_string(),
            format!("refs/remotes/{}", switch.name),
            format!("refs/heads/{local}"),
        );
        let (on_remote, has_local) = tokio::task::spawn_blocking(move || {
            (ref_exists(&path, &remote), ref_exists(&path, &name))
        })
        .await
        .unwrap_or((false, false));
        if !on_remote {
            return Ok(failed(format!(
                "{} is not a branch on a remote of this folder.",
                switch.name
            )));
        }
        !has_local
    } else {
        false
    };
    // A new branch must not read like one that is there (CDXC:Git 2026-11-30 DECISION on
    // `typed_operations::branch_name_skeleton`). "Too close", not "reads the same": the compare
    // form also joins names that look a little different (`v3` and `v³`).
    if switch.create {
        let (path, name) = (folder.to_string(), local.clone());
        let twin = tokio::task::spawn_blocking(move || {
            super::session_branch::look_alike_branch(&path, &name)
        })
        .await
        .ok()
        .flatten();
        if let Some(twin) = twin {
            return Ok(failed(format!(
                "The branch {twin} is too close to that name. Pick another name."
            )));
        }
    }
    let (action, branch) = if switch.create {
        ("switchNewBranch", local.clone())
    } else if track {
        ("switchTrackBranch", switch.name.clone())
    } else {
        ("switchBranch", local.clone())
    };
    let mut params = Map::new();
    params.insert("branch".to_string(), json!(branch));
    let result = run_project_git_action(projects, action, folder, params).await?;
    if exit_code(&result) != 0 {
        return Ok(failed(git_refusal(&result, "Could not switch the branch.")));
    }
    let path = folder.to_string();
    let on = tokio::task::spawn_blocking(move || crate::session_branch_change::head_branch(&path))
        .await
        .ok()
        .flatten();
    Ok(if on.as_deref() == Some(local.as_str()) {
        json!({ "state": "done", "branch": local })
    } else {
        failed(format!("Git did not move this folder onto {local}."))
    })
}

/// What `folderBranch` asks: `{name, remote?, create?, force?}`.
pub(super) struct FolderSwitch {
    pub(super) name: String,
    pub(super) remote: bool,
    pub(super) create: bool,
    pub(super) force: bool,
}

impl FolderSwitch {
    pub(super) fn read(value: &Value) -> std::result::Result<Self, DomainStateError> {
        let flag = |key: &str| value.get(key).and_then(Value::as_bool) == Some(true);
        let name = value
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        // Each kind of name Ghostex does not take has its own sentence for the card.
        if let Some(problem) =
            crate::typed_operations::git_branch_name_problem(name, flag("create"))
        {
            return Err(DomainStateError::bad_request(problem));
        }
        // A new branch whose name mixes look-alike letters of two alphabets reads like another
        // name (`typed_operations::mixes_look_alike_letters`).
        if flag("create") && crate::typed_operations::mixes_look_alike_letters(name) {
            return Err(DomainStateError::bad_request(
                "This name mixes letters of two alphabets that look the same. Pick another name.",
            ));
        }
        let name = name.to_string();
        Ok(Self {
            name,
            remote: flag("remote"),
            create: flag("create"),
            force: flag("force"),
        })
    }

    /// The local branch a pick lands on: a remote `origin/x` checks out as `x`, which git makes
    /// track it.
    pub(super) fn local_name(&self) -> String {
        if self.remote {
            self.name
                .split_once('/')
                .map_or(self.name.clone(), |(_, rest)| rest.to_string())
        } else {
            self.name.clone()
        }
    }
}

/// `folderBranch`: switches the project's own folder to a branch, or says why not yet. The answer
/// is the tray's full answer with `folderSwitch`: `{state: "done", branch}`, `{state: "blocked",
/// branch, session}`, `{state: "confirm", branch, changes}` or `{state: "failed", branch, message}`.
pub(crate) async fn switch_folder_branch(
    state: &AppState,
    project: &Value,
    session: &Value,
    request: &Value,
) -> std::result::Result<Value, ProjectWorktreeOperationError> {
    let switch = FolderSwitch::read(request)?;
    let project_id = value_text(project, "projectId")?;
    let session_id = value_text(session, "sessionId")?;
    let mut context_params = Map::new();
    context_params.insert("projectId".to_string(), json!(project_id));
    let context = resolve_project_worktree_operation_context(state, &context_params)?;
    let path = context.source_path.clone();
    let blocked = |working: Working| {
        let title = match working {
            Working::Own => "This chat".to_string(),
            Working::Other(title) => title,
        };
        json!({ "state": "blocked", "branch": switch.name, "session": title })
    };
    let outcome = if let Some(working) = working_now(state, &project_id, &session_id, &path).await {
        blocked(working)
    } else {
        let changes = if switch.create || switch.force {
            0
        } else {
            let path = path.clone();
            tokio::task::spawn_blocking(move || changed_files(&path))
                .await
                .unwrap_or(0)
        };
        if changes > 0 {
            json!({ "state": "confirm", "branch": switch.name, "changes": changes })
        // Looked at again right before git runs: a chat may have started its turn meanwhile.
        } else if let Some(working) = working_now(state, &project_id, &session_id, &path).await {
            blocked(working)
        } else {
            run_switch(&context.projects, &path, &switch).await?
        }
    };
    let mut answer = super::read_tray(state, project, session).await?;
    if let Some(object) = answer.as_object_mut() {
        object.insert("folderSwitch".to_string(), outcome);
    }
    Ok(answer)
}

/// The Branch changed card's Switch back (server/src/session_branch_change.rs): checks `branch` out
/// in the session's own `folder`. Refused, with what to do, while another session of the project
/// is working (its files would change mid-turn) or the folder has uncommitted changes (the card
/// has no room to ask whether to take them along, as the new chat's branch menu does).
pub(crate) async fn switch_session_folder_back(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    folder: &str,
    branch: &str,
) -> std::result::Result<(), DomainStateError> {
    let refused = |message: String| DomainStateError {
        code: "invalidState",
        message,
    };
    match working_now(state, project_id, session_id, folder).await {
        Some(Working::Own) => {
            return Err(refused(
                "This chat's agent is working. Switch back once it finishes.".to_string(),
            ));
        }
        Some(Working::Other(title)) => {
            return Err(refused(format!(
                "{title} is working in this folder. Switch back once it finishes."
            )));
        }
        None => {}
    }
    let path = folder.to_string();
    let changes = tokio::task::spawn_blocking(move || changed_files(&path))
        .await
        .unwrap_or(0);
    if changes > 0 {
        return Err(refused(
            "This folder has changes that are not committed. Commit or stash them, then switch back."
                .to_string(),
        ));
    }
    let mut context_params = Map::new();
    context_params.insert("projectId".to_string(), json!(project_id));
    let context = resolve_project_worktree_operation_context(state, &context_params)
        .map_err(|_| refused("Could not find this chat's project.".to_string()))?;
    // Said here, with what to do: a card that only said "Could not switch the branch." left the
    // user with nothing (review of PR #943).
    if let Some(problem) = crate::typed_operations::git_branch_name_problem(branch, false) {
        return Err(refused(problem.to_string()));
    }
    let mut params = Map::new();
    params.insert("branch".to_string(), json!(branch));
    let result = run_project_git_action(&context.projects, "switchBranch", folder, params)
        .await
        .map_err(|error| {
            // The refusal's own first line, which names no path.
            let message = match error {
                ProjectWorktreeOperationError::Domain(error) => error.message,
                ProjectWorktreeOperationError::Typed(error) => error.message,
                ProjectWorktreeOperationError::ProjectPath(_) => String::new(),
            };
            let line = message.lines().next().unwrap_or_default().trim();
            refused(if line.is_empty() {
                "Ghostex could not run the switch in this chat's folder.".to_string()
            } else {
                line.to_string()
            })
        })?;
    if exit_code(&result) == 0 {
        Ok(())
    } else {
        Err(refused(git_refusal(
            &result,
            "Git could not switch back, and gave no reason.",
        )))
    }
}
