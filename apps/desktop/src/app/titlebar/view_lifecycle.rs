use crate::app::core::*;
use crate::app::model::runtime_state::*;
use crate::app::model::titlebar_mode::*;
use crate::prelude::*;

impl GhostexGpuiApp {
    pub(crate) fn titlebar_view_mode_for_index(&self, index: u64) -> Option<TitlebarMode> {
        self.titlebar_mode_switcher_items()
            .into_iter()
            .find(|item| item.mode.switcher_index() == index)
            .map(|item| item.mode)
    }

    pub(crate) fn sleep_titlebar_view(&mut self, mode: TitlebarMode, cx: &mut gpui::Context<Self>) {
        self.sleep_titlebar_view_with_code_server_policy(mode, false, cx);
    }

    pub(crate) fn sleep_titlebar_view_keeping_local_code_warm(
        &mut self,
        mode: TitlebarMode,
        cx: &mut gpui::Context<Self>,
    ) {
        self.sleep_titlebar_view_with_code_server_policy(mode, true, cx);
    }

    fn sleep_titlebar_view_with_code_server_policy(
        &mut self,
        mode: TitlebarMode,
        keep_local_code_warm: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if !mode.is_project_editor_mode() {
            return;
        }
        // Close the visibility/startup gate before releasing runtime ownership.
        self.project_editor_shell.mark_mode_sleeping(mode);
        self.project_editor_auto_sleep_epochs.bump(mode);
        if mode == TitlebarMode::Source {
            if keep_local_code_warm {
                if self.remove_classic_code_editor_surfaces(cx) {
                    self.refresh_project_workarea_runtime_cef_surfaces_from_runtime_state(cx);
                }
            } else {
                self.stop_source_code_server_runtime(cx);
            }
        } else if mode == TitlebarMode::Browser {
            // Explicit Browser sleep cancels any pending startup reload so async context/tunnel
            // callbacks cannot wake or recreate surfaces behind the user's back.
            self.pending_startup_browser_reload = false;
            self.pending_startup_browser_remote_machines.clear();
            // Pages of this project still waiting to be made are not made later: the sleep wins
            // (`waiting_parked_browser_pages`).
            if let Some(project_id) = self.browser_tabs_project_id.as_deref() {
                self.waiting_parked_browser_pages
                    .retain(|(waiting, _)| waiting != project_id);
            }
            let tab_ids = self.browser_surfaces.keys().copied().collect::<Vec<_>>();
            for tab_id in tab_ids {
                self.remove_browser_surface(tab_id, cx);
            }
        } else if let Some(slot) = ProjectWorkareaCefSurfaceSlotKey::for_titlebar_mode(mode) {
            self.remove_project_workarea_runtime_cef_surface(slot, cx);
        }
        let project_id = self.agents_workspace_project_id.clone();
        self.release_parked_project_pages(project_id.as_deref(), Some(mode));
        if mode == TitlebarMode::Source && keep_local_code_warm {
            self.stop_code_runtimes_without_pages(cx);
        }
        self.update_active_mode_cef_child_visibility(cx);
        self.persist_shell_layout_state();
        cx.notify();
    }

    pub(crate) fn reload_titlebar_view(
        &mut self,
        mode: TitlebarMode,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !mode.is_project_editor_mode() || !self.titlebar_mode_available(mode) {
            return;
        }
        if mode.is_storybook() {
            self.project_view_command(
                &crate::app::project_views::ProjectViewCommand {
                    id: "storybook".into(),
                    operation: "restart".into(),
                },
                window,
                cx,
            );
            return;
        }
        // The native Automate view has no page to reload; Reload refetches its automations.
        if mode == TitlebarMode::Automate
            && self.project_editor_shell.is_mode_awake(mode)
            && let Some(view) = self.native_automate.clone()
        {
            view.update(cx, |view, cx| view.load(cx));
            cx.notify();
            return;
        }
        /*
        CDXC:CodeEditor 2026-12-01 WHY (GitHub #928):
        Reload only reloaded the Code page when there was one, and otherwise did nothing, so a
        Code view stuck loading (no page, a launch that never answered, a failure) stayed stuck
        until the app restarted. Reload now reloads a page that has loaded and otherwise starts a
        fresh launch, as the card's Retry does.
        */
        if mode == TitlebarMode::Source && self.project_editor_shell.is_mode_awake(mode) {
            let loaded_page = self
                .project_workarea_runtime_cef_surfaces
                .get(&self.active_code_editor_slot())
                .filter(|owned| owned.page_loaded.load(std::sync::atomic::Ordering::Relaxed))
                .map(|owned| owned.surface.clone());
            match loaded_page {
                Some(surface) => surface.update(cx, |surface, _| surface.reload()),
                None => self.retry_source_code_server_load(cx),
            }
            cx.notify();
            return;
        }
        let surface = if mode == TitlebarMode::Browser {
            self.browser_surface_for_pane(self.browser_tabs.focused_pane)
        } else {
            ProjectWorkareaCefSurfaceSlotKey::for_titlebar_mode(mode).and_then(|slot| {
                self.project_workarea_runtime_cef_surfaces
                    .get(&self.shown_workarea_slot(slot))
                    .map(|owned| owned.surface.clone())
            })
        };
        if self.project_editor_shell.is_mode_awake(mode)
            && let Some(surface) = surface
        {
            surface.update(cx, |surface, _| surface.reload());
        } else if self.view_scope().is_none() {
            self.set_active_mode(mode, window, cx);
        }
        cx.notify();
    }
}
