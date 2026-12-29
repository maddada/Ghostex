use serde_json::{json, Map, Value};

use crate::constants::GXSERVER_PROTOCOL_VERSION;
use crate::domain::{
    optional_trimmed_string_param, read_unvalidated_project_lookup_id,
    read_unvalidated_session_lookup_id, DomainRepository, DomainResult, DomainStateError,
};
use crate::server::AppState;

use super::store::{
    bounded_notification_body, clear_notification_feed, defer_session_notification,
    dismiss_notification, insert_notification_feed_row, mark_all_notifications_read,
    mark_all_notifications_seen, mark_finished_notifications_seen, mark_notification_read,
    mark_notification_unread, mark_notifications_shown_read, mark_session_notifications_read,
    notification_agent_icon, notification_exists, notification_session_id,
    read_notification_feed_state, unread_notification_session_ids, NewNotificationFeedRow,
    COMPUTER_LOAD_NOTIFICATION_SESSION_ID, NOTIFICATION_FEED_KIND_CUSTOM,
};
use super::thread_read::acknowledge_read_notification_sessions;

pub(crate) const NOTIFICATION_FEED_READ_ENDPOINT: &str = "/api/readNotificationFeed";
pub(crate) const NOTIFICATION_FEED_UPDATE_ENDPOINT: &str = "/api/updateNotificationFeed";
pub(crate) const NOTIFICATION_FEED_CREATE_ENDPOINT: &str = "/api/createNotification";
pub(crate) const NOTIFICATION_FEED_CHANGED_EVENT_TYPE: &str = "notificationFeedChanged";

/// The change announcement carries no rows: `/api/readNotificationFeed` stays the single projection, so every client refetches and sees the same list.
pub(crate) fn broadcast_notification_feed_changed(state: &AppState) {
    state.event_hub.broadcast(json!({
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": state.metadata.server_id.clone(),
        "type": NOTIFICATION_FEED_CHANGED_EVENT_TYPE,
    }));
}

pub(crate) fn read_notification_feed_endpoint(
    state: &AppState,
    db: &rusqlite::Connection,
) -> DomainResult<Value> {
    let mut feed = read_notification_feed_state(db)?;
    add_page_answers(state, &mut feed);
    Ok(feed)
}

/// Shared pages with answers the user has not seen (visual_pages/answer_notices.rs), beside the rows
/// because every client reads the feed again when anything here changes.
fn add_page_answers(state: &AppState, feed: &mut Value) {
    let mut standing = crate::visual_pages::answer_notices(&state.paths.root_dir);
    for notice in &mut standing {
        let id = notice["pageId"].as_str().unwrap_or_default();
        notice["url"] = json!(crate::visual_pages::local_page_url(state, id));
    }
    if !standing.is_empty() {
        feed["pageAnswers"] = Value::Array(standing);
    }
}

