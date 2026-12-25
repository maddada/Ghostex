//! The app side of the native Automate view: which project it shows, rendering it in the view
//! panel, and handing it the store's answers (gx_store/create/board.rs) to its session-list requests.

use super::requests::AutomateScope;
use super::view::{AutomateHostInfo, NATIVE_AUTOMATE_SESSIONS_REQUEST_PREFIX, NativeAutomateView};
use crate::GhostexGpuiApp;
use crate::app::helpers::*;
use crate::app::model::*;
use gpui::{
    AnyElement, AnyView, AppContext as _, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, StyleRefinement, Styled as _, Window, div,
};

fn native_automate_scope_from_snapshot(
    snapshot: &GpuiProjectSnapshot,
    all_automations_enabled: bool,
) -> Option<AutomateScope> {
    if !snapshot.feature_availability.automate {
        return None;
    }
    let active_project_id = snapshot.active_project_id.as_ref()?.0.clone();
    let editor_id = snapshot.surface_ids.automate_board_id.clone()?;
    if active_project_id == GPUI_QUICK_AUTOMATIONS_PROJECT_ID {
        return Some(AutomateScope {
            all_projects: true,
            project_id: active_project_id,
            project_path: String::new(),
            project_name: GPUI_QUICK_AUTOMATIONS_DISPLAY_TITLE.to_string(),
            remote_machine_id: None,
            editor_id,
            coming_soon: !all_automations_enabled,
        });
    }
    if snapshot.is_quick_projectless {
        return None;
    }
    let project_path = snapshot
        .in_memory_project_path
        .as_ref()?
        .to_string_lossy()
        .to_string();
    let remote_reference = gpui_remote_project_reference_from_project_id(&active_project_id);
    let project_id = remote_reference
        .as_ref()
        .map(|reference| reference.project_id.clone())
        .unwrap_or(active_project_id);
    let remote_machine_id = remote_reference.map(|reference| reference.remote_machine_id);
    Some(AutomateScope {
        all_projects: false,
        project_id,
        project_path,
        project_name: snapshot.display_name.clone(),
        remote_machine_id,
        editor_id,
        coming_soon: false,
    })
}

impl GhostexGpuiApp {
    /// The Automate scope for the sidebar's active project: no Automate feature, a projectless
    /// context, or missing identity leaves the static placeholder.
    fn native_automate_scope(&self) -> Option<AutomateScope> {
        let snapshot = self.view_project_snapshot()?;
        native_automate_scope_from_snapshot(
            snapshot,
            self.sidebar_runtime_settings_snapshot
                .all_automations_enabled,
        )
    }

    /// A GBot routine card's Edit (session_chat/host_actions.rs): the Automate view with routine
    /// `automation_id` selected, when `project_id` (the GBot's project) is the active project, as it
    /// is while its chat shows, and an automation the search found (quick_access/open_found.rs).
    /// False when it isn't, so the caller opens GBot Settings, or waits for the project.
    pub(crate) fn open_native_automate_for_routine(
        &mut self,
        remote_machine_id: Option<&str>,
        project_id: &str,
        automation_id: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let in_scope = self.native_automate_scope().is_some_and(|scope| {
            !scope.all_projects
                && scope.remote_machine_id.as_deref() == remote_machine_id
                && scope.project_id == project_id
        });
        if !in_scope || !self.titlebar_mode_available(TitlebarMode::Automate) {
            return false;
        }
        let view = match self.native_automate.clone() {
            Some(view) => view,
            None => {
                let app = cx.weak_entity();
                let view = cx.new(|cx| NativeAutomateView::new(app, cx));
                self.native_automate = Some(view.clone());
                view
            }
        };
        view.update(cx, |view, cx| {
            view.focus_automation(automation_id.to_string(), cx)
        });
        let shown = self.set_active_mode(TitlebarMode::Automate, window, cx);
        cx.notify();
        shown
    }

    /// The view panel's Automate page. See the DECISION on `NativeAutomateView`'s `Render`.
    ///
    /// CDXC:Automations 2026-09-23 WHY:
    /// The page is a cached view, so it is rebuilt only when it notifies itself, its project or the window glass and light appearance changed (checked here), or the settings it draws from changed (`native_automate_notify_appearance`), not on every app redraw (terminal output, status indicators). Anything else it reads from outside must notify it.
    pub(crate) fn render_native_automate_surface(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scope = self.native_automate_scope();
        self.render_native_automate_surface_for(scope, window, cx)
    }

