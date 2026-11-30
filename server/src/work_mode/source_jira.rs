//! Jira Cloud as a ticket source: issues named `ACM-12`, matched in branches by the project keys
//! the workspace's Jira sign-in can see, listed from the account's and the linked projects' open
//! issues. Create ticket opens Jira's own Create page (jira.rs).

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

use serde_json::Value;

use super::*;

pub(crate) struct JiraSource;

const NO_JIRA_SIGN_IN: &str =
    "Sign in to Jira first: Settings > Workspaces, or ghostex issues jira.";

impl JiraSource {
    /// The workspace sign-in a scope's project uses: the workspace the background pass found it in
    /// (a worktree follows its parent checkout), else the one it stores.
    fn credential(scope: &TicketScope) -> Option<JiraCredential> {
        let found = project_jira(scope.project_id);
        let workspace_id = found
            .as_ref()
            .map(|found| found.workspace_id.as_str())
            .or(scope.workspace_id);
        scope.credentials?.jira_credential(workspace_id)
    }

    /// The credential's fingerprint and site, or, on the projection, what the pass found.
    fn known(scope: &TicketScope) -> Option<(u64, String)> {
        Self::credential(scope)
            .map(|credential| (credential.fingerprint(), credential.site))
            .or_else(|| project_jira(scope.project_id).map(|found| (found.fingerprint, found.site)))
    }
}

pub(crate) fn ticket_of_jira_issue(issue: JiraIssue, site: &str, me: Option<&str>) -> Ticket {
    let assigned_to_me = me.is_some() && issue.assignee_id.as_deref() == me;
    Ticket {
        status: jira_status(
            issue.status_category.as_deref(),
            issue.status_name.as_deref(),
        ),
        url: Some(jira_browse_url(site, &issue.key)),
        ticket: TicketRef::new(WorkSourceId::Jira, issue.key),
        title: issue.summary,
        updated_at: issue.updated,
        state: issue.status_category,
        assignee: issue.assignee_name.map(|name| WorkItemPerson {
            name,
            avatar_url: issue.assignee_avatar,
            is_me: assigned_to_me,
        }),
        assigned_to_me,
        labels: issue.labels,
        cycle: None,
        branch_name: None,
        project: None,
        pull_request_urls: Vec::new(),
        team: issue.project_key,
    }
}

