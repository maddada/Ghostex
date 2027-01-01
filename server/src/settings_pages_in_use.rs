//! `/api/readSettingsPagesInUse`: which of the optional things with a Settings page of their own
//! are set up on this computer, so Settings lists a page only once it matters (CDXC:Settings
//! 2026-12-27 DECISION in apps/desktop/src/app/window/settings_modal/page_listing.rs, which also
//! has the pages the settings file alone decides). It reads files and one row of the database:
//! nothing is asked of 1Password, a CLI or a service, so opening Settings never starts one.

use serde_json::{json, Value};

use crate::managed_tools::desktop_control;
use crate::media;
use crate::server::AppState;

/// `{ pages: { <Settings page id>: bool } }`. A page this gxserver doesn't name stays listed.
pub(crate) fn read_endpoint_value(state: &AppState) -> Value {
    let paths = &state.paths;
    let home = &paths.home_dir;
    let voice_key = crate::voice_agent::any_key_saved(paths);
    json!({ "pages": {
        "autopilot": crate::autopilot::used_before(paths),
        "computerUse": desktop_control::trycua_executable(home).is_some()
            || desktop_control::spaceo_executable(home).is_some(),
        "dictation": voice_key || crate::voice_agent::local_dictation_installed(home),
        "grokBot": crate::grokbot::connected(paths),
        "mediaGen": media::set_up(paths),
        "secrets": crate::secret_providers::any_added(paths),
        "sharing": crate::sharing::config::used_before(&paths.root_dir),
        "storage": crate::storage_extension::installed(),
        "sync": crate::settings_sync::synced_before(paths),
        "voiceAgent": voice_key,
    } })
}
