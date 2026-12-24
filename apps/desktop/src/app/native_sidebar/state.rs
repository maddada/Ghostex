use gpui::ScrollHandle;
use std::sync::Arc;

use super::model::NativeSidebarSnapshot;
use crate::GhostexGpuiApp;

#[derive(Default)]
pub(crate) struct NativeSidebarState {
    pub(crate) checks: super::device_checks::Checks,
    /// The Unified sidebar, installed only while Settings › Sidebar selects it
    /// (gx_store/unified_sidebar.rs); the classic snapshot below is still built and kept.
    pub(crate) unified: Option<Arc<super::unified::model::UnifiedSidebarSnapshot>>,
    /// Ghostex Flow's list, drawn in place of either of them while the window shows Flow
    /// (gx_store/flow_sidebar.rs, native_sidebar/flow/).
    #[cfg(not(ghostex_web))]
    pub(crate) flow: super::flow::FlowListState,
    /// A dragged project header is over this group, and below its middle when `true`.
    pub(crate) unified_drop_target: Option<(String, bool)>,
    /// Redraws the Unified sidebar once a second while a card shows a running timer.
    pub(crate) unified_tick: Option<gpui::Task<()>>,
    pub(crate) disclosures: super::disclosure::SidebarDisclosures,
    pub(crate) group_bounds: std::collections::HashMap<String, gpui::Bounds<gpui::Pixels>>,
    pub(crate) space_gesture: super::space_gesture::SpaceGesture,
    pub(crate) completion_flashes: std::collections::HashMap<String, web_time::Instant>,
    pub(crate) bounds: gpui::Bounds<gpui::Pixels>,
    pub(crate) menu: Option<super::menu_state::SidebarMenuState>,
    pub(crate) next_menu_request: u64,
    /// Where the sidebar menu button was last painted, so its menu can drop down from it.
    pub(crate) more_button_bounds: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// Chief's row (native_sidebar/chief.rs): where it was last painted, for its menus; whether
    /// the other computers' Chiefs are unfolded under it; and, per computer, the agents its Change
    /// Agent offers (chief_agents.rs).
    pub(crate) chief_row_bounds: super::menus::MenuOwner,
    pub(crate) chief_others_expanded: bool,
    pub(crate) chief_agents: std::collections::HashMap<String, super::chief_agents::ChiefAgents>,
    /// The trigger of the menu the last outside press dismissed, and where that press landed: a
    /// click on that trigger made by the same press is the closing half of a toggle (menus.rs).
    pub(crate) menu_dismissed_by_press: Option<(String, gpui::Point<gpui::Pixels>)>,
    /// CDXC:Sidebar 2026-09-17 WHY:
    /// A frame profile found snapshot and session deep copies dominating the UI thread during redraws.
    /// Share immutable snapshots with row callbacks; incoming patches and clock updates use copy-on-write mutation.
    pub(crate) snapshot: Option<Arc<NativeSidebarSnapshot>>,
    /// The docked sidebar's cached view, created on its first draw (native_sidebar/host.rs).
    pub(crate) host: Option<gpui::Entity<super::host::NativeSidebarHost>>,
    pub(crate) scroll: ScrollHandle,
    pub(crate) scroll_offsets: std::collections::HashMap<String, gpui::Point<gpui::Pixels>>,
    pub(crate) pending_scroll_offset: Option<gpui::Point<gpui::Pixels>>,
    pub(crate) pending_reveal: Option<super::model::NativeSidebarRevealRequest>,
    pub(crate) handled_rename: Option<u64>,
    /// A sessions group a session's Move to New Group / New Sessions Group just made: its inline
    /// rename opens once the group is in the snapshot, and its header is scrolled into view once
    /// it has been drawn (render.rs, `begin_pending_group_rename`).
    pub(crate) pending_group_rename: Option<(String, web_time::Instant)>,
    pub(crate) pending_group_reveal: Option<String>,
    pub(crate) handled_reveal: Option<u64>,
    pub(crate) scroll_animation: Option<super::scroll::SidebarScrollAnimation>,
    pub(crate) reveal_flash: Option<(String, web_time::Instant)>,
    pub(crate) dragging: Option<(&'static str, String)>,
    pub(crate) drop_command: Option<serde_json::Value>,
    /// The last drop target resolved and what it resolved to (the command with its landing, or
    /// nothing), so a drag that keeps moving over one row plans that drop once (drag.rs).
    pub(crate) drop_memo: Option<(serde_json::Value, Option<serde_json::Value>)>,
    /// The list's scroll offset the last frame of a drag drew (scroll.rs).
    pub(crate) drag_scroll_offset: Option<gpui::Point<gpui::Pixels>>,
    pub(crate) name_editor: Option<super::rename::SidebarNameEditor>,
    /// The tab each extension panel shows and the text blocks expanded (extension_panel/).
    pub(crate) extension_panel_ui: ghostex_gx_core::extension_panel::ExtensionPanelUiState,
    /// Recently submitted review buttons, including pending clicks. Store no message text.
    pub(crate) panel_reviews: std::collections::VecDeque<(u64, &'static str)>,
    /// Diagnostic timings for extension panel redraws (extension_panel/timing.rs).
    pub(crate) extension_panel_timing: super::extension_panel::timing::ExtensionPanelRedrawTiming,
    /// The checklist an Add item field is open on, by `<extension>|<surface>|<block>`.
    pub(crate) extension_add_item: Option<String>,
    /// The panel below the Projects list (extension_panel/dock.rs): its line's drag, whether the
    /// pointer is on the line, its own scroll, and the split's bounds as last drawn.
    pub(crate) extension_dock_drag: Option<super::extension_panel::ExtensionDockDrag>,
    pub(crate) extension_dock_rail_hovered: bool,
    pub(crate) extension_dock_scroll: ScrollHandle,
    pub(crate) extension_dock_area: super::menus::MenuOwner,
    /// The side panel view's width as last drawn, which decides a map's layout there.
    pub(crate) extension_side_panel_width: f32,
    pub(crate) extension_side_panel_bounds: gpui::Bounds<gpui::Pixels>,
    /// The hover texts of panels' project and session items (gx_store/panel_refs.rs).
    pub(crate) extension_ref_hover:
        std::cell::RefCell<Option<crate::app::gx_store::panel_refs::PanelRefHoverCache>>,
    pub(crate) pointer_inside: bool,
    /// Whether last frame's rows carried their hover tooltips; see `render_native_sidebar`.
    pub(crate) row_tooltips_attached: bool,
    pub(crate) hovered_collection: Option<String>,
    pub(crate) hovered_section: Option<String>,
    pub(crate) hovered_group: Option<String>,
    /// This frame's project header probes; `hovered_group` follows them.
    pub(crate) header_hover: super::project_hover::ProjectHeaderHoverProbes,
    pub(crate) hovered_session: Option<String>,
    /// Where the keyboard goes back to when it leaves the sidebar (keyboard.rs).
    pub(crate) keyboard: super::keyboard::SidebarKeyboardState,
    /// The row whose floating links card is open (window/session_links_card.rs on the desktop,
    /// web_host/session_links.rs in the web build).
    pub(crate) links_card_session: Option<String>,
    /// The pointer is on the floating links card.
    pub(crate) links_card_hovered: bool,
    /// Where the web build drew the card last, for telling whether the pointer is on it.
    #[cfg_attr(not(ghostex_web), allow(dead_code))]
    pub(crate) links_card_bounds: std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>,
    /// The card's window on the desktop.
    pub(crate) links_card_window: Option<gpui::AnyWindowHandle>,
    /// The list the card shows (the web build draws it in its own page).
    #[cfg_attr(not(ghostex_web), allow(dead_code))]
    pub(crate) links_card_list: Option<gpui::Entity<super::links_list::SessionLinksList>>,
    /// The Main Hub row the pointer rests on (its home header's group id, or `chief-row` for the
    /// row under the Spaces bar), and the top of that row in the window when its card opened
    /// (chief.rs, window/main_hub_card.rs on the desktop, web_host/main_hub_card.rs on the web).
    pub(crate) main_hub_card_pending: Option<String>,
    pub(crate) main_hub_card_open: Option<(String, f32)>,
    /// Whether the row whose card is open was laid out this frame under the pointer, where the
    /// card opened (chief.rs `main_hub_card_row_probe`); the desktop's card closes when not.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) main_hub_card_row: std::rc::Rc<std::cell::Cell<bool>>,
    /// The merged-PR popup a row's merge badge opened (work_chips.rs; window/merged_pr_popup.rs
    /// on the desktop, web_host/merged_pr_popup.rs on the web), and the last one a press outside
    /// closed, with when.
    pub(crate) merged_popup: Option<super::work_chips::MergedPopupOpen>,
    pub(crate) merged_popup_closed: Option<(String, web_time::Instant)>,
    /// The popup's window on the desktop.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) merged_popup_window: Option<gpui::AnyWindowHandle>,
    /// The project whose missing-folder popover is open under its header (folder_mark.rs), and
    /// the last one a click outside closed, with when.
    pub(crate) folder_popover: Option<super::folder_mark::FolderPopover>,
    pub(crate) folder_popover_closed: Option<(String, web_time::Instant)>,
    /// The session whose links list is open in the header dropdown (native_sidebar/links_list.rs).
    pub(crate) links_list_session: Option<ghostex_gx_core::SessionKey>,
    /// The pointer is on the peeking usage strip itself, so leaving the pin for a card keeps it up.
    pub(crate) usage_peek_hovered: bool,
    /// The pointer is on the peeking strip's frosted window (under window glass it draws there).
    pub(crate) usage_frosted_hovered: bool,
    /// The rail's usage button is hovered, or was until a moment ago (app/sidebar_rail/render.rs):
    /// the unpinned strip peeks meanwhile.
    pub(crate) usage_rail_hovered: bool,
    /// Counts the rail button's hovers, so a grace timer started when one ended does nothing once
    /// the pointer is back.
    pub(crate) usage_rail_hover_generation: u64,
    /// Every painted session card's bounds. A tooltip captures its span the moment hover starts, so the card it belongs to must already be known then.
    pub(crate) session_card_bounds: std::collections::HashMap<String, gpui::Bounds<gpui::Pixels>>,
    /// Armed Delayed Send / Close After Done labels by sidebar session id, for every session rather than only the rows the snapshot shows (session_chat_armed_actions.rs).
    pub(crate) armed_actions: std::collections::HashMap<String, serde_json::Value>,
    /// The keyboard focus order's stops (focus_order.rs).
    pub(crate) focus_stops: super::focus_order::SidebarFocusStops,
}

impl NativeSidebarState {
    pub(crate) fn is_dragging(&self, kind: &str, id: &str) -> bool {
        self.dragging
            .as_ref()
            .is_some_and(|(drag_kind, drag_id)| *drag_kind == kind && drag_id == id)
    }
}

impl GhostexGpuiApp {
    /// Installs the list the renderer draws: the scroll scope it belongs to, the reveal it carries,
    /// the disclosure animations, the open menu, the project view scope options, and the browser
    /// focus the row highlight reads.
    pub(crate) fn install_native_sidebar_snapshot(
        &mut self,
        snapshot: Arc<NativeSidebarSnapshot>,
        cx: &mut gpui::Context<Self>,
    ) {
        // CDXC:Sidebar 2026-10-30 WHY:
        // User: "when unified sidebar is enabled then i often see the sidebar scroll by itself when i activate another session". The Unified list shares this scroll box, but it is one list for every Space and machine, so it has no per-Space position to restore: opening a session in another Space switched the Project sidebar's hidden Space, which put that Space's saved offset on the Unified list. While the Unified sidebar is drawn the scope swap is skipped and the list stays where the user left it.
        //
        // CDXC:Spaces 2026-11-05 WHY:
        // While Spaces scopes the Unified list (gx-core `unified_space_scope`), that list is one per Space again, and its Space is the one in this scope, so a switch saves and restores its offset as the Project sidebar's does, under keys of its own so the two sidebars' offsets never mix. Without Spaces the swap stays skipped, as above.
        let unified_scoped = self
            .native_sidebar
            .unified
            .as_ref()
            .map(|unified| unified.space.is_some());
        let own_list = "unified";
        // Ghostex Flow's list is one for every computer too, and one per Space.
        #[cfg(not(ghostex_web))]
        let (unified_scoped, own_list) = match &self.native_sidebar.flow.view {
            Some(view) => (Some(view.spaces.is_some()), "flow"),
            None => (unified_scoped, own_list),
        };
        let offset_key = |snapshot: &NativeSidebarSnapshot| {
            // In Flow the rail's lists take the lanes' place, each with an offset of its own.
            let instead = own_list == "flow" && snapshot.lists_a_rail_list();
            match unified_scoped.filter(|_| !instead) {
                Some(true) => format!("{own_list}|{}", snapshot.scroll_scope),
                Some(false) => own_list.to_string(),
                None => snapshot.scroll_scope.clone(),
            }
        };
        let offset_now = offset_key(&snapshot);
        let offset_before = self.native_sidebar.snapshot.as_deref().map(offset_key);
        if let Some(before) = offset_before.filter(|before| *before != offset_now) {
            self.native_sidebar
                .scroll_offsets
                .insert(before, self.native_sidebar.scroll.offset());
            self.native_sidebar.pending_scroll_offset = Some(
                self.native_sidebar
                    .scroll_offsets
                    .get(&offset_now)
                    .copied()
                    .unwrap_or_default(),
            );
            self.native_sidebar.scroll_animation = None;
            self.native_sidebar.group_bounds.clear();
            self.native_sidebar.session_card_bounds.clear();
        }
        if let Some(request) = &snapshot.reveal_request
            && self.native_sidebar.handled_reveal != Some(request.request_id)
        {
            self.native_sidebar.pending_reveal = Some(request.clone());
            self.native_sidebar.handled_reveal = Some(request.request_id);
        }
        self.native_sidebar
            .disclosures
            .sync(&snapshot, self.gpui_reduce_motion_enabled);
        if let Some(menu) = self.native_sidebar.menu.as_mut() {
            menu.refresh(&snapshot);
        }
        // The old runtime draws no session row focused while a browser tab of the active group owns focus; rows read that per frame, so it is derived here, once per snapshot (gx_store/local_focus.rs).
        let browser_focus = snapshot.groups.iter().any(|group| {
            group.is_active
                && group
                    .sessions
                    .iter()
                    .any(|session| session.is_focused && session.is_browser())
        });
        self.gx_store_note_sidebar_snapshot_browser_focus(browser_focus);
        let work_view_was_available = self.work_view_available();
        self.native_sidebar.snapshot = Some(snapshot);
        self.finish_project_view_restore(cx);
        self.leave_work_view_if_unavailable(work_view_was_available, cx);
        self.work_view_sync_current_session(cx);
        // The setting can change while the popover is open (including via the CLI).
        if self
            .native_sidebar
            .links_card_session
            .as_deref()
            .and_then(ghostex_gx_core::SessionKey::parse_sidebar_session_id)
            .is_some_and(|key| self.session_links_hidden(&key))
        {
            self.close_session_links_card(cx);
        }
        #[cfg(not(ghostex_web))]
        if self
            .native_sidebar
            .links_list_session
            .as_ref()
            .is_some_and(|key| self.session_links_hidden(key))
        {
            self.clear_gpui_titlebar_popup_from_window(
                crate::app::window::GpuiTitlebarPopupKind::SessionLinks,
                cx,
            );
            self.native_sidebar.links_list_session = None;
        }
        cx.notify();
    }
}
