/*
CDXC:Telemetry 2026-08-26:
`POST /api/recordClientEvent` — the desktop app's loopback ping and, since
2026-09-03, the mobile app's hello (forwarded by `ghostex client-hello` over
SSH). This is the ONLY way a client process contributes to analytics. The
desktop, web, and mobile apps never talk to PostHog; they hand gxserver a
two-field body and gxserver decides whether anything is sent.

The trust model here is "none". The body is parsed defensively, only the
events listed in `CLIENT_PING_EVENTS` are accepted, and every property is
re-validated against the same taxonomy every server-side emitter goes through.
Anything that does not fit is dropped silently with a debug log — the caller is
fire-and-forget and never reads the response, so there is nothing useful to tell
it, and an error status would only tempt someone into adding a retry for
telemetry.
*/

use serde_json::Value;

use super::{
    capture::{self, ClientPlatform},
    extensions::{self, ExtensionRef},
    taxonomy::{
        self, EVENT_ACHIEVEMENT_ACTION, EVENT_APP_LAUNCHED, EVENT_CLIENT_CONNECTED,
        EVENT_EXTENSION_DISABLED, EVENT_EXTENSION_ENABLED, EVENT_FEATURE_USED,
        EVENT_ONBOARDING_STEP, EVENT_RELIABILITY_ERROR, EVENT_SESSION_MODE_SWITCHED,
        EVENT_SURFACE_OPENED,
    },
};

/// Handle one `{"event": "...", "properties": {...}}` body. Never fails: the
/// endpoint always answers 2xx.
pub fn record_client_event(body: &Value) {
    let Some(event) = body.get("event").and_then(Value::as_str).map(str::trim) else {
        super::debug_log("recordClientEvent body has no event name".to_string());
        return;
    };
    // A desktop started with the analytics launch option (gate.rs). Never captured.
    if event == "analytics.off" {
        super::gate::opt_out_until_exit();
        return;
    }
    // Retired event still sent by older desktop/phone clients: accept and ignore silently so
    // older builds never break or log rejections.
    if event == "sidebar_layout.changed" {
        return;
    }
    if !taxonomy::is_client_ping_event(event) {
        super::debug_log(format!(
            "recordClientEvent rejected {event}: not a client ping event"
        ));
        return;
    }
    let properties = body.get("properties");
    match event {
        EVENT_APP_LAUNCHED => record_app_launched(properties),
        EVENT_SURFACE_OPENED => record_surface_opened(properties),
        EVENT_CLIENT_CONNECTED => record_client_connected(properties),
        EVENT_ONBOARDING_STEP => {
            if let Some(step) = enum_property(properties, "step", taxonomy::ONBOARDING_STEPS) {
                let raw_client = properties.and_then(|properties| properties.get("client"));
                let client = match raw_client {
                    None | Some(Value::Null) => None,
                    Some(Value::String(value)) => {
                        match taxonomy::match_enum(taxonomy::ONBOARDING_CLIENTS, value) {
                            Some(client) => Some(client),
                            None => return,
                        }
                    }
                    _ => return,
                };
                let screen = enum_property(properties, "screen", taxonomy::ONBOARDING_SCREENS);
                capture::onboarding_step(step, screen, client);
            }
        }
        EVENT_RELIABILITY_ERROR => {
            if let Some(category) = enum_property(
                properties,
                "category",
                taxonomy::RELIABILITY_ERROR_CATEGORIES,
            ) {
                let agent_id = properties
                    .and_then(|properties| properties.get("agent_id"))
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .map(|value| taxonomy::normalize_agent_id(Some(value)));
                // CDXC:Telemetry 2026-12-06: a phone's connect failure says why, from a closed
                // table; any other category, or a reason outside the table, carries none.
                let reason = (category == "mobile_connect_failed")
                    .then(|| {
                        enum_property(
                            properties,
                            "reason",
                            taxonomy::MOBILE_CONNECT_FAILURE_REASONS,
                        )
                    })
                    .flatten();
                capture::reliability_error_with_reason(category, agent_id, reason);
            }
        }
        EVENT_SESSION_MODE_SWITCHED => {
            let agent = enum_property(properties, "agent", taxonomy::NATIVE_AGENT_FAMILIES);
            let direction = enum_property(
                properties,
                "direction",
                taxonomy::SESSION_MODE_SWITCH_DIRECTIONS,
            );
            let source = enum_property(properties, "source", taxonomy::SESSION_MODE_SWITCH_SOURCES);
            let client = enum_property(properties, "client", taxonomy::SESSION_MODE_CLIENTS)
                .unwrap_or("desktop");
            let chat_state =
                enum_property(properties, "chat_state", taxonomy::SESSION_MODE_CHAT_STATES);
            if let (Some(agent), Some(direction), Some(source)) = (agent, direction, source) {
                capture::session_mode_switched(agent, direction, source, client, chat_state);
            }
        }
        EVENT_FEATURE_USED => {
            let feature = enum_property(properties, "feature", taxonomy::FEATURES);
            let action = enum_property(properties, "action", taxonomy::FEATURE_ACTIONS);
            let client = enum_property(properties, "client", taxonomy::FEATURE_CLIENTS);
            if let (Some(feature), Some(action)) = (feature, action) {
                if taxonomy::CLIENT_FEATURE_ACTIONS.contains(&(feature, action)) {
                    capture::feature_used(feature, action, client);
                }
            }
        }
        EVENT_ACHIEVEMENT_ACTION => {
            let Some(action) = enum_property(
                properties,
                "action",
                crate::achievements::ACHIEVEMENT_ACTIONS,
            ) else {
                super::debug_log("recordClientEvent achievement.action has no known action".into());
                return;
            };
            let badge_scoped =
                crate::achievements::BADGE_SCOPED_ACHIEVEMENT_ACTIONS.contains(&action);
            let achievement = if badge_scoped {
                enum_property(
                    properties,
                    "achievement",
                    crate::achievements::ACHIEVEMENT_IDS,
                )
            } else {
                None
            };
            if badge_scoped && achievement.is_none() {
                super::debug_log(
                    "recordClientEvent achievement.action missing known achievement id".into(),
                );
                return;
            }
            let client = enum_property(properties, "client", taxonomy::FEATURE_CLIENTS);
            capture::achievement_action(action, achievement, client);
        }
        EVENT_EXTENSION_ENABLED | EVENT_EXTENSION_DISABLED => {
            record_built_in_extension_toggled(properties, event == EVENT_EXTENSION_ENABLED);
        }
        _ => {}
    }
}

