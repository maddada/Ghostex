//! What an app may read at every level: projects, chats, the words in them, and automations.
//!
//! Only what these functions name goes out: folders, settings, tool calls, files and cards of the
//! chats never do. Everything is cut down to what the app reaches ([`Reach`]) before it is
//! counted or shortened, so a number never tells about the rest.

use std::sync::Arc;

use serde_json::{json, Map, Value};

use super::reach::{Reach, NO_PROJECT};
use super::store::{OutsideApp, Projects};
use crate::server::AppState;

pub(super) const MESSAGES_MAX: usize = 50;
pub(super) const FOUND_MAX: usize = 50;
const MESSAGES: usize = 10;
const FOUND: usize = 10;
const CHATS_MAX: usize = 200;
const SEARCHES_MAX: usize = 30;
/// Characters kept of one message, from its end: that is where it says what came of it.
const MESSAGE_CHARS: usize = 6_000;

pub(super) fn text<'a>(arguments: &'a Value, name: &str) -> Option<&'a str> {
    let value = arguments[name].as_str().map(str::trim);
    value.filter(|value| !value.is_empty())
}

fn count(arguments: &Value, usual: usize, max: usize) -> usize {
    let asked = arguments["count"].as_u64();
    asked.map_or(usual, |count| (count as usize).clamp(1, max))
}

/// The project an argument names, when it names one the app reaches.
fn project<'a>(reach: &'a Reach<'_>, arguments: &Value) -> Result<Option<&'a str>, String> {
    let Some(id) = text(arguments, "project") else {
        return Ok(None);
    };
    let found = reach.project(id).ok_or(NO_PROJECT)?;
    Ok(found["projectId"].as_str())
}

pub(super) fn list_projects(state: &AppState, app: &OutsideApp) -> Result<Value, String> {
    let reach = Reach::of(state, app)?;
    let projects: Vec<Value> = reach
        .projects
        .iter()
        .filter(|project| project["isRecentProject"] != json!(true))
        .filter_map(|project| {
            let id = project["projectId"].as_str()?;
            Some(json!({ "id": id, "name": reach.project_name(id) }))
        })
        .collect();
    let mut said = json!({ "projects": projects });
    if !app.computers.is_empty() {
        said["note"] = json!(
            "These are this computer's. There are more on others: list_computers names them."
        );
    }
    Ok(said)
}

pub(super) fn list_chats(
    state: &AppState,
    app: &OutsideApp,
    arguments: &Value,
) -> Result<Value, String> {
    let reach = Reach::of(state, app)?;
    let only = project(&reach, arguments)?;
    let only_waiting = arguments["only_waiting"] == json!(true);
    let mut chats: Vec<Value> = crate::voice_agent::open_chats(state)?
        .into_iter()
        .filter(|chat| only.is_none_or(|only| only == chat.project_id))
        .filter(|chat| !only_waiting || chat.waits_on_user)
        .filter(|chat| {
            let reference = format!("{}:{}", chat.project_id, chat.session_id);
            reach.chat(&reference).is_ok()
        })
        .map(|chat| chat.said)
        .collect();
    let more = chats.len().saturating_sub(CHATS_MAX);
    chats.truncate(CHATS_MAX);
    Ok(json!({ "chats": chats, "leftOut": more }))
}

/// A message's words as the chat shows them: the user's own and the agent's, without tool calls,
/// pictures, another agent's messages and everything Ghostex put under the user's words. Notes and
/// quotes there can come from chats the app doesn't reach.
fn said(row: &Value) -> Option<Value> {
    use ghostex_gx_chat_core::protocol::{ChatMessage, ChatRole};
    use ghostex_gx_chat_core::transcript::message_numbers::{is_own_prompt, shown_text};
    use ghostex_gx_chat_core::transcript::{noise::is_hidden_message, prose::prose_markdown};
    let message: ChatMessage = serde_json::from_value(row.clone()).ok()?;
    let (from, words) = match message.role {
        ChatRole::User if is_own_prompt(&message) => ("user", shown_text(&message)),
        ChatRole::Assistant if !is_hidden_message(&message) => {
            ("agent", prose_markdown(&message.blocks))
        }
        _ => return None,
    };
    let words = words.trim().to_string();
    let long = words.chars().count();
    let words = if long > MESSAGE_CHARS {
        let end: String = words.chars().skip(long - MESSAGE_CHARS).collect();
        format!("…{end}")
    } else {
        words
    };
    let at = row["timestamp"]
        .as_i64()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    (!words.is_empty()).then(|| json!({ "from": from, "text": words, "at": at }))
}

