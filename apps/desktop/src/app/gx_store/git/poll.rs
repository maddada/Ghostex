//! The background Git poll behind the project headers' +/- numbers, and the active project's
//! titlebar state on the same cadence. Ported from the old runtime's `git/diff-stats.ts`; each probe
//! is one gxserver read (`/api/readProjectGitState` with `diffStatsOnly`).
//!
//! CDXC:Git 2026-08-16:
//! Background polls must be invisible unless the numbers actually change: a probe publishes only
//! resolved, changed numbers, and a failed probe keeps the last ones for the next cycle.

use std::time::Duration;

use ghostex_gx_core::git_menu::{GitDiffStatsRead, GitPollTarget, plan_git_poll_cycle};
use ghostex_gx_core::{MachineId, ProjectDiffStats, ProjectKey};

use super::calls::{self, Remote};
use super::hud::GitReadOptions;
use super::scope::GitScope;
use crate::GhostexGpuiApp;

/// One project a cycle probes.
#[derive(Clone, Debug)]
struct PollProbe {
    target: GitPollTarget,
    key: ProjectKey,
    /// Where Git is slow, the last answer will do. Not so in the first cycle after the window
    /// showed again, which reads every header anew.
    paced: bool,
}

impl GhostexGpuiApp {
    /// Starts the poll once (`startGitPollingDriver`).
    pub(crate) fn gx_store_git_start_poll(&mut self, cx: &mut gpui::Context<Self>) {
        if self.gx_store.git.poll_started {
            return;
        }
        self.gx_store.git.poll_started = true;
        self.git_schedule_poll_cycle(true, cx);
    }

