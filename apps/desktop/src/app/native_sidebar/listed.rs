//! Which list the sidebar shows, and the place each list was left scrolled to.
//!
//! Everything that draws, drags, folds or selects rows goes by [`NativeSidebarState::listed`], in
//! Ghostex Classic and in Ghostex Flow alike.

use std::sync::Arc;

use super::model::NativeSidebarSnapshot;
use super::state::NativeSidebarState;
use crate::GhostexGpuiApp;

impl NativeSidebarState {
    /// The list on screen: the projects, or a list the rail has put in their place.
    pub(crate) fn listed(&self) -> Option<&Arc<NativeSidebarSnapshot>> {
        self.snapshot.as_ref()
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
        Some(
            match self.unified.as_ref().map(|unified| unified.space.is_some()) {
                Some(true) => format!("unified|{}", listed.scroll_scope),
                Some(false) => "unified".to_string(),
                None => listed.scroll_scope.clone(),
            },
        )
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
    /// Puts the projects' list in place, dropping the replaced snapshot on a background thread so
    /// freeing hundreds of cached project/menu trees never stalls the GPUI main thread under memory
    /// pressure.
    pub(super) fn list_native_projects(
        &mut self,
        projects: Arc<NativeSidebarSnapshot>,
        cx: &mut gpui::Context<Self>,
    ) {
        let sidebar = &mut self.native_sidebar;
        let mut previous = None;
        sidebar.change_list(|sidebar| {
            previous = sidebar.snapshot.replace(projects);
        });
        if let Some(previous) = previous {
            cx.background_executor()
                .spawn(async move {
                    drop(previous);
                })
                .detach();
        }
        self.sync_native_disclosures();
    }

    fn sync_native_disclosures(&mut self) {
        let sidebar = &mut self.native_sidebar;
        if let Some(listed) = sidebar.listed().cloned() {
            let reduce_motion = self.gpui_reduce_motion_enabled;
            sidebar.disclosures.sync(&listed, reduce_motion);
        }
    }
}