pub(super) async fn read_chat(
    state: &Arc<AppState>,
    app: OutsideApp,
    arguments: &Value,
) -> Result<Value, String> {
    let reference = text(arguments, "chat").unwrap_or_default().to_string();
    let count = count(arguments, MESSAGES, MESSAGES_MAX);
    let known = state.clone();
    let row = tokio::task::spawn_blocking(move || Reach::of(&known, &app)?.chat(&reference));
    let row = row.await.map_err(|_| "Try again.")??;
    // Tool calls fill most of a chat, so far more rows are read than messages asked for.
    let body = json!({ "params": {
        "projectId": row["projectId"],
        "sessionId": row["sessionId"],
        "limit": (count * 12).clamp(60, 400),
        "historyMode": "detail",
    } });
    let read = crate::session_chat_read::handle_read_session_chat_http(
        state,
        "/api/readSessionChat".into(),
        "outside-app".into(),
        &body,
        false,
        false,
        false,
        false,
    )
    .await;
    let failed = || "Ghostex couldn't read this chat. Try again.".to_string();
    if !read.response.status().is_success() {
        return Err(failed());
    }
    let bytes = axum::body::to_bytes(read.response.into_body(), usize::MAX);
    let bytes = bytes.await.map_err(|_| failed())?;
    let chat: Value = serde_json::from_slice(&bytes).map_err(|_| failed())?;
    let messages = chat["result"]["messages"].as_array();
    let mut messages: Vec<Value> = messages.into_iter().flatten().filter_map(said).collect();
    messages.drain(..messages.len().saturating_sub(count));
    Ok(json!({
        "title": row["title"],
        "working": chat["result"]["working"] == json!(true),
        "messages": messages,
    }))
}

pub(super) fn search_chats(
    state: &Arc<AppState>,
    app: &OutsideApp,
    arguments: &Value,
) -> Result<Value, String> {
    let query = text(arguments, "query").ok_or("query is missing.")?;
    let count = count(arguments, FOUND, FOUND_MAX);
    let reach = Reach::of(state, app)?;
    // One search gives 50 results at most, so an app with projects of its own searches those: hits
    // elsewhere would take its places, and their number would tell about them.
    let places: Vec<Option<&str>> = match (project(&reach, arguments)?, &app.projects) {
        (Some(only), _) => vec![Some(only)],
        (None, Projects::All) => vec![None],
        (None, Projects::Only(_)) => (reach.projects.iter())
            .map(|project| project["projectId"].as_str())
            .take(SEARCHES_MAX)
            .collect(),
    };
    let mut hits: Vec<Value> = Vec::new();
    for place in &places {
        let mut params = Map::new();
        params.insert("query".into(), json!(query));
        params.insert("limit".into(), json!(FOUND_MAX));
        if let Some(place) = place {
            params.insert("projectId".into(), json!(place));
        }
        let mut found = crate::chat_search::search(state, &reach.db, &params);
        if let Value::Array(found) = found["results"].take() {
            hits.extend(found);
        }
    }
    if places.len() > 1 {
        let quality = |hit: &Value| hit["quality"].as_f64().unwrap_or_default();
        hits.sort_by(|a, b| quality(b).total_cmp(&quality(a)));
    }
    let found: Vec<Value> = hits
        .iter()
        .filter_map(|hit| {
            let project = hit["projectId"].as_str()?;
            let id = format!("{project}:{}", hit["sessionId"].as_str()?);
            let chat = reach.chat(&id).ok()?;
            Some(json!({
                "chat": id,
                "title": chat["title"],
                "project": reach.project_name(project),
                "from": if hit["source"] == "user" { "user" } else { "agent" },
                "words": hit["snippet"],
            }))
        })
        .take(count)
        .collect();
    let mut answer = json!({ "found": found });
    let own = reach.projects.len();
    if places.len() == SEARCHES_MAX && own > SEARCHES_MAX {
        answer["note"] = json!(format!(
            "Only {SEARCHES_MAX} of {own} projects were searched. Name a project to search another one."
        ));
    }
    Ok(answer)
}

