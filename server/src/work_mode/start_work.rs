//! Starting work on a ticket (`/api/startWorkOnTicket`): a new agent session in a worktree on the
//! ticket's branch, linked to the ticket, with nothing typed into it.
//!
//! CDXC:WorkMode 2026-10-09 DECISION:
//! User: starting work on a ticket "should just start it but not send any message to that
//! agent": the session starts in a new worktree on the ticket's branch, linked to the ticket, and
//! the user types the first message. A second session on a ticket that already has one works in
//! the first one's worktree and branch (one ticket, one branch, one PR). The Work page's Start
//! chat, Create Linear ticket and `ghostex work-mode start` all come through here.

use std::path::Path;
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Map, Value};

use crate::agents::{read_agent_settings, DEFAULT_PROMPT_AGENT_ID};
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::{
    create_worktree_session, schedule_presentation_session_delta, AppState,
    ProjectWorktreeOperationError,
};
use crate::session_git_status::run_gh_command;
use crate::storage::open_gxserver_database;
use crate::worktree_sessions::{read_worktree_session_marker, slugify_branch_title};

use super::*;

/// The ticket a request names: exactly one Linear issue, one GitHub issue, one Jira issue or one
/// GitHub PR.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum WorkTicket {
    Linear(String),
    Github(u64),
    Jira(String),
    /// A PR number (as text) or URL, as `gh pr view` takes it.
    PullRequest(String),
}

impl WorkTicket {
    pub(crate) fn from_params(params: &Map<String, Value>) -> Result<Self, DomainStateError> {
        Self::of(WorkItemRef::from_params(params).map_err(DomainStateError::bad_request)?)
    }

    pub(crate) fn of(item: WorkItemRef) -> Result<Self, DomainStateError> {
        Ok(match item {
            WorkItemRef::Ticket(ticket) => match ticket.source {
                WorkSourceId::Linear => Self::Linear(ticket.id),
                WorkSourceId::Github => Self::Github(ticket.id.parse().map_err(|_| {
                    DomainStateError::bad_request("ticketId must be a GitHub issue number.")
                })?),
                WorkSourceId::Jira => Self::Jira(ticket.id),
            },
            WorkItemRef::PullRequest(selector) => Self::PullRequest(selector),
        })
    }

    /// The `setSessionWorkLinks`-shaped request that links a session to this ticket.
    fn link_request(&self) -> Map<String, Value> {
        let mut request = Map::new();
        match self {
            Self::Linear(identifier) => {
                request.insert("linearIssues".to_string(), json!([identifier]));
            }
            Self::Github(number) => {
                request.insert("githubIssues".to_string(), json!([number]));
            }
            Self::Jira(key) => {
                request.insert("jiraIssues".to_string(), json!([key]));
            }
            Self::PullRequest(selector) => {
                request.insert("pullRequest".to_string(), json!(selector));
            }
        }
        request
    }

    /// The ticket of a source, `None` for a PR.
    fn ticket_ref(&self) -> Option<TicketRef> {
        match self {
            Self::Linear(identifier) => Some(TicketRef::new(WorkSourceId::Linear, identifier)),
            Self::Github(number) => Some(TicketRef::new(WorkSourceId::Github, number.to_string())),
            Self::Jira(key) => Some(TicketRef::new(WorkSourceId::Jira, key)),
            Self::PullRequest(_) => None,
        }
    }

    /// Whether a session already works on this ticket, by its links or its worktree's branch.
    pub(crate) fn is_linked(&self, targets: &WorkTargets, worktree_branch: &str) -> bool {
        // A PR is decided by the PR's plan, which knows its number and branch.
        self.ticket_ref().is_some_and(|ticket| {
            targets.ids_of(ticket.source).contains(&ticket.id)
                || work_source(ticket.source).branch_names(worktree_branch, &ticket.id)
        })
    }
}

/// What start-work settled before the session is created.
pub(crate) struct TicketWorkPlan {
    project_id: String,
    agent_id: String,
    /// A worktree a session on this ticket already works in.
    pub(crate) existing_worktree: Option<String>,
    /// The ticket's branch, when there is no such worktree.
    pub(crate) branch: Option<String>,
    /// The links the new session gets.
    pub(crate) links: Map<String, Value>,
    /// `{ number, url }` when the ticket is a PR.
    pull_request: Option<Value>,
}

