//! Which project a folder belongs to, whether its agents may use boxes, and the card that asks.

use std::path::{Path, PathBuf};

use ghostex_gx_cloud::agentbox::{self, Place};
use ghostex_gx_protocol::approval::SensitiveAction;
use ghostex_gx_protocol::cloud_box::{CloudProviderConnectionState, CloudProviderId};
use serde_json::{json, Map, Value};

use super::store::{self, Answer};
use crate::agentbox::run_boxes::Engine;
use crate::paths::GxserverPaths;
use crate::platform::git_program::own_git_command;
use crate::security::ActionRequest;
use crate::server::AppState;

/// The folder a command was asked for in.
#[derive(Clone, Debug)]
pub(super) struct Project {
    /// Every worktree of a project has this one: the repository's own folder.
    pub(super) key: String,
    pub(super) name: String,
    /// The worktree's main folder, and where in it the caller is.
    pub(super) worktree: PathBuf,
    pub(super) folder: String,
    pub(super) branch: Option<String>,
}

pub(super) fn git(folder: &Path, args: &[&str]) -> Option<String> {
    let output = own_git_command(folder, args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub(super) fn of_folder(cwd: &str) -> Answer<Project> {
    let cwd = Path::new(cwd);
    let real = cwd
        .is_absolute()
        .then(|| std::fs::canonicalize(cwd).ok())
        .flatten()
        .ok_or("Run this from a project's folder.")?;
    let mut top = real.clone();
    // A folder inside a submodule belongs to the project around it.
    loop {
        top = git(&top, &["rev-parse", "--show-toplevel"])
            .map(PathBuf::from)
            .ok_or("This folder isn't a git project. A box gets a project's files through git, so run `git init` here first.")?;
        match git(&top, &["rev-parse", "--show-superproject-working-tree"]) {
            Some(around) if !around.is_empty() => top = PathBuf::from(around),
            _ => break,
        }
    }
    let common = git(
        &top,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .and_then(|dir| std::fs::canonicalize(dir).ok())
    .ok_or("Git couldn't say which project this folder belongs to.")?;
    let named = if common.file_name().is_some_and(|name| name == ".git") {
        common.parent().unwrap_or(&common)
    } else {
        &common
    };
    Ok(Project {
        key: common.to_string_lossy().into_owned(),
        name: named
            .file_name()
            .map(|name| name.to_string_lossy().trim_end_matches(".git").to_string())
            .unwrap_or_else(|| "this project".to_string()),
        folder: real
            .strip_prefix(&top)
            .map(|inside| inside.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default(),
        branch: git(&top, &["symbolic-ref", "-q", "--short", "HEAD"]),
        worktree: top,
    })
}

pub(super) const SECURITY_WORK: &str = "Nothing was sent: this worktree's or branch's name says it is work on a security hole, and that stays on this computer until it is public. Run the command here.";

/// Work on a security hole nobody may read about yet stays on this computer. Its worktree or branch
/// is named after it, which is all there is to see.
pub(super) fn is_security_work(project: &Project) -> bool {
    let folder = project
        .worktree
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    names_security_work(&folder) || project.branch.as_deref().is_some_and(names_security_work)
}

pub(super) fn names_security_work(name: &str) -> bool {
    let name = name.to_lowercase();
    ["vuln", "ghsa", "cve-", "advisory", "embargo"]
        .iter()
        .any(|word| name.contains(word))
        || name
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word == "security" || word == "cve")
}

/// Whether this computer's agents have boxes at all: Cloud Boxes is on and a service is connected.
pub(crate) fn can_run(paths: &GxserverPaths) -> bool {
    crate::agentbox::cloud_boxes_enabled() && !connected(paths).is_empty()
}

/// The services a run can use, in the order they are tried.
pub(super) fn connected(paths: &GxserverPaths) -> Vec<super::super::store::StoredProvider> {
    [
        CloudProviderId::Instabox,
        CloudProviderId::Agent37,
        CloudProviderId::Boat,
    ]
    .iter()
    .filter_map(|provider| {
        super::super::store::read_provider(paths, provider)
            .ok()
            .flatten()
    })
    .filter(|stored| {
        stored.row.state == CloudProviderConnectionState::Connected && stored.key_sealed.is_some()
    })
    .collect()
}

/// The user's yes that came with a request.
///
/// CDXC:CloudBoxes 2026-12-25 WHY: `approval_for` runs before the call, and asks nothing when it can't
/// read the folder or AgentBox doesn't answer at that moment. The run finds both out anew, so a gate
/// that asked nothing let a run through that then allowed the project for good. It takes the yes itself.
pub(super) enum Yes {
    /// The user's own app, phone or terminal.
    Own,
    /// The project a card was approved for, if one was.
    Card(Option<String>),
}

impl Yes {
    /// Read on the request's own task: a blocking thread knows no caller.
    pub(super) fn of_request(state: &AppState) -> Self {
        use crate::audit::Actor;
        match Actor::current() {
            Actor::Owner { .. }
            | Actor::PairedDevice { .. }
            | Actor::SharedToken {
                claimed_session: None,
            } => Self::Own,
            _ => Self::Card(
                crate::audit::request_approval()
                    .and_then(|approval| state.security.approvals.consumed_target(&approval.id)),
            ),
        }
    }

    pub(super) fn covers(&self, project: &Project) -> bool {
        match self {
            Self::Own => true,
            Self::Card(approved) => approved.as_ref() == Some(&project.key),
        }
    }
}

fn agentbox_engine(
    paths: &GxserverPaths,
    provider: Option<&CloudProviderId>,
) -> Answer<(Place, Engine)> {
    let place = provider
        .and_then(agentbox::place)
        .ok_or("Say --on agentbox for a box on this computer, or --on agentbox:<server> for one on a server of the user's.")?;
    let engine = Engine::at(paths, &place)?;
    Ok((place, engine))
}

/// Whether AgentBox can make a box where `provider` says.
pub(super) fn agentbox_ready(
    paths: &GxserverPaths,
    provider: Option<&CloudProviderId>,
) -> Answer<()> {
    agentbox_engine(paths, provider)?.1.installed()
}

/// The project as it is allowed at one place of AgentBox's. A yes for the paid services isn't one for
/// Docker on this computer or on a server of the user's, nor the other way round, and one for a server
/// is for its address: the same name may mean another server later.
pub(super) fn at_agentbox(
    paths: &GxserverPaths,
    mut project: Project,
    provider: Option<&CloudProviderId>,
) -> Answer<Project> {
    let (place, engine) = agentbox_engine(paths, provider)?;
    let at = match (&place, engine.address()) {
        (Place::Server(name), Some(address)) => format!("{name}={address}:"),
        _ => String::new(),
    };
    project.key = format!("{}:{at}{}", agentbox::PROVIDER, project.key);
    project.name = format!("{} ({})", project.name, place.label());
    Ok(project)
}

/// The card for a project's first AgentBox box at one place.
fn agentbox_card(project: &Project, place: &Place, address: &str) -> ActionRequest {
    let (what, detail) = match place {
        Place::Computer => (
            format!("Run {}'s commands in a box on this computer", project.name),
            "AgentBox makes the box in Docker here, free, with up to half of this computer's processors and memory.".to_string(),
        ),
        Place::Server(server) => (
            format!("Run {}'s commands on your server {server} ({address})", project.name),
            "AgentBox makes the box in Docker there. The project's files go to that server, and Ghostex can't count what it costs.".to_string(),
        ),
    };
    ActionRequest::new(SensitiveAction::UseCloudBoxes, what).detail(format!(
        "{detail} Files git ignores, .env files, keys and your sign-ins stay out of it. Only for code you trust: a harmful program could get out of a box in Docker and into the computer it runs on. You are asked once for this project."
    ))
}

/// The approval a run action needs: the first one in a project, and a higher daily limit (`raise.rs`).
///
/// CDXC:CloudBoxes 2026-12-25 DECISION:
/// User, on which projects may use the boxes: "ask per project". One card the first time an agent wants a box in a project; its other worktrees, chats and later runs never ask again.
pub(crate) fn approval_for(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Option<ActionRequest> {
    let action = params.get("action").and_then(Value::as_str)?;
    match action {
        "runStart" | "runProject" => {
            if action == "runProject" && params.get("allowed") != Some(&json!(true)) {
                return None;
            }
            let project = of_folder(params.get("cwd").and_then(Value::as_str)?).ok()?;
            let provider = params
                .get("provider")
                .and_then(Value::as_str)
                .map(CloudProviderId::from_wire)
                .filter(|_| action == "runStart")
                .filter(agentbox::is);
            if provider.is_some() {
                let (place, engine) = agentbox_engine(paths, provider.as_ref()).ok()?;
                let key = at_agentbox(paths, project.clone(), provider.as_ref())
                    .ok()?
                    .key;
                if is_security_work(&project)
                    || store::project(paths, &key).ok()?.is_some()
                    || !engine.is_here()
                {
                    return None;
                }
                return Some(
                    agentbox_card(&project, &place, engine.address().unwrap_or_default())
                        .target(key.clone())
                        .params(json!({ "project": key }))
                        .shared(),
                );
            }
            let services = connected(paths);
            // A run that is refused anyway asks nothing. Allowing the project always does.
            let refused = services.is_empty() || is_security_work(&project);
            if (action == "runStart" && refused)
                || store::project(paths, &project.key).ok()?.is_some()
            {
                return None;
            }
            let services: Vec<&str> = match services.as_slice() {
                [] => vec!["the service you connect"],
                some => some.iter().map(|stored| stored.row.id.label()).collect(),
            };
            Some(
                ActionRequest::new(
                    SensitiveAction::UseCloudBoxes,
                    format!("Run {}'s heavy work on your cloud boxes", project.name),
                )
                .detail(format!(
                    "The project's files go to your own account at {}. Files git ignores, .env files, keys and databases stay here. At most ${:.0} a day. You are asked once for this project.",
                    services.join(" or "),
                    super::limits::daily_limit(paths)
                ))
                .target(project.key.clone())
                .params(json!({ "project": project.key }))
                .shared(),
            )
        }
        "runLimit" => super::raise::request(paths, params),
        _ => None,
    }
}
