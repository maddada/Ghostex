//! Achievements: the badges earned by using Ghostex well, on a page in the work area opened from
//! the rail's ⋯ menu, and the small card at the sidebar's bottom when one is new
//! (native_sidebar/achievement_notice.rs). gxserver counts them (server/src/achievements/).
//!
//! CDXC:Achievements 2026-12-27 DECISION:
//! User: "we need to have achievements in ghostex in the rail unpinned". So Achievements is a row of
//! the rail's ⋯ menu under General that anyone can pin, and is pinned for nobody. The page keeps
//! the sidebar like Usage and Storage; Escape or the button leave it again.
//!
//! CDXC:Achievements 2026-12-27 DECISION:
//! User: "let's say they complete 20 they get the call with me the extra are just for bragging
//! rights and they can post on twitter also when all main ones done (extras get shown when he
//! finishes all main ones)" and, on the reward, "free short consultation to boost his agentic
//! engineering skills ... limited time offer, wont say when ends". So the page shows the twenty
//! until they are all earned, then the picture to post on X, the free call while the offer is on,
//! and the extras.

mod board;
mod full_set;
mod page;

pub(crate) use board::{Notice, keep_notices_coming, note_achievement, note_found_chat};
pub(crate) use page::AchievementsPage;

use gpui::{AppContext as _, Context, Entity, Window};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// The Achievements page in the work area while its takeover is on, made on the first draw.
    pub(crate) fn achievements_takeover_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<AchievementsPage> {
        if let Some(view) = self.achievements_takeover.clone() {
            return view;
        }
        let weak = cx.entity().downgrade();
        let view = cx.new(|cx| AchievementsPage::new(weak, cx));
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        self.achievements_takeover = Some(view.clone());
        view
    }

    /// Shows the page, with the card of badge `id` on it.
    pub(crate) fn show_achievements_page(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        board::open_with(id);
        #[cfg(not(ghostex_web))]
        self.show_takeover_page(crate::app::claude_web::TakeoverPage::Achievements, cx);
        #[cfg(ghostex_web)]
        self.web_show_achievements(cx);
        if let Some(page) = self.achievements_takeover.clone() {
            page.update(cx, |page, cx| page.show_asked_badge(cx));
        }
    }

    /// Escape on the page: leaves it the way its rail button does.
    #[cfg(not(ghostex_web))]
    pub(crate) fn leave_achievements_page(&mut self, cx: &mut Context<Self>) {
        if self.takeover_page_on() == Some(crate::app::claude_web::TakeoverPage::Achievements) {
            self.turn_claude_off(cx);
        }
    }

    /// Whether two chats are on screen at once, for the badge Side by Side.
    #[cfg(not(ghostex_web))]
    pub(crate) fn two_chats_side_by_side(&self) -> bool {
        if self.islands_on() {
            return self.island_chats_on_screen().nth(1).is_some();
        }
        self.agents_workspace
            .rendered_leaf_order()
            .into_iter()
            .filter_map(|pane| self.agents_workspace.active_session_in_pane(pane))
            .filter(|shell| {
                self.workspace_terminal_key_for_shell_session(*shell)
                    .is_some()
            })
            .nth(1)
            .is_some()
    }
}
