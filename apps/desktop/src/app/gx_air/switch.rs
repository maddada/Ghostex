//! Which of the two this window shows, and the switch between them.

use ghostex_gx_core::SessionKey;
use ghostex_settings_catalog::built_in_extensions::GX_AIR;
use gpui::{Context, Window};
use serde_json::{Value, json};

use super::faces::BigFace;
use super::list::AirSidebar;
use super::page_beside::{PageBeside, PageDrag};
use crate::GhostexGpuiApp;
use crate::app::claude_web::TakeoverPage;
use crate::app::gx_store::RowFocusOptions;
use crate::app::model::{
    GpuiPreferredAgentInterface, GpuiShellLayoutState, ShellFocusTarget, TitlebarMode,
};
use crate::app::session_popup::SessionPopupId;
use crate::app::titlebar::open_targets_and_window_controls::built_in_extension_enabled;
use crate::cef;

/// The sidebar's width as it was drawn, until the user drags it.
pub(crate) const SIDEBAR_WIDTH: f32 = 300.0;

pub(crate) struct GxAir {
    /// Gx Air is on in Settings.
    available: bool,
    /// This window shows Gx Air instead of Gx Max.
    on: bool,
    pub(crate) sidebar_width: f32,
    /// What Gx Max looked like, for the way back.
    max: MaxWindow,
    /// Gx Air shows one chat of a project whose chats are split in Gx Max.
    one_of_split: bool,
    pub(super) big_face: BigFace,
    pub(super) sidebar: AirSidebar,
    /// The Live page beside the chat.
    pub(super) page: Option<PageBeside>,
    /// The width the user dragged it to.
    pub(super) page_width: Option<f32>,
    pub(super) page_drag: Option<PageDrag>,
}

/// The parts of Gx Max's window that no project remembers.
#[derive(Clone, Debug, Default, PartialEq)]
struct MaxWindow {
    /// Whose side panel was open or expanded.
    project: Option<String>,
    picker_open: bool,
    maximized: bool,
    flow: bool,
}

impl MaxWindow {
    fn read(saved: &Value) -> Self {
        let on = |key: &str| saved[key] == Value::Bool(true);
        Self {
            project: saved["project"].as_str().map(str::to_string),
            picker_open: on("pickerOpen"),
            maximized: on("maximized"),
            flow: on("flow"),
        }
    }

    fn json(&self) -> Value {
        json!({
            "project": self.project,
            "pickerOpen": self.picker_open,
            "maximized": self.maximized,
            "flow": self.flow,
        })
    }
}

fn big_face_setting() -> BigFace {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    BigFace::read(
        settings
            .object()
            .get("gxAirShowBig")
            .unwrap_or(&Value::Null),
    )
}

impl GxAir {
    /// From the window's saved layout, which goes back to Gx Max's when the window was left in Gx Air
    /// and cannot open in it.
    ///
    /// CDXC:GxAir 2026-12-26 DECISION: User (build brief): after a restart the app opens in the one used last, and "if Gx Air ever fails to start, the app falls back to Gx Max".
    pub(crate) fn restored(layout: &mut GpuiShellLayoutState) -> Self {
        let saved = layout.gx_air.take().unwrap_or_default();
        let available = built_in_extension_enabled(GX_AIR);
        let was_on = saved["on"] == Value::Bool(true);
        let on = was_on && available && !cef::gx_air_gave_up();
        let max = MaxWindow::read(&saved["max"]);
        let mut one_of_split = saved["oneOfSplit"] == Value::Bool(true);
        if was_on && !on {
            // The project's own view comes back by itself (`unsettled_project_view_restore`).
            if max.project == layout.agents_workspace_project_id {
                layout.view_panel_picker_open = max.picker_open;
                layout.view_panel_maximized = max.maximized;
            }
            if max.flow
                && let Some(Value::Object(islands)) = layout.islands.as_mut()
            {
                islands.insert("on".into(), Value::Bool(true));
            }
            if std::mem::take(&mut one_of_split) {
                layout.agents_workspace.focus_mode_pane = None;
            }
        }
        Self {
            available,
            on,
            sidebar_width: saved["sidebarWidth"]
                .as_f64()
                .map_or(SIDEBAR_WIDTH, |width| width as f32),
            max,
            one_of_split,
            big_face: big_face_setting(),
            sidebar: AirSidebar::read(&saved["sidebar"]),
            page: None,
            page_width: saved["pageWidth"].as_f64().map(|width| width as f32),
            page_drag: None,
        }
    }