/// `params` with the `source` a `ticketId` sent without one names, decided here so every client
/// reads an ID the same way: GitHub for a number, Linear for anything else.
pub(crate) fn with_ticket_source(params: &Map<String, Value>) -> Map<String, Value> {
    let mut params = params.clone();
    let named = |key: &str| params.get(key).filter(|value| !value.is_null());
    let Some(ticket_id) = named("ticketId").filter(|_| named("source").is_none()) else {
        return params;
    };
    let number = ticket_id.as_u64().is_some()
        || ticket_id
            .as_str()
            .is_some_and(|text| text.trim().trim_start_matches('#').parse::<u64>().is_ok());
    // In a project whose tracker is Jira, `ACM-12` is a Jira issue.
    let jira_project = params
        .get("projectId")
        .and_then(Value::as_str)
        .is_some_and(|project_id| cached_project_work_tracker(project_id) == WorkSourceId::Jira);
    let source = if number {
        WorkSourceId::Github
    } else if jira_project {
        WorkSourceId::Jira
    } else {
        WorkSourceId::Linear
    };
    params.insert("source".to_string(), json!(source.as_wire()));
    params
}

pub(crate) async fn start_work_on_ticket(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, ProjectWorktreeOperationError> {
    let plan_state = state.clone();
    let plan_params = params.clone();
    let plan = tokio::task::spawn_blocking(move || {
        let params = with_ticket_source(&plan_params);
        let ticket = WorkTicket::from_params(&params)?;
        plan_ticket_work(&plan_state, &params, &ticket)
    })
    .await
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Start work task failed: {error}"),
    })??;
    let project_id = plan.project_id.clone();

    let mut create = Map::new();
    create.insert("projectId".to_string(), json!(project_id));
    create.insert("agentId".to_string(), json!(plan.agent_id));
    for (keys, target) in [
        (["model", "agentModel"], "agentModel"),
        (["effort", "agentEffort"], "agentEffort"),
    ] {
        if let Some(value) = keys.iter().find_map(|key| text_param(params, key)) {
            create.insert(target.to_string(), json!(value));
        }
    }
    match (&plan.existing_worktree, &plan.branch) {
        (Some(path), _) => {
            create.insert("existingWorktree".to_string(), json!({ "path": path }));
        }
        (None, Some(branch)) => {
            create.insert("branch".to_string(), json!(branch));
        }
        (None, None) => {
            return Err(
                DomainStateError::bad_request("No branch was found for this ticket.").into(),
            )
        }
    }
    let created = create_worktree_session(state, &create).await?;
    let session_id = created
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    // The session is live from here on: a link that fails to save is reported, not rolled back.
    // Off the async runtime: the link may wait while another save of the session's links holds
    // `hold_work_links_lock`.
    let (link_state, link_project, link_session, links) = (
        state.clone(),
        project_id.clone(),
        session_id.clone(),
        plan.links.clone(),
    );
    tokio::task::spawn_blocking(move || {
        link_session_to_ticket(&link_state, &link_project, &link_session, &links)
    })
    .await
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Start work task failed: {error}"),
    })??;
    Ok(json!({
        "projectId": project_id,
        "sessionId": session_id,
        "branch": created.get("branch").cloned().unwrap_or(Value::Null),
        "worktreePath": created.get("worktreePath").cloned().unwrap_or(Value::Null),
        "pullRequest": plan.pull_request.clone().unwrap_or(Value::Null),
        "links": plan.links,
    }))
}

