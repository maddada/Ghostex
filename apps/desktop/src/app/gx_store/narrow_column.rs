//! Keeps what the closed sidebar's narrow column shows (gx-core `sidebar_view/narrow_column.rs`) in
//! step with the list, and says where a click on one of its entries goes.

use ghostex_gx_core::flow_lanes::{flow_groups, flow_scope};
use ghostex_gx_core::{
    ChangeSummary, ColumnEntry, FoldedStatus, HOME_SPACE_ID, SidebarUiIntent, SidebarViewModel,
    column_entries, column_last_chat_at_home, column_space_at_home, column_status_of_home,
    inputs_in_space,
};

use super::flow_sidebar::computer_id;
use super::host::now_ms;
use super::unified_sidebar::unified_machines;
use crate::GhostexGpuiApp;

#[derive(Default)]
pub(crate) struct NarrowColumnHost {
    pub(crate) entries: Vec<ColumnEntry>,
    pub(crate) home: Option<HomeEntry>,
    /// The Space picked before Home.
    before_home: Option<String>,
    /// That Space's list, which the sidebar does not draw while Home is picked.
    other: Option<SidebarViewModel>,
}

/// Home at the top of the column. Classic without Spaces has none: there the chats without a project
/// are a project of the list like the others.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct HomeEntry {
    pub(crate) picked: bool,
    /// Its dot, while the list has its chats; otherwise its Space's tile says it.
    pub(crate) status: Option<FoldedStatus>,
}

impl GhostexGpuiApp {
    /// Brings the column up to date. `changes` is what changed in the store since the last time.
    pub(crate) fn gx_store_update_narrow_column(
        &mut self,
        changes: &ChangeSummary,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.sidebar_closes_to_column() {
            self.gx_store.narrow_column = NarrowColumnHost::default();
            return;
        }
        let model = self.gx_store.sidebar_list.model();
        let projects = model.view();
        let picked = projects.spaces.iter().find(|space| space.selected);
        let picked = picked.map(|space| space.id.clone());
        let at_home = picked.as_deref() == Some(HOME_SPACE_ID);
        let before = self.gx_store.narrow_column.before_home.as_deref();
        let other = column_space_at_home(projects, before);
        let has_home = projects
            .spaces
            .iter()
            .any(|space| space.id == HOME_SPACE_ID);
        let home = (has_home || self.islands_on()).then(|| HomeEntry {
            picked: at_home,
            status: (at_home || !has_home).then(|| column_status_of_home(model.drawn_view())),
        });
        let entries = match &other {
            None => {
                self.gx_store.narrow_column.other = None;
                column_entries(self.gx_store.sidebar_list.model().drawn_view())
            }
            // Nothing shows them while the sidebar is open.
            Some(_) if !self.sidebar_layout_collapsed() => {
                self.gx_store.narrow_column.other = None;
                Vec::new()
            }
            Some(space) => self.gx_store_column_beside_home(space, changes),
        };
        let host = &mut self.gx_store.narrow_column;
        if !at_home && picked.is_some() {
            host.before_home = picked;
        }
        if host.entries != entries || host.home != home {
            host.entries = entries;
            host.home = home;
            if self.sidebar_column_shown() {
                cx.notify();
            }
        }
    }

    /// The entries of `space`, with Home picked.
    fn gx_store_column_beside_home(
        &mut self,
        space: &str,
        changes: &ChangeSummary,
    ) -> Vec<ColumnEntry> {
        let now = now_ms();
        let in_flow = self.islands_on();
        let store = &mut self.gx_store;
        let inputs = inputs_in_space(&store.sidebar_list.last_inputs, space);
        let mut model = store.narrow_column.other.take().unwrap_or_default();
        let entries = if in_flow {
            let Some(list) = store.flow_lanes.list.clone() else {
                return Vec::new();
            };
            let host = &store.flow_lanes.sidebar;
            let computers = unified_machines(&store.core, &inputs);
            let computers: Vec<_> = computers.iter().map(|(id, _)| computer_id(id)).collect();
            let lanes = flow_groups(
                &list,
                Vec::new(),
                host.mark.as_ref(),
                &flow_scope(store.core.presentation(), &inputs, &list),
                &host.state,
                &computers,
                false,
                now,
            );
            model.update_lanes(Some(lanes), &inputs, now);
            model.lanes_view().map(column_entries).unwrap_or_default()
        } else {
            model.update(&store.core, &inputs, changes, now);
            column_entries(model.view())
        };
        store.narrow_column.other = Some(model);
        entries
    }

    /// With Home picked in Classic, picks the Space whose projects the column shows.
    pub(crate) fn gx_store_leave_home_for_column(&mut self, cx: &mut gpui::Context<Self>) {
        let projects = self.gx_store.sidebar_list.view();
        let before = self.gx_store.narrow_column.before_home.as_deref();
        if let Some(space_id) = column_space_at_home(projects, before) {
            let pick = SidebarUiIntent::SelectSpace { space_id };
            self.gx_store_apply_sidebar_ui_intent(pick, cx);
        }
    }

    /// Picks Home, and says which of its chats was used last. Picking it by itself opens nothing, as
    /// a click on its tile would.
    pub(crate) fn gx_store_pick_home(&mut self, cx: &mut gpui::Context<Self>) -> Option<String> {
        self.gx_store_apply_sidebar_ui_intent(
            SidebarUiIntent::SelectSpace {
                space_id: HOME_SPACE_ID.to_string(),
            },
            cx,
        );
        let ui = self.gx_store.sidebar_ui.state();
        let recent = ui.collapse.recent_sessions_by_space.get(&ui.section_key());
        let recent = recent.and_then(|spaces| spaces.get(HOME_SPACE_ID));
        let recent = recent.map(Vec::as_slice).unwrap_or_default();
        column_last_chat_at_home(self.gx_store.sidebar_list.model().drawn_view(), recent)
    }
}