    /// The All Automations overview, whatever project is active: the rail's All Automations
    /// takeover (claude_web/place.rs `TakeoverPage::AllAutomations`). It shares the Automate view,
    /// which the side panel hides while the takeover is on.
    pub(crate) fn render_native_automate_all_projects_surface(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scope = AutomateScope {
            all_projects: true,
            project_id: GPUI_QUICK_AUTOMATIONS_PROJECT_ID.to_string(),
            project_path: String::new(),
            project_name: GPUI_QUICK_AUTOMATIONS_DISPLAY_TITLE.to_string(),
            remote_machine_id: None,
            editor_id: ghostex_gx_core::quick_automations_board_id(),
            coming_soon: !self
                .sidebar_runtime_settings_snapshot
                .all_automations_enabled,
        };
        self.render_native_automate_surface_for(Some(scope), window, cx)
    }

    fn render_native_automate_surface_for(
        &mut self,
        scope: Option<AutomateScope>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let Some(scope) = scope else {
            let signature = ProjectEditorPlaceholderSignature::for_mode(TitlebarMode::Automate)
                .expect("Automate placeholder signature must exist");
            return self.render_project_editor_placeholder(signature, cx);
        };
        let view = match self.native_automate.clone() {
            Some(view) => view,
            None => {
                let app = cx.weak_entity();
                let view = cx.new(|cx| NativeAutomateView::new(app, cx));
                self.native_automate = Some(view.clone());
                view
            }
        };
        // Same bridge context the CEF page's automation requests ran with (workspace_events.rs).
        // The All Automations overview has none: it is this computer's own All Automations
        // project, whose requests name each automation's project, so the rail's takeover never
        // borrows a remote project that happens to be active.
        let mut context = if scope.all_projects {
            None
        } else {
            project_board_bridge_runtime_context_from_snapshot(self.view_project_snapshot())
        };
        if let Some(context) = context.as_mut()
            && let Some(remote_machine_id) = context.remote_machine_id.as_deref()
        {
            context.remote_target = self.gpui_remote_gxserver_request_target(remote_machine_id);
        }
        let host = AutomateHostInfo {
            #[cfg(target_os = "linux")]
            window: window.window_handle(),
            #[cfg(target_os = "macos")]
            main_window_native_view: self.parent_ns_view,
            main_window_bounds: self.main_window_bounds,
            display_id: self.main_window_display_id,
            palette: self.gpui_native_modal_palette(),
        };
        let appearance = (
            window_glass_active_in(window),
            CHROME_LIGHT_APPEARANCE.load(std::sync::atomic::Ordering::Relaxed),
        );
        let changed = view.update(cx, |view, cx| {
            view.sync(scope, context, host, appearance, cx)
        });
        if changed {
            // A notify from inside this draw would only reach the next frame.
            window.render_view_this_frame(view.entity_id());
        }
        div()
            .id("ghostex-gpui-native-automate-host")
            .size_full()
            .min_w_0()
            .min_h_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.focus_project_editor_surface(TitlebarMode::Automate, window, cx);
                }),
            )
            .child(AnyView::from(view).cached(StyleRefinement::default().size_full()))
            .into_any_element()
    }

    /// The settings or theme the Automate page draws from changed.
    pub(crate) fn native_automate_notify_appearance(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some(view) = self.native_automate.as_ref() {
            gpui::App::notify(cx, view.entity_id());
        }
    }

    /// Hands a sidebar-runtime board response to the Automate view when it answers one of the
    /// view's own session-list requests. False for every other response.
    pub(crate) fn route_native_automate_board_response(
        &mut self,
        response: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let ours = response
            .get("requestId")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|id| id.starts_with(NATIVE_AUTOMATE_SESSIONS_REQUEST_PREFIX));
        if !ours {
            return false;
        }
        if let Some(view) = self.native_automate.clone() {
            view.update(cx, |view, cx| view.receive_sessions_response(response, cx));
        }
        true
    }
}
