//! Taking the card away: the question first (window/remove_getting_started_modal.rs).

use super::state::CardState;
use crate::GhostexGpuiApp;
use crate::app::model::GpuiAppModalKind;
use crate::app::window::remove_getting_started_modal::{
    GpuiRemoveGettingStartedModalWindow, REMOVE_GETTING_STARTED_MODAL_INITIAL_HEIGHT,
    REMOVE_GETTING_STARTED_MODAL_WIDTH, RemoveGettingStartedHost,
};
use gpui::AppContext as _;

impl GhostexGpuiApp {
    pub(super) fn ask_to_remove_getting_started(&mut self, cx: &mut gpui::Context<Self>) {
        self.act_on_getting_started("remove_asked", None, |_| {}, cx);
        let palette = self.gpui_native_dialog_palette();
        let host: RemoveGettingStartedHost = self.native_app_modal_host(cx, |app, remove, cx| {
            app.release_native_app_modal_window(GpuiAppModalKind::RemoveGettingStarted, cx);
            if remove {
                let take_away = |state: &mut CardState| {
                    if let Some(board) = state.board.as_mut() {
                        board.removed = true;
                    }
                };
                app.act_on_getting_started("removed", None, take_away, cx);
            }
            cx.notify();
        });
        self.open_native_app_modal(
            GpuiAppModalKind::RemoveGettingStarted,
            REMOVE_GETTING_STARTED_MODAL_WIDTH,
            REMOVE_GETTING_STARTED_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| GpuiRemoveGettingStartedModalWindow::new(palette, host, window, cx))
            },
            cx,
        );
    }
}