impl WorkSource for JiraSource {
    fn name(&self, _scope: &TicketScope) -> Cow<'static, str> {
        Cow::Borrowed("Jira")
    }

    fn link_kind(&self) -> Cow<'static, str> {
        Cow::Borrowed("jira")
    }

    fn key(&self, id: &str, _repo: &str) -> String {
        format!("jira:{id}")
    }

    fn label(&self, id: &str) -> String {
        id.to_string()
    }

    fn untitled(&self, id: &str) -> String {
        id.to_string()
    }

    fn keys_name_a_repo(&self) -> bool {
        false
    }

    fn invalid_ref(&self, text: &str) -> String {
        format!("\"{text}\" is not a Jira issue key like ACM-12.")
    }

    fn team_of(&self, id: &str) -> Option<String> {
        id.rsplit_once('-').map(|(project, _)| project.to_string())
    }

    fn parse_ref(&self, text: &str) -> Option<String> {
        normalize_jira_key(text)
    }

    fn can_read(&self, scope: &TicketScope) -> bool {
        Self::credential(scope).is_some()
    }

    fn tickets_in_branch(&self, scope: &TicketScope, branch: &str) -> Vec<String> {
        Self::known(scope)
            .and_then(|(fingerprint, _)| cached_jira_project_keys(fingerprint))
            .map(|keys| linear_identifiers_in_branch(branch, &keys))
            .unwrap_or_default()
    }

    fn branch_names(&self, branch: &str, id: &str) -> bool {
        self.team_of(id).is_some_and(|project| {
            linear_identifiers_in_branch(branch, &[project]).contains(&id.to_string())
        })
    }

    fn tickets_in_pull_request(
        &self,
        known_keys: &[String],
        pull_request: &PullRequestText,
    ) -> Vec<String> {
        linear_identifiers_in_branch(pull_request.head, known_keys)
    }

    /// One request per sign-in: the account's issues plus the projects its sessions link.
    fn plan_list(&self, projects: &[WorkProjectInput], plan: &mut WorkFeedPlan) {
        let mut requests: HashMap<u64, JiraFeedRequest> = HashMap::new();
        for input in projects
            .iter()
            .filter(|input| input.tracker == WorkSourceId::Jira)
        {
            let Some(credential) = input.credentials.jira_credential(Some(&input.workspace_id))
            else {
                continue;
            };
            let request =
                requests
                    .entry(credential.fingerprint())
                    .or_insert_with(|| JiraFeedRequest {
                        credential,
                        project_keys: BTreeSet::new(),
                    });
            for session in &input.sessions {
                for key in work_targets(&input.project, session).ids_of(WorkSourceId::Jira) {
                    if let Some(project) = self.team_of(&key) {
                        request.project_keys.insert(project);
                    }
                }
            }
        }
        plan.jira = requests.into_values().collect();
    }

    fn list_stale(&self, plan: &WorkFeedPlan) -> bool {
        jira_feeds_stale(&plan.jira)
    }

    fn refresh_list(&self, plan: &WorkFeedPlan, force: bool) {
        refresh_jira_feeds(&plan.jira, force);
    }

    /// Each sign-in's project keys, then the issues the sessions link.
    fn refresh_tickets(&self, pass: &TicketPass) {
        let mut credentials: HashMap<u64, JiraCredential> = HashMap::new();
        for project_id in pass.projects.keys() {
            let Some(found) = project_jira(project_id) else {
                continue;
            };
            if let Some(credential) = pass.credentials.jira_credential(Some(&found.workspace_id)) {
                credentials.insert(credential.fingerprint(), credential);
            }
        }
        let mut budget = MAX_JIRA_REQUESTS_PER_PASS;
        for credential in credentials.values() {
            if budget == 0 {
                break;
            }
            if refresh_jira_project_keys(credential) {
                budget -= 1;
            }
        }

        let mut wanted: HashMap<u64, Vec<String>> = HashMap::new();
        for session in pass.sessions {
            let Some((project_id, project)) = session
                .get("projectId")
                .and_then(Value::as_str)
                .and_then(|project_id| pass.projects.get_key_value(project_id))
            else {
                continue;
            };
            let Some(found) = project_jira(project_id) else {
                continue;
            };
            wanted
                .entry(found.fingerprint)
                .or_default()
                .extend(work_targets(project, session).ids_of(WorkSourceId::Jira));
        }
        for (fingerprint, keys) in &wanted {
            if budget == 0 {
                break;
            }
            if let Some(credential) = credentials.get(fingerprint) {
                budget = budget.saturating_sub(refresh_jira_issues(credential, keys, budget));
            }
        }
    }

    fn known_keys(&self, scope: &TicketScope, plan: &WorkFeedPlan) -> Vec<String> {
        let mut keys: Vec<String> = plan
            .jira
            .iter()
            .flat_map(|request| request.project_keys.iter().cloned())
            .collect();
        keys.extend(
            Self::known(scope)
                .and_then(|(fingerprint, _)| cached_jira_project_keys(fingerprint))
                .unwrap_or_default(),
        );
        keys
    }

    fn list_holds_every_open_ticket(&self) -> bool {
        false
    }

    fn status_follows_pull_request(&self) -> bool {
        false
    }

    fn cached_list(&self, _projects: &[WorkProjectInput], plan: &WorkFeedPlan) -> SourceList {
        let mut list = SourceList::default();
        for request in &plan.jira {
            list.known_keys.extend(request.project_keys.iter().cloned());
            list.known_keys.extend(
                cached_jira_project_keys(request.credential.fingerprint()).unwrap_or_default(),
            );
            match cached_jira_feed(request) {
                Some(Ok(issues)) => {
                    list.tickets
                        .extend(issues.into_iter().map(|issue| ListedTicket {
                            ticket: ticket_of_jira_issue(
                                issue,
                                &request.credential.site,
                                request.credential.account_id.as_deref(),
                            ),
                            project_id: None,
                            repo: String::new(),
                        }))
                }
                Some(Err(error)) => list.errors.push(format!("Jira: {error}")),
                None => {}
            }
        }
        list
    }

    fn cached_ticket(&self, scope: &TicketScope, id: &str) -> TicketRead {
        let Some((fingerprint, site)) = Self::known(scope) else {
            return TicketRead::Unread;
        };
        match cached_jira_issue(fingerprint, id) {
            Some(Some(issue)) => TicketRead::Found(ticket_of_jira_issue(issue, &site, None)),
            Some(None) => TicketRead::NotFound,
            None => TicketRead::Unread,
        }
    }

    fn read_detail(&self, scope: &TicketScope, id: &str, force: bool) -> Result<Value, String> {
        let credential = Self::credential(scope).ok_or(NO_JIRA_SIGN_IN)?;
        cached_detail(
            format!("jira:{}:{id}", credential.fingerprint()),
            force,
            || fetch_jira_issue_detail(&credential, id),
        )
    }

    /// Jira's own Create page makes Jira issues (CDXC:WorkMode 2026-11-28 in jira.rs).
    fn create(&self, scope: &TicketScope, _draft: &TicketDraft) -> Result<CreatedTicket, String> {
        let credential = Self::credential(scope).ok_or(NO_JIRA_SIGN_IN)?;
        Err(format!(
            "Create Jira issues on Jira's own page: {}",
            jira_create_url(&credential.site)
        ))
    }

    /// `acm-12-fix-the-login`, from the issue's summary.
    fn branch_for(&self, scope: &TicketScope, id: &str) -> Result<String, String> {
        let credential = Self::credential(scope).ok_or(NO_JIRA_SIGN_IN)?;
        let answer = fetch_jira_issue(&credential, id, "summary")
            .map_err(|error| error.message(&format!("issue {id}")))?;
        let key = id.to_ascii_lowercase();
        Ok(
            match answer
                .pointer("/fields/summary")
                .and_then(Value::as_str)
                .and_then(crate::worktree_sessions::slugify_branch_title)
            {
                Some(slug) => format!("{key}-{slug}"),
                None => key,
            },
        )
    }
}
