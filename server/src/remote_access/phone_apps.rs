/*!
The Ghostex phone apps that said hello to this computer since gxserver started, for the desktop's
"Update Ghostex on your phone" card.

CDXC:RemotePairing 2026-12-24 DECISION:
User (approved Q5 `phone_pairing_push`): the desktop shows a quiet card when a connected phone runs
an app too old for current over-the-air updates, so its owner updates it from the store. User
(Q2573, "Every phone that can't get fixes"): an old phone is no longer hidden by a newer one, which
supersedes keeping only the last version heard per phone OS (2026-12-06). Phones already tell
gxserver their app version on every connect (`ghostex client-hello`, the `client.connected` body of
`/api/recordClientEvent`); that body is also read here, kept only in memory on this computer and
never sent anywhere, whatever the analytics choice. `/api/pairedDevices` answers it as `phoneApps`
(an extra field older phones and desktops ignore).

A hello over the phone's own link names the paired device; one through the CLI (an older app, or
plain SSH) names nobody, so those are told apart by phone OS and its version: two such phones on
the same OS version still count as one, the last heard. When a phone moves from the second kind to
the first, usually because its app was updated, its old entry stops being heard and is dropped.
Nothing links the two entries but the phone OS and version, so a quiet old phone can be hidden by a
paired one on the same version until it connects again, and an unnamed phone that updates its OS and
its app together can leave its old entry behind for up to seven days.
SEE-ALSO: apps/desktop/src/app/native_sidebar/phone_card.rs (the card), server/src/ghostex_cli/actions/parse_workspace.rs (`parse_client_hello`, the body).
*/
use crate::security::Principal;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// A connected phone says hello every hour, so an entry this quiet has likely moved on.
const HELLO_QUIET_MS: u64 = 2 * 60 * 60 * 1000;
/// A phone not heard for this long is no longer reported.
const FORGET_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// Bounds the map: a caller with this computer's token can send any OS version.
const MAX_PHONES: usize = 64;

#[derive(Clone, PartialEq, Eq, Hash)]
enum PhoneKey {
    Device(String),
    Unnamed,
}

struct HeardApp {
    key: PhoneKey,
    os: &'static str,
    os_version: String,
    app_version: String,
    seen_at_ms: u64,
}

static HEARD: Mutex<Vec<HeardApp>> = Mutex::new(Vec::new());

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
pub fn note_client_event(caller: &Principal, body: &Value) {
    if body.get("event").and_then(Value::as_str) != Some("client.connected") {
        return;
    }
    let Some(properties) = body.get("properties") else {
        return;
    };
    let version = |name: &str| {
        properties
            .get(name)
            .and_then(Value::as_str)
            .and_then(clean_version)
    };
    let os: &'static str = match properties.get("client_os").and_then(Value::as_str) {
        Some("ios") => "ios",
        Some("android") => "android",
        _ => return,
    };
    let Some(app_version) = version("client_app_version") else {
        return;
    };
    let app = HeardApp {
        key: match caller {
            Principal::Device { device_id } => PhoneKey::Device(device_id.clone()),
            _ => PhoneKey::Unnamed,
        },
        os,
        os_version: version("client_os_version").unwrap_or_default(),
        app_version,
        seen_at_ms: crate::security::now_ms(),
    };
    let mut heard = HEARD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    heard.retain(|known| match (&known.key, &app.key) {
        (PhoneKey::Device(known_id), PhoneKey::Device(id)) => known_id != id,
        (PhoneKey::Unnamed, PhoneKey::Unnamed) => {
            (known.os, &known.os_version) != (app.os, &app.os_version)
        }
        _ => true,
    });
    if heard.len() >= MAX_PHONES {
        // Anyone with this computer's token can send unnamed hellos, so those make room first.
        let oldest_unnamed = heard
            .iter()
            .position(|known| known.key == PhoneKey::Unnamed);
        heard.remove(oldest_unnamed.unwrap_or(0));
    }
    heard.push(app);
}

/// `[{ "os": "ios" | "android", "appVersion": "12.4.0", "seenAt": <ms> }]`, one per phone heard.
/// `devices` is the paired devices' list the same answer carries: a removed phone goes with it.
pub fn phone_apps_json(devices: &Value) -> Value {
    let paired: HashSet<&str> = devices
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|device| device["id"].as_str())
        .collect();
    let now = crate::security::now_ms();
    let mut heard = HEARD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    heard.retain(|app| now.saturating_sub(app.seen_at_ms) < FORGET_MS);
    let mut named_since: HashMap<(&str, &str), u64> = HashMap::new();
    for app in heard.iter() {
        if matches!(&app.key, PhoneKey::Device(id) if paired.contains(id.as_str())) {
            let latest = named_since
                .entry((app.os, app.os_version.as_str()))
                .or_default();
            *latest = (*latest).max(app.seen_at_ms);
        }
    }
    Value::Array(
        heard
            .iter()
            .filter(|app| match &app.key {
                PhoneKey::Device(id) => paired.contains(id.as_str()),
                PhoneKey::Unnamed => {
                    let moved_on = named_since
                        .get(&(app.os, app.os_version.as_str()))
                        .is_some_and(|named| *named > app.seen_at_ms);
                    !(moved_on && now.saturating_sub(app.seen_at_ms) > HELLO_QUIET_MS)
                }
            })
            .map(|app| {
                json!({
                    "os": app.os,
                    "appVersion": app.app_version,
                    "seenAt": app.seen_at_ms,
                })
            })
            .collect(),
    )
}