/// A built-in extension's switch the user pressed (CDXC:Telemetry 2026-12-06 in task.rs). Only
/// `kind: built_in` with a settings-catalog id that has a switch is accepted; installed
/// extensions are reported by gxserver itself from `/api/updateExtensionState`.
fn record_built_in_extension_toggled(properties: Option<&Value>, enabled: bool) {
    let text = |key: &str| {
        properties
            .and_then(|properties| properties.get(key))
            .and_then(Value::as_str)
    };
    if text("kind") != Some("built_in") {
        return;
    }
    let Some(id) = text("extension")
        .map(str::trim)
        .and_then(ghostex_settings_catalog::built_in_extensions::switchable_id)
    else {
        super::debug_log("recordClientEvent extension toggle has no built-in id".to_string());
        return;
    };
    capture::extension_toggled(ExtensionRef::BuiltIn(id), "built_in", enabled);
}

/// `properties[key]` when it is one of `allowed`.
fn enum_property(
    properties: Option<&Value>,
    key: &str,
    allowed: &'static [&'static str],
) -> Option<&'static str> {
    properties
        .and_then(|properties| properties.get(key))
        .and_then(Value::as_str)
        .and_then(|value| taxonomy::match_enum(allowed, value))
}

fn record_app_launched(properties: Option<&Value>) {
    /*
    `client` is pinned to `desktop` here rather than read from the body: this
    endpoint IS the desktop ping, and accepting the client kind from the caller
    would let a mis-tagged (or hand-crafted) request pollute the one dimension
    the event exists to report.
    */
    let Some(app_version) = properties
        .and_then(|properties| properties.get("app_version"))
        .and_then(Value::as_str)
        .and_then(taxonomy::normalize_version_string)
    else {
        super::debug_log("recordClientEvent app.launched has no usable app_version".to_string());
        return;
    };
    /*
    CDXC:Telemetry 2026-11-20:
    On Linux the desktop also says which desktop environment or compositor and
    which session type it runs in (its own `XDG_CURRENT_DESKTOP` and
    `XDG_SESSION_TYPE`, which a gxserver started by systemd may not have).
    Mapped onto the closed tables here, so a custom session name is `other`.
    */
    let text = |key: &str| {
        properties
            .and_then(|properties| properties.get(key))
            .and_then(Value::as_str)
    };
    capture::app_launched(
        app_version,
        text("linux_desktop").and_then(super::settings_snapshot::linux_desktop),
        text("linux_session").and_then(super::settings_snapshot::linux_session),
    );
}

