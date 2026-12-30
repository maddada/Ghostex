//! What a Git menu row, the project header's Git button, a Git hotkey and the sidebar's Git and
//! worktree menu items do. Ported from the old runtime's `runSidebarGitAction`,
//! `runSidebarGitPromptAction`, `runSidebarGitPullRequestAgentWorkflow`, `runGitMutation` and their
//! remote twins; the decisions are gx-core's (`plan_git_action_before_read`,
//! `plan_git_action_after_read`).

use ghostex_gx_core::git_menu::{
    GitAction, GitActionStep, GitMutation, GitState, GitToastLevel, agent_workflow_title,
    plan_git_action_after_read, plan_git_action_before_read, pull_request_agent_prompt,
    user_visible_git_error,
};
use ghostex_gx_core::{Event, Intent, ProjectKey};
use serde_json::{Value, json};

use super::calls;
use super::hud::GitReadOptions;
use super::prompt_agent::{HudAgent, PromptAgentLaunch};
use super::review::CommitRun;
use super::scope::{GitScope, ScopeMiss};
use super::toasts::{ToastOptions, new_toast_id};
use crate::GhostexGpuiApp;
use crate::app::consts::{
    GPUI_SIDEBAR_NATIVE_PROJECT_PATH_ACTION_MESSAGE_TYPE,
    GPUI_SIDEBAR_NATIVE_PROJECT_PATH_ACTION_MESSAGE_VERSION,
};
use crate::app::gx_store::host::now_ms;

/// Longest Git error shown as a toast's text; a longer one goes behind Copy details.
const GIT_TOAST_PLAIN_CHARS: usize = 160;

/// Where a Git action came from.
#[derive(Clone, Debug)]
pub(crate) enum GitActionTarget {
    /// A sidebar group (a project's own, a user-made one inside it, or a remote project's).
    Group(String),
    /// A scoped project id (the titlebar's active project).
    Project(String),
}

/// The pull request agent workflow's inputs.
#[derive(Debug, Default)]
pub(crate) struct PullRequestWorkflow {
    pub(crate) agent_id: Option<String>,
    pub(crate) file_paths: Option<Vec<String>>,
    pub(crate) has_explicit_file_selection: bool,
    pub(crate) has_commit: bool,
    pub(crate) message: String,
    /// On the default branch: move the work onto a new branch first.
    pub(crate) create_branch: bool,
    /// The commit bar's Commit this starts.
    pub(crate) run: Option<CommitRun>,
}

impl GhostexGpuiApp {
    /// A titlebar Git menu row, the Commit button or a Git hotkey: a fixed selector only
    /// (`handleGpuiTitlebarGitAction`). `refresh` is the menu opening.
    pub(crate) fn gx_store_git_titlebar_action(
        &mut self,
        selector: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if selector == crate::app::consts::GPUI_TITLEBAR_GIT_ACTION_REFRESH_SELECTOR {
            self.git_refresh_titlebar_menu(cx);
            return true;
        }
        let Some(action) = GitAction::from_selector(selector) else {
            return false;
        };
        match self.git_active_scoped_project_id() {
            Some(active) => self.git_run_action(GitActionTarget::Project(active), action, cx),
            None => self.git_toast(
                GitToastLevel::Warning,
                "Git unavailable",
                ToastOptions::described("Select a project in the sidebar, then try again."),
                cx,
            ),
        }
        true
    }

