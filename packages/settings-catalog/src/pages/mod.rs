//! The searchable pages other than General, Theme and Hotkeys, in the order Settings lists them.
mod about;
mod accounts;
mod actions;
mod agents;
mod autopilot;
mod background_model;
mod beads;
mod broadcast_mode;
mod browser_profiles;
mod browser_use;
mod cloud_boxes;
mod collab;
mod computer_use;
mod connectors;
mod coordinators;
mod debugging;
mod dictation;
mod extensions;
mod flow;
mod freefall;
mod grok_bot;
mod integrations;
mod mac_permissions;
mod media_gen;
mod open_targets;
mod os_integration;
mod permissions;
mod projects;
mod remote;
mod secrets;
mod security;
mod sharing;
mod storage;
mod sync;
mod updates;
mod voice_agent;
mod workspaces;

pub use remote::{devices_page_title, DEVICES_PAGES};

/// The page with everything that only counts in Ghostex Flow.
pub const FLOW_PAGE: &str = "flow";
/// Whether Flow shows the Back and Forward buttons.
pub const FLOW_BACK_FORWARD: &str = "flowBackForwardButtons";
/// Whether the window's own X asks first in Flow while panes are open.
pub const FLOW_ASK_BEFORE_WINDOW_CLOSE: &str = "flowAskBeforeWindowClose";

use crate::rows::Page;
use crate::Platform;

pub fn pages(platform: Platform) -> Vec<Page> {
    vec![
        updates::page(),
        debugging::page(),
        about::page(),
        actions::page(),
        broadcast_mode::page(),
        flow::page(platform),
        accounts::page(),
        coordinators::page(),
        permissions::page(),
        autopilot::page(),
        collab::page(),
        agents::page(),
        background_model::page(),
        media_gen::page(),
        integrations::page(),
        browser_use::page(),
        computer_use::page(),
        grok_bot::page(),
        browser_profiles::page(),
        cloud_boxes::page(),
        extensions::page(platform),
        open_targets::page(),
        beads::page(),
        os_integration::page(),
        projects::page(),
        remote::page(),
        sync::page(),
        sharing::page(),
        secrets::page(),
        workspaces::page(),
        connectors::page(),
        dictation::page(),
        voice_agent::page(),
        freefall::page(),
        storage::page(),
        mac_permissions::page(),
    ]
}
