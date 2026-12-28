//! The review dialog's direct merge into main (`confirmSidebarGitDirectMerge` and its remote twin).
//!
//! CDXC:Git 2026-09-25 WHY:
//! This computer's merge used to be re-implemented client-side (verify main, check the parent is
//! clean, check out main, merge) while a remote machine already used gxserver's
//! `/api/mergeWorktreeIntoMain`. Both use the endpoint now, so the daemon derives main, the parent
//! and the branch for every client (`CDXC:Git 2026-06-24-18:55`). The conflict agent's prompt no
//! longer quotes git's merge output, which the endpoint does not return; the agent reads the
//! conflict state itself.

use ghostex_gx_core::ProjectKey;
use ghostex_gx_core::git_menu::{
    GitState, GitToastLevel, REMOTE_MERGE_CONFLICT_PROMPT, agent_workflow_title,
    merge_conflict_prompt, resolve_trusted_file_selection, user_visible_git_error,
};
use serde_json::{Value, json};

use super::calls;
use super::prompt_agent::PromptAgentLaunch;
use super::review::GitReviewConfirm;
use super::scope::GitScope;
use super::toasts::{ToastOptions, new_toast_id};
use crate::GhostexGpuiApp;
use crate::app::gx_store::AskedFrom;

const MERGE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

