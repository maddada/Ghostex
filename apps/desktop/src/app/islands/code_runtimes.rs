//! The VS Code servers behind the strip's panes. One serves every folder of its computer
//! (`SharedSourceCodeServerChild`), and Classic only ever needs the one of the project on screen
//! (`source_code_server_runtime`). The strip can have VS Code open for projects on several
//! computers, so the others are here, and take its place while the app works for one of theirs.

use std::time::{Duration, Instant};

use gpui::Context;

use crate::GhostexGpuiApp;
use crate::app::consts::SOURCE_CODE_SERVER_WARM_KEEP_ALIVE;
use crate::app::model::runtime_state::*;
use crate::app::model::titlebar_mode::*;

impl GhostexGpuiApp {
    /// This window's VS Code servers, for another window that needs one of them.
    pub(crate) fn code_runtimes(&self) -> impl Iterator<Item = &SourceCodeServerRuntimeOwner> {
        let others = self.islands.view_pages.code_runtimes.iter();
        std::iter::once(&self.source_code_server_runtime).chain(others)
    }

    fn take_code_runtime_of(
        &mut self,
        machine: &CodeMachine,
    ) -> Option<SourceCodeServerRuntimeOwner> {
        let others = &mut self.islands.view_pages.code_runtimes;
        let at = others
            .iter()
            .position(|runtime| runtime.machine() == *machine)?;
        Some(others.swap_remove(at))
    }

    fn keep_code_runtime(&mut self, runtime: SourceCodeServerRuntimeOwner) {
        if !runtime.is_unused() {
            self.islands.view_pages.code_runtimes.push(runtime);
        }
    }

    /// Puts the server of the project's computer in place, and returns the one that was there when
    /// it was another.
    pub(super) fn put_in_code_runtime(
        &mut self,
        project: &str,
    ) -> Option<SourceCodeServerRuntimeOwner> {
        let machine = CodeMachine::of_project(project);
        let own = self.take_code_runtime_of(&machine).or_else(|| {
            let current = &self.source_code_server_runtime;
            let fits = current.is_unused() || current.machine() == machine;
            (!fits).then(SourceCodeServerRuntimeOwner::new)
        });
        let was = own.map(|own| std::mem::replace(&mut self.source_code_server_runtime, own));
        let snapshot = self.latest_sidebar_project_snapshot.as_ref();
        let target = snapshot.and_then(|snapshot| self.source_code_server_runtime_target(snapshot));
        if let Some(target) = target {
            self.source_code_server_runtime.work_for(target);
        }
        was
    }

    pub(super) fn put_back_code_runtime(&mut self, was: Option<SourceCodeServerRuntimeOwner>) {
        if let Some(was) = was {
            let own = std::mem::replace(&mut self.source_code_server_runtime, was);
            self.keep_code_runtime(own);
        }
    }

    /// Runs `run` with the server `is` picks in place: an answer came for it, whichever view the
    /// window shows by now.
    pub(crate) fn with_code_runtime<R>(
        &mut self,
        is: impl Fn(&SourceCodeServerRuntimeOwner) -> bool,
        run: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let others = &mut self.islands.view_pages.code_runtimes;
        let other = (!is(&self.source_code_server_runtime))
            .then(|| others.iter().position(is))
            .flatten();
        let Some(other) = other else {
            return run(self);
        };
        let own = others.swap_remove(other);
        let was = std::mem::replace(&mut self.source_code_server_runtime, own);
        self.islands.view_pages.runtime_aside = true;
        let result = run(self);
        self.islands.view_pages.runtime_aside = false;
        self.put_back_code_runtime(Some(was));
        result
    }

    /// Classic's own server is away (`with_code_runtime`), so nothing is to be concluded about
    /// Classic's pages.
    pub(crate) fn code_runtime_is_aside(&self) -> bool {
        self.islands.view_pages.runtime_aside
    }

    /// Classic shows VS Code for a project of this computer now. It goes on with the server the
    /// strip had there, and the one it leaves goes on while a page of the strip still needs it.
    pub(crate) fn code_runtime_for_classic(&mut self, target: &SourceCodeServerRuntimeTarget) {
        if self.view_scope().is_some() || self.code_runtime_is_aside() {
            return;
        }
        let project = target.active_project_id.0.clone();
        let current = self.source_code_server_runtime.machine();
        let machine = CodeMachine::of_project(&project);
        if !self.source_code_server_runtime.is_unused() && current == machine {
            return;
        }
        let own = self.take_code_runtime_of(&machine);
        let own = own.or_else(|| {
            let waits = |project: &String| CodeMachine::of_project(project) == current;
            let waits = self.projects_with_parked_code_from_flow().iter().any(waits);
            waits.then(SourceCodeServerRuntimeOwner::new)
        });
        if let Some(own) = own {
            let was = std::mem::replace(&mut self.source_code_server_runtime, own);
            self.keep_code_runtime(was);
        }
    }

    /// VS Code pages that waited in Classic for their panes went to sleep, so their servers may go.
    pub(crate) fn stop_code_runtimes_without_pages(&mut self, cx: &mut Context<Self>) {
        self.stop_code_runtimes_but_of(Vec::new(), cx);
    }