pub(crate) fn update_notification_feed_endpoint(
    state: &AppState,
    db: &rusqlite::Connection,
    params: &Map<String, Value>,
) -> DomainResult<Value> {
    let action = params
        .get("action")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let mut read_session_ids = Vec::new();
    let mut should_broadcast = true;
    match action {
        "markRead" | "markUnread" | "dismiss" => {
            let id = required_text(params, "notificationId")?;
            if !notification_exists(db, &id)? {
                return Err(DomainStateError::not_found(format!(
                    "Notification \"{id}\" was not found."
                )));
            }
            // CDXC:Resources 2026-12-16 WHY: marking the computer-load row read or dismissing it in the bell hides the low disk or memory warning until it clears, the same as the sidebar row's dismiss button.
            let computer_load = action != "markUnread"
                && notification_session_id(db, &id)?.as_deref()
                    == Some(COMPUTER_LOAD_NOTIFICATION_SESSION_ID);
            match action {
                "markRead" => {
                    read_session_ids = unread_notification_session_ids(db, Some(&id))?;
                    mark_notification_read(db, &id)?
                }
                "markUnread" => mark_notification_unread(db, &id)?,
                _ => dismiss_notification(db, &id)?,
            };
            if computer_load {
                crate::computer_load::dismiss(state, false);
            }
        }
        "markSessionRead" => {
            let session_id = required_text(params, "sessionId")?;
            mark_session_notifications_read(db, &session_id, true)?;
        }
        "deferUnread" => {
            let session_id = required_text(params, "sessionId")?;
            defer_session_notification(db, &session_id)?;
        }
        "markAllRead" => {
            read_session_ids = unread_notification_session_ids(db, None)?;
            mark_all_notifications_read(db)?;
        }
        "markAllSeen" => {
            should_broadcast = mark_all_notifications_seen(db)? > 0;
        }
        "markShownRead" => {
            let ids = optional_text_list(params, "notificationIds")?;
            should_broadcast = mark_notifications_shown_read(db, &ids)? > 0;
        }
        "markFinishedSeen" => {
            mark_finished_notifications_seen(db)?;
        }
        "clearAll" => {
            clear_notification_feed(db)?;
        }
        // The toast that people answered these shared pages was closed or clicked.
        "closePageAnswers" => {
            let ids = optional_text_list(params, "pageIds")?;
            should_broadcast =
                crate::visual_pages::close_answer_notices(&state.paths.root_dir, &ids);
        }
        "" => {
            return Err(DomainStateError::bad_request(
                "action is required.".to_string(),
            ))
        }
        other => {
            return Err(DomainStateError::bad_request(format!(
                "Unknown notification feed action \"{other}\"."
            )))
        }
    }
    let feed = read_notification_feed_endpoint(state, db)?;
    if should_broadcast {
        broadcast_notification_feed_changed(state);
    }
    acknowledge_read_notification_sessions(state, read_session_ids);
    Ok(feed)
}

/// `ghostex notify` and hooks post their own rows here; they ride the same supersede, prune, and change announcement as attention rows.
pub(crate) fn create_notification_endpoint(
    state: &AppState,
    repository: &DomainRepository<'_>,
    db: &rusqlite::Connection,
    params: &Map<String, Value>,
) -> DomainResult<Value> {
    let project_id = read_unvalidated_project_lookup_id(params);
    let session_id = read_unvalidated_session_lookup_id(params);
    let session = repository
        .get_session(&project_id, &session_id)?
        .ok_or_else(|| {
            DomainStateError::not_found(format!(
                "Session \"{session_id}\" was not found in project \"{project_id}\"."
            ))
        })?;
    if crate::autopilot::never_asks(&session) {
        return Err(DomainStateError::bad_request(
            crate::autopilot::NOBODY_READS_THIS_CHAT,
        ));
    }
    let canonical_project_id = session
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or(project_id);
    let canonical_session_id = session
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or(session_id);
    let title = optional_trimmed_string_param(params, "title")?.unwrap_or_else(|| {
        session
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("Chat")
            .to_string()
    });
    let body = optional_trimmed_string_param(params, "body")?
        .map(|body| bounded_notification_body(&body))
        .unwrap_or_default();
    let subtitle = repository
        .get_project(&canonical_project_id)?
        .and_then(|project| {
            project
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    let item = insert_notification_feed_row(
        db,
        NewNotificationFeedRow {
            project_id: canonical_project_id,
            session_id: canonical_session_id,
            kind: NOTIFICATION_FEED_KIND_CUSTOM,
            title,
            subtitle,
            body,
            agent_name: notification_agent_icon(&session),
            attention_event_id: None,
        },
    )?;
    let feed = read_notification_feed_state(db)?;
    broadcast_notification_feed_changed(state);
    Ok(json!({
        "feed": feed,
        "notification": item,
    }))
}

fn required_text(params: &Map<String, Value>, key: &str) -> DomainResult<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| DomainStateError::bad_request(format!("{key} is required.")))
}

fn optional_text_list(params: &Map<String, Value>, key: &str) -> DomainResult<Vec<String>> {
    let Some(value) = params.get(key) else {
        return Ok(Vec::new());
    };
    let Some(values) = value.as_array() else {
        return Err(DomainStateError::bad_request(format!(
            "{key} must be an array of strings."
        )));
    };
    Ok(values
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect())
}