impl GhostexGpuiApp {
    pub(crate) fn git_confirm_direct_merge(
        &mut self,
        confirm: GitReviewConfirm,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(review) = self.gx_store.git.reviews.remove(&confirm.request_id) else {
            self.git_publish_menu_state(cx);
            return;
        };
        let remote = review.remote.is_some();
        let scope = match self.git_scope_for_project(&review.project_id) {
            Ok(scope) => scope,
            Err(_) if remote => {
                return self.git_toast(
                    GitToastLevel::Warning,
                    "Remote merge unavailable",
                    ToastOptions::described(
                        "Reconnect the remote machine before merging this worktree.",
                    ),
                    cx,
                );
            }
            Err(_) => {
                self.git_toast(
                    GitToastLevel::Error,
                    "Direct merge unavailable",
                    ToastOptions::described(
                        "That project was closed. Pick it again in the sidebar.",
                    ),
                    cx,
                );
                return self.git_publish_menu_state(cx);
            }
        };
        // A project that is not a worktree merges its own branch (CDXC:Changes 2026-10-25 in
        // server/src/server/worktree_ops/projects.rs).
        let worktree = scope.worktree.clone();
        let conflict_agent = self.git_workflow_agent(confirm.agent_id.as_deref());
        if !remote && !conflict_agent.has_command() {
            self.git_toast(
                GitToastLevel::Error,
                "Agent unavailable",
                ToastOptions::described("Choose a configured prompt agent before merging."),
                cx,
            );
            return self.git_publish_menu_state(cx);
        }
        let read = match remote {
            true => gpui::Task::ready(GitState {
                is_repo: true,
                ..GitState::default()
            }),
            false => self.git_read_for_confirm(&scope, cx),
        };
        cx.spawn(async move |this, cx| {
            let state = read.await;
            let _ = this.update(cx, |this, cx| {
                if !state.is_repo {
                    return this.git_toast(
                        GitToastLevel::Warning,
                        "Git unavailable",
                        ToastOptions::described("Open a Git repository before merging this worktree."),
                        cx,
                    );
                }
                let trusted = match review.has_commit {
                    false => None,
                    true => match resolve_trusted_file_selection(
                        &review,
                        confirm.file_paths.as_deref(),
                    ) {
                        Ok(selection) => Some(selection),
                        Err(_) => {
                            let description = match remote {
                                true => "Choose files from the current remote Git review before merging.",
                                false => "Choose files from the current Git review before merging.",
                            };
                            this.git_toast(
                                GitToastLevel::Warning,
                                "Invalid file selection",
                                ToastOptions::described(description),
                                cx,
                            );
                            if !remote {
                                this.git_set_busy(false, cx);
                            }
                            return;
                        }
                    },
                };
                let commit = trusted.map(|selection| {
                    json!({
                        "agentId": this.git_default_prompt_agent_id(confirm.agent_id.as_deref()),
                        "filePaths": selection.file_paths,
                        "message": confirm.message,
                    })
                });
                let branch = state
                    .branch
                    .clone()
                    .or_else(|| worktree.as_ref().and_then(|worktree| worktree.branch.clone()));
                this.git_run_direct_merge(
                    scope,
                    commit,
                    branch,
                    worktree.as_ref().and_then(|worktree| worktree.name.clone()),
                    confirm.agent_id.clone(),
                    confirm.delete_worktree_after,
                    confirm.merge_repo_count,
                    cx,
                );
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn git_run_direct_merge(
        &mut self,
        scope: GitScope,
        commit: Option<Value>,
        branch: Option<String>,
        worktree_name: Option<String>,
        agent_id: Option<String>,
        delete_after: bool,
        repo_count: usize,
        cx: &mut gpui::Context<Self>,
    ) {
        let remote = scope.is_remote();
        let toast_id = new_toast_id("git");
        // CDXC:MultiRepo 2026-11-27 WHY: one Merge in a project that spans several repos merges
        // each of them, so its toast says how many instead of naming one main branch.
        let title = match (remote, repo_count) {
            (_, count) if count > 1 => format!("Merging {count} repos…"),
            (true, _) => "Merging on the remote computer…".to_string(),
            (false, _) => "Merging into main…".to_string(),
        };
        self.git_toast(
            GitToastLevel::Info,
            &title,
            ToastOptions::persistent(&toast_id),
            cx,
        );
        if !remote {
            self.git_set_busy(true, cx);
            self.git_forget_leases(&scope.project_id(), false);
        }
        let target = scope.remote.clone();
        let project_id = scope.project_id();
        let asked = self.gx_store_asked_from();
        cx.spawn(async move |this, cx| {
            let result = async {
                if let Some(commit) = commit {
                    calls::run_ship_workflow(
                        target.clone(),
                        json!({ "commit": commit, "projectId": project_id }),
                    )
                    .await?;
                }
                calls::call(
                    target.clone(),
                    "/api/mergeWorktreeIntoMain",
                    json!({ "projectId": project_id }),
                    Some(MERGE_TIMEOUT),
                )
                .await
            }
            .await;
            let follow_up = this.update(cx, |this, cx| {
                this.git_after_direct_merge(
                    &scope,
                    result,
                    &toast_id,
                    branch.as_deref(),
                    worktree_name.as_deref(),
                    agent_id.as_deref(),
                    delete_after,
                    asked,
                    cx,
                )
            });
            if let Ok(Some(follow_up)) = follow_up {
                follow_up.await;
                let _ = this.update(cx, |this, cx| {
                    this.git_toast(
                        GitToastLevel::Success,
                        "Merged into main",
                        ToastOptions::keyed(&toast_id),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// What follows the merge. A local merge that went through finishes with its toast after the
    /// worktree delete it asked for; the task that returns is that delete.
    #[allow(clippy::too_many_arguments)]
    fn git_after_direct_merge(
        &mut self,
        scope: &GitScope,
        result: Result<Value, crate::app::gx_store::GxRpcError>,
        toast_id: &str,
        branch: Option<&str>,
        worktree_name: Option<&str>,
        agent_id: Option<&str>,
        delete_after: bool,
        asked: AskedFrom,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Task<()>> {
        let remote = scope.is_remote();
        let answer = match result {
            Ok(answer) => answer,
            Err(error) => {
                if !remote {
                    self.git_set_busy(false, cx);
                }
                let (title, fallback) = match remote {
                    true => (
                        "Remote direct merge failed",
                        "Remote The merge didn't finish. Try again.",
                    ),
                    false => ("Direct merge failed", "The merge didn't finish. Try again."),
                };
                self.git_toast(
                    GitToastLevel::Error,
                    title,
                    ToastOptions::keyed(toast_id)
                        .with_description(user_visible_git_error(&error.message, fallback)),
                    cx,
                );
                return None;
            }
        };
        let parent_project_id = answer
            .get("parentProjectId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let conflicts = answer.get("status").and_then(Value::as_str) == Some("conflicts");
        if !remote {
            // CDXC:Git 2026-07-29: the merge's writes land in the PARENT, and a parent read already
            // in flight would otherwise store its pre-merge answer; the GitHub lease goes with it
            // because it is per branch and this flow checks the parent out onto main.
            if let Some(parent) = parent_project_id.as_deref() {
                self.git_forget_leases(parent, true);
            }
            self.git_set_busy(false, cx);
        }
        if answer.get("multiRepo") == Some(&Value::Bool(true)) {
            return self.git_after_multi_repo_merge(scope, &answer, toast_id, delete_after, cx);
        }
        if conflicts {
            self.git_toast(
                GitToastLevel::Warning,
                match remote {
                    true => "Remote merge conflicts need resolution",
                    false => "Merge conflicts need resolution",
                },
                ToastOptions::keyed(toast_id),
                cx,
            );
            if let Some(parent) = parent_project_id {
                self.git_start_merge_conflict_agent(
                    scope,
                    &parent,
                    branch,
                    worktree_name,
                    agent_id,
                    asked,
                    cx,
                );
            }
            return None;
        }
        if remote {
            self.git_toast(
                GitToastLevel::Success,
                "Merged into main on the remote computer",
                ToastOptions::keyed(toast_id),
                cx,
            );
            if delete_after {
                self.git_delete_worktree_after_completed(scope, cx).detach();
            }
            return None;
        }
        Some(match delete_after {
            true => self.git_delete_worktree_after_completed(scope, cx),
            false => gpui::Task::ready(()),
        })
    }

    /// Merge in a project that spans several repos (Q5277): each repo merged into its own default
    /// branch, deepest first, and the first conflict or refusal stopped it. The toast lists every
    /// repo; a conflict is left for the user in that repo (the project folder is not a repo, so
    /// no conflict agent starts there).
    fn git_after_multi_repo_merge(
        &mut self,
        scope: &GitScope,
        answer: &Value,
        toast_id: &str,
        delete_after: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Task<()>> {
        let rows = answer
            .get("repos")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let lines: Vec<String> = rows
            .iter()
            .map(|row| {
                let name = row["name"].as_str().unwrap_or("repo");
                let into = row["into"].as_str().unwrap_or("its default branch");
                let what = match row["status"].as_str().unwrap_or_default() {
                    "merged" => format!("merged into {into}"),
                    "skipped" => "no new commits, skipped".to_string(),
                    "notReached" => "not merged, stopped before it".to_string(),
                    "conflicts" => format!("conflicts merging into {into}"),
                    _ => "not merged".to_string(),
                };
                match row["message"]
                    .as_str()
                    .filter(|message| !message.is_empty())
                {
                    Some(message) if row["status"] != "merged" && row["status"] != "skipped" => {
                        format!("{name}: {what}. {message}")
                    }
                    _ => format!("{name}: {what}"),
                }
            })
            .collect();
        let merged = rows.iter().filter(|row| row["status"] == "merged").count();
        let description = lines.join("\n");
        let (level, title) = match answer["status"].as_str().unwrap_or_default() {
            "merged" => (
                GitToastLevel::Success,
                format!(
                    "Merged {}",
                    ghostex_gx_protocol::plural(merged, "repo", "repos")
                ),
            ),
            "nothing" => (
                GitToastLevel::Info,
                "Nothing to merge: no repo has new commits".to_string(),
            ),
            "conflicts" => (
                GitToastLevel::Warning,
                "Merge stopped on conflicts".to_string(),
            ),
            _ => (GitToastLevel::Warning, "Merge stopped".to_string()),
        };
        self.git_toast(
            level,
            &title,
            ToastOptions::keyed(toast_id).with_description(description),
            cx,
        );
        if answer["status"] == "merged" && delete_after {
            self.git_delete_worktree_after_completed(scope, cx).detach();
        }
        None
    }

    /// `launchMergeConflictAgent`: a prompt agent on the parent project, resolving the conflicts.
    #[allow(clippy::too_many_arguments)]
    fn git_start_merge_conflict_agent(
        &mut self,
        scope: &GitScope,
        parent_project_id: &str,
        branch: Option<&str>,
        worktree_name: Option<&str>,
        agent_id: Option<&str>,
        asked: AskedFrom,
        cx: &mut gpui::Context<Self>,
    ) {
        let parent_key = ProjectKey {
            machine: scope.key.machine.clone(),
            project_id: parent_project_id.to_string(),
        };
        let Ok(parent) = self.git_scope_for_key(parent_key) else {
            return;
        };
        let agent = self.git_workflow_agent(agent_id);
        let prompt = match scope.is_remote() {
            true => REMOTE_MERGE_CONFLICT_PROMPT.to_string(),
            false => merge_conflict_prompt(
                &parent.title,
                branch.unwrap_or_default(),
                worktree_name.unwrap_or(&scope.title),
                "",
            ),
        };
        self.git_start_prompt_agent(
            &parent,
            agent,
            PromptAgentLaunch {
                prompt,
                title: Some(agent_workflow_title("Merge Conflicts")),
                ..PromptAgentLaunch::default()
            },
            asked,
            cx,
        )
        .detach();
    }
}
