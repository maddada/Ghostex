//! The one minute tick that sorts the workers of every unfolded coordinator again, in the Project
//! sidebar and the Unified one (CDXC:Coordinators 2026-12-31 in gx-core
//! sidebar_view/worker_order.rs). It runs only while one is unfolded.

use std::time::Duration;

use ghostex_gx_core::{ChangeSummary, WorkerOrder};

use crate::GhostexGpuiApp;

const RESORT_EVERY: Duration = Duration::from_secs(60);
/// A pointer that lies still over the sidebar this long holds no sort: the user may be typing in a
/// chat for an hour with it there.
const POINTER_RESTS: Duration = Duration::from_secs(5);
/// How soon a sort that waits for the pointer looks again.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

impl GhostexGpuiApp {
    /// Starts the tick when a coordinator is unfolded and it does not run yet.
    pub(super) fn gx_store_book_worker_resort(&mut self, cx: &mut gpui::Context<Self>) {
        if self.gx_store.worker_resort_runs || !self.shows_sorted_workers() {
            return;
        }
        self.gx_store.worker_resort_runs = true;
        cx.spawn(async move |this, cx| {
            let mut wait = RESORT_EVERY;
            loop {
                cx.background_executor().timer(wait).await;
                let next = this.update(cx, |this, cx| {
                    if !this.shows_sorted_workers() {
                        this.gx_store.worker_resort_runs = false;
                        return None;
                    }
                    // No row moves away under a pointer in use or under an open menu.
                    let pointer = &this.native_sidebar;
                    if (pointer.pointer_inside
                        && (pointer.pointer_moved_at)
                            .is_some_and(|moved| moved.elapsed() < POINTER_RESTS))
                        || this.native_sidebar.menu.is_some()
                        || cx.has_active_drag()
                    {
                        return Some(LOOK_AGAIN);
                    }
                    this.gx_store_sort_workers_again(cx);
                    Some(RESORT_EVERY)
                });
                match next {
                    Ok(Some(next)) => wait = next,
                    _ => return,
                }
            }
        })
        .detach();
    }

    fn shows_sorted_workers(&self) -> bool {
        let list = &self.gx_store.sidebar_list.last_inputs;
        match list.settings.unified_sidebar {
            true => !self.gx_store.unified_sidebar.worker_order.is_empty(),
            false => !list.ui.worker_order.is_empty(),
        }
    }

    /// The builds sort what has no kept order.
    fn gx_store_sort_workers_again(&mut self, cx: &mut gpui::Context<Self>) {
        let list = &mut self.gx_store.sidebar_list.last_inputs;
        list.ui.worker_order = WorkerOrder::default();
        if list.settings.unified_sidebar {
            self.gx_store.unified_sidebar.worker_order = WorkerOrder::default();
            self.gx_store_unified_sidebar_changed(&ChangeSummary::default(), cx);
        } else {
            self.gx_store_sidebar_state_changed(cx);
        }
    }
}
