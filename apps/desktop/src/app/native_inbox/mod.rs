//! The Inbox: what every project on every computer waits on the user for, and what finished,
//! grouped by project (gx-core `inbox_list.rs` decides what it shows and counts). The sidebar's
//! Inbox row (native_sidebar/inbox_row.rs) opens it in the work area as a takeover
//! (claude_web/place.rs `TakeoverPage::Inbox`) that keeps the sidebar; Escape or the row leave it
//! again, and so does opening one of its chats. The web build draws the same page in its work area
//! (apps/gpui-web/src/app/web_host/inbox.rs).
//!
//! CDXC:Inbox 2026-12-23 DECISION:
//! User, of the sidebar's Inbox: "button there to open inbox view which brings everything from all
//! the projects"; then "do part 2 of catch up also. im waiting for the inbox in the sidebar". How
//! the page looks was left open on the options page, so it is the recommended one there: grouped by
//! project, with the pings open and the finished work folded. Catch up on the page goes through it
//! all beside the list (run/).
//! SEE-ALSO: apps/desktop/src/app/gx_store/inbox/ (the lists and the answers),
//! apps/mobile/app/src/inbox/ (the phone's page).

mod folds;
#[cfg(not(ghostex_web))]
mod in_window;
mod menus;
mod motion;
mod page;
mod page_actions;
mod page_rows;
mod parts;
mod render;
mod rows;
mod run;
mod sender;

pub(crate) use folds::{InboxFolds, fold_all_picture};
pub(crate) use menus::on_this_client;
pub(crate) use page::InFlow;
pub(crate) use page::InboxPage;
pub(crate) use page_actions::PageAnswerChange;
#[cfg(not(ghostex_web))]
pub(crate) use page_actions::import_page_answers;
pub(in crate::app) use parts::section_chevron;
pub(crate) use rows::{is_notice, row_icon};
#[cfg(not(ghostex_web))]
pub(crate) use run::PendingInboxRunUiRestore;

#[cfg(not(ghostex_web))]
use ghostex_gx_core::SessionKey;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement as _, ParentElement as _,
    Styled as _, Window, div,
};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// The page with its menus, which are drawn here so they show wherever in it they hang.
    pub(crate) fn render_inbox_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = self.inbox_takeover_view(window, cx);
        div()
            .relative()
            .size_full()
            .child(gpui::AnyView::from(view))
            .children(self.render_native_region_menu(window, cx))
            .into_any_element()
    }

    /// The Inbox page while its takeover is on, made the first time it draws.
    fn inbox_takeover_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InboxPage> {
        #[cfg(not(ghostex_web))]
        if let Some(view) = self.islands_inbox() {
            return view.clone();
        }
        if let Some(view) = self.inbox_takeover.clone() {
            return view;
        }
        self.come_back_to_inbox_run();
        let weak = cx.entity().downgrade();
        let folds = self.gx_store.inbox.folds.clone();
        let view = cx.new(|cx| InboxPage::new(weak, folds, cx));
        #[cfg(not(ghostex_web))]
        if let Some(restore) = self.pending_inbox_run_ui_restore.take() {
            view.update(cx, |page, _| page.stage_run_ui_restore(restore));
        }
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        self.inbox_takeover = Some(view.clone());
        view
    }

    /// Whether the Inbox is the page on screen.
    #[cfg(not(ghostex_web))]
    pub(crate) fn inbox_showing(&self) -> bool {
        // Ghostex Flow has one of its own (islands/inbox.rs).
        if self.islands_on() {
            return self.islands_inbox().is_some();
        }
        self.takeover_page_on() == Some(crate::app::claude_web::TakeoverPage::Inbox)
    }

    #[cfg(not(ghostex_web))]
    pub(crate) fn toggle_inbox_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.islands_leave_inbox(cx) {
            return;
        }
        if self.islands_on() {
            self.show_inbox_page(cx);
            return;
        }
        self.toggle_takeover_page(crate::app::claude_web::TakeoverPage::Inbox, window, cx);
        self.gx_store_join_inbox(cx);
    }

    #[cfg(not(ghostex_web))]
    pub(crate) fn show_inbox_page(&mut self, cx: &mut Context<Self>) {
        if self.islands_on() {
            self.islands_show_inbox(cx);
        } else {
            self.show_takeover_page(crate::app::claude_web::TakeoverPage::Inbox, cx);
        }
        self.gx_store_join_inbox(cx);
    }

    /// Escape leaves the Inbox the way its row does.
    #[cfg(not(ghostex_web))]
    pub(crate) fn leave_inbox_page(&mut self, cx: &mut Context<Self>) {
        if !self.islands_leave_inbox(cx) && self.inbox_showing() {
            self.turn_claude_off(cx);
        }
    }

    /// Opens a row's chat, with the details of `ask` when the row is one that waits.
    #[cfg(not(ghostex_web))]
    pub(in crate::app) fn open_inbox_chat(
        &mut self,
        session: &SessionKey,
        ask: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.gx_store_show_session_on_its_machine(session, Default::default(), cx);
        if ask.is_some() {
            self.request_open_ask_details(&session.to_sidebar_session_id(), ask, cx);
        }
    }

    /// Opens a row's page where a link to a page opens.
    #[cfg(not(ghostex_web))]
    pub(in crate::app) fn open_inbox_page(
        &mut self,
        session: &SessionKey,
        url: &str,
        cx: &mut Context<Self>,
    ) {
        crate::app::native_sidebar::getting_started::note_page_opened_from_inbox(cx);
        let remote = session.machine.remote_id().map(|machine_id| {
            crate::app::helpers::GpuiRemoteProjectReference {
                remote_machine_id: machine_id.to_string(),
                project_id: session.project_id.clone(),
            }
        });
        self.open_visual_page_link(url.to_string(), remote, cx);
    }
}
