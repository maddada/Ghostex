//! Freefall: a voice and screen agent by Walid Boulanouar and contributors (MIT,
//! https://github.com/walidboulanouar/freefall), run by Ghostex as the Freefall built-in
//! extension, on a Mac and, through Ghostex's fork (https://github.com/maddada/freefall), on Linux
//! with Hyprland or sway and on Windows (also with gxserver in WSL). gxserver owns its install (a pinned, reviewed commit built in Ghostex's own folder,
//! `install.rs`), its API keys (sealed in the vault, `keys.rs`) and its brain, the Python process
//! that talks to the models (`brain.rs`); the desktop app runs the small Swift driver that captures
//! the screen and the microphone and acts (apps/desktop/src/app/freefall/), so macOS asks Ghostex
//! for those permissions; on Linux and Windows that is the fork's `freefall-linux control` or
//! `freefall-windows control`.
//!
//! CDXC:Freefall 2026-12-15 DECISION:
//! User: "Please add an extension to ghostex for this: https://github.com/walidboulanouar/freefall show it as a new button in the rail i can click to activate this mode (similar ui to the voice agent we already have) i want it to have settings page under extensions for configuring stuff like which model etc". Q1654-Q1656: Mac only (Freefall itself is macOS 14+; replaced 2026-12-16 by Q1662: Linux too, Hyprland first, through a fork of Freefall that Ghostex publishes and installs, see install.rs), Ghostex installs a version we checked on first use (like Install Hex), and the mode does both: it starts in Live (always listening) and the panel switches to Ask (hold to talk or type) at any time.
//! SEE-ALSO: packages/settings-catalog/src/pages/freefall.rs (the settings), apps/desktop/src/app/freefall/ (rail button, panel, driver), server/src/freefall/driver/ (the Swift driver's source).

mod brain;
mod cua_driver;
mod feature;
mod http;
mod install;
mod keys;
mod remote;

pub(crate) use http::handle_freefall_http;
pub(crate) use remote::{
    current_state_frame, on_renderer_connected, on_renderer_disconnected,
    CAPABILITY_FREEFALL_REMOTE, COMMAND_ENDPOINT, EVENTS_STREAM_FREEFALL, REPORT_STATE_ENDPOINT,
    STATE_CHANGED_EVENT_TYPE,
};

/// The routes of this module, for route access (protocol.rs) and the owner gate
/// (server/security_gates.rs).
pub(crate) const READ_ENDPOINT: &str = "/api/readFreefall";
pub(crate) const INSTALL_ENDPOINT: &str = "/api/installFreefall";
pub(crate) const START_ENDPOINT: &str = "/api/startFreefall";
pub(crate) const STOP_ENDPOINT: &str = "/api/stopFreefall";
pub(crate) const SET_KEY_ENDPOINT: &str = "/api/setFreefallKey";

/// Whether `endpoint_path` belongs to the Freefall HTTP module.
pub(crate) fn is_endpoint(endpoint_path: &str) -> bool {
    matches!(
        endpoint_path,
        READ_ENDPOINT
            | INSTALL_ENDPOINT
            | START_ENDPOINT
            | STOP_ENDPOINT
            | SET_KEY_ENDPOINT
            | COMMAND_ENDPOINT
            | REPORT_STATE_ENDPOINT
    )
}

/// The routes only the user may call (an agent may not install Freefall, start the process that
/// clicks on the screen, drive it remotely, or change its keys).
pub(crate) fn owner_only(endpoint_path: &str) -> bool {
    matches!(
        endpoint_path,
        INSTALL_ENDPOINT
            | START_ENDPOINT
            | SET_KEY_ENDPOINT
            | COMMAND_ENDPOINT
            | REPORT_STATE_ENDPOINT
    )
}
