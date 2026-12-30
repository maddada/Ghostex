//! `/api/readSetting`: reads one safe, catalogued setting of this computer (used by
//! `ghostex settings get <key> --computer <name>`).
//!
//! CDXC:RemoteMachines 2026-12-30 WHY:
//! `/api/readSharedSettings` dumps the whole settings file and `homeFolder` and stays owner-only.
//! Reading a single setting from another connected computer needs its own narrow read-only route
//! that enforces the catalog allow-list on this computer and never returns secrets, sign-ins,
//! account/remote state, internal state, proxy URLs, or custom shell commands.

use axum::http::StatusCode;
use ghostex_settings_catalog::help::{CatalogEntry, ValueType, INTERNAL_STATE_SECTION};
use ghostex_settings_catalog::{
    availability, built_in_extensions, new_chats_open_in, Platform, ToJson,
};
use serde_json::{json, Map, Value};

use super::*;

pub const READ_SETTING_ENDPOINT: &str = "/api/readSetting";

/// Settings that may hold credentials, shell commands with embedded tokens, private paths, or
/// remote device/account details even though their tab or key name doesn't match the broad filters.
const SENSITIVE_KEYS: &[&str] = &[
    "downloadProxyUrl",
    "chatStatusLineCommand",
    "customSessionTitleGenerationCommand",
    "customDefaultEditorCommand",
    "globalWorktreeCommand",
    "homeSecretFolders",
    "grokWebStartPage",
    "customViews",
    "remoteMachines",
];

const SENSITIVE_KEY_WORDS: &[&str] = &[
    "token",
    "password",
    "secret",
    "apikey",
    "credential",
    "login",
    "signin",
    "cookie",
    "oauth",
    "proxyurl",
    "auth",
];

/// Whether `entry` is safe to return from `/api/readSetting` (including to connected computers
/// with Agent access enabled).
pub(crate) fn is_peer_readable_setting(entry: &CatalogEntry) -> bool {
    if entry.section == INTERNAL_STATE_SECTION || entry.value_type == ValueType::Ui {
        return false;
    }
    if matches!(
        entry.tab.as_str(),
        "accounts" | "remote" | "secrets" | "workspaces"
    ) {
        return false;
    }
    if SENSITIVE_KEYS.contains(&entry.key.as_str()) {
        return false;
    }
    let lowered = entry.key.to_ascii_lowercase();
    !SENSITIVE_KEY_WORDS
        .iter()
        .any(|word| lowered.contains(word))
}

fn read_migrated_settings(
    paths: &crate::paths::GxserverPaths,
) -> std::io::Result<Map<String, Value>> {
    let mut object = crate::shared_settings_file::read_shared_settings_checked(paths)?
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    ghostex_settings_catalog::migrate_experimental_features_switch(&mut object);
    ghostex_settings_catalog::migrate_retired_chat_looks(&mut object);
    ghostex_settings_catalog::migrate_marked_handovers(&mut object);
    ghostex_settings_catalog::permission_level::migrate_permission_level(&mut object);
    ghostex_settings_catalog::migrate_removed_theme_presets(&mut object);
    if let Ok(Some(Value::Object(held))) =
        crate::held_settings::with_held(paths, Some(Value::Object(object.clone())))
    {
        object = held;
    }
    Ok(object)
}

fn effective_default(entry: &CatalogEntry) -> Option<Value> {
    availability::platform_default(Platform::current(), &entry.key)
        .map(|value| value.to_json().to_value())
        .or_else(|| entry.default.map(|value| value.to_value()))
}

fn hidden_here(entry: &CatalogEntry, file: &Map<String, Value>) -> bool {
    !built_in_extensions::page_available_on(&entry.tab, Platform::current())
        || availability::row_hidden(Platform::current(), &entry.key, |key| {
            file.get(key).and_then(Value::as_str).map(str::to_string)
        })
}

pub(crate) fn handle_read_setting_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let key = params
        .get("key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|key| !key.is_empty());
    let Some(key) = key else {
        return domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError::bad_request("key is required."),
        );
    };
    let catalog = ghostex_settings_catalog::help::catalog();
    let Some(entry) = catalog.settings.iter().find(|entry| entry.key == key) else {
        return domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError::bad_request(format!("Unknown setting \"{key}\".")),
        );
    };
    if !is_peer_readable_setting(entry) {
        return routed_json(
            Some(endpoint_path),
            StatusCode::FORBIDDEN,
            rpc_error(
                "forbidden",
                format!(
                    "\"{key}\" can't be read from another computer because it may contain account, remote-device, or private settings."
                ),
                Some(request_id),
            ),
        );
    }
    let file = match read_migrated_settings(&state.paths) {
        Ok(file) => file,
        Err(error) => {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: format!("Could not read the settings file: {error}"),
                },
            );
        }
    };
    let default = effective_default(entry);
    let (value, source) = match file.get(&entry.key) {
        Some(value) if !value.is_null() => {
            (new_chats_open_in::named(&entry.key, value.clone()), "file")
        }
        _ => (default.clone().unwrap_or(Value::Null), "default"),
    };
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(
            request_id,
            json!({
                "key": entry.key,
                "value": value,
                "source": source,
                "default": default,
                "hidden": hidden_here(entry, &file),
                "computer": {
                    "name": crate::connected_computers::this_computer_name(),
                    "serverId": state.metadata.server_id,
                },
            }),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(key: &str) -> CatalogEntry {
        ghostex_settings_catalog::help::catalog()
            .settings
            .into_iter()
            .find(|entry| entry.key == key)
            .unwrap_or_else(|| panic!("expected catalog key {key}"))
    }

    #[test]
    fn peer_readable_filter_allows_normal_settings_and_blocks_secrets_and_signins() {
        for allowed in [
            "coordinatorUseV2",
            "sidebarVersion",
            "terminalFontFamily",
            "defaultAgentId",
            "sessionChatFontFamily",
        ] {
            assert!(
                is_peer_readable_setting(&find(allowed)),
                "{allowed} should be readable"
            );
        }
        for blocked in [
            "agentSignIns",
            "grokWebLogins",
            "remoteMachines",
            "remoteScreenKeys",
            "downloadProxyUrl",
            "chatStatusLineCommand",
            "customSessionTitleGenerationCommand",
            "customDefaultEditorCommand",
            "globalWorktreeCommand",
            "homeSecretFolders",
            "grokWebStartPage",
            "customViews",
            "hotkeys",
            "workspaceLinearApiKey",
            "slackSecrets",
            "voiceAgentOpenaiKey",
        ] {
            assert!(
                !is_peer_readable_setting(&find(blocked)),
                "{blocked} must be refused"
            );
        }
    }
}
