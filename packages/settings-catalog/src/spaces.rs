//! Whether Spaces is on: one switch, `sidebarSpacesEnabled`, in Settings > Sidebar. Off hides
//! everything about Spaces (the sidebar's Space row, Space menus and drop targets, the Space rows of
//! Settings, the Go to Space hotkeys, Quick Access rows, the Space verbs of `ghostex`) and views
//! behave as if there were one Space; saved Spaces are kept. The desktop, the GPUI web build,
//! gx-core and gxserver all ask here.
//!
//! CDXC:Spaces 2026-12-07 DECISION:
//! User: "computers also must be moved to the preview place. same for spaces being shown and how we merge spaces etc must be all in sidebar page with preview". The Spaces switch, the Active projects star and the Space tint are rows of Settings > Sidebar, drawn in its preview (the Spaces bar, its star, the tint); what switching Spaces does (When switching to a Space, Switch Space when opening a session from another Space) stays in a Spaces section on Sidebar & Sessions, shown while Spaces is on. Supersedes the placement in the 2026-11-10 decision (its own Spaces section on Sidebar & Sessions); still kept from it: Spaces is an option, not an extension, and the switch keeps its key `sidebarSpacesEnabled` and its default, so older apps on the other side of sync or the phone read the same key.
//! SEE-ALSO: packages/settings-catalog/src/general/sidebar.rs (`sidebar_look`, `spaces`), apps/desktop/src/app/window/settings_modal/tabs/general/sidebar_look/page.rs (`layout_rows`), apps/desktop/src/app/window/settings_modal/tabs/general/sidebar.rs (`spaces_section`), server/src/sidebar_spaces.rs (`read_sidebar_spaces_enabled`).

use crate::json::J;
use serde_json::{Map, Value};

/// The Spaces switch; `true` means on.
pub const SWITCH_KEY: &str = "sidebarSpacesEnabled";

/// What a new install saves for the Spaces switch, and what resetting it saves. Its catalog
/// default stays `true`: that is what an older profile that never saved the switch reads.
///
/// CDXC:Spaces 2026-12-15 DECISION:
/// User (Q1591, fresh-install audit): "Reset turns Spaces off, like a new install". `ghostex settings reset sidebarSpacesEnabled`, the Settings row's reset mark and Settings > About > Reset all settings save it off, and a new install shows no reset mark on it; older profiles that never saved it keep Spaces on (CDXC:Spaces 2026-12-12 in server/src/native_mode_default.rs).
pub const NEW_PROFILE_ENABLED: bool = false;

/// The Active projects switch (`true` means on, the default): the star tile first in the Spaces
/// row, which lists the projects being worked on from every Space.
///
/// CDXC:Spaces 2026-11-12 DECISION:
/// User: "i wanna add a feature called 'active projects' and it should just show the projects that i'm actively working on from all spaces in 1 place so i can jump between them easily without switching spaces ... should be feature can be disabled but enabled by default (can right click on Active Space button in the sidebar to remove it). should be shown on the left of all spaces and have star icon". Its switch is the first row under the Spaces switch in Settings > Sessions > Spaces, shown only while Spaces is on, and the star's right-click menu turns it off.
pub const ACTIVE_PROJECTS_KEY: &str = "sidebarActiveProjects";

/// The tint switch (`true` means on, the default): the selected Space's colour washes the
/// sidebar, the top of the window and the selected rows (CDXC:Spaces 2026-12-07 DECISION in
/// apps/desktop/src/app/helpers/space_tint.rs).
pub const TINT_KEY: &str = "sidebarSpaceTint";

/// The rows shown only while Spaces is on, which a Settings search leaves out while it is off.
pub const SETTING_KEYS: &[&str] = &[
    ACTIVE_PROJECTS_KEY,
    TINT_KEY,
    "sidebarSpaceSwitchBehavior",
    "sidebarSpaceFollowActiveSession",
    crate::swipe_keys::SPACES_KEY,
];

/// The hotkeys that are listed and fire only while Spaces is on.
pub const HOTKEYS: &[&str] = &[
    "goToSpace1",
    "goToSpace2",
    "goToSpace3",
    "goToSpace4",
    "goToSpace5",
    "goToSpace6",
    "goToSpace7",
    "goToSpace8",
    "goToSpace9",
];

/// Whether Spaces is on, reading saved values through `read` and falling back to the default.
pub fn enabled_with(read: impl Fn(&str) -> Option<bool>) -> bool {
    read(SWITCH_KEY).unwrap_or_else(|| crate::default_value(SWITCH_KEY) == Some(&J::Bool(true)))
}

/// [`enabled_with`] over a settings object (the settings file or the desktop's snapshot).
pub fn enabled(settings: &Map<String, Value>) -> bool {
    enabled_with(|key| settings.get(key).and_then(Value::as_bool))
}

/// Whether the selected Space's colour tints the app, over a settings object.
pub fn tint_enabled(settings: &Map<String, Value>) -> bool {
    settings
        .get(TINT_KEY)
        .and_then(Value::as_bool)
        .unwrap_or_else(|| crate::default_value(TINT_KEY) == Some(&J::Bool(true)))
}

/// [`enabled`] over any settings value; a missing or non-object value reads the default.
pub fn enabled_in_value(settings: Option<&Value>) -> bool {
    enabled_with(|key| {
        settings
            .and_then(|settings| settings.get(key))
            .and_then(Value::as_bool)
    })
}

/// What a surface says when something needs Spaces while it is off.
pub fn turned_off_message() -> String {
    format!(
        "Spaces is turned off. Turn it on in Settings > Sidebar.{}",
        crate::built_in_extensions::terminal_hint(SWITCH_KEY, true)
    )
}
