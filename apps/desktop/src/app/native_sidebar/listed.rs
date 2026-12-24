//! Which list the sidebar shows, and the place each list was left scrolled to.
//!
//! The projects' list is always there: it holds what the rest of the app looks a project up in.
//! While the window shows Ghostex Flow its lanes are a list of their own beside it, of the same
//! kind, and everything that draws, drags, folds or selects rows goes by [`NativeSidebarState::listed`].

use std::sync::Arc;

use serde_json::Value;

use super::model::NativeSidebarSnapshot;
use super::state::NativeSidebarState;
use crate::GhostexGpuiApp;

impl NativeSidebarState {
    /// The list on screen: the lanes in Ghostex Flow, unless the rail has put a list of its own in
    /// their place, and the projects' otherwise.
    pub(crate) fn listed(&self) -> Option<&Arc<NativeSidebarSnapshot>> {
        let projects = self.snapshot.as_ref()?;
        let lanes = self.lanes.as_ref();
        Some(
            lanes
                .filter(|_| !projects.lists_a_rail_list())
                .unwrap_or(projects),
        )
    }

    /// The sidebar's menu, which has the lanes' in Ghostex Flow, also under a list of the rail's.
    pub(super) fn own_more_menu<'a>(&'a self, projects: &'a NativeSidebarSnapshot) -> &'a Value {
        let lanes = self.lanes.as_ref();
        lanes.map_or(&projects.more_menu, |lanes| &lanes.more_menu)
    }

    /// What the scroll position belongs to.
    ///
    /// CDXC:Sidebar 2026-10-30 WHY:
    /// User: "when unified sidebar is enabled then i often see the sidebar scroll by itself when i activate another session". The Unified list shares this scroll box, but it is one list for every Space and machine, so it has no per-Space position to restore: opening a session in another Space switched the Project sidebar's hidden Space, which put that Space's saved offset on the Unified list. While the Unified sidebar is drawn the scope swap is skipped and the list stays where the user left it.
    ///
    /// CDXC:Spaces 2026-11-05 WHY:
    /// While Spaces scopes the Unified list (gx-core `unified_space_scope`), that list is one per Space again, and its Space is the one in this scope, so a switch saves and restores its offset as the Project sidebar's does, under keys of its own so the two sidebars' offsets never mix. Without Spaces the swap stays skipped, as above.
    fn scroll_key(&self) -> Option<String> {
        let listed = self.listed()?;
        // Ghostex Flow's list says which Space of it this is, and the rail's lists have their own.
        let unified = self.unified.as_ref().filter(|_| self.lanes.is_none());
        Some(match unified.map(|unified| unified.space.is_some()) {
            Some(true) => format!("unified|{}", listed.scroll_scope),
            Some(false) => "unified".to_string(),
            None => listed.scroll_scope.clone(),
        })
    }

    /// Makes a change that may bring another list on screen, which then stands where the user left
    /// it.
    fn change_list(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.scroll_key();
        change(self);
        let now = self.scroll_key();
        let (Some(before), Some(now)) = (before, now) else {
            return;
        };
        if before == now {
            return;
        }
        // One that was never drawn is still to go where it was left.
        let was_at = self.pending_scroll_offset.take();
        let was_at = was_at.unwrap_or_else(|| self.scroll.offset());
        self.scroll_offsets.insert(before, was_at);
        let left_at = self.scroll_offsets.get(&now).copied();
        self.pending_scroll_offset = Some(left_at.unwrap_or_default());
        self.scroll_animation = None;
        self.group_bounds.clear();
        self.session_card_bounds.clear();
    }
}

impl GhostexGpuiApp {
    /// Puts the projects' list in place.
    pub(super) fn list_native_projects(&mut self, projects: Arc<NativeSidebarSnapshot>) {
        let sidebar = &mut self.native_sidebar;
        sidebar.change_list(|sidebar| {
            if let Some(lanes) = &mut sidebar.lanes
                && !Arc::ptr_eq(&lanes.hud, &projects.hud)
            {
                Arc::make_mut(lanes).hud = projects.hud.clone();
            }
            sidebar.snapshot = Some(projects);
        });
        self.sync_native_disclosures();
    }

    /// Puts Ghostex Flow's lanes in place, or lets them go.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn list_native_lanes(
        &mut self,
        lanes: Option<Arc<NativeSidebarSnapshot>>,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some((menu, lanes)) = self.native_sidebar.menu.as_mut().zip(lanes.as_ref()) {
            menu.refresh(lanes);
        }
        self.native_sidebar
            .change_list(|sidebar| sidebar.lanes = lanes);
        self.sync_native_disclosures();
        self.notify_native_sidebar(cx);
    }

    fn sync_native_disclosures(&mut self) {
        let sidebar = &mut self.native_sidebar;
        if let Some(listed) = sidebar.listed().cloned() {
            let reduce_motion = self.gpui_reduce_motion_enabled;
            sidebar.disclosures.sync(&listed, reduce_motion);
        }
    }
}
