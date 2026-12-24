//! `ghostex box prepare-session [--request <file>]`: get the checkout up to date, put the session
//! on its own branch (Q1005: from the latest base branch, not the snapshot's), copy the ticked
//! secret files in, pick the session's login, and start the agent session on the box's gxserver
//! with the first message.

use std::path::{Path, PathBuf};

use ghostex_gx_protocol::cloud_box::{
    box_files, BoxPrepareSessionRequest, BoxPrepareSessionResult, SessionCloudBoxRuntime,
    CLOUD_BOX_RUNTIME_SETTINGS_KEY,
};
use serde_json::{json, Map, Value};

use super::git::{default_branch, folder_name, git, has_origin, is_repository};
use super::{logins, state};
use crate::ghostex_cli::{args::Flags, rpc};

/// How long prepare waits for the agent to report its own session id after starting.
const AGENT_SESSION_ID_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

fn read_request(path: Option<&str>) -> Result<BoxPrepareSessionRequest, String> {
    let ticket = state::require_ticket()?;
    let path = path.map(PathBuf::from).unwrap_or_else(|| {
        state::private_dir(&ticket.provider).join(box_files::PREPARE_SESSION_REQUEST)
    });
    let request: BoxPrepareSessionRequest = serde_json::from_slice(
        &std::fs::read(&path).map_err(|error| format!("Can't read {}: {error}", path.display()))?,
    )
    .map_err(|error| {
        format!(
            "{} is not a prepare-session request: {error}",
            path.display()
        )
    })?;
    if request.box_id != ticket.box_id {
        return Err(format!(
            "That request is for {}, but this is {}.",
            request.box_id, ticket.box_id
        ));
    }
    if request.checkout_path.trim().is_empty() || !request.checkout_path.starts_with('/') {
        return Err("The request needs an absolute checkoutPath.".to_string());
    }
    Ok(request)
}

/// Clones the repository when the box has no checkout yet (a blank box), else fetches.
fn ensure_checkout(request: &BoxPrepareSessionRequest) -> Result<PathBuf, String> {
    let checkout = PathBuf::from(&request.checkout_path);
    if !checkout.exists() {
        let url = request.repo_url.as_deref().ok_or_else(|| {
            format!(
                "{} is not on this box and the request names no repository to clone.",
                checkout.display()
            )
        })?;
        if let Some(parent) = checkout.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("Can't make {}: {error}", parent.display()))?;
        }
        let signed_in = is_github(url) && github_login_for_git(Path::new("/"));
        // gh's login serves git only over https, so a signed-in box clones a GitHub SSH origin
        // (`git@github.com:o/r.git`) as the https form of the same repository.
        let clone_url = match github_https_form(url) {
            Some(https) if signed_in => https,
            _ => url.to_string(),
        };
        git(
            checkout.parent().unwrap_or(Path::new("/")),
            &["clone", &clone_url, &checkout.to_string_lossy()],
        )
        .map_err(|error| needs_github_login(url, signed_in, error))?;
    } else if !is_repository(&checkout) {
        return Err(format!("{} is not a git checkout.", checkout.display()));
    } else if has_origin(&checkout) {
        git(&checkout, &["fetch", "--prune", "origin"])?;
    }
    Ok(checkout)
}

/// Whether `url` (https, ssh:// or scp-like `git@github.com:o/r`) is on github.com, by its host.
fn is_github(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    host.split(':')
        .next()
        .unwrap_or_default()
        .eq_ignore_ascii_case("github.com")
}

/// The https form of a GitHub SSH origin (`git@github.com:o/r.git`, `ssh://git@github.com/o/r`);
/// `None` for anything else.
fn github_https_form(url: &str) -> Option<String> {
    if !is_github(url) {
        return None;
    }
    let path = match url.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("ssh") => rest.split_once('/')?.1,
        Some(_) => return None,
        None => url.split_once(':')?.1,
    };
    let path = path.trim_start_matches('/');
    (!path.is_empty()).then(|| format!("https://github.com/{path}"))
}

/// Whether the box is signed in to GitHub (`gh`, saved in the project's snapshot, Q1019); when it
/// is, git is set to use that login, so a private repository clones.
fn github_login_for_git(dir: &Path) -> bool {
    let gh = |args: &[&str]| {
        std::process::Command::new("gh")
            .args(args)
            .current_dir(dir)
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|output| output.status.success())
    };
    gh(&["auth", "status"]) && gh(&["auth", "setup-git"])
}

