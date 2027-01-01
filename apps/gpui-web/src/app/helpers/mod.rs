//! Same module paths as the desktop's `helpers/`. `chrome_palette`, `clipboard_read`, `drag_ghost`, `indicator_animation` and `markdown_table_csv` are the desktop files; the others hold only the items `build.rs` lifts out of the desktop files of the same name (see `extracted-items.txt`), because the rest of those files is native-only.
pub(crate) mod chrome_palette;
pub(crate) mod clipboard_image;
/// The web reads through GPUI Kit fields, apart from the Space editor's logo paste.
#[allow(dead_code)]
pub(crate) mod clipboard_read;
/// The browser version draws only some of the views that use it.
#[allow(dead_code)]
pub(crate) mod clock;
pub(crate) mod download_button;
/// The shared drag ghost look; the web draws only some of the ghosts that use it.
#[allow(dead_code)]
pub(crate) mod drag_ghost;
pub(crate) mod even_tabs;
#[allow(dead_code)]
pub(crate) mod file_dialog;
pub(crate) mod floating_glass;
pub(crate) mod frozen_glass;
pub(crate) mod indicator_animation;
pub(crate) mod markdown_table_csv;
pub(crate) mod menu_letters;
pub(crate) mod settings_backdrop;
pub(crate) mod space_tint;
pub(crate) mod theme_role_defaults;
pub(crate) mod theme_roles;
#[allow(dead_code, unused_imports)]
pub(crate) mod titlebar {
    use crate::app::helpers::*;
    use crate::*;
    include!(concat!(env!("OUT_DIR"), "/titlebar.rs"));
}
#[allow(dead_code, unused_imports)]
pub(crate) mod sidebar {
    use crate::*;
    include!(concat!(env!("OUT_DIR"), "/sidebar.rs"));
}

#[allow(dead_code, unused_imports)]
pub(crate) mod agents_hub {
    use crate::*;
    include!(concat!(env!("OUT_DIR"), "/agents_hub.rs"));
}
#[allow(dead_code, unused_imports)]
pub(crate) mod project {
    use crate::*;
    include!(concat!(env!("OUT_DIR"), "/project.rs"));
}
/// The id checks the desktop's modal and sidebar bridges run on a session or project id, lifted from the desktop files that hold them.
#[allow(dead_code, unused_imports)]
pub(crate) mod ids {
    use crate::*;
    include!(concat!(env!("OUT_DIR"), "/ids.rs"));
}
pub(crate) mod web;
/// Settings counts a built-in extension turned on or off (desktop `helpers/telemetry.rs`); the page sends no client telemetry.
pub(crate) mod telemetry {
    pub(crate) fn record_gpui_built_in_extension_toggled_telemetry(_id: &str, _enabled: bool) {}
    pub(crate) fn record_gpui_achievement_action_telemetry(
        _action: &'static str,
        _achievement: Option<&str>,
    ) {
    }
}
/// Settings > General's web runtime row (desktop `helpers/web_runtime_removed.rs`): the mark lives on the desktop's disk, which a page cannot read, so the row shows the runtime as installed.
pub(crate) mod web_runtime_removed {
    pub(crate) fn web_runtime_removed() -> bool {
        false
    }
}
pub(crate) mod window_art;
pub(crate) mod window_art_style;
/// The work area frame's sizes and colours (the desktop's file): the page draws the same card.
/// The macOS lights' positions in it have no caller in a page.
#[allow(dead_code)]
pub(crate) mod work_area_frame;

/// The data URL decoders the desktop's `helpers/browser.rs` re-exports (data_url_image.rs).
#[allow(unused_imports)]
pub(crate) use crate::data_url_image::{
    browser_favicon_data_url_metadata, browser_favicon_decode_base64,
    browser_favicon_image_format_for_mime, browser_favicon_percent_decode,
};
pub(crate) use agents_hub::*;
pub(crate) use chrome_palette::*;
pub(crate) use clipboard_read::*;
pub(crate) use drag_ghost::*;
pub(crate) use even_tabs::title_width;
pub(crate) use floating_glass::*;
pub(crate) use frozen_glass::*;
pub(crate) use ids::*;
pub(crate) use indicator_animation::*;
pub(crate) use project::*;
pub(crate) use settings_backdrop::*;
pub(crate) use sidebar::*;
pub(crate) use space_tint::*;
pub(crate) use theme_roles::*;
pub(crate) use titlebar::*;
pub(crate) use web::*;
pub(crate) use window_art::*;
pub(crate) use work_area_frame::*;
