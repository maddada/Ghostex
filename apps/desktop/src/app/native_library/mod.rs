//! The Library: everything the agents made, of every project and every connected computer, as
//! thumbnails or as a list with details. Each computer answers for its own Agents folder
//! (server/src/library/). With Media Gen on it shows what Media Gen made, with Media Gen's box
//! under it. The GPUI web build compiles these files too.
//!
//! CDXC:Library 2026-12-30 DECISION:
//! User, on the page "One Agents folder and a Library in the app": "let's somehow please merge this with media gen, so we can show the media gen stuff with 1 click but hidden by default / also we need details view and thumbnails view and grouping and sorting pls / also u need audio as type of file / Default to grouping by day sorted most recent to least recent thumbnails view please / but we remember what the user picked / also we need to see list of projects to filter in but shows me field to type in to filter, and we need to show the projects by most recent". So Media Gen is no page of its own any more: its button opens the Library with Media Gen on (`TakeoverPage::MediaGen`), and the Library's own button opens it without.
//! SEE-ALSO: packages/gx-core/src/sidebar_rail.rs (both buttons), apps/desktop/src/app/native_media_gen/ (the box and the details).

mod actions;
mod cards;
mod groups;
#[cfg(not(ghostex_web))]
mod here;
#[cfg(ghostex_web)]
#[path = "here_web.rs"]
mod here;
mod model;
mod pictures;
mod render;

pub(crate) use model::LibraryPage;

use gpui::{AppContext as _, Context, Entity, Window};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// The Library in the work area while its takeover is on, made on the first draw. `media` is
    /// whether it opens with Media Gen on.
    pub(crate) fn library_takeover_view(
        &mut self,
        media: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<LibraryPage> {
        if let Some(view) = self.library_takeover.clone() {
            if view.read(cx).opened_for != media {
                // The other of the two buttons was pressed while it was open.
                cx.defer_in(window, {
                    let view = view.downgrade();
                    move |_, window, cx| {
                        let _ = view.update(cx, |page, cx| page.open_for(media, window, cx));
                    }
                });
            }
            return view;
        }
        let app = cx.entity().downgrade();
        let view = cx.new(|cx| LibraryPage::new(app, media, window, cx));
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        // Its first look asks this app for the computers.
        let first_look = view.downgrade();
        cx.defer(move |cx| {
            let _ = first_look.update(cx, |page, cx| page.look(cx));
        });
        self.library_takeover = Some(view.clone());
        view
    }

    /// Escape on the page: leaves it the way its rail button does.
    #[cfg(not(ghostex_web))]
    pub(crate) fn leave_library(&mut self, cx: &mut Context<Self>) {
        use crate::app::claude_web::TakeoverPage;
        if matches!(
            self.takeover_page_on(),
            Some(TakeoverPage::Library | TakeoverPage::MediaGen)
        ) {
            self.turn_claude_off(cx);
        }
    }

    /// The page's own Media Gen button: the rail shows which of the two is on.
    #[cfg(not(ghostex_web))]
    pub(crate) fn library_media_switched(&mut self, media: bool, cx: &mut Context<Self>) {
        use crate::app::claude_web::TakeoverPage;
        let page = if media {
            TakeoverPage::MediaGen
        } else {
            TakeoverPage::Library
        };
        if self.takeover_page_on() != Some(page) {
            self.show_takeover_page(page, cx);
        }
    }
}
