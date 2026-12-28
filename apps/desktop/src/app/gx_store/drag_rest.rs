//! What the computers send waits while the user drags something.

use std::time::Duration;

use gpui::{AsyncApp, Context, Pixels, Point, WeakEntity};
use web_time::Instant;

use crate::GhostexGpuiApp;

/// A pointer that stood still this long rests.
const REST: Duration = Duration::from_millis(100);
/// Nothing waits longer than this, however long the pointer keeps moving: a command of the `ghostex`
/// CLI comes the same way and waits 8 seconds for its answer (server `APP_TIMEOUT_MS`).
const LONGEST: Duration = Duration::from_secs(4);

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
        if last.replace(place) == Some(place) {
            return;
        }
        cx.background_executor().timer(REST).await;
    }
}

impl GhostexGpuiApp {
    /// Where the pointer is during a drag, and how far the sidebar's list is scrolled: held at the
    /// list's edge, the pointer rests and the list moves.
    fn dragged_to(&self, cx: &mut Context<Self>) -> Option<(Point<Pixels>, Point<Pixels>)> {
        if !cx.has_active_drag() {
            return None;
        }
        let pointer = self
            .main_window_handle?
            .update(cx, |_, window, _| window.mouse_position())
            .ok()?;
        Some((pointer, self.native_sidebar.scroll.offset()))
    }
}
