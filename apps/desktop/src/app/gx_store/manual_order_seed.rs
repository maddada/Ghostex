//! Moving the Project sidebar to Manual session order from the order it showed.
//!
//! CDXC:Sidebar 2026-12-22 DECISION in packages/gx-core/src/sidebar_view/inputs.rs
//! (`ProjectSessionOrder`): Manual is the default, and moving to it, by choice (Sort & Filter,
//! Settings, the phone, another computer's synced settings) or because the default changed, starts
//! from the order the list showed, never a shuffled or old hidden manual order.
//!
//! CDXC:Sidebar 2026-12-22 WHY:
//! The list is built once more under the order being left, the way it was drawn, so its rows can be
//! numbered in that order (gx-core `plan_manual_order_seed`): locally at once
//! (`ReorderProjectSessions`, the drag's own local-first write) and then on gxserver
//! (`/api/updateSessionOrder`). Only then does the list draw Manual, so it never shows the old
//! numbers for a frame. Someone who never saved a Session order (the old default, Recent) is shown
//! Recent until their rows are numbered, and then `projectSessionOrder: manual` is saved, so this
//! happens once and the phone, which reads the saved value, follows.
//!
//! CDXC:Sidebar 2026-12-25 WHY:
//! gxserver numbers the rows itself at its first start while no order is saved
//! (server/src/session_order_start.rs) and says so (`manual_order_ready`). Numbering them again
//! here would undo what was dragged since, in the browser or on the phone, so the app then only
//! saves `manual`.

use std::time::Duration;

use ghostex_gx_core::{
    Event, Intent, MachineId, ProjectSessionOrder, SidebarSettings, plan_manual_order_seed,
};
use serde_json::json;

use super::host::now_ms;
use super::rpc::gxserver_rpc_result_task;
use super::sidebar_list_inputs::DESKTOP_SORT_MODE;
use crate::GhostexGpuiApp;

const ORDER_RPC_TIMEOUT: Duration = Duration::from_secs(10);

/// What the list last drew and whether a move to Manual is on its way.
#[derive(Debug, Default)]
pub(crate) struct ManualOrderSeed {
    /// The Session order the list was last built under; `None` before the first build.
    drawn: Option<ProjectSessionOrder>,
    /// `drawn` was a saved order, not the Recent an unsaved one waits under.
    drawn_by_choice: bool,
    /// The last build under `drawn` read this computer's loaded rows, so they can be numbered.
    drawn_loaded: bool,
    /// Rows were numbered and `projectSessionOrder: manual` is being saved.
    saving: bool,
    /// Projects numbered, and order calls that failed, this app run.
    pub(crate) projects_seeded: u64,
    pub(crate) failures: u64,
}

impl GhostexGpuiApp {
    /// The settings the list is built with this time: the saved ones, except that a move to Manual
    /// keeps the order being left until that order is numbered (see the module comment).
    pub(super) fn gx_store_manual_order_seed(
        &mut self,
        mut settings: SidebarSettings,
        local_loaded: bool,
        cx: &mut gpui::Context<Self>,
    ) -> SidebarSettings {
        let target = settings.project_session_order;
        let seed = &mut self.gx_store.manual_order_seed;
        if target != ProjectSessionOrder::Manual {
            seed.drawn = Some(target);
            seed.drawn_by_choice = true;
            seed.drawn_loaded = local_loaded;
            seed.saving = false;
            return settings;
        }
        if seed.saving && settings.project_session_order_saved {
            seed.saving = false;
        }
        let leaving = match seed.drawn {
            _ if seed.saving => None,
            Some(ProjectSessionOrder::Manual) => None,
            Some(order) => Some(order),
            None if settings.project_session_order_saved => None,
            // Never saved: the list showed Recent, the default until 2026-12-22.
            None => Some(ProjectSessionOrder::Recent),
        };
        let Some(leaving) = leaving else {
            seed.drawn = Some(ProjectSessionOrder::Manual);
            return settings;
        };
        let numbered_by_server = !settings.project_session_order_saved
            && !seed.drawn_by_choice
            && self
                .gx_store
                .core
                .presentation()
                .machine(&MachineId::Local)
                .is_some_and(|machine| machine.manual_order_ready());
        if numbered_by_server {
            let seed = &mut self.gx_store.manual_order_seed;
            seed.drawn = Some(ProjectSessionOrder::Manual);
            seed.saving = true;
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |this, cx| this.save_manual_session_order(cx));
            })
            .detach();
            return settings;
        }
        let seed = &self.gx_store.manual_order_seed;
        let ready = seed.drawn == Some(leaving)
            && seed.drawn_loaded
            && self.gx_store.sidebar_list.built()
            && self.gx_store_sidebar_list_ready();
        if !ready {
            let seed = &mut self.gx_store.manual_order_seed;
            seed.drawn = Some(leaving);
            seed.drawn_loaded = local_loaded;
            settings.project_session_order = leaving;
            settings.sort_mode = DESKTOP_SORT_MODE;
            return settings;
        }
        let plans = plan_manual_order_seed(&self.gx_store.core, self.gx_store.sidebar_list.model());
        let mut calls = Vec::new();
        for (project, session_ids) in plans {
            let output = self.gx_store.core.handle(
                Event::Intent(Intent::ReorderProjectSessions {
                    project: project.clone(),
                    session_ids: session_ids.clone(),
                }),
                now_ms(),
            );
            if !output.changes.is_empty() {
                self.gx_store.sidebar_list.note_changes(&output.changes);
            }
            debug_assert!(project.machine == MachineId::Local);
            calls.push(json!({ "projectId": project.project_id, "sessionIds": session_ids }));
        }
        let save = !settings.project_session_order_saved;
        let seed = &mut self.gx_store.manual_order_seed;
        seed.projects_seeded += calls.len() as u64;
        seed.drawn = Some(ProjectSessionOrder::Manual);
        seed.saving = save;
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let mut failures = 0;
            for params in calls {
                let result = gxserver_rpc_result_task(
                    &background,
                    "/api/updateSessionOrder",
                    params,
                    ORDER_RPC_TIMEOUT,
                )
                .await;
                if result.is_err() {
                    failures += 1;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.gx_store.manual_order_seed.failures += failures;
                if save {
                    this.save_manual_session_order(cx);
                }
            });
        })
        .detach();
        settings
    }

    /// Saves Manual as the Session order the default became.
    fn save_manual_session_order(&mut self, cx: &mut gpui::Context<Self>) {
        self.handle_gpui_app_modal_update_settings_patch_message(
            &json!({
                "type": "updateSettingsPatch",
                "source": "sidebar:projectSessionOrderDefault",
                "patch": { ghostex_gx_core::PROJECT_SESSION_ORDER_SETTING_KEY: "manual" },
            }),
            cx,
        );
    }
}