    pub(crate) fn on(&self) -> bool {
        self.on
    }
}

impl GhostexGpuiApp {
    pub(crate) fn gx_air_on(&self) -> bool {
        self.gx_air.on
    }

    /// The sidebar's menu offers the switch in a workspace window while Gx Air is on in Settings.
    pub(crate) fn gx_air_offered(&self) -> bool {
        self.gx_air.available && !self.is_side_panel_instance()
    }

    /// Gx Air in the window's saved layout; `null` in a window that never used it.
    pub(crate) fn gx_air_saved_json(&self) -> Value {
        let air = &self.gx_air;
        let untouched = air.sidebar_width == SIDEBAR_WIDTH && air.sidebar.untouched();
        if !air.on && untouched {
            return Value::Null;
        }
        json!({
            "on": air.on,
            "sidebarWidth": air.sidebar_width,
            "max": air.max.json(),
            "oneOfSplit": air.one_of_split,
            "sidebar": air.sidebar.json(),
            "pageWidth": air.page_width,
        })
    }

    /// The settings were read again: Gx Air may have been turned on or off.
    pub(crate) fn gx_air_settings_changed(&mut self, cx: &mut Context<Self>) {
        self.gx_air.big_face = big_face_setting();
        self.gx_air_list_changed(cx);
        let available = built_in_extension_enabled(GX_AIR);
        if self.gx_air.available == available {
            return;
        }
        self.gx_air.available = available;
        // The sidebar's menu gains or loses its row.
        self.gx_store_menu_host_moved();
        self.gx_store_install_sidebar_list(cx);
        if !available && self.gx_air.on {
            self.defer_in_main_window(cx, |app, window, cx| app.set_gx_air_on(false, window, cx));
        }
        cx.notify();
    }

    /// Swaps what is inside the window. The chat stays the one that is open, as it is.
    ///
    /// CDXC:GxAir 2026-12-26 DECISION: User: "should just switch everything while keeping the same window by swapping what's inside it basically and it should close any floating windows also".
    pub(crate) fn set_gx_air_on(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on == self.gx_air.on || (on && !self.gx_air_offered()) {
            return;
        }
        self.close_floating_windows_for_switch(window, cx);
        let focus = self.shell_focus;
        if on {
            self.enter_gx_air(cx);
        } else {
            self.leave_gx_air(cx);
        }
        self.panel_motion.settle();
        if matches!(focus, ShellFocusTarget::AgentsPane(_)) {
            self.set_shell_focus(ShellFocusTarget::AgentsPane(
                self.agents_workspace.focused_pane,
            ));
        }
        self.request_keyboard_handoff_for_shell_focus(cx);
        self.reconcile_agents_pane_surfaces(cx);
        self.update_active_mode_cef_child_visibility(cx);
        self.gx_store_unified_sidebar_changed(&Default::default(), cx);
        self.persist_shell_layout_state();
        if on {
            self.gx_air_first_start(cx);
        }
        cx.notify();
    }

    fn enter_gx_air(&mut self, cx: &mut Context<Self>) {
        let flow = self.islands_on();
        // Read before Flow goes, which puts Classic's own chat back.
        let flows_chat = self.islands_session_in_use(cx);
        if flow {
            self.set_islands_on(false, cx);
        }
        if self
            .takeover_page_on()
            .is_some_and(|page| page != TakeoverPage::Inbox)
        {
            self.turn_claude_off(cx);
        }
        // Each project keeps its view (`capture_outgoing_project_view_state`), and none of them is
        // open in Gx Air.
        self.capture_outgoing_project_view_state();
        self.gx_air.max = MaxWindow {
            project: self.agents_workspace_project_id.clone(),
            picker_open: self.view_panel_picker_open,
            maximized: self.view_panel_maximized,
            flow,
        };
        self.view_panel_picker_open = false;
        self.view_panel_maximized = false;
        self.change_active_mode_with_pane_state(TitlebarMode::Agents, cx);
        self.pending_project_view_restore = None;
        self.gx_air.on = true;
        if let Some((session, shown)) = flows_chat {
            self.gx_air_open_flows_chat(&session, shown, cx);
        }
        self.gx_air_show_one_chat(cx);
    }

