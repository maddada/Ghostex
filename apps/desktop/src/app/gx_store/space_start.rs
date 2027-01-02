//! What starting with Spaces reads and writes in the store (native_sidebar/space_start/ draws it,
//! gx-core's sidebar_view/space_start.rs has the rules).

use ghostex_gx_core::{
    MachineId, SidebarSettings, SpaceMemberKind, SpacesDocument, has_any_space, next_space_look,
    plan_space_with_members, space_start_rows,
};
use ghostex_settings_catalog::spaces;
use serde_json::json;

use crate::GhostexGpuiApp;
use crate::app::native_sidebar::space_start::answers;

/// Someone who started with Spaces in the sidebar gets the Active projects star with this many of
/// their own: before that it lists what the other two or three tabs list anyway.
const SPACES_BEFORE_THE_STAR: usize = 3;

impl GhostexGpuiApp {
    /// The list's settings while there is no Space: as if Spaces were off, so a new user's sidebar
    /// never holds a row with only a button to make one. Nothing is decided before this computer's
    /// Spaces are known, and nothing changes for people who have one.
    pub(super) fn gx_store_settle_space_start(&mut self, settings: &mut SidebarSettings) {
        let store = self.gx_store.core.presentation();
        let Some(any) = has_any_space(store) else {
            return;
        };
        answers::note_switch(settings.sidebar_spaces_enabled, any);
        if !any {
            settings.sidebar_spaces_enabled = false;
        } else if answers::started_here() {
            let own = store
                .machine(&MachineId::Local)
                .and_then(|machine| machine.side_state().spaces.as_ref())
                .map_or(0, |spaces| spaces.spaces.len());
            settings.active_projects &= own >= SPACES_BEFORE_THE_STAR;
        }
        if self.native_sidebar.space_start.no_space == any {
            self.native_sidebar.space_start.no_space = !any;
            self.gx_store_menu_host_moved();
        }
    }

    /// Counts the projects of someone without a Space, after the list took the latest changes, and
    /// closes a Space being made when the sidebar went somewhere else.
    pub(super) fn gx_store_count_space_start(&mut self, cx: &mut gpui::Context<Self>) {
        self.close_space_maker_elsewhere(cx);
        if self.native_sidebar.space_start.no_space {
            let rows = space_start_rows(
                self.gx_store.core.presentation(),
                &self.gx_store.sidebar_list.last_inputs,
            );
            self.native_sidebar.space_start.projects = rows.iter().map(|row| row.projects).sum();
        }
    }

    /// This computer's Spaces as they are held now.
    fn gx_store_held_spaces(&self) -> SpacesDocument {
        match self.gx_store.spaces.sync.has_document() {
            true => self.gx_store.spaces.sync.document().clone(),
            false => SpacesDocument::default(),
        }
    }

    /// Whether this computer has a Space, and the icon and colour its next one gets.
    pub(crate) fn gx_store_next_space(&self) -> (bool, (&'static str, &'static str)) {
        let held = self.gx_store_held_spaces();
        (!held.state.order.is_empty(), next_space_look(&held.state))
    }

    /// Makes a Space with what was ticked for it, turns Spaces on and opens it. False without a
    /// name.
    pub(crate) fn gx_store_make_space(
        &mut self,
        name: &str,
        look: (&str, &str),
        members: &[(SpaceMemberKind, String)],
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let made = plan_space_with_members(
            &self.gx_store_held_spaces(),
            name,
            look,
            self.gx_store_placement_workspace_id(),
            members,
            super::host::now_ms() as i64,
        );
        let Some((space_id, document)) = made else {
            return false;
        };
        self.gx_document_edit::<SpacesDocument>(document, cx);
        let on =
            spaces::enabled(crate::shared_settings::shared_sidebar_settings_snapshot().object());
        if !on {
            self.handle_gpui_app_modal_update_settings_patch_message(
                &json!({
                    "patch": { spaces::SWITCH_KEY: true },
                    "source": "sidebar:spaceStart",
                    "type": "updateSettingsPatch",
                }),
                cx,
            );
        }
        self.dispatch_native_sidebar_ui(json!({"type": "selectSpace", "spaceId": space_id}), cx);
        true
    }
}