/// `projectId`, else the project holding `path` (the CLI's current folder).
pub(crate) fn plan_ticket_work(
    state: &AppState,
    params: &Map<String, Value>,
    ticket: &WorkTicket,
) -> Result<TicketWorkPlan, DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project = resolve_work_mode_project(&repository, params)?;
    let project_id = project
        .get("projectId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let project_id = project_id.as_str();
    let agent_id = text_param(params, "agentId").unwrap_or_else(|| {
        read_agent_settings(&db)
            .ok()
            .and_then(|settings| {
                settings
                    .get("defaultPromptAgentId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| DEFAULT_PROMPT_AGENT_ID.to_string())
    });

    let pull_request = match ticket {
        WorkTicket::PullRequest(selector) => {
            let project_path = project
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let team_keys = project_linear_api_key(state, &project).and_then(|api_key| {
                refresh_linear_team_keys(&api_key);
                cached_linear_team_keys(linear_key_fingerprint(&api_key))
            });
            Some(plan_pull_request(
                project_path,
                team_keys.as_deref(),
                selector,
            )?)
        }
        _ => None,
    };
    let links = pull_request
        .as_ref()
        .map(|plan| plan.links.clone())
        .unwrap_or_else(|| ticket.link_request());
    let pull_request_value = pull_request
        .as_ref()
        .map(|plan| json!({ "number": plan.number, "url": plan.url }));

    let existing_worktree =
        existing_ticket_worktree(&repository, &project, ticket, pull_request.as_ref())?;
    if existing_worktree.is_some() {
        return Ok(TicketWorkPlan {
            project_id: project_id.to_string(),
            agent_id,
            existing_worktree,
            branch: None,
            links,
            pull_request: pull_request_value,
        });
    }

    let branch = match ticket.ticket_ref() {
        Some(ticket_ref) => {
            let credentials = WorkCredentials::new(&state.paths);
            let scope = TicketScope {
                project_id,
                workspace_id: crate::workspaces::stored_project_workspace_id(&project),
                cwd: project.get("path").and_then(Value::as_str),
                credentials: Some(&credentials),
            };
            work_source(ticket_ref.source)
                .branch_for(&scope, &ticket_ref.id)
                .map_err(|message| {
                    // The sources answer words only; this one keeps its code for Run in terminal.
                    if message == GITHUB_SIGN_IN_MESSAGE {
                        github_sign_in_required()
                    } else {
                        DomainStateError::bad_request(message)
                    }
                })?
        }
        None => {
            let plan = pull_request
                .as_ref()
                .ok_or_else(|| DomainStateError::bad_request("The PR could not be read."))?;
            plan.prepare_branch(
                project
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            )?;
            plan.branch.clone()
        }
    };
    Ok(TicketWorkPlan {
        project_id: project_id.to_string(),
        agent_id,
        existing_worktree: None,
        branch: Some(branch),
        links,
        pull_request: pull_request_value,
    })
}

/// The worktree of a session in the project that already works on the ticket (or on the PR, by its
/// plan), still on disk.
pub(crate) fn existing_ticket_worktree(
    repository: &DomainRepository,
    project: &Value,
    ticket: &WorkTicket,
    pull_request: Option<&PullRequestPlan>,
) -> Result<Option<String>, DomainStateError> {
    let project_id = project
        .get("projectId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    Ok(repository
        .list_sessions(Some(project_id))?
        .iter()
        .find_map(|session| {
            let marker = read_worktree_session_marker(session)?;
            if !Path::new(&marker.path).is_dir() {
                return None;
            }
            let targets = work_targets(project, session);
            let linked = match pull_request {
                Some(plan) => plan.is_linked(&targets, &marker.branch),
                None => ticket.is_linked(&targets, &marker.branch),
            };
            linked.then_some(marker.path)
        }))
}

/// The error code of a request that needs `gh auth login` first, so a client can offer Run in
/// terminal (`ghAuthLogin`, server/src/shown_commands/) beside the message; it answers as a bad
/// request, and clients that don't know the code show the message as before.
pub(crate) const GITHUB_SIGN_IN_REQUIRED: &str = "githubSignInRequired";
const GITHUB_SIGN_IN_MESSAGE: &str = "Sign in to GitHub first (gh auth login).";

fn github_sign_in_required() -> DomainStateError {
    DomainStateError {
        code: GITHUB_SIGN_IN_REQUIRED,
        message: GITHUB_SIGN_IN_MESSAGE.to_string(),
    }
}

/// `<gh user>/<number>-<slug of the title>`, like `yahia/218-arabic-plan-cards`.
pub(crate) fn github_issue_branch(cwd: &str, number: u64) -> Result<String, DomainStateError> {
    let login = github_login().ok_or_else(github_sign_in_required)?;
    let number_text = number.to_string();
    let title = run_gh_command(
        Some(cwd),
        &[
            "issue",
            "view",
            &number_text,
            "--json",
            "title",
            "--jq",
            ".title",
        ],
    )
    .map(|title| title.trim().to_string())
    .filter(|title| !title.is_empty())
    .ok_or_else(|| {
        DomainStateError::bad_request(format!("GitHub has no issue #{number} in this repository."))
    })?;
    Ok(match slugify_branch_title(&title) {
        Some(slug) => format!("{login}/{number}-{slug}"),
        None => format!("{login}/{number}"),
    })
}

/// The signed-in `gh` user, lowercased like Linear's branch names. Kept once known: it only
/// changes when the user signs in as someone else, and a restart picks that up.
fn github_login() -> Option<String> {
    static LOGIN: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    let cache = LOGIN.get_or_init(|| Mutex::new(None));
    if let Some(login) = cache.lock().ok().and_then(|login| login.clone()) {
        return Some(login);
    }
    let login = run_gh_command(None, &["api", "user", "--jq", ".login"])
        .map(|login| login.trim().to_ascii_lowercase())
        .filter(|login| {
            !login.is_empty() && login.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })?;
    if let Ok(mut cached) = cache.lock() {
        *cached = Some(login.clone());
    }
    Some(login)
}

fn link_session_to_ticket(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    request: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    link_started_session(&repository, &db, project_id, session_id, request)?;
    schedule_presentation_session_delta(state, &db, &repository, project_id, session_id)
}

/// The key a project's Linear calls use (its own, its workspace's, or the shared one).
pub(crate) fn project_linear_api_key(state: &AppState, project: &Value) -> Option<String> {
    linear_api_key(
        &state.paths,
        project.get("projectId").and_then(Value::as_str),
        crate::workspaces::stored_project_workspace_id(project),
    )
}

/// The Linear ticket IDs this project's sessions work on, for picking a new ticket's team.
pub(crate) fn project_linear_identifiers(
    state: &AppState,
    project_id: &str,
) -> Result<Vec<String>, DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Some(project) = repository.get_project(project_id)? else {
        return Ok(Vec::new());
    };
    Ok(repository
        .list_sessions(Some(project_id))?
        .iter()
        .flat_map(|session| work_targets(&project, session).ids_of(WorkSourceId::Linear))
        .collect())
}

fn text_param(params: &Map<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;

    fn ticket(request: Value) -> WorkTicket {
        WorkTicket::from_params(request.as_object().unwrap())
            .map_err(|error| error.message)
            .unwrap()
    }

    /// The targets of a session on no known branch, linked by hand to `work_links`.
    fn targets(work_links: Value) -> WorkTargets {
        let project = json!({ "projectId": "PStartWorkLinks", "path": "/gx-char/start-work" });
        let session = json!({
            "projectId": "PStartWorkLinks",
            "sessionId": "S1",
            "runtimeSettings": { "workLinks": work_links },
        });
        work_targets(&project, &session)
    }

    #[test]
    fn starting_work_links_the_new_session_to_its_ticket() {
        let request = |value: Value| Value::Object(ticket(value).link_request());
        assert_eq!(
            request(json!({ "source": "linear", "ticketId": "acm-1" })),
            json!({ "linearIssues": ["ACM-1"] })
        );
        assert_eq!(
            request(json!({ "source": "github", "ticketId": "#12" })),
            json!({ "githubIssues": [12] })
        );
        assert_eq!(
            request(json!({ "pullRequest": "https://github.com/acme/app/pull/5" })),
            json!({ "pullRequest": "https://github.com/acme/app/pull/5" })
        );
    }

    #[test]
    fn a_worktree_is_reused_when_its_session_links_the_ticket_or_its_branch_names_it() {
        let linear = ticket(json!({ "source": "linear", "ticketId": "ACM-1" }));
        let github = ticket(json!({ "source": "github", "ticketId": 12 }));
        let unlinked = targets(Value::Null);
        assert!(linear.is_linked(&targets(json!({ "linearIssues": ["ACM-1"] })), "main"));
        assert!(linear.is_linked(&unlinked, "leandro/acm-1-fix"));
        assert!(!linear.is_linked(&unlinked, "leandro/acm-2-fix"));
        assert!(!linear.is_linked(&targets(json!({ "githubIssues": [1] })), "main"));
        assert!(github.is_linked(&targets(json!({ "githubIssues": [12] })), "main"));
        assert!(github.is_linked(&unlinked, "leandro/12-fix"));
        assert!(!github.is_linked(&unlinked, "leandro/acm-12-fix"));
        let pull_request = ticket(json!({ "pullRequest": 5 }));
        assert!(!pull_request.is_linked(&targets(json!({ "pullRequest": 5 })), "main"));
    }
}