    /// CDXC:GxAir 2026-12-28 WHY: Gx Air draws Ghostex Classic's panes, and leaving Flow selects the chat Classic had last (`return_to_todays_window`), so Gx Air showed that one instead of the chat the user was in. It is opened as a click on its row in Gx Air would, after Gx Air is on and Classic's own view was captured, so its project's view does not open here.
    fn gx_air_open_flows_chat(
        &mut self,
        session: &SessionKey,
        shown: GpuiPreferredAgentInterface,
        cx: &mut Context<Self>,
    ) {
        self.gx_store_space_stays_for(session);
        let options = RowFocusOptions {
            preferred_interface: Some(shown),
            ..RowFocusOptions::default()
        };
        self.gx_store_focus_session_row(&session.to_sidebar_session_id(), options, cx);
    }

    fn leave_gx_air(&mut self, cx: &mut Context<Self>) {
        self.gx_air_put_page_aside(cx);
        self.gx_air_show_whole_split();
        self.gx_air.on = false;
        let max = std::mem::take(&mut self.gx_air.max);
        let same_project = max.project == self.agents_workspace_project_id;
        self.view_panel_picker_open = same_project && max.picker_open;
        self.view_panel_maximized = same_project && max.maximized;
        self.apply_project_view_state_for_active_project(cx);
        if max.flow {
            self.set_islands_on(true, cx);
        }
    }

    /// CDXC:GxAir 2026-12-26 WHY: Gx Air has one chat on the right, but the panes are Gx Max's, where a project's chats can be split. Gx Max's own focus mode shows the focused one alone and keeps the split; it is taken back before the project is parked or Gx Max returns, unless the user had it on themselves.
    pub(crate) fn gx_air_show_one_chat(&mut self, cx: &mut Context<Self>) {
        if !self.gx_air.on {
            return;
        }
        let workspace = &mut self.agents_workspace;
        let wants = Some(workspace.focused_pane);
        let split =
            workspace.focus_mode_pane.is_none() && workspace.rendered_leaf_order().len() > 1;
        if !split && (!self.gx_air.one_of_split || workspace.focus_mode_pane == wants) {
            return;
        }
        workspace.focus_mode_pane = wants;
        self.gx_air.one_of_split = true;
        self.reconcile_agents_pane_surfaces(cx);
    }

    pub(crate) fn gx_air_show_whole_split(&mut self) {
        if std::mem::take(&mut self.gx_air.one_of_split) {
            self.agents_workspace.focus_mode_pane = None;
        }
    }

    /// Counts this start until it lasted, for the way back to Gx Max.
    pub(crate) fn gx_air_drawn(&self) {
        if self.gx_air.on {
            cef::note_gx_air();
        }
    }

    /// Whether what was asked for is only in Gx Max; it says so when it is.
    ///
    /// CDXC:GxAir 2026-12-26 DECISION: User: no internal browser, files or Git in Gx Air ("the advanced stuff" stays in Gx Max). A shortcut, the search or a link can still ask for one of them: links and files open in the computer's own apps, and the rest answers with this notice instead of nothing.
    pub(crate) fn gx_air_keeps_out(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.gx_air.on {
            return false;
        }
        self.dispatch_gpui_workspace_action_toast(
            "info",
            ghostex_i18n::tr("That is in Sessions mode"),
            ghostex_i18n::tr("To use it, pick Settings and more > Switch to Sessions mode."),
            cx,
        );
        true
    }

    fn close_floating_windows_for_switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_native_sidebar_menu(cx);
        self.close_gpui_titlebar_popup(None, window, cx);
        self.dismiss_main_hub_card(cx);
        // A page keeps what was typed in it, so it comes back as it was left.
        if !self.hide_visual_page_modal(cx) {
            self.remove_native_app_modal_window(cx);
        }
        self.remove_settings_window(cx);
        let popups: Vec<SessionPopupId> =
            self.session_popups.iter().map(|popup| popup.id).collect();
        for popup in popups {
            self.close_session_popup_window(popup, cx);
        }
        self.close_side_panel_windows_for_switch(cx);
    }
}
