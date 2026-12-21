//! Preview states for the Chromium runtime's Uninstall (CDXC:CefRuntime 2026-12-08 in
//! app/helpers/web_runtime_removed.rs): `browser-runtime` (installed, with Uninstall),
//! `browser-runtime-uninstall` (its confirm dialog), `browser-runtime-removed` (uninstalled, with
//! Install), and the Extensions store with the runtime uninstalled (`extensions-browser-removed`).
use serde_json::{Value, json};

/// Whether the state shows the runtime uninstalled.
fn removed(state: &str) -> bool {
    matches!(
        state,
        "browser-runtime-removed" | "extensions-browser-removed"
    )
}

/// The `open` message of a state.
pub(super) fn open_message(state: &str) -> Option<Value> {
    crate::app::helpers::web_runtime_removed::set_preview_web_runtime_removed(removed(state));
    match state {
        "browser-runtime" | "browser-runtime-uninstall" | "browser-runtime-removed" => {
            Some(json!({ "initialTab": "browser", "initialSection": "browserRuntime" }))
        }
        _ => None,
    }
}

/// The component status the page asks for, as plugins_modal.rs builds it.
pub(super) fn answers(state: &str, message: &Value) -> Vec<Value> {
    if message["type"] != "requestPluginSettingsStatus" {
        return Vec::new();
    }
    let removed = removed(state);
    vec![json!({
        "plugins": [
            {
                "canReinstall": true,
                "id": "code",
                "status": "installed",
                "statusLabel": "Installed",
                "version": "6f3e4df1e6b8-p2",
            },
            {
                "canReinstall": true,
                "canUninstall": !removed,
                "id": "cef",
                "removed": removed,
                "removesAtNextLaunch": true,
                "status": if removed { "notInstalled" } else { "installed" },
                "statusLabel": if removed { "Uninstalled" } else { "Installed" },
                "version": if removed { Value::Null } else { json!("158.0.6+g23f1736+chromium-158.0.8127.89") },
            }
        ],
        "type": "pluginSettingsStatus",
    })]
}