    /// The sidebar commands this family answers. Returns whether it did, in which case the command
    /// must not also reach the old runtime.
    pub(crate) fn gx_store_run_sidebar_git(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if command.get("type").and_then(Value::as_str) != Some("command") {
            return false;
        }
        let Some(message) = command.get("message") else {
            return false;
        };
        let text = |key: &str| {
            message
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        match message.get("type").and_then(Value::as_str) {
            Some("runSidebarGitAction") => {
                let Some(action) =
                    text("action").and_then(|action| GitAction::from_selector(&action))
                else {
                    return true;
                };
                let target = match (text("groupId"), text("projectId")) {
                    (Some(group_id), _) => GitActionTarget::Group(group_id),
                    (None, Some(project_id)) => GitActionTarget::Project(project_id),
                    (None, None) => match self.git_active_scoped_project_id() {
                        Some(active) => GitActionTarget::Project(active),
                        None => {
                            self.git_toast(
                                GitToastLevel::Warning,
                                "Git unavailable",
                                ToastOptions::described(
                                    "Select a project in the sidebar, then try again.",
                                ),
                                cx,
                            );
                            return true;
                        }
                    },
                };
                self.git_run_action(target, action, cx);
                true
            }
            Some("exportSessionTranscript") => {
                if let Some(session_id) = text("sessionId") {
                    self.git_export_session_transcript(&session_id, cx);
                }
                true
            }
            Some("promptDeleteWorktreeForGroup") => {
                if let Some(group_id) = text("groupId") {
                    self.git_prompt_delete_worktree(&group_id, cx);
                }
                true
            }
            Some("promptRenameWorktreeForGroup") => {
                if let Some(group_id) = text("groupId") {
                    self.git_prompt_rename_worktree(&group_id, cx);
                }
                true
            }
            _ => false,
        }
    }

    /// `runSidebarGitAction`.
    pub(crate) fn git_run_action(
        &mut self,
        target: GitActionTarget,
        action: GitAction,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store.git.counters.actions += 1;
        let names_remote = match &target {
            GitActionTarget::Group(id) | GitActionTarget::Project(id) => id.starts_with("remote:"),
        };
        let resolved = match &target {
            GitActionTarget::Group(group_id) => self.git_scope_for_group(group_id),
            GitActionTarget::Project(project_id) => self.git_scope_for_project(project_id),
        };
        let scope = match resolved {
            Ok(scope) => scope,
            Err(ScopeMiss::RemoteUnavailable) | Err(ScopeMiss::Unknown) if names_remote => {
                let key = match &target {
                    GitActionTarget::Group(id) => ghostex_gx_core::group_project(id),
                    GitActionTarget::Project(id) => ProjectKey::parse_workspace_project_id(id),
                };
                let machine_id = key.and_then(|key| key.machine.remote_id().map(str::to_string));
                return self.git_remote_disconnected_notice(machine_id.as_deref(), cx);
            }
            Err(ScopeMiss::RemoteUnavailable) => {
                return self.git_remote_disconnected_notice(None, cx);
            }
            Err(ScopeMiss::Unknown) => {
                return self.git_toast(
                    GitToastLevel::Warning,
                    "Git unavailable",
                    ToastOptions::described("Select a project in the sidebar, then try again."),
                    cx,
                );
            }
        };
        if !scope.is_remote() && !self.git_scope_is_active(&scope) {
            self.git_go_to_project(&scope.key, cx);
        }
        if let Some(GitActionStep::PromptWorkflow { title, prompt }) =
            plan_git_action_before_read(action)
        {
            self.git_run_prompt_workflow(scope, title, prompt, None, None, cx);
            return;
        }
        let read = self.git_refresh_state(
            scope.clone(),
            match scope.is_remote() {
                true => GitReadOptions::default(),
                false => GitReadOptions {
                    force: true,
                    publish_busy: true,
                    toast_on_failure: true,
                    ..GitReadOptions::default()
                },
            },
            cx,
        );
        cx.spawn(async move |this, cx| {
            let state = read.await;
            let _ = this.update(cx, |this, cx| {
                this.git_act_on_state(scope, action, state, cx);
            });
        })
        .detach();
    }

    /// The project an action is about comes into view, where the user is: in Flow its strip, which
    /// leaves the project Classic was on alone.
    pub(crate) fn git_go_to_project(&mut self, project: &ProjectKey, cx: &mut gpui::Context<Self>) {
        #[cfg(not(ghostex_web))]
        if self.islands_on() {
            self.islands_focus_project(project, cx);
            return;
        }
        self.git_focus_project(project, cx);
    }

    /// `focusProjectId`: the store's focus moves to the project and, on this computer, the Agents
    /// workspace follows it (`resolveGitProjectForMessage`, a worktree delete's parent).
    pub(crate) fn git_focus_project(&mut self, project: &ProjectKey, cx: &mut gpui::Context<Self>) {
        let output = self.gx_store.core.handle(
            Event::Intent(Intent::FocusProject {
                project: project.clone(),
            }),
            now_ms(),
        );
        if !output.changes.is_empty() {
            self.gx_store.sidebar_list.note_changes(&output.changes);
            self.gx_store_update_sidebar_list(cx);
        }
        if project.machine.is_local() {
            self.swap_agents_workspace_to_project_id(Some(project.project_id.clone()), cx);
        }
    }

    fn git_act_on_state(
        &mut self,
        scope: GitScope,
        action: GitAction,
        state: GitState,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(step) =
            plan_git_action_after_read(action, &state, scope.is_worktree(), scope.is_remote())
        else {
            return;
        };
        match step {
            GitActionStep::Toast(toast) => self.git_planned_toast(&toast, cx),
            GitActionStep::PromptWorkflow { title, prompt } => {
                self.git_run_prompt_workflow(scope, title, prompt, None, Some(state), cx);
            }
            GitActionStep::Review(review) => self.git_open_review(&scope, &state, review, cx),
            GitActionStep::OpenExistingPullRequest => {
                self.git_open_existing_pull_request(&scope, cx);
            }
            GitActionStep::PullRequestAgentWorkflow => {
                self.git_run_pull_request_agent_workflow(
                    scope,
                    state,
                    PullRequestWorkflow::default(),
                    cx,
                );
            }
            GitActionStep::Mutation {
                mutation,
                started,
                finished,
            } => {
                let params = match mutation {
                    GitMutation::Push => json!({ "projectId": scope.project_id(), "push": true }),
                    GitMutation::Sync => json!({ "projectId": scope.project_id(), "sync": true }),
                };
                self.git_run_mutation(&scope, started, finished, params, None, cx)
                    .detach();
            }
        }
    }

    /// The agent a workflow names, or the default prompt agent, as far as this app knows it.
    pub(crate) fn git_workflow_agent(&self, requested: Option<&str>) -> HudAgent {
        let agent_id = self.git_default_prompt_agent_id(requested);
        self.git_hud_agent(&agent_id).unwrap_or(HudAgent {
            agent_id,
            ..HudAgent::default()
        })
    }

    /// `runSidebarGitPromptAction` / `runRemoteSidebarGitPromptAction`: start a prompt agent on a
    /// repository with a fixed prompt. `known` is a state the caller read a moment ago.
    pub(crate) fn git_run_prompt_workflow(
        &mut self,
        scope: GitScope,
        title: &'static str,
        prompt: String,
        agent_id: Option<String>,
        known: Option<GitState>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store.git.counters.workflows += 1;
        let asked = self.gx_store_asked_from();
        let read = match known {
            Some(state) => gpui::Task::ready(state),
            None => self.git_refresh_state(
                scope.clone(),
                match scope.is_remote() {
                    true => GitReadOptions::default(),
                    false => GitReadOptions {
                        force: true,
                        publish_busy: true,
                        toast_on_failure: true,
                        ..GitReadOptions::default()
                    },
                },
                cx,
            ),
        };
        cx.spawn(async move |this, cx| {
            let state = read.await;
            let started = this.update(cx, |this, cx| {
                if !state.is_repo {
                    let (title, description) = match scope.is_remote() {
                        true => (
                            "Remote Git unavailable",
                            "Open a Git repository on the remote machine to use this workflow.",
                        ),
                        false => (
                            "Git unavailable",
                            "Open a Git repository to use this workflow.",
                        ),
                    };
                    this.git_toast(
                        GitToastLevel::Warning,
                        title,
                        ToastOptions::described(description),
                        cx,
                    );
                    return None;
                }
                let agent = this.git_workflow_agent(agent_id.as_deref());
                if !scope.is_remote() && !agent.has_command() {
                    this.git_toast(
                        GitToastLevel::Error,
                        "Agent unavailable",
                        ToastOptions::described(
                            "Choose a configured prompt agent before starting this Git workflow.",
                        ),
                        cx,
                    );
                    return None;
                }
                Some(this.git_start_prompt_agent(
                    &scope,
                    agent,
                    PromptAgentLaunch {
                        prompt,
                        title: Some(agent_workflow_title(title)),
                        ..PromptAgentLaunch::default()
                    },
                    asked,
                    cx,
                ))
            });
            let Ok(Some(started)) = started else {
                return;
            };
            let result = started.await;
            let _ = this.update(cx, |this, cx| match (result, scope.is_remote()) {
                (Ok(_), false) => this.git_toast(
                    GitToastLevel::Success,
                    "Git workflow started",
                    ToastOptions::default(),
                    cx,
                ),
                (Ok(_), true) => this.git_toast(
                    GitToastLevel::Success,
                    "Remote Git workflow started",
                    ToastOptions::default(),
                    cx,
                ),
                // The old runtime let a local failure go unreported here.
                (Err(_), false) => {}
                (Err(_), true) => this.git_toast(
                    GitToastLevel::Error,
                    "Remote Git workflow failed",
                    ToastOptions::described(
                        "Ghostex on that computer could not start the agent. Check your default agent in Settings > Agents, then try again.",
                    ),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// `runSidebarGitPullRequestAgentWorkflow` / its remote twin.
    ///
    /// CDXC:Git 2026-06-24-16:45:
    /// Visible PR-agent workflows are for user-observable, non-delete PR creation only. The terminal
    /// session can report gxserver lifecycle/activity, but it cannot prove that `gh pr create`
    /// produced an open PR; delete-after cleanup must stay on the direct gxserver PR result path.
    pub(crate) fn git_run_pull_request_agent_workflow(
        &mut self,
        scope: GitScope,
        state: GitState,
        workflow: PullRequestWorkflow,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store.git.counters.workflows += 1;
        let provider = state.provider();
        let terms = provider.terms();
        let agent = self.git_workflow_agent(workflow.agent_id.as_deref());
        if !scope.is_remote() && !agent.has_command() {
            return self.git_toast(
                GitToastLevel::Error,
                "Agent unavailable",
                ToastOptions::described(terms.agent_required_description),
                cx,
            );
        }
        let selected: Vec<String> = match &workflow.file_paths {
            Some(paths) if !paths.is_empty() => paths.clone(),
            _ => state.files.iter().map(|file| file.path.clone()).collect(),
        };
        let prompt = pull_request_agent_prompt(
            workflow.has_explicit_file_selection,
            workflow.has_commit,
            workflow.message.trim(),
            &selected,
            workflow.create_branch,
            provider,
        );
        let remote = scope.is_remote();
        let started = self.git_start_prompt_agent(
            &scope,
            agent,
            PromptAgentLaunch {
                prompt,
                title: Some(agent_workflow_title(terms.commit_push_short_label)),
                ..PromptAgentLaunch::default()
            },
            self.gx_store_asked_from(),
            cx,
        );
        cx.spawn(async move |this, cx| {
            let result = started.await;
            if let Some(run) = workflow.run {
                run.end(result.is_ok());
            }
            let _ = this.update(cx, |this, cx| {
                let (level, title, description) = match (result.is_ok(), remote) {
                    (true, false) => (GitToastLevel::Success, terms.workflow_started_title, None),
                    (true, true) => (
                        GitToastLevel::Success,
                        terms.remote_workflow_started_title,
                        None,
                    ),
                    (false, false) => (
                        GitToastLevel::Error,
                        terms.workflow_failed_title,
                        Some("Ghostex could not start the agent. Check your default agent in Settings > Agents, then try again."),
                    ),
                    (false, true) => (
                        GitToastLevel::Error,
                        terms.remote_workflow_failed_title,
                        Some("Ghostex on that computer could not start the agent. Check your default agent in Settings > Agents, then try again."),
                    ),
                };
                let options = description.map(ToastOptions::described).unwrap_or_default();
                this.git_toast(level, title, options, cx);
            });
        })
        .detach();
    }

    /// `runGitMutation` / `runRemoteGitMutation`: one gxserver ship workflow inside the started and
    /// finished toasts. `shown_toast_id` is the started toast when the press already showed it. The
    /// task answers the workflow's result on success.
    pub(crate) fn git_run_mutation(
        &mut self,
        scope: &GitScope,
        started: &'static str,
        finished: &'static str,
        params: Value,
        shown_toast_id: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<Option<Value>> {
        let toast_id = shown_toast_id.unwrap_or_else(|| new_toast_id("git"));
        self.git_toast(
            GitToastLevel::Info,
            started,
            ToastOptions::persistent(&toast_id),
            cx,
        );
        if !scope.is_remote() {
            self.git_set_busy(true, cx);
            // CDXC:Git 2026-07-29: every Git write drops the project's lease before it runs, so a
            // write that fails halfway cannot leave the pre-write state to be drawn again.
            self.git_forget_leases(&scope.project_id(), false);
        }
        let scope = scope.clone();
        let remote = scope.remote.clone();
        cx.spawn(async move |this, cx| {
            let result = calls::run_ship_workflow(remote, params).await;
            let refreshed = this
                .update(cx, |this, cx| {
                    if scope.is_remote() {
                        return None;
                    }
                    this.git_refresh_diff_stats(None, &scope.key, false, cx);
                    match &result {
                        Ok(_) => Some(this.git_refresh_state(
                            scope.clone(),
                            GitReadOptions {
                                force: true,
                                ..GitReadOptions::default()
                            },
                            cx,
                        )),
                        Err(_) => {
                            this.git_set_busy(false, cx);
                            None
                        }
                    }
                })
                .ok()
                .flatten();
            if let Some(refreshed) = refreshed {
                refreshed.await;
            }
            this.update(cx, |this, cx| match result {
                Ok(value) => {
                    match multi_repo_failures(&value) {
                        // Every repo went through, or a one-repo answer.
                        None => this.git_toast(
                            GitToastLevel::Success,
                            finished,
                            ToastOptions::keyed(&toast_id),
                            cx,
                        ),
                        // CDXC:Changes 2026-11-27 DECISION: User picked "Commit the rest, list
                        // each repo" (Q5276): the repos that could went through, the toast says
                        // how many did not and why, and the Changes view lists each repo.
                        Some((failed, total, reasons)) => this.git_toast(
                            match failed == total {
                                true => GitToastLevel::Error,
                                false => GitToastLevel::Warning,
                            },
                            &format!(
                                "{} didn't finish in {failed} of {total} repos",
                                started.trim_end_matches('…')
                            ),
                            ToastOptions::keyed(&toast_id).with_description(reasons),
                            cx,
                        ),
                    }
                    Some(value)
                }
                Err(error) => {
                    let fallback = match scope.is_remote() {
                        true => "Ghostex on the other computer couldn't finish this.",
                        false => "Ghostex couldn't finish this.",
                    };
                    // CDXC:Notices 2026-11-06: gxserver's short, readable Git errors stay the
                    // description (CDXC:Git 2026-07-11); long raw git output goes behind Copy
                    // details instead of filling the toast (Q1411).
                    let message = user_visible_git_error(&error.message, fallback);
                    let options = if message.chars().count() > GIT_TOAST_PLAIN_CHARS {
                        ToastOptions::keyed(&toast_id)
                            .with_description(
                                "Git reported a problem. Copy details has what it said.",
                            )
                            .with_copy_text(message)
                    } else {
                        ToastOptions::keyed(&toast_id).with_description(message)
                    };
                    this.git_toast(
                        GitToastLevel::Error,
                        &format!("{} didn't finish", started.trim_end_matches('…')),
                        options,
                        cx,
                    );
                    None
                }
            })
            .ok()
            .flatten()
        })
    }

    /// Opens the project's open pull request (`openExistingPullRequestInBrowser`, or its remote
    /// twin). Rust re-reads the pull request before it opens anything (`CDXC:Git 2026-06-24-15:43`).
    pub(crate) fn git_open_existing_pull_request(
        &mut self,
        scope: &GitScope,
        cx: &mut gpui::Context<Self>,
    ) {
        let action = match scope.is_remote() {
            true => "openRemoteExistingPullRequestInBrowser",
            false => "openExistingPullRequestInBrowser",
        };
        self.git_native_project_action(action, &scope.scoped_id(), None, cx);
    }

    /// One fixed native project-path action (`postNativeProjectPathAction`).
    pub(crate) fn git_native_project_action(
        &mut self,
        action: &str,
        scoped_project_id: &str,
        file_path: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut payload = json!({
            "action": action,
            "projectId": scoped_project_id,
            "type": GPUI_SIDEBAR_NATIVE_PROJECT_PATH_ACTION_MESSAGE_TYPE,
            "version": GPUI_SIDEBAR_NATIVE_PROJECT_PATH_ACTION_MESSAGE_VERSION,
        });
        if let Some(file_path) = file_path {
            payload["filePath"] = json!(file_path);
        }
        self.receive_sidebar_native_project_path_action_payload(&payload.to_string(), cx);
    }
}

/// In a project that spans several repos, the repos whose part of a ship failed: how many, out of
/// how many, and each one's reason (`name: reason` lines). `None` when none failed.
fn multi_repo_failures(answer: &Value) -> Option<(usize, usize, String)> {
    if answer.get("multiRepo") != Some(&Value::Bool(true)) {
        return None;
    }
    let repos = answer.get("repos")?.as_array()?;
    let reasons: Vec<String> = repos
        .iter()
        .filter_map(|repo| {
            Some(format!(
                "{}: {}",
                repo.get("name")?.as_str()?,
                repo.get("error")?.as_str()?
            ))
        })
        .collect();
    (!reasons.is_empty()).then(|| (reasons.len(), repos.len(), reasons.join("\n")))
}