    /// Stops the servers nothing needs: no page of a pane, no page of Classic, and no project of
    /// `open`. Ready local servers stay warm for `SOURCE_CODE_SERVER_WARM_KEEP_ALIVE` (Q3941) so
    /// reopens within 10 minutes skip server startup, then stop automatically.
    pub(super) fn stop_code_runtimes_but_of(&mut self, open: Vec<String>, cx: &mut Context<Self>) {
        let mut needed = self.projects_with_code_pages();
        needed.extend(self.projects_with_parked_code_from_flow());
        needed.extend(open);
        let needs = |runtime: &SourceCodeServerRuntimeOwner| {
            let machine = runtime.machine();
            let installs = runtime.state == SourceCodeServerRuntimeLaunchState::Installing;
            installs
                || needed
                    .iter()
                    .any(|project| CodeMachine::of_project(project) == machine)
        };
        let mut next_warm_expiry: Option<Duration> = None;
        let note_warm_expiry = |next: &mut Option<Duration>, remaining: Duration| {
            *next = Some(next.map_or(remaining, |current| current.min(remaining)));
        };
        self.islands.view_pages.code_runtimes.retain_mut(|runtime| {
            if needs(runtime) {
                runtime.clear_warm_idle();
                return true;
            }
            let _ = runtime.refresh_child_exit();
            if let Some(remaining) = runtime.warm_idle_remaining(SOURCE_CODE_SERVER_WARM_KEEP_ALIVE)
            {
                note_warm_expiry(&mut next_warm_expiry, remaining);
                return true;
            }
            false
        });
        let classics = self.project_workarea_runtime_cef_surfaces.keys();
        let classics = classics.copied().any(|slot| slot.is_code_editor());
        // In Classic, an awake VS Code view on screen may still be starting, without a page.
        let classic_source_awake = !self.islands_on()
            && self.active_mode == TitlebarMode::Source
            && self
                .project_editor_shell
                .is_mode_awake(TitlebarMode::Source);
        let current_needed = classic_source_awake
            || needs(&self.source_code_server_runtime)
            || classics
            || self.has_parked_code_pages();
        if current_needed {
            self.source_code_server_runtime.clear_warm_idle();
        } else if !self.source_code_server_runtime.is_unused() {
            let _ = self.source_code_server_runtime.refresh_child_exit();
            if let Some(remaining) = self
                .source_code_server_runtime
                .warm_idle_remaining(SOURCE_CODE_SERVER_WARM_KEEP_ALIVE)
            {
                note_warm_expiry(&mut next_warm_expiry, remaining);
            } else {
                self.stop_source_code_server_runtime(cx);
            }
        }
        if let Some(delay) = next_warm_expiry {
            self.schedule_warm_code_runtime_expiry(delay, cx);
        }
    }

    fn schedule_warm_code_runtime_expiry(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let deadline = Instant::now() + delay;
        if self
            .islands
            .view_pages
            .warm_code_runtime_expiry_at
            .is_some_and(|armed| armed <= deadline)
        {
            return;
        }
        self.islands.view_pages.warm_code_runtime_expiry_generation = self
            .islands
            .view_pages
            .warm_code_runtime_expiry_generation
            .wrapping_add(1);
        let generation = self.islands.view_pages.warm_code_runtime_expiry_generation;
        self.islands.view_pages.warm_code_runtime_expiry_at = Some(deadline);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(delay + Duration::from_millis(100))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.islands.view_pages.warm_code_runtime_expiry_generation != generation {
                    return;
                }
                this.islands.view_pages.warm_code_runtime_expiry_at = None;
                this.stop_code_runtimes_without_pages(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Every VS Code server of this window but the one in place stops, with its pages: the app
    /// quits, the editor was removed, or its settings changed.
    pub(crate) fn stop_other_code_runtimes(&mut self, cx: &mut Context<Self>) {
        for runtime in std::mem::take(&mut self.islands.view_pages.code_runtimes) {
            self.close_code_pages_of(&runtime.machine(), cx);
        }
        self.island_view_pages_due(cx);
    }

    /// The connection to this computer is made anew: its server there goes with its old one, unless
    /// that one still answers (CDXC:CodeEditor 2026-09-23 in remote_conn/reconnect.rs).
    pub(crate) fn stop_code_runtime_of(
        &mut self,
        remote_machine_id: &str,
        keep_working: bool,
        cx: &mut Context<Self>,
    ) {
        let is = |runtime: &SourceCodeServerRuntimeOwner| runtime.machine().is(remote_machine_id);
        if !self.islands.view_pages.code_runtimes.iter().any(is) {
            return;
        }
        self.with_code_runtime(is, |app| {
            app.refresh_source_code_server_runtime_child(cx);
            let ready = SourceCodeServerRuntimeLaunchState::Ready;
            if !(keep_working && app.source_code_server_runtime.state == ready) {
                app.stop_source_code_server_runtime(cx);
            }
        });
        self.island_view_pages_due(cx);
    }

    /// The pages of the server in place are gone with it.
    pub(crate) fn close_code_pages_in_flow(&mut self, cx: &mut Context<Self>) -> bool {
        let machine = self.source_code_server_runtime.machine();
        let closed = self.close_code_pages_of(&machine, cx);
        self.island_view_pages_due(cx);
        closed
    }

    /// Classic's timers and its limit of awake views leave a view alone that Flow has in a pane:
    /// its page sleeps when nobody saw it for its Auto Sleep time (`sleep_hidden_island_views`).
    pub(crate) fn flow_keeps_view_awake(&self, mode: TitlebarMode) -> bool {
        self.islands_on() && self.islands_hold_view(mode)
    }
}
