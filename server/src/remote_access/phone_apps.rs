/*!
The Ghostex phone apps that said hello to this computer since gxserver started: the last app
version heard per phone OS, for the desktop's "Update Ghostex on your phone" card.

CDXC:RemotePairing 2026-12-06 DECISION:
User (approved Q5 `phone_pairing_push`): the desktop shows a quiet card when a connected phone runs
an app too old for current over-the-air updates (iPhone or Android before 12.5.0), so its owner
updates it from the store. Phones already tell gxserver their app version on every connect
(`ghostex client-hello`, the `client.connected` body of `/api/recordClientEvent`); that body is
also read here, kept only in memory on this computer and never sent anywhere, whatever the
analytics choice. `/api/pairedDevices` answers it as `phoneApps` (an extra field older phones and
desktops ignore). A hello carries no device id, so this is per OS, the last version heard.
SEE-ALSO: apps/desktop/src/app/native_sidebar/phone_card.rs (the card), server/src/ghostex_cli/actions/parse_workspace.rs (`parse_client_hello`, the body).
*/
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Mutex;

struct HeardApp {
    app_version: String,
    seen_at_ms: u64,
}

static HEARD: Mutex<BTreeMap<&'static str, HeardApp>> = Mutex::new(BTreeMap::new());

/// A dotted version of plain numbers (`12.4.0`), as the phone sends it.
fn clean_version(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let valid = !raw.is_empty()
        && raw.len() <= 32
        && raw.split('.').count() <= 4
        && raw
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
    valid.then(|| raw.to_string())
}

/// Reads a `/api/recordClientEvent` body: a phone's `client.connected` hello records its app.
pub fn note_client_event(body: &Value) {
    if body.get("event").and_then(Value::as_str) != Some("client.connected") {
        return;
    }
    let Some(properties) = body.get("properties") else {
        return;
    };
    let os: &'static str = match properties.get("client_os").and_then(Value::as_str) {
        Some("ios") => "ios",
        Some("android") => "android",
        _ => return,
    };
    let Some(app_version) = properties
        .get("client_app_version")
        .and_then(Value::as_str)
        .and_then(clean_version)
    else {
        return;
    };
    let now = crate::security::now_ms();
    let mut heard = HEARD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    heard.insert(
        os,
        HeardApp {
            app_version,
            seen_at_ms: now,
        },
    );
}

/// `[{ "os": "ios" | "android", "appVersion": "12.4.0", "seenAt": <ms> }]`.
pub fn phone_apps_json() -> Value {
    let heard = HEARD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Value::Array(
        heard
            .iter()
            .map(|(os, app)| {
                json!({
                    "os": os,
                    "appVersion": app.app_version,
                    "seenAt": app.seen_at_ms,
                })
            })
            .collect(),
    )
}
