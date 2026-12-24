//! The page's stand-in for the desktop's `gx_store/computer_icons.rs`, which `unified_new_session.rs` (the New Thread picker's machine columns) reads. The page has one computer and no remote connections, so no gxserver answer is kept (`computer_icon_facts` is always `None`) and the sidebar draws no mark (`gx_store_computer_marks` is empty); the picker then falls back to this computer's own system logo, the same fallback the desktop uses with only this computer.

use std::collections::HashMap;

use crate::GhostexGpuiApp;
use crate::app::window::native_modal_kit::ComputerGlyph;

/// What one computer's gxserver answered: the desktop's field set, never filled on the page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ComputerIconFacts {
    pub(crate) icon: Option<String>,
    pub(crate) kind: Option<String>,
    pub(crate) platform: Option<String>,
    pub(crate) logo: Option<String>,
}

/// A computer's mark in the sidebar: its icon's drawing and its full name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ComputerMark {
    pub(crate) icon: ComputerGlyph,
    pub(crate) name: String,
}

/// Keeps the serving computer's icon and letters, as its gxserver answered when the page connected
/// (web_transport.rs), for the chat's where pill.
pub(crate) fn note_serving_computer_icon(answer: &serde_json::Value) {
    let text = |key: &str| answer.get(key).and_then(serde_json::Value::as_str);
    let asset = ghostex_gx_core::computer_icons::computer_icon_asset(
        text("icon"),
        text("logo"),
        text("kind"),
        text("platform"),
    );
    crate::app::gx_chat::session_directory::set_this_computer_icon(ComputerGlyph::new(
        asset,
        text("letters"),
    ));
}

pub(crate) fn computer_icon_facts(_machine_id: &str) -> Option<ComputerIconFacts> {
    None
}

fn local_short_name() -> &'static std::sync::Mutex<Option<String>> {
    static PICKED: std::sync::OnceLock<std::sync::Mutex<Option<String>>> =
        std::sync::OnceLock::new();
    PICKED.get_or_init(Default::default)
}

/// Keeps the short name picked for the serving computer, as its gxserver answered when the page
/// connected (web_transport.rs).
pub(crate) fn set_local_picked_short_name(short_name: Option<&str>) {
    let short_name = short_name
        .map(ghostex_gx_core::computer_short_names::clean_computer_short_name)
        .filter(|short_name| !short_name.is_empty());
    *local_short_name()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = short_name;
}

/// The short name picked for the serving computer, which its Ghostex AI and Autopilot rows read.
pub(crate) fn local_picked_short_name() -> Option<String> {
    local_short_name()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// The desktop's `computer_picked_short_name`, for the chat's where pill: the page knows only the
/// serving computer's.
pub(crate) fn computer_picked_short_name(machine_id: &str) -> Option<String> {
    (machine_id == crate::app::gx_chat::LOCAL_MACHINE_ID)
        .then(local_picked_short_name)
        .flatten()
}

impl GhostexGpuiApp {
    pub(super) fn gx_store_computer_marks(
        &self,
        _tabs: &[ghostex_gx_core::MachineTabInput],
    ) -> HashMap<String, ComputerMark> {
        HashMap::new()
    }
}
