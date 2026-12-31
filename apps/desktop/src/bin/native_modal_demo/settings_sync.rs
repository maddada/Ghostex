//! Preview of the Sync and Autopilot Settings pages against a real gxserver (a throwaway one from
//! `cargo xtask test-server`), so the pages show live computers and notes, or Autopilot's log.
//!
//! States: `sync`, `sync-import-confirm` (the Import settings? confirm for a file that changes a few
//! settings; `sync-import-confirm-list` with its list shown), `sync-transfer` (Sync searched for its Export and
//! import rows), `autopilot`, `autopilot-supervisor`, `collab`, `security`. Environment: `GHOSTEX_NATIVE_MODAL_DEMO_GXSERVER_URL` (`http://127.0.0.1:<port>`)
//! and `GHOSTEX_NATIVE_MODAL_DEMO_GXSERVER_TOKEN_FILE` (that server's `auth/token`). Without them
//! the page shows the service as unreachable. `security` also takes `GHOSTEX_NATIVE_MODAL_DEMO_SECTION`
//! (a section a link names, such as `agentChanges`, or `log`) and `GHOSTEX_NATIVE_MODAL_DEMO_QUERY` (a Settings search).
use serde_json::{Value, json};

pub(super) fn owns(state: &str) -> bool {
    state == "sync"
        || state.starts_with("sync-import-confirm")
        || state == "sync-transfer"
        || state == "autopilot"
        || state == "autopilot-supervisor"
        || state == "collab"
        || state == "sharing"
        || state == "security"
}

pub(super) fn open_message(state: &str) -> Option<Value> {
    // `autopilot-supervisor` is Autopilot searched for its Supervisor section (the notes folder path).
    if state == "autopilot-supervisor" {
        return Some(json!({ "initialTab": "autopilot", "initialSearchQuery": "supervisor" }));
    }
    // `sync-transfer` is Sync searched for its Export and import rows.
    if state == "sync-transfer" {
        return Some(json!({ "initialTab": "sync", "initialSearchQuery": "settings file" }));
    }
    if state.starts_with("sync-import-confirm") {
        return Some(json!({ "initialTab": "sync" }));
    }
    let mut open = json!({ "initialTab": state });
    // `security` is Agent Permissions: at the section a link names, or searched.
    if state == "security" {
        for (key, name) in [
            ("initialSection", "GHOSTEX_NATIVE_MODAL_DEMO_SECTION"),
            ("initialSearchQuery", "GHOSTEX_NATIVE_MODAL_DEMO_QUERY"),
        ] {
            // As written: a section's name counts its capitals (`agentChanges`).
            let value = std::env::var(name).unwrap_or_default();
            if !value.trim().is_empty() {
                open[key] = json!(value.trim());
            }
        }
    }
    owns(state).then_some(open)
}

/// The `collab` state with Collab installed and nothing shared or logged yet, whether or not the
/// configured gxserver has the extension: the page's empty lists.
pub(super) fn collab_stand_in(path: &str, params: &Value) -> Option<Value> {
    match (path, params["op"].as_str()) {
        ("/api/extensionComponents", Some("list")) => Some(json!({
            "components": [{ "name": "collab", "installed": true, "version": "0.1.0" }]
        })),
        ("/api/collab", Some("read")) => Some(json!({
            "installed": true,
            "config": { "enabled": true },
            "shares": []
        })),
        ("/api/collab", Some("audit")) => Some(json!({ "entries": [] })),
        _ => None,
    }
}

/// Two computers and a phone, for the Main computer row of Gx Air's settings.
pub(super) fn main_computer_stand_in(path: &str, params: &Value) -> Option<Value> {
    if path == "/api/previewSettingsSync" {
        let change =
            |title: &str, from: &str, to: &str| json!({ "title": title, "from": from, "to": to });
        return Some(json!({
            "main": { "serverId": "S2", "name": "Sam's laptop", "known": true },
            "picking": true,
            "categories": [{
                "settingKey": "syncSoundsAndNotifications",
                "label": "Sounds and notifications",
                "merged": false,
                "mainKnown": true,
                "computers": [{
                    "serverId": "S1", "name": "Living room PC", "thisComputer": true, "known": true,
                    "changes": [
                        change("Agent finished sound", "Off", "Glass"),
                        change("Sound volume", "100", "40"),
                        change("Finished-work border", "on", "off"),
                    ],
                }],
            }],
        }));
    }
    let main = match path {
        "/api/readSettingsSync" => "S1",
        "/api/setSettingsSyncPrimary" => params["serverId"].as_str()?,
        _ => return None,
    };
    let name = if main == "S1" {
        "Living room PC"
    } else {
        "Sam's laptop"
    };
    Some(json!({
        "primary": { "serverId": main, "name": name, "thisComputer": main == "S1", "connected": true },
        "computers": [
            { "serverId": "S1", "name": "Living room PC", "thisComputer": true },
            { "serverId": "S2", "name": "Sam's laptop", "connected": true },
            { "serverId": "P1", "name": "Sam's phone", "phone": true },
        ],
    }))
}

/// The computers the Reset all settings? confirmation names, for its states with others.
pub(super) fn reset_stand_in(state: &str) -> Option<Value> {
    let primary = match state {
        "about-reset-confirm-main" => json!({ "serverId": "S2", "name": "Sam's laptop" }),
        "about-reset-confirm-shared" => Value::Null,
        _ => return None,
    };
    Some(json!({
        "primary": primary,
        "computers": [
            { "serverId": "S1", "name": "Living room PC", "thisComputer": true },
            { "serverId": "S2", "name": "Sam's laptop", "connected": true },
            { "serverId": "S3", "name": "Office Mac" },
        ],
    }))
}

pub(super) fn gxserver_rpc_available() -> bool {
    !super::super::env("GHOSTEX_NATIVE_MODAL_DEMO_GXSERVER_URL").is_empty()
}

/// Forwards the page's call to the configured gxserver.
pub(super) fn rpc(path: &str, params: &Value) -> Result<Value, String> {
    let base = super::super::env("GHOSTEX_NATIVE_MODAL_DEMO_GXSERVER_URL");
    let token = std::fs::read_to_string(super::super::env(
        "GHOSTEX_NATIVE_MODAL_DEMO_GXSERVER_TOKEN_FILE",
    ))
    .map_err(|error| error.to_string())?;
    let body = json!({ "protocolVersion": 1, "params": params });
    let output = std::process::Command::new("curl")
        .args([
            "-s",
            "--max-time",
            "15",
            "-X",
            "POST",
            &format!("{base}{path}"),
        ])
        .args(["-H", &format!("authorization: Bearer {}", token.trim())])
        .args(["-H", "content-type: application/json"])
        .args(["-H", "x-gxserver-protocol-version: 1"])
        .args(["-d", &body.to_string()])
        .output()
        .map_err(|error| error.to_string())?;
    let answer: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    answer.get("result").cloned().ok_or_else(|| {
        answer
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("No answer")
            .to_string()
    })
}
