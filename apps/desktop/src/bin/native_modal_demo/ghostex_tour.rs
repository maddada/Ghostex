//! "Ghostex in one minute" tour preview.
//! Run with `GHOSTEX_NATIVE_MODAL_DEMO=ghostex-tour` and `GHOSTEX_NATIVE_MODAL_DEMO_THEME=dark|light`.
use super::ghostex_tour_modal::*;
use gpui::{App, AppContext as _};
use std::rc::Rc;

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let host: GhostexTourHost = Rc::new(|command, cx: &mut App| match command {
        GhostexTourCommand::WatchVideo => eprintln!("ghostex-tour: watch {GHOSTEX_TOUR_VIDEO_URL}"),
        GhostexTourCommand::Dismiss => {
            eprintln!("ghostex-tour: dismiss");
            cx.quit();
        }
    });
    let config = GhostexTourModalConfig {
        palette: demo.palette,
    };
    let _ = super::open_modal_window(
        GHOSTEX_TOUR_MODAL_WIDTH,
        GHOSTEX_TOUR_MODAL_INITIAL_HEIGHT,
        move |window, cx| cx.new(|cx| GpuiGhostexTourModalWindow::new(config, host, window, cx)),
        cx,
    );
}
