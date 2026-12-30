//! The card that suggests Spaces, over the list: gx-core says when (sidebar_view/space_start.rs
//! has the user's words). It takes its turn with the sidebar's other cards (CDXC:Sidebar
//! 2026-12-27 in usage.rs).

use super::super::appearance::SidebarAppearance;
use super::super::github_star::card_button;
use super::answers;
use crate::GhostexGpuiApp;
use ghostex_gx_core::SidebarMode;
use ghostex_i18n::{tr, tr_args};
use gpui::{AnyElement, StatefulInteractiveElement as _};

impl GhostexGpuiApp {
    /// Whether the card shows or a Space is being made, so the cards after it wait and Getting
    /// started folds.
    pub(in super::super) fn space_start_shown(&self, cx: &mut gpui::Context<Self>) -> bool {
        self.native_sidebar.space_start.maker.is_some() || self.space_suggestion_shown(cx)
    }

    fn space_suggestion_shown(&self, cx: &mut gpui::Context<Self>) -> bool {
        let start = &self.native_sidebar.space_start;
        start.no_space
            && start.maker.is_none()
            && self.gx_store_sidebar_mode() == SidebarMode::Projects
            && self
                .native_sidebar
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| {
                    snapshot.selected_machine_id == ghostex_gx_core::LOCAL_MACHINE_ID
                        && !snapshot.gbots_mode
                })
            && answers::card_due(start.projects)
            && !super::super::agents_in_terminal_card::pending()
            && !super::super::unsend_card::asking()
            && !self.phone_notice_due(cx)
    }

    pub(in super::super) fn render_space_suggestion(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if !self.space_suggestion_shown(cx) {
            return None;
        }
        let projects = self.native_sidebar.space_start.projects;
        // Turning the switch on brings the card to someone with few projects or none too.
        let title = if projects > 1 {
            tr_args(
                "{count} projects in one list",
                &[("count", &projects.to_string())],
            )
        } else {
            tr("Your first Space").into()
        };
        Some(self.native_sidebar_card(
            "native-sidebar-space-suggestion",
            "titlebar/stack.svg",
            title,
            tr("Organize related projects into Spaces, like separate profiles, and swipe between them here in the sidebar."),
            [
                card_button(
                    "native-sidebar-space-suggestion-make",
                    tr("Make a Space"),
                    None,
                    true,
                    appearance,
                )
                .on_click(cx.listener(|app, _, window, cx| {
                    cx.stop_propagation();
                    app.open_space_maker(window, cx);
                })),
                card_button(
                    "native-sidebar-space-suggestion-later",
                    tr("Not now"),
                    None,
                    false,
                    appearance,
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    cx.stop_propagation();
                    answers::not_now(app.native_sidebar.space_start.projects);
                    cx.refresh_windows();
                })),
            ],
            appearance,
        ))
    }
}
