//! Storage: a map of what fills each of your computers' disks, and Ghostex's own leftovers, from
//! the Storage extension's disk scanner (`ghostex-storage`, which gxserver downloads on Install).
//! The rail's Storage button opens it in the work area as a takeover (claude_web/place.rs
//! `TakeoverPage::Storage`), keeping the sidebar like Usage; Escape or the button leave it again.
//! The web build draws the same page in its work area (apps/gpui-web/src/app/web_host/storage.rs).
//!
//! CDXC:Storage 2026-12-16 DECISION:
//! User (Storage design page, approved): the page is disktree's map, "each box is a folder, sized by the space it takes. The colour shows what kind of data it is, and stripes mean the space can be won back", with a computer switcher at the top that changes which computer's disk is shown (since 2026-12-27 the app's one computer dropdown, not a row of buttons: CDXC:RemoteMachines 2026-12-27 in window/settings_modal/fields/computer_dropdown.rs), Size/Files/Age, Rescan, the panel with the disk's free space, Ghostex space first ("worktrees, build output inside them, old app copies, and agent temp folders") and Worth a look, and a review before anything goes (how things are selected: CDXC:Storage 2026-12-27 in selection.rs). Each computer scans its own disk and the desktop draws what it sends back; a computer without the scanner shows Install.
//! SEE-ALSO: packages/gx-protocol/src/storage_component.rs (the calls), server/src/storage_extension
//! (gxserver's side), packages/settings-catalog/src/pages/storage.rs (Settings › Storage),
//! .dependencies/disktree (the layout and palette this ports, MIT).

mod colors;
pub(crate) mod format;
mod legend;
mod map;
mod menu;
mod model;
mod panel;
mod presence;
mod render;
mod review;
mod rpc;
mod selection;
mod treemap;

pub(crate) use model::StoragePage;
pub(crate) use presence::{
    note_storage_installed, storage_installed_here, storage_to_install_here,
};

use gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement as _, ParentElement as _,
    Styled as _, Window, div,
};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// The page with its right click menu, drawn here so it shows wherever on the page it opens.
    pub(crate) fn render_storage_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = self.storage_takeover_view(window, cx);
        div()
            .relative()
            .size_full()
            .child(gpui::AnyView::from(view))
            .children(self.render_native_region_menu(window, cx))
            .into_any_element()
    }

    /// The Storage page in the sessions column while its takeover is on, made the first time it
    /// draws and reading the computer on screen.
    fn storage_takeover_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StoragePage> {
        if let Some(view) = self.storage_takeover.clone() {
            return view;
        }
        let weak = cx.entity().downgrade();
        let view = cx.new(|cx| StoragePage::new(weak, cx));
        // Asked after this draw: listing the computers reads the app, which is drawing now.
        let first_load = view.downgrade();
        cx.defer(move |cx| {
            let _ = first_load.update(cx, |page, cx| page.load(false, cx));
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        self.storage_takeover = Some(view.clone());
        view
    }

    /// Escape on the page's top folder: leaves Storage the way its rail button does.
    #[cfg(not(ghostex_web))]
    pub(crate) fn leave_storage_page(&mut self, cx: &mut Context<Self>) {
        if self.takeover_page_on() == Some(crate::app::claude_web::TakeoverPage::Storage) {
            self.turn_claude_off(cx);
        }
    }
}