fn record_surface_opened(properties: Option<&Value>) {
    let Some(surface) = properties
        .and_then(|properties| properties.get("surface"))
        .and_then(Value::as_str)
        .and_then(|surface| taxonomy::match_enum(taxonomy::SURFACES, surface))
    else {
        super::debug_log("recordClientEvent surface.opened has no known surface".to_string());
        return;
    };
    let Some((extension, client)) = surface_opened_details(surface, properties) else {
        super::debug_log("recordClientEvent surface.opened has invalid details".to_string());
        return;
    };
    capture::surface_opened(surface, extension, client);
}

/*
CDXC:Telemetry 2026-10-27:
The two details a `surface.opened` may carry beyond its surface. `extension` is
read only for the `extension` surface, and the raw id the client sent is turned
into a built-in id, an official Store id, or `custom` right here, so the id a
user gave their own extension or view stops at gxserver. `client` defaults to
none (older desktops sent none); a phone's screens (`mobile_*`) must say
`mobile` and the desktop's must not, so one client cannot report the other's
views.
*/
pub(super) fn surface_opened_details(
    surface: &'static str,
    properties: Option<&Value>,
) -> Option<(Option<ExtensionRef>, Option<&'static str>)> {
    let text = |key: &str| {
        properties
            .and_then(|properties| properties.get(key))
            .and_then(Value::as_str)
    };
    let extension = if surface == "extension" {
        let id = text("extension").unwrap_or("");
        let mut resolved = extensions::resolve_extension(id);
        // A Store extension installed since the last heartbeat is in the refreshed catalog cache.
        if resolved == ExtensionRef::Custom {
            if let Some(telemetry) = super::queue::handle() {
                extensions::load_official_store_ids(&telemetry.paths().extensions_dir);
                resolved = extensions::resolve_extension(id);
            }
        }
        Some(resolved)
    } else {
        None
    };
    let client = match text("client") {
        None => None,
        Some(client) => Some(taxonomy::match_enum(taxonomy::SURFACE_CLIENTS, client)?),
    };
    let mobile_surface = surface.starts_with("mobile_");
    if mobile_surface != (client == Some("mobile")) {
        return None;
    }
    Some((extension, client))
}

/// CDXC:Telemetry 2026-09-06 WHY:
/// The standalone `ghostex web` bootstrap forwards its hello through this endpoint because analytics remain owned by gxserver.
/// Older mobile callers omit `client`, so retain their mobile classification and OS validation while accepting an explicit web client with a browser-derived platform.
fn record_client_connected(properties: Option<&Value>) {
    let client = match properties.and_then(|value| value.get("client")) {
        None => "mobile",
        Some(Value::String(client)) if client == "mobile" => "mobile",
        Some(Value::String(client)) if client == "web" => "web",
        _ => return,
    };
    let platforms = if client == "web" {
        taxonomy::CLIENT_PLATFORMS
    } else {
        taxonomy::MOBILE_PLATFORMS
    };
    let raw_os = properties.and_then(|value| value.get("client_os"));
    let os = raw_os
        .and_then(Value::as_str)
        .and_then(|os| taxonomy::match_enum(platforms, os));
    if os.is_none() && (client == "mobile" || raw_os.is_some_and(|value| !value.is_null())) {
        super::debug_log("recordClientEvent client.connected has no valid client_os".to_string());
        return;
    }
    let version = |key: &str| {
        properties
            .and_then(|properties| properties.get(key))
            .and_then(Value::as_str)
            .and_then(taxonomy::normalize_version_string)
    };
    capture::client_connected(
        client,
        ClientPlatform {
            os,
            os_version: version("client_os_version"),
            app_version: version("client_app_version"),
        },
    );
}