/// CDXC:CloudBoxes 2026-11-21 WHY: a box with no GitHub login can't clone a private repository,
/// and the chat showed git's own words ("could not read Username for 'https://github.com':
/// terminal prompts disabled"). Said plainly. The message never repeats the URL: an origin can
/// carry a token (`https://user:ghp_…@github.com/…`), which git's own error leaves out.
/// Only GitHub refusing a caller with no login counts: over https that reads the same for a
/// private repository and a mistyped public one, so both get this message; a 403 or "Repository
/// not found" (a login without access) keeps git's error.
fn needs_github_login(url: &str, signed_in: bool, error: String) -> String {
    let refused = [
        "could not read Username",
        "Authentication failed",
        "Permission denied (publickey)",
        "Host key verification failed",
    ]
    .iter()
    .any(|sign| error.contains(sign));
    if !is_github(url) || signed_in || !refused {
        return error;
    }
    "This box isn't signed in to GitHub, so it can't clone this project's repository: a private repository needs a GitHub login on the box, saved in the project's snapshot."
        .to_string()
}

/// `origin/<base>` when the remote has it, else the local `<base>`.
fn start_point(checkout: &Path, base: &str) -> String {
    let remote = format!("origin/{base}");
    if git(checkout, &["rev-parse", "--verify", "--quiet", &remote]).is_ok() {
        remote
    } else {
        base.to_string()
    }
}

fn branch_exists(checkout: &Path, branch: &str) -> bool {
    git(
        checkout,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_ok()
}

/// `wanted`, or `wanted-2`, `-3`… when this box or origin already has that branch, so a session
/// never lands on someone else's work (Q1005: every session gets a new branch).
fn unique_branch(checkout: &Path, wanted: &str) -> String {
    let taken = |name: &str| {
        branch_exists(checkout, name)
            || git(
                checkout,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/remotes/origin/{name}"),
                ],
            )
            .is_ok()
    };
    (1..100)
        .map(|attempt| {
            if attempt == 1 {
                wanted.to_string()
            } else {
                format!("{wanted}-{attempt}")
            }
        })
        .find(|name| !taken(name))
        .unwrap_or_else(|| format!("{wanted}-{}", std::process::id()))
}

/// Lets the agent push its branch (Q1014): `git push` sets the upstream itself, git signs in
/// through `gh` when the snapshot carries a GitHub login (Q1019), and commits get the gh user's
/// name when the box has none. Best effort: without gh the push asks for credentials and fails,
/// which the agent reports.
fn prepare_push(cwd: &Path) {
    let _ = git(cwd, &["config", "push.autoSetupRemote", "true"]);
    let gh = |args: &[&str]| {
        std::process::Command::new("gh")
            .args(args)
            .current_dir(cwd)
            .stdin(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    if gh(&["auth", "status"]).is_none() {
        return;
    }
    let _ = gh(&["auth", "setup-git"]);
    if git(cwd, &["config", "user.email"]).is_err() {
        if let Some(login) =
            gh(&["api", "user", "--jq", ".login"]).filter(|login| !login.is_empty())
        {
            let name = gh(&["api", "user", "--jq", ".name // empty"])
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| login.clone());
            let _ = git(cwd, &["config", "user.name", &name]);
            let _ = git(
                cwd,
                &[
                    "config",
                    "user.email",
                    &format!("{login}@users.noreply.github.com"),
                ],
            );
        }
    }
}

/// Uncommitted changes, leaving out the secret files box mode copied in.
fn has_changes(checkout: &Path, placed: &state::Placed) -> bool {
    git(checkout, &["status", "--porcelain"])
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.get(3..))
        .any(|path| {
            let absolute = checkout.join(path.trim_matches('"'));
            !placed
                .secret_files
                .iter()
                .any(|file| Path::new(&file.path) == absolute)
        })
}

