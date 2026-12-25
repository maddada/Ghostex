//! Which strips of Ghostex Flow the picked Space has, and going to the Space of a chat. The strips
//! are the projects of Ghostex Classic's sidebar, which Flow has too (gx-core
//! `FlowDocument::for_strips`), so the list itself, its rows and its folds are Classic's own.

use ghostex_gx_core::flow_lanes::{
    FlowScope, FlowSpaceRef, FlowSpaceTile, flow_scope, flow_spaces,
};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// Another Space was picked, Show Hidden was switched, or the strips changed: the strip in the
    /// window follows once it stands still.
    pub(super) fn gx_store_follow_flow_scope(&mut self, cx: &mut gpui::Context<Self>) {
        let store = &mut self.gx_store;
        let Some(list) = store.flow_lanes.list.clone() else {
            return;
        };
        let inputs = &store.sidebar_list.last_inputs;
        let scope = flow_scope(store.core.presentation(), inputs, &list);
        if store.flow_lanes.scope == scope {
            return;
        }
        store.flow_lanes.scope = scope;
        match self.islands_sliding(cx) {
            true => self.gx_store.flow_lanes.held = true,
            false => self.islands_follow_lanes(cx),
        }
    }

    /// The strips the Space row has picked.
    pub(crate) fn gx_store_flow_scope(&self) -> &FlowScope {
        &self.gx_store.flow_lanes.scope
    }

    /// The Spaces something can be kept for; empty while Spaces are off.
    pub(crate) fn gx_store_flow_spaces(&self) -> Vec<FlowSpaceTile> {
        let store = &self.gx_store;
        flow_spaces(store.core.presentation(), &store.sidebar_list.last_inputs)
    }

    /// The Space `lane` is in; an empty id for one outside them.
    pub(crate) fn gx_store_flow_space_of(&self, lane: &str) -> Option<FlowSpaceRef> {
        let list = self.gx_store.flow_lanes.list.as_ref()?;
        let space = list
            .spaces
            .iter()
            .find(|space| space.lanes.iter().any(|known| known.id == lane))?;
        Some(space.space.clone())
    }
}
