//! "Remove Getting started?" preview: `GHOSTEX_NATIVE_MODAL_DEMO=remove-getting-started`, state
//! `crew`, `scene` or `map`.
use super::remove_getting_started_modal::*;
use gpui::{App, AppContext as _};
use std::rc::Rc;

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let look = match demo.state.as_str() {
        "scene" => RemoveLook::Scene,
        "map" => RemoveLook::Map,
        _ => RemoveLook::Crew,
    };
    let palette = demo.palette;
    let host: RemoveGettingStartedHost = Rc::new(|remove, cx: &mut App| {
        eprintln!("remove-getting-started: remove {remove}");
        cx.quit();
    });
    let _ = super::open_modal_window(
        look.width(),
        REMOVE_GETTING_STARTED_INITIAL_HEIGHT,
        move |window, cx| {
            cx.new(|cx| {
                GpuiRemoveGettingStartedModalWindow::new(
                    palette,
                    look,
                    host,
                    |id| async move {
                        let art = ghostex_settings_catalog::artwork_by_id(id)?;
                        let store = std::env::var_os("GHOSTEX_COMPONENT_STORE_DIR")?;
                        std::fs::read(
                            std::path::PathBuf::from(store)
                                .join("theme-art")
                                .join(ghostex_settings_catalog::artwork_file_name(art)),
                        )
                        .ok()
                    },
                    window,
                    cx,
                )
            })
        },
        cx,
    );
}
