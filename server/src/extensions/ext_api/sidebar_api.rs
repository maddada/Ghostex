//! Custom sidebar read and organization endpoints under `/api/ext/v1`:
//! - `GET /api/ext/v1/spaces` (`spaces.read`)
//! - `GET /api/ext/v1/inbox` (`inbox.read`, counts only — never approval/secret payloads)
//! - `GET /api/ext/v1/usage` (`usage.read`, provider usage percentages/resets only — never emails/tokens)
//! - `POST /api/ext/v1/sessions/pin` (`sessions.manage`)
//! - `POST /api/ext/v1/sessions/rename` (`sessions.manage`)
//! - `POST /api/ext/v1/sessions/park` (`sessions.manage`)
//!
//! Closing, deleting, changing permission levels, pairing, and approvals stay strictly outside
//! the extension API (CDXC:Extensions 2026-12-30).

use serde_json::{json, Map, Value};

use super::super::{ExtensionError, ExtensionPermission, SidebarExtension};
use crate::server::{
    presentation_delta::{presentation_write, queue_session_change, session_change_committed},
    AppState,
};

const MAX_SESSION_TITLE_CHARS: usize = 200;

/// `GET /api/ext/v1/spaces` (`spaces.read`): this computer's Spaces and which projects belong to
/// each Space (both direct `memberProjectIds` and projects inherited from `memberCollectionIds`).
pub(super) fn read_spaces(
    state: &AppState,
    extension: &SidebarExtension,
) -> Result<Value, ExtensionError> {
    super::require_permission(extension, ExtensionPermission::SpacesRead)?;
    let db = crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| ExtensionError::internal(format!("Could not open database: {error}")))?;
    let enabled = crate::sidebar_spaces::read_sidebar_spaces_enabled(&state.paths);
    let raw = crate::sidebar_spaces::read_sidebar_spaces(&db).map_err(|error| {
        ExtensionError::internal(format!("Could not read Spaces: {}", error.message))
    })?;
    let collections = crate::sidebar_project_collections::read_sidebar_project_collections(&db)
        .map_err(|error| {
            ExtensionError::internal(format!(
                "Could not read project collections: {}",
                error.message
            ))
        })?;
    Ok(project_spaces(enabled, &raw, &collections))
}

fn project_spaces(enabled: bool, raw: &Value, collections_state: &Value) -> Value {
    let active_space_id = raw
        .get("activeSpaceId")
        .and_then(Value::as_str)
        .map(str::to_string);
    let order: Vec<String> = raw
        .get("order")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let collections_map = collections_state
        .get("collections")
        .and_then(Value::as_object);
    let spaces_map = raw.get("spaces").and_then(Value::as_object);
    let mut spaces = Vec::new();
    if let Some(map) = spaces_map {
        let mut seen = std::collections::BTreeSet::new();
        for id in order.iter().chain(map.keys()) {
            if !seen.insert(id.as_str()) {
                continue;
            }
            let Some(space) = map.get(id).and_then(Value::as_object) else {
                continue;
            };
            if space.get("hidden").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let mut project_ids: Vec<String> = Vec::new();
            let mut seen_projects = std::collections::HashSet::new();
            let mut push_project = |project_id: &str| {
                if seen_projects.insert(project_id.to_string()) {
                    project_ids.push(project_id.to_string());
                }
            };
            for field in ["memberProjectIds", "projectIds"] {
                if let Some(items) = space.get(field).and_then(Value::as_array) {
                    for project_id in items.iter().filter_map(Value::as_str) {
                        push_project(project_id);
                    }
                }
            }
            if let Some(collection_ids) = space.get("memberCollectionIds").and_then(Value::as_array)
            {
                for collection_id in collection_ids.iter().filter_map(Value::as_str) {
                    if let Some(items) = collections_map
                        .and_then(|collections| collections.get(collection_id))
                        .and_then(|collection| collection.get("projectIds"))
                        .and_then(Value::as_array)
                    {
                        for project_id in items.iter().filter_map(Value::as_str) {
                            push_project(project_id);
                        }
                    }
                }
            }
            spaces.push(json!({
                "id": id,
                "name": space.get("name").and_then(Value::as_str).unwrap_or(id.as_str()),
                "icon": space.get("icon").and_then(Value::as_str),
                "color": space.get("color").and_then(Value::as_str),
                "projectIds": project_ids,
                "muted": space.get("muted").and_then(Value::as_bool).unwrap_or(false),
            }));
        }
    }
    json!({
        "ok": true,
        "enabled": enabled,
        "activeSpaceId": active_space_id,
        "spaces": spaces,
    })
}

