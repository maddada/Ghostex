//! What the computers send waits while the user drags something.

use std::time::Duration;

use gpui::{AsyncApp, Context, Pixels, Point, WeakEntity};
use web_time::Instant;

use crate::GhostexGpuiApp;

/// A pointer that stood still this long rests.
const REST: Duration = Duration::from_millis(100);
/// Nothing waits longer than this, however long the pointer keeps moving: what the server asks the
/// app comes the same way, and the shortest it waits for an answer is 2.5 seconds
/// (server/src/freefall/remote.rs).
const LONGEST: Duration = Duration::from_secs(2);

/// Returns once no drag is under way, or the one that is stands still.
///
/// CDXC:Sidebar 2026-12-28 WHY:
/// User, dragging a session past a list full of working ones: "it hitches :\ please fix this". Every state change of any session brings the lists, the menus and the tabs up to date, on the thread that draws and for longer than a picture may take, and with many agents at work there are several a second. While the pointer moves they wait for each other and are taken in together, so nothing is lost and no row moves away under the pointer; a drag that is held still shows them.
pub(super) async fn drag_rests(app: &WeakEntity<GhostexGpuiApp>, cx: &mut AsyncApp) {
    let began = Instant::now();
    let mut last = None;
    while began.elapsed() < LONGEST {
        let Ok(Some(place)) = app.update(cx, |app, cx| app.dragged_to(cx)) else {
            return;
        };
        if last.as_ref() == Some(&place) {
            return;
        }
        last = Some(place);
        cx.background_executor().timer(REST).await;
    }
}

impl GhostexGpuiApp {
    /// Where the pointer is during a drag, as each window has it (the revealed sidebar is one of its
    /// own), and how far the sidebar's list is scrolled: held at the list's edge, the pointer rests
    /// and the list moves.
    fn dragged_to(&self, cx: &mut Context<Self>) -> Option<(Vec<Point<Pixels>>, Point<Pixels>)> {
        if !cx.has_active_drag() {
            return None;
        }
        let mut pointers = Vec::new();
        for window in cx.windows() {
            pointers.extend(window.update(cx, |_, window, _| window.mouse_position()));
        }
        Some((pointers, self.native_sidebar.scroll.offset()))
    }

    /// Takes in what waited, before a drop is written: it still says the order from before the drop
    /// and would put the row back until the server answers.
    pub(crate) fn gx_store_take_in_waiting(&mut self, cx: &mut Context<Self>) {
        // A client whose thread ended is noticed by its own loop (`start_gx_store_client`).
        self.gx_store_pump(cx);
        self.gx_store_pump_all_remote(cx);
        self.gx_store_flush_remote_updates(cx);
    }
}