/// Puts the session's folder on its branch and returns the folder.
fn prepare_branch(
    checkout: &Path,
    request: &BoxPrepareSessionRequest,
    placed: &state::Placed,
) -> Result<PathBuf, String> {
    let base = request
        .base_branch
        .clone()
        .filter(|base| !base.trim().is_empty())
        .or_else(|| default_branch(checkout))
        .ok_or_else(|| "Can't tell which branch to start from.".to_string())?;
    let from = start_point(checkout, &base);
    let branch = request
        .branch
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        .map(|name| unique_branch(checkout, name));
    let branch = branch.as_deref();
    if request.worktree {
        let branch = branch.ok_or("A worktree on the box needs a branch name.")?;
        let parent = checkout.parent().unwrap_or(Path::new("/"));
        let name = checkout
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "project".to_string());
        let folder = parent
            .join(format!("{name}-worktrees"))
            .join(folder_name(branch));
        if is_repository(&folder) {
            return Ok(folder);
        }
        let folder_text = folder.to_string_lossy().into_owned();
        if branch_exists(checkout, branch) {
            git(checkout, &["worktree", "add", &folder_text, branch])?;
        } else {
            // `--no-track`: the new branch must not take `origin/<base>` as its upstream, or the
            // agent's plain `git push` is refused; its first push sets its own (push.autoSetupRemote).
            git(
                checkout,
                &[
                    "worktree",
                    "add",
                    "--no-track",
                    "-b",
                    branch,
                    &folder_text,
                    &from,
                ],
            )?;
        }
        return Ok(folder);
    }
    let current = git(checkout, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_default();
    let target = branch.unwrap_or(base.as_str());
    if current == target {
        if branch.is_none() && from != base {
            // This folder on the base branch: bring it up to date when that is a fast-forward.
            let _ = git(checkout, &["merge", "--ff-only", &from]);
        }
        return Ok(checkout.to_path_buf());
    }
    if has_changes(checkout, placed) {
        return Err(format!(
            "The box's checkout has uncommitted changes on {current}; start this session in a new worktree instead."
        ));
    }
    if branch_exists(checkout, target) {
        git(checkout, &["checkout", target])?;
    } else {
        git(checkout, &["checkout", "--no-track", "-b", target, &from])?;
    }
    Ok(checkout.to_path_buf())
}

/// A project-relative path that stays inside the project.
fn inside(cwd: &Path, relative: &str) -> Option<PathBuf> {
    let relative = Path::new(relative);
    let safe = !relative.is_absolute()
        && relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)));
    safe.then(|| cwd.join(relative))
}

/// Copies the ticked secret files into the session's folder and records them.
pub(crate) fn place_secret_files(
    cwd: &Path,
    secrets: &ghostex_gx_protocol::cloud_box::BoxSecretsFile,
    placed: &mut state::Placed,
) -> Result<Vec<String>, String> {
    let mut written = Vec::new();
    for file in &secrets.files {
        let target = inside(cwd, &file.path)
            .ok_or_else(|| format!("\"{}\" is not a path inside the project.", file.path))?;
        state::write_private(&target, file.contents.as_bytes())?;
        let entry = state::PlacedSecretFile {
            path: target.to_string_lossy().into_owned(),
            source: file.path.clone(),
        };
        if !placed.secret_files.contains(&entry) {
            placed.secret_files.push(entry);
        }
        written.push(target.to_string_lossy().into_owned());
    }
    Ok(written)
}

fn text<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

