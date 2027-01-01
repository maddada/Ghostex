//! "Remove Getting started?" preview: `GHOSTEX_NATIVE_MODAL_DEMO=remove-getting-started`.
use super::remove_getting_started_modal::*;
use gpui::{App, AppContext as _};
use std::rc::Rc;

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let palette = demo.palette;
    let host: RemoveGettingStartedHost = Rc::new(|remove, cx: &mut App| {
        eprintln!("remove-getting-started: remove {remove}");
        cx.quit();
    });
    let _ = super::open_modal_window(
        REMOVE_GETTING_STARTED_MODAL_WIDTH,
        REMOVE_GETTING_STARTED_MODAL_INITIAL_HEIGHT,
        move |window, cx| {
            cx.new(|cx| GpuiRemoveGettingStartedModalWindow::new(palette, host, window, cx))
        },
        cx,
    );
}