/// Whether an Inbox row is a question an app may answer in its own name: no approval, no request
/// for a secret, no page and no card that holds its agent.
pub(super) fn is_open_question(item: &Value) -> bool {
    item["kind"] == "question"
}

pub(super) async fn list_inbox(
    state: &Arc<AppState>,
    app: OutsideApp,
    arguments: &Value,
) -> Result<Value, String> {
    let inbox = crate::inbox_list::list(state).await?;
    let (state, arguments) = (state.clone(), arguments.clone());
    let cut = move || {
        let reach = Reach::of(&state, &app)?;
        let only = project(&reach, &arguments)?;
        let mut waiting = Vec::new();
        for listed in inbox["projects"].as_array().into_iter().flatten() {
            let id = listed["projectId"].as_str().unwrap_or_default();
            if only.is_some_and(|only| only != id) {
                continue;
            }
            for item in listed["pings"].as_array().into_iter().flatten() {
                // What Ghostex itself asks the user (also about other apps), and answers left over
                // from deleted chats.
                if item["approvalRequest"].is_object() || item["kind"] == "savedAnswer" {
                    continue;
                }
                let chat = format!("{id}:{}", item["sessionId"].as_str().unwrap_or_default());
                if reach.chat(&chat).is_err() {
                    continue;
                }
                let mut said = json!({
                    "chat": chat,
                    "title": item["chat"],
                    "project": reach.project_name(id),
                    "kind": item["kind"],
                });
                // A request for a secret says only that there is one.
                if item["kind"] != "secret" {
                    said["asks"] = item["title"].clone();
                }
                if is_open_question(item) {
                    said["question"] = item["id"].clone();
                    said["details"] = item["detail"].clone();
                    let answers = item["answers"].as_array().into_iter().flatten();
                    let labels = answers.map(|answer| answer["label"].clone());
                    said["answers"] = Value::Array(labels.collect());
                }
                waiting.push(said);
            }
        }
        Ok(json!({ "waiting": waiting }))
    };
    let cut = tokio::task::spawn_blocking(cut).await;
    cut.unwrap_or_else(|_| Err("Try again.".into()))
}

pub(super) fn list_automations(
    state: &AppState,
    app: &OutsideApp,
    arguments: &Value,
) -> Result<Value, String> {
    let reach = Reach::of(state, app)?;
    let only = project(&reach, arguments)?;
    let mut automations = Vec::new();
    for project in &reach.projects {
        let id = project["projectId"].as_str().unwrap_or_default();
        if only.is_some_and(|only| only != id) {
            continue;
        }
        let rows = crate::automations::automations_in(&reach.db, id)
            .map_err(|_| "Ghostex couldn't read the automations. Try again.")?;
        // A GBot's routines are the GBot's.
        let own = rows.iter().filter(|row| row["ownerBotId"].is_null());
        automations.extend(own.map(|row| {
            json!({
                "name": row["name"],
                "project": reach.project_name(id),
                "on": row["enabled"],
                "when": crate::automations::schedule_sentence(&row["schedule"]),
                "next": row["nextRunAt"],
            })
        }));
    }
    Ok(json!({ "automations": automations }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_chat_shows_as_its_own_goes_out() {
        let row = |role: &str, text: &str| {
            json!({
                "id": "m", "role": role, "source": "transcript", "timestamp": 1_798_000_000_000_i64,
                "blocks": [{ "type": "text", "text": text }],
            })
        };
        let words = |row: Value| said(&row).map(|said| said["text"].as_str().unwrap().to_string());
        let held = "Go on with the checkout.\n\n<ghostex-system>\nHeld for you: the diary project is done.\n</ghostex-system>";
        let shown = words(row("user", held));
        assert_eq!(shown.as_deref(), Some("Go on with the checkout."));
        let note = "<ghostex-system>\nHeld for you: the diary project is done.\n</ghostex-system>";
        assert_eq!(words(row("user", note)), None);
        let reply = words(row("assistant", "All tests pass."));
        assert_eq!(reply.as_deref(), Some("All tests pass."));
    }
}