/// The agent session id the box's gxserver learned for the session, waiting a little for the
/// agent's first hook.
fn wait_for_agent_session_id(project_id: &str, session_id: &str, flags: &Flags) -> Option<String> {
    let started = std::time::Instant::now();
    loop {
        if let Ok(snapshot) =
            rpc::call_gxserver_rpc("/api/readPresentationSnapshot", &json!({}), flags)
        {
            let found = snapshot
                .pointer("/snapshot/sessions")
                .and_then(Value::as_array)
                .and_then(|sessions| {
                    sessions.iter().find(|session| {
                        text(session, "/projectId") == Some(project_id)
                            && text(session, "/sessionId") == Some(session_id)
                    })
                })
                .and_then(|session| text(session, "/agentSessionId").map(str::to_string));
            if found.is_some() {
                return found;
            }
        }
        if started.elapsed() >= AGENT_SESSION_ID_WAIT {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

/// The home draft's model and effort, as the box's `createAgentSession` takes them: it launches
/// Claude with `--model`/`--effort` and Codex with `-m`/`model_reasoning_effort`, like a local
/// create, and the session's pill reads them from that command.
fn session_model_params(request: &BoxPrepareSessionRequest, params: &mut Value) {
    for (key, value) in [
        ("agentModel", &request.agent_model),
        ("agentEffort", &request.agent_effort),
    ] {
        if let Some(value) = value
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            params[key] = json!(value);
        }
    }
}

pub(crate) fn run_prepare_session(
    request_path: Option<&str>,
) -> Result<BoxPrepareSessionResult, String> {
    let request = read_request(request_path)?;
    let ticket = state::require_ticket()?;
    // Logins are copied into the private folder below.
    state::ensure_private_dir(&ticket.provider)?;
    let mut placed = state::read_placed()?;
    // Agent 37's base image has Node and Git but no coding agents. Keep existing
    // installations on snapshots and use the same installer as Settings on a blank box.
    if ticket.provider == ghostex_gx_protocol::cloud_box::CloudProviderId::Agent37 {
        let agent = request.agent_id.as_str();
        if matches!(agent, "codex" | "claude" | "opencode" | "pi")
            && !std::process::Command::new("sh")
                .args(["-c", r#"command -v "$1""#, "sh", agent])
                .output()
                .is_ok_and(|out| out.status.success())
        {
            let output =
                std::process::Command::new(ghostex_gx_protocol::cloud_box::BOX_GHOSTEX_BIN)
                    .args(["agent-cli", "install", agent])
                    .output()
                    .map_err(|e| e.to_string())?;
            if !output.status.success() {
                return Err(format!("Couldn't install {agent} on the Agent 37 box."));
            }
        }
    }
    let checkout = ensure_checkout(&request)?;
    let cwd = prepare_branch(&checkout, &request, &placed)?;
    let secrets = logins::read_secrets(&ticket.provider);
    place_secret_files(&cwd, &secrets, &mut placed)?;
    let cwd_text = cwd.to_string_lossy().into_owned();
    if !placed.checkouts.contains(&cwd_text) {
        placed.checkouts.push(cwd_text.clone());
    }
    state::write_placed(&placed)?;

    let account = logins::activate(
        &ticket.provider,
        &request.agent_id,
        request.account_id.as_deref(),
    )?;
    let runs_claude = request.agent_id == "claude"
        || account
            .as_ref()
            .is_some_and(|account| account.kind == logins::CLAUDE_BOX_TOKEN);
    if runs_claude {
        logins::prepare_claude_folder(&cwd)?;
    }
    prepare_push(&cwd);

    let branch = git(&cwd, &["rev-parse", "--abbrev-ref", "HEAD"])
        .ok()
        .filter(|name| name != "HEAD");
    let flags = Flags::default();
    let project =
        rpc::call_gxserver_rpc("/api/addProjectPath", &json!({ "path": cwd_text }), &flags)
            .map_err(|error| format!("The box's gxserver did not add the project: {error}"))?;
    let project_id = text(&project, "/project/projectId")
        .ok_or("The box's gxserver added the project without an id.")?
        .to_string();
    let cloud_box = SessionCloudBoxRuntime {
        box_id: ticket.box_id.clone(),
        provider: ticket.provider.clone(),
        home_project_id: request
            .home_project_id
            .clone()
            .or(ticket.home_project_id.clone()),
        home_machine_id: request
            .home_machine_id
            .clone()
            .or(ticket.home_machine_id.clone()),
        home_session_id: request.home_session_id.clone(),
        snapshot_id: request.snapshot_id.clone(),
        branch: branch.clone(),
        agent_session_id: None,
    };
    let mut runtime = Map::new();
    runtime.insert(
        CLOUD_BOX_RUNTIME_SETTINGS_KEY.to_string(),
        serde_json::to_value(&cloud_box).unwrap_or_default(),
    );
    if let Some(message) = request
        .first_message
        .as_deref()
        .filter(|message| !message.trim().is_empty())
    {
        runtime.insert("firstUserMessage".to_string(), json!(message));
    }
    let mut params = json!({
        "agentId": request.agent_id,
        "projectId": project_id,
        "runtimeSettings": Value::Object(runtime),
    });
    session_model_params(&request, &mut params);
    if let Some(title) = request
        .title
        .as_deref()
        .filter(|title| !title.trim().is_empty())
    {
        params["title"] = json!(title);
    }
    let created = rpc::call_gxserver_rpc("/api/createAgentSession", &params, &flags)
        .map_err(|error| format!("The box's gxserver did not create the session: {error}"))?;
    let session_id = text(&created, "/session/sessionId")
        .ok_or("The box's gxserver created no session.")?
        .to_string();
    rpc::call_gxserver_rpc(
        "/api/startSessionProvider",
        &json!({ "projectId": project_id, "sessionId": session_id }),
        &flags,
    )
    .map_err(|error| format!("The session was created but did not start: {error}"))?;
    // `firstUserMessage` only names the session; the message itself goes through the session's
    // chat queue as its startup send, which holds it until the agent's input is up (the way
    // `ghostex board start-work` delivers a bead's prompt).
    let message = request
        .first_message
        .as_deref()
        .filter(|message| !message.trim().is_empty());
    // The pictures home copied into the private folder go with it (a message of pictures alone too).
    let images: Vec<&String> = request
        .image_paths
        .iter()
        .filter(|path| Path::new(path).is_file())
        .collect();
    if message.is_some() || !images.is_empty() {
        rpc::call_gxserver_rpc(
            "/api/queueSessionChatPrompt",
            &json!({
                "projectId": project_id,
                "sessionId": session_id,
                "text": message.unwrap_or_default(),
                "imagePaths": images,
                "startupSend": true,
            }),
            &flags,
        )
        .map_err(|error| {
            format!("The session started but its first message was not queued: {error}")
        })?;
    }
    let agent_session_id = text(&created, "/session/runtimeSettings/agentSessionId")
        .map(str::to_string)
        .or_else(|| wait_for_agent_session_id(&project_id, &session_id, &flags));
    Ok(BoxPrepareSessionResult {
        project_id,
        session_id,
        cwd: cwd_text,
        branch,
        agent_session_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_is_created_on_the_drafts_model_and_effort() {
        let mut params = json!({"agentId": "claude", "projectId": "P1"});
        let request = BoxPrepareSessionRequest {
            agent_id: "claude".to_string(),
            agent_model: Some("claude-opus-5-5".to_string()),
            agent_effort: Some("high".to_string()),
            ..BoxPrepareSessionRequest::default()
        };
        session_model_params(&request, &mut params);
        assert_eq!(params["agentModel"], "claude-opus-5-5");
        assert_eq!(params["agentEffort"], "high");

        // Nothing picked: the box's own default, and no empty flag.
        let mut params = json!({"agentId": "codex"});
        let request = BoxPrepareSessionRequest {
            agent_id: "codex".to_string(),
            agent_effort: Some("  ".to_string()),
            ..BoxPrepareSessionRequest::default()
        };
        session_model_params(&request, &mut params);
        assert!(params.get("agentModel").is_none());
        assert!(params.get("agentEffort").is_none());
    }

    /// On the box, `createAgentSession` launches Claude and Codex on the request's model and
    /// effort, and the session's pill shows them before the agent reports anything.
    #[test]
    fn the_box_session_runs_and_shows_the_requested_model() {
        use crate::domain::DomainRepository;
        use crate::session_chat_options::{
            read_session_chat_launch_selection, SessionChatOptionAgent,
        };
        let home = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(home.path().join("ghostex")));
        crate::storage::initialize_gxserver_storage(&paths).unwrap();
        let db = crate::storage::open_gxserver_database(&paths).unwrap();
        let repository = DomainRepository::new(&db, "box-session-model-test");
        let project = repository
            .create_project(
                json!({"path": home.path(), "name": "Box"})
                    .as_object()
                    .unwrap(),
            )
            .unwrap();
        for (agent, option_agent, model, effort, flags) in [
            (
                "claude",
                SessionChatOptionAgent::Claude,
                "claude-opus-5-5",
                "high",
                ["--model claude-opus-5-5", "--effort high"],
            ),
            (
                "codex",
                SessionChatOptionAgent::Codex,
                "gpt-6.1-sol",
                "xhigh",
                ["gpt-6.1-sol", "model_reasoning_effort=xhigh"],
            ),
        ] {
            let request = BoxPrepareSessionRequest {
                agent_id: agent.to_string(),
                agent_model: Some(model.to_string()),
                agent_effort: Some(effort.to_string()),
                ..BoxPrepareSessionRequest::default()
            };
            let mut params = json!({"agentId": agent, "projectId": project["projectId"]});
            session_model_params(&request, &mut params);
            let resolved = crate::agents::create_agent_session_params_for_project(
                &db,
                &project,
                params.as_object().unwrap(),
            )
            .unwrap();
            let session = repository.create_session(&resolved, false).unwrap();
            let command = session
                .pointer("/launchSettings/agentLaunchPlan/command")
                .or_else(|| session.pointer("/runtimeSettings/agentCommand"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            for flag in flags {
                assert!(command.contains(flag), "{agent}: {command}");
            }
            let shown = read_session_chat_launch_selection(
                &repository,
                project["projectId"].as_str().unwrap(),
                session["sessionId"].as_str().unwrap(),
                Some(option_agent),
            )
            .unwrap();
            assert!(shown.model.is_some(), "{agent}: no model in the pill");
            assert_eq!(shown.effort.unwrap().value, effort);
            if agent == "claude" {
                assert!(
                    shown.model.unwrap().label.contains("Opus"),
                    "the pill names the model the box runs"
                );
            } else {
                assert_eq!(shown.model.unwrap().value, model);
            }
        }
    }
}