    /// One cycle: every project that renders a header, spread over the cycle, then the next cycle
    /// (`scheduleGitPollingCycle`).
    ///
    /// CDXC:Git 2026-10-23 WHY:
    /// The cycle probes about one project a second, and each probe runs `git diff --numstat` in
    /// that repository, so a minimized or covered window kept a Git process a second running for
    /// numbers nobody could see. While the window is not presented no cycle runs; the visibility
    /// watch starts a fresh one the moment it shows again, so every header is re-read on return.
    fn git_schedule_poll_cycle(&mut self, paced: bool, cx: &mut gpui::Context<Self>) {
        self.gx_store.git.poll_generation += 1;
        let generation = self.gx_store.git.poll_generation;
        self.git_watch_window_visibility(cx);
        if self.gx_store.git.window_hidden {
            return;
        }
        self.gx_store.git.counters.poll_cycles += 1;
        if !project_numbers_shown() {
            self.git_forget_diff_stats(cx);
        }
        let probes = self.git_poll_probes(paced);
        let cycle = plan_git_poll_cycle(probes.iter().map(|probe| probe.target.clone()).collect());
        for (delay_ms, target) in cycle.probes {
            let Some(probe) = probes
                .iter()
                .find(|probe| probe.target.key == target.key)
                .cloned()
            else {
                continue;
            };
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(delay_ms))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.gx_store.git.poll_generation == generation
                        && !this.gx_store.git.window_hidden
                    {
                        this.git_poll_probe(probe, cx);
                    }
                });
            })
            .detach();
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(cycle.cycle_ms))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.gx_store.git.poll_generation == generation {
                    this.git_schedule_poll_cycle(true, cx);
                }
            });
        })
        .detach();
    }

    /// The window was presented or stopped being presented (`WindowVisibility`).
    #[cfg_attr(ghostex_web, allow(dead_code))]
    fn git_window_visibility_changed(&mut self, visible: bool, cx: &mut gpui::Context<Self>) {
        let hidden = !visible;
        if self.gx_store.git.window_hidden == hidden {
            return;
        }
        self.gx_store.git.window_hidden = hidden;
        if visible && self.gx_store.git.poll_started {
            self.git_schedule_poll_cycle(false, cx);
        }
    }

    /// Follows this window's visibility once its handle is known (the first render records it).
    #[cfg(not(ghostex_web))]
    fn git_watch_window_visibility(&mut self, cx: &mut gpui::Context<Self>) {
        if self.gx_store.git.visibility_watch.is_some() {
            return;
        }
        let Some(handle) = self.main_window_handle else {
            return;
        };
        let app = cx.weak_entity();
        let watch = handle.update(cx, |_, window, _| {
            let watch = window.observe_window_visibility(move |visibility, _, cx| {
                let _ = app.update(cx, |this, cx| {
                    this.git_window_visibility_changed(visibility.is_visible(), cx);
                });
            });
            (watch, !window.is_visible())
        });
        if let Ok((watch, hidden)) = watch {
            self.gx_store.git.visibility_watch = Some(watch);
            self.gx_store.git.window_hidden = hidden;
        }
    }

    /// The page's tab visibility is not followed; the web build polls as before.
    #[cfg(ghostex_web)]
    fn git_watch_window_visibility(&mut self, _cx: &mut gpui::Context<Self>) {}

    /// The projects whose header the sidebar draws right now: this computer's projects with a
    /// folder, and a remote machine's while its stream is live
    /// (`getVisibleProjectDiffStatsRefreshTargets`).
    fn git_poll_probes(&self, paced: bool) -> Vec<PollProbe> {
        let view = self.gx_store.sidebar_list.view();
        let presentation = self.gx_store.core.presentation();
        view.groups
            .iter()
            .filter_map(|group| {
                let context = group.core.project_context.as_ref()?;
                let key = match &group.core.remote_machine {
                    Some(machine) => {
                        ProjectKey::remote(machine.machine_id.clone(), machine.project_id.clone()?)
                    }
                    None => ProjectKey::local(context.project_id.clone()),
                };
                // The computer these numbers come from: a project on several computers is not stale
                // while another one of them can be reached (gx-core `sidebar_view/merged.rs`).
                let is_live = presentation.machine(&key.machine).is_some_and(|machine| {
                    machine.connection().phase == ghostex_gx_core::ConnectionPhase::Live
                });
                if !key.machine.is_local()
                    && (!is_live || presentation.loaded_live(&key.machine).is_none())
                {
                    return None;
                }
                let path = context.path.trim().trim_end_matches('/');
                if path.is_empty() {
                    return None;
                }
                let target = match key.machine {
                    MachineId::Local => GitPollTarget::local(&key.project_id),
                    MachineId::Remote(_) => GitPollTarget::remote(&key.to_workspace_project_id()),
                };
                Some(PollProbe { target, key, paced })
            })
            .collect()
    }

    /// One project's probe (`refreshProjectDiffStatsTarget`): its numbers, and for the active local
    /// project its titlebar state too, with the GitHub probe deferred so this loop never puts a
    /// `gh pr view` into a switch-time burst (`CDXC:Git 2026-07-29`).
    ///
    /// CDXC:Git 2026-12-30 WHY:
    /// GitHub #3524 (a repository with about 180,000 files, where one `git diff` costs a second of
    /// processor time): the active project was asked for its numbers and for its full state in the
    /// same moment, and gxserver ran the same `git diff --numstat HEAD` for each. The full read's
    /// answer carries the numbers, so they are asked for alone only when it has none.
    ///
    /// CDXC:Git 2026-12-30 DECISION:
    /// User (Q4025, "i think we can reduce git checks a lot", their pick "Only what shows, keep the
    /// numbers"): the poll asks only for what is on screen. The Commit button's state is read here
    /// while the button is in the header; with it under the three dots, opening that menu reads it
    /// (`git_refresh_titlebar_menu`). The numbers are not asked for while Settings hides them.
    fn git_poll_probe(&mut self, probe: PollProbe, cx: &mut gpui::Context<Self>) {
        let scope = match self.git_scope_for_key(probe.key.clone()) {
            Ok(scope) if !scope.projectless => scope,
            _ => return,
        };
        let reads_button =
            !scope.is_remote() && self.git_scope_is_active(&scope) && self.git_button_shown(cx);
        if !reads_button && project_numbers_shown() {
            self.git_refresh_diff_stats(scope.remote.clone(), &probe.key, probe.paced, cx);
        }
        // A remote project whose automatic Git read could not run or failed (its computer was
        // still connecting or asleep) is read again, silently, now that its stream is live
        // (`CDXC:Git 2026-11-09`).
        if scope.is_remote() {
            let scoped_id = probe.key.to_workspace_project_id();
            if self.gx_store.git.retry_remote_scope.as_deref() == Some(scoped_id.as_str()) {
                self.git_refresh_scoped(&scoped_id, true, cx);
            }
        }
        // CDXC:Git 2026-11-18 WHY:
        // GitHub #666 (Windows, 14 projects, large repositories): this full read (about eight git
        // processes) was started every cycle whether or not the previous one had finished, so once
        // a read took longer than a cycle they stacked up. The poll skips the project while its
        // last poll-driven read is still running; a read the user asks for is never skipped.
        if reads_button {
            let pending_key = scope.scoped_id();
            if !self
                .gx_store
                .git
                .pending_poll_state_reads
                .insert(pending_key.clone())
            {
                return;
            }
            let read = self.git_refresh_state(
                scope,
                GitReadOptions {
                    defer_git_hub: true,
                    force: true,
                    header_too: true,
                    paced: probe.paced,
                    ..GitReadOptions::default()
                },
                cx,
            );
            cx.spawn(async move |this, cx| {
                read.await;
                let _ = this.update(cx, |this, _| {
                    this.gx_store
                        .git
                        .pending_poll_state_reads
                        .remove(&pending_key);
                });
            })
            .detach();
        }
    }

    /// The header numbers out of the active project's full read, or a read of their own when it
    /// brought none: a clean checkout, one with no commit yet, a project of several repositories, a
    /// failed read, or lines of new files to count (`showUntrackedProjectDiffWhenNoTrackedChanges`).
    pub(super) fn git_header_from_full_read(
        &mut self,
        scope: &GitScope,
        stats: Option<GitDiffStatsRead>,
        paced: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let project_id = scope.project_id();
        let usable = stats.filter(|stats| {
            !stats.is_repo
                || stats.additions != 0
                || stats.deletions != 0
                || !counts_untracked_when_clean()
        });
        match usable {
            Some(stats) => self.git_set_diff_stats(project_id, stats.into_stats(), cx),
            None => self.git_refresh_diff_stats(None, &ProjectKey::local(project_id), paced, cx),
        }
    }

    /// Re-reads one project's header numbers (`refreshProjectDiffStats`). Also run right after a
    /// write (`CDXC:Git 2026-08-16`: the cycle stretches with sidebar size, so a commit could
    /// otherwise leave the header stale for the better part of a minute).
    pub(crate) fn git_refresh_diff_stats(
        &mut self,
        remote: Remote,
        key: &ProjectKey,
        paced: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let pending_key = key.to_workspace_project_id();
        if !self
            .gx_store
            .git
            .pending_diff_probes
            .insert(pending_key.clone())
        {
            return;
        }
        self.gx_store.git.counters.poll_probes += 1;
        let count_untracked = counts_untracked_when_clean();
        let project_id = key.project_id.clone();
        cx.spawn(async move |this, cx| {
            let result =
                calls::read_diff_stats(remote, project_id.clone(), count_untracked, paced).await;
            let _ = this.update(cx, |this, cx| {
                this.gx_store.git.pending_diff_probes.remove(&pending_key);
                let Some(stats) = result.ok().and_then(|read| read.diff_stats) else {
                    return;
                };
                this.git_set_diff_stats(project_id, stats.into_stats(), cx);
            });
        })
        .detach();
    }

    /// Drops the numbers nobody asks for any more, so a project's card names no old changes.
    fn git_forget_diff_stats(&mut self, cx: &mut gpui::Context<Self>) {
        if self.gx_store.git.diff_stats.is_empty() {
            return;
        }
        self.gx_store.git.diff_stats.clear();
        let facts = &mut self.gx_store.runtime_facts;
        facts.project_diff_stats.clear();
        facts.rows_generation += 1;
        self.gx_store_sidebar_state_changed(cx);
    }

    /// `setProjectDiffStats`: the header is redrawn only when its numbers changed.
    fn git_set_diff_stats(
        &mut self,
        project_id: String,
        stats: ProjectDiffStats,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.gx_store.git.diff_stats.get(&project_id) == Some(&stats) {
            return;
        }
        self.gx_store
            .git
            .diff_stats
            .insert(project_id.clone(), stats);
        // The list reads the numbers from the same inputs the runtime's facts channel filled, keyed
        // by the project id the view looks them up by.
        let facts = &mut self.gx_store.runtime_facts;
        facts.project_diff_stats.insert(project_id, stats);
        facts.rows_generation += 1;
        self.gx_store_sidebar_state_changed(cx);
    }
}

/// Settings: the numbers beside a project's name are shown.
fn project_numbers_shown() -> bool {
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("hideProjectHeaderDiffStats")
        .and_then(serde_json::Value::as_bool)
        != Some(true)
}

/// Settings: a project with no tracked changes shows the lines of its new files.
fn counts_untracked_when_clean() -> bool {
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("showUntrackedProjectDiffWhenNoTrackedChanges")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
}