/// `GET /api/ext/v1/inbox` (`inbox.read`): Inbox counts only (never approval payloads,
/// questions, secret requests, or chat text).
pub(super) async fn read_inbox(
    state: &AppState,
    extension: &SidebarExtension,
) -> Result<Value, ExtensionError> {
    super::require_permission(extension, ExtensionPermission::InboxRead)?;
    let list = crate::inbox_list::wanted(state)
        .await
        .map_err(|error| ExtensionError::internal(format!("Could not read Inbox: {error}")))?;
    Ok(project_inbox_counts(&list))
}

fn project_inbox_counts(list: &Value) -> Value {
    let count = list.get("count").and_then(Value::as_u64).unwrap_or(0);
    let projects: Vec<Value> = list
        .get("projects")
        .and_then(Value::as_array)
        .map(|projects| {
            projects
                .iter()
                .filter_map(|project| {
                    let project_id = project.get("projectId")?.as_str()?;
                    let pings = project
                        .get("pings")
                        .and_then(Value::as_array)
                        .map(|items| items.len() as u64)
                        .unwrap_or(0);
                    let finished = project
                        .get("finished")
                        .and_then(Value::as_array)
                        .map(|items| items.len() as u64)
                        .unwrap_or(0);
                    let snoozed = project
                        .get("snoozed")
                        .and_then(Value::as_array)
                        .map(|items| items.len() as u64)
                        .unwrap_or(0);
                    Some(json!({
                        "projectId": project_id,
                        "pings": pings,
                        "finished": finished,
                        "snoozed": snoozed,
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "ok": true,
        "count": count,
        "projects": projects,
    })
}

/// `GET /api/ext/v1/usage` (`usage.read`): cached provider usage meter percentages and reset times
/// only (never emails, account tokens, or raw credential errors).
pub(super) fn read_usage(
    state: &AppState,
    extension: &SidebarExtension,
) -> Result<Value, ExtensionError> {
    super::require_permission(extension, ExtensionPermission::UsageRead)?;
    let mut params = Map::new();
    params.insert("operation".into(), json!("titlebar"));
    params.insert("cachedOnly".into(), json!(true));
    let raw = crate::accounts::endpoint::dispatch(state, &params).map_err(|error| {
        ExtensionError::internal(format!("Could not read usage: {}", error.message))
    })?;
    Ok(project_usage_meters(&raw))
}

fn project_usage_meters(raw: &Value) -> Value {
    let mut meters = Vec::new();
    for bucket in ["accounts", "usageAccounts", "hubAccounts"] {
        let Some(entries) = raw.get(bucket).and_then(Value::as_array) else {
            continue;
        };
        for account in entries {
            if account.get("showInTitlebar").and_then(Value::as_bool) == Some(false)
                || account.get("userDisabled").and_then(Value::as_bool) == Some(true)
            {
                continue;
            }
            let provider = account
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if provider.is_empty() {
                continue;
            }
            let id = account
                .get("titlebarKey")
                .or_else(|| account.get("id"))
                .and_then(Value::as_str)
                .unwrap_or(provider);
            // Prefer short indicator/provider label; never expose raw email addresses.
            let label = account
                .get("indicator")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty() && *value != "-")
                .unwrap_or(provider);
            let status = account
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("ready");
            let stale = account
                .get("usageStale")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let windows: Vec<&Value> = account
                .get("usage")
                .and_then(Value::as_array)
                .map(|windows| {
                    windows
                        .iter()
                        .filter(|w| w.get("model").is_none_or(Value::is_null))
                        .collect()
                })
                .unwrap_or_default();
            let primary = windows.first().copied();
            let secondary = windows.get(1).copied();
            meters.push(json!({
                "id": id,
                "provider": provider,
                "label": label,
                "status": status,
                "primaryPercent": primary.and_then(|w| w.get("usedPercent")).and_then(Value::as_f64),
                "primaryResetsAt": primary.and_then(|w| w.get("resetsAt")).and_then(Value::as_str),
                "secondaryPercent": secondary.and_then(|w| w.get("usedPercent")).and_then(Value::as_f64),
                "secondaryResetsAt": secondary.and_then(|w| w.get("resetsAt")).and_then(Value::as_str),
                "stale": stale,
            }));
        }
    }
    json!({
        "ok": true,
        "meters": meters,
    })
}

fn parse_session_ref(body: &Value) -> Result<(String, String), ExtensionError> {
    let reference = body
        .get("session")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            ExtensionError::bad_request(
                "Name the session: \"session\": \"<projectId>:<sessionId>\".",
            )
        })?;
    let (project_id, session_id) = reference
        .split_once(':')
        .ok_or_else(|| ExtensionError::bad_request("session must be <projectId>:<sessionId>."))?;
    if project_id.is_empty() || session_id.is_empty() {
        return Err(ExtensionError::bad_request(
            "session must be <projectId>:<sessionId>.",
        ));
    }
    Ok((project_id.to_string(), session_id.to_string()))
}

/// Applies one tightly-scoped session metadata update (`isPinned`, `title`, or `isParked`) on
/// behalf of an extension with `sessions.manage`. Never touches approval levels, folders, GBot
/// markers, or deletion.
fn update_session_field(
    state: &AppState,
    extension: &SidebarExtension,
    project_id: &str,
    session_id: &str,
    patch: Map<String, Value>,
    check_thread_shelf: bool,
) -> Result<Value, ExtensionError> {
    super::require_permission(extension, ExtensionPermission::SessionsManage)?;
    let db = crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| ExtensionError::internal(format!("Could not open database: {error}")))?;
    let repository = crate::domain::DomainRepository::new(&db, &state.metadata.server_id);
    let Some(current_session) = repository
        .get_session(project_id, session_id)
        .map_err(|error| ExtensionError::internal(format!("Could not read session: {error}")))?
    else {
        return Err(ExtensionError::not_found(format!(
            "No session {project_id}:{session_id}."
        )));
    };
    let mut params = Map::new();
    params.insert("projectId".into(), json!(project_id));
    params.insert("sessionId".into(), json!(session_id));
    let setting_title = patch.contains_key("title");
    params.extend(patch);
    if setting_title {
        let mut runtime = current_session
            .get("runtimeSettings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        runtime.insert("titleSource".to_string(), json!("user"));
        params.insert("runtimeSettings".into(), Value::Object(runtime));
    }
    if check_thread_shelf {
        crate::coordinators::refuse_shelving_thread(&db, &params)
            .map_err(|error| ExtensionError::bad_request(error.message))?;
    }
    let session = presentation_write(state, &db, |events| {
        let updated = repository.update_session(&params)?;
        queue_session_change(events, &repository, project_id, session_id)?;
        Ok(updated)
    })
    .map_err(|error| {
        ExtensionError::internal(format!("Could not update session: {}", error.message))
    })?;
    session_change_committed(state, &repository, project_id, session_id);
    Ok(json!({
        "ok": true,
        "session": format!("{project_id}:{session_id}"),
        "isPinned": session.get("isPinned").and_then(Value::as_bool).unwrap_or(false),
        "isParked": session.get("isParked").and_then(Value::as_bool).unwrap_or(false),
        "title": session.get("title").and_then(Value::as_str).unwrap_or_default(),
    }))
}

/// `POST /api/ext/v1/sessions/pin` `{ session, pinned }` (`sessions.manage`).
pub(super) fn pin_session(
    state: &AppState,
    extension: &SidebarExtension,
    body: &Value,
) -> Result<Value, ExtensionError> {
    let (project_id, session_id) = parse_session_ref(body)?;
    let pinned = body
        .get("pinned")
        .and_then(Value::as_bool)
        .ok_or_else(|| ExtensionError::bad_request("Set \"pinned\": true or false."))?;
    let mut patch = Map::new();
    patch.insert("isPinned".into(), json!(pinned));
    update_session_field(state, extension, &project_id, &session_id, patch, false)
}

/// `POST /api/ext/v1/sessions/rename` `{ session, title }` (`sessions.manage`).
pub(super) fn rename_session(
    state: &AppState,
    extension: &SidebarExtension,
    body: &Value,
) -> Result<Value, ExtensionError> {
    let (project_id, session_id) = parse_session_ref(body)?;
    let title = body
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.chars().count() <= MAX_SESSION_TITLE_CHARS)
        .ok_or_else(|| {
            ExtensionError::bad_request(format!(
                "title must be 1 to {MAX_SESSION_TITLE_CHARS} characters."
            ))
        })?;
    let mut patch = Map::new();
    patch.insert("title".into(), json!(title));
    update_session_field(state, extension, &project_id, &session_id, patch, false)
}

/// `POST /api/ext/v1/sessions/park` `{ session, parked }` (`sessions.manage`).
pub(super) fn park_session(
    state: &AppState,
    extension: &SidebarExtension,
    body: &Value,
) -> Result<Value, ExtensionError> {
    let (project_id, session_id) = parse_session_ref(body)?;
    let parked = body
        .get("parked")
        .and_then(Value::as_bool)
        .ok_or_else(|| ExtensionError::bad_request("Set \"parked\": true or false."))?;
    let mut patch = Map::new();
    patch.insert("isParked".into(), json!(parked));
    update_session_field(state, extension, &project_id, &session_id, patch, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extensions::{is_valid_allowed_host, sidebar_page_csp};

    #[test]
    fn allowed_hosts_validation_and_csp_are_strict() {
        assert!(is_valid_allowed_host("https://api.example.com"));
        assert!(is_valid_allowed_host("https://api.example.com:8443"));
        assert!(!is_valid_allowed_host("http://api.example.com"));
        assert!(!is_valid_allowed_host("https://*.example.com"));
        assert!(!is_valid_allowed_host("https://api.example.com/path"));
        assert!(!is_valid_allowed_host("https://api.example.com/"));
        assert!(!is_valid_allowed_host("https://user@api.example.com"));
        assert!(!is_valid_allowed_host(
            "https://api.example.com; script-src *"
        ));

        let empty_csp = sidebar_page_csp(&[]);
        assert!(empty_csp.contains("connect-src 'self';"));
        assert!(empty_csp.contains("worker-src 'self';"));
        assert!(empty_csp.contains("frame-src 'none'"));
        assert!(empty_csp.contains("frame-ancestors 'none'"));
        assert!(empty_csp.contains("object-src 'none'"));

        let with_host = sidebar_page_csp(&[
            "https://api.example.com".to_string(),
            "http://evil.invalid".to_string(),
        ]);
        assert!(with_host.contains("connect-src 'self' https://api.example.com;"));
        assert!(!with_host.contains("evil.invalid"));
    }

    #[test]
    fn spaces_projection_expands_collection_projects() {
        let raw_spaces = json!({
            "order": ["sp-work"],
            "spaces": {
                "sp-work": {
                    "name": "Work",
                    "icon": "briefcase",
                    "color": "#7c6df2",
                    "memberProjectIds": ["P-direct"],
                    "memberCollectionIds": ["col-1"],
                    "muted": false
                }
            }
        });
        let collections = json!({
            "collections": {
                "col-1": {
                    "title": "Backend",
                    "projectIds": ["P-grouped-1", "P-grouped-2", "P-direct"]
                }
            }
        });
        let projected = project_spaces(true, &raw_spaces, &collections);
        assert_eq!(projected["enabled"], true);
        let project_ids = projected["spaces"][0]["projectIds"].as_array().unwrap();
        assert_eq!(
            project_ids,
            &vec![
                json!("P-direct"),
                json!("P-grouped-1"),
                json!("P-grouped-2")
            ]
        );
    }

    #[test]
    fn inbox_projection_exposes_counts_only() {
        let raw = json!({
            "count": 3,
            "projects": [{
                "projectId": "P1",
                "pings": [{"id": "approval-secret", "detail": "sensitive"}],
                "finished": [{"id": "f1"}, {"id": "f2"}],
                "snoozed": []
            }]
        });
        let projected = project_inbox_counts(&raw);
        assert_eq!(projected["count"], 3);
        assert_eq!(projected["projects"][0]["projectId"], "P1");
        assert_eq!(projected["projects"][0]["pings"], 1);
        assert_eq!(projected["projects"][0]["finished"], 2);
        assert_eq!(projected["projects"][0]["snoozed"], 0);
        assert!(!projected.to_string().contains("sensitive"));
    }

    #[test]
    fn usage_projection_strips_emails_and_hidden_accounts() {
        let raw = json!({
            "accounts": [
                {
                    "titlebarKey": "claude:1",
                    "provider": "claude",
                    "indicator": "C1",
                    "email": "private@example.com",
                    "status": "ready",
                    "showInTitlebar": true,
                    "usage": [
                        {"usedPercent": 42.0, "resetsAt": "2026-12-30T22:00:00Z"},
                        {"usedPercent": 15.0, "resetsAt": "2027-01-04T00:00:00Z"}
                    ]
                },
                {
                    "titlebarKey": "codex:hidden",
                    "provider": "codex",
                    "showInTitlebar": false
                }
            ]
        });
        let projected = project_usage_meters(&raw);
        let meters = projected["meters"].as_array().unwrap();
        assert_eq!(meters.len(), 1);
        assert_eq!(meters[0]["provider"], "claude");
        assert_eq!(meters[0]["label"], "C1");
        assert_eq!(meters[0]["primaryPercent"], 42.0);
        assert_eq!(meters[0]["secondaryPercent"], 15.0);
        assert!(!projected.to_string().contains("private@example.com"));
    }
}
