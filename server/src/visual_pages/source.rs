//! Refreshing a published page from the HTML file it came from: `ghostex show` hands gxserver the
//! file's path (publish.rs), the desktop's page window asks here whether the file changed while
//! the page is open, and on the reader's click the file is prepared again (local images inlined,
//! theme added, as `ghostex show` does) and replaces the page under the same address, so its card,
//! answers and draft stay with it.
//!
//! CDXC:SessionChat 2026-10-22 SEE-ALSO:
//! The user's decision is on apps/desktop/src/app/window/visual_page_modal/source.rs, which asks and shows the refresh button.

use std::{fs, path::Path};

use axum::http::StatusCode;
use serde_json::{json, Value};

use crate::{
    domain::{read_domain_rpc_params, DomainStateError},
    protocol::rpc_success,
    server::{domain_error_response, routed_json, AppState, RoutedResponse},
};

use super::{
    prepare::{page_too_large, prepare_page},
    store::{
        is_page_id, read_record, read_record_shared, replace_page_html, source_modified_ms,
        StoreAnswersError, VISUAL_PAGE_MAX_BYTES,
    },
};

pub(crate) const READ_VISUAL_PAGE_SOURCE_ENDPOINT: &str = "/api/readVisualPageSource";
pub(crate) const REFRESH_VISUAL_PAGE_ENDPOINT: &str = "/api/refreshVisualPage";

/// The file the page was published from and its modification time, in one `stat`.
fn source_file_modified_ms(record: &Value) -> Option<(&str, Option<u64>)> {
    let raw = record.get("sourcePath").and_then(Value::as_str)?;
    let path = Path::new(raw);
    if !path.is_absolute() {
        return None;
    }
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let modified = metadata
        .modified()
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok());
    Some((raw, modified))
}

fn page_id_param(body: &Value) -> Result<String, DomainStateError> {
    let params = read_domain_rpc_params(body)?;
    params
        .get("pageId")
        .and_then(Value::as_str)
        .filter(|id| is_page_id(id))
        .map(str::to_string)
        .ok_or_else(|| DomainStateError::bad_request("This call requires pageId."))
}

/// The chat that sent a page: the worker a coordinator's chat got it from (`fromThread`), with what
/// opens its chat, else the chat that published it. `None` when that chat is gone from this computer;
/// one on another computer goes by the name it had when it sent the page.
fn page_sender(state: &AppState, record: &Value, project: &str, session: &str) -> Option<Value> {
    let said = |session: &Value| {
        (
            crate::coordinators::session_title_of(session),
            text(session, "agentId").to_string(),
        )
    };
    let from = &record["fromThread"];
    let (from_project, from_session) = (text(from, "projectId"), text(from, "sessionId"));
    if from_project.is_empty() || from_session.is_empty() {
        let (title, agent) = said(&crate::switch_requests::lookup_session(
            state, project, session,
        )?);
        return Some(json!({ "title": title, "agent": agent }));
    }
    let server = text(from, "globalRef")
        .split(':')
        .next()
        .unwrap_or_default();
    let elsewhere = !server.is_empty() && server != state.metadata.server_id.as_str();
    let (title, agent) = if elsewhere {
        (text(from, "title").to_string(), String::new())
    } else {
        said(&crate::switch_requests::lookup_session(
            state,
            from_project,
            from_session,
        )?)
    };
    Some(json!({
        "title": title,
        "agent": agent,
        "serverId": if elsewhere { server } else { "" },
        "projectId": from_project,
        "sessionId": from_session,
    }))
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or_default()
}

/// `/api/readVisualPageSource` `{pageId}`: `{pageId, refreshable, changed, questionsLeft}`.
/// `refreshable` says the page knows its file and the file is there; `changed` that the file
/// changed since the page was published or last refreshed; `questionsLeft` that a question on it
/// has no answer yet (`questions_left_in`; added 2026-11-11, so an older gxserver leaves it out);
/// `questionsAnswered` and `questionsTotal` how many of its questions the reader's draft answers
/// and how many it asks (`page_question_counts`, null for a page with no questions; added
/// 2026-11-11 for the dock's page rows); `questionsSent` how many of them the reader sent on their
/// own while the page stays open (cards.rs; added 2026-12-23); `projectId` and `sessionId` the session that published
/// it, null for none (added 2026-11-13 for the page window's Snooze); `starred` whether the page
/// or a version of its file is starred in that session's chat, null without one (added 2026-11-16);
/// `createdAtMs` when it was published, in milliseconds since the epoch, null when its record has no
/// time (added 2026-11-25 for the page window's ⋯ menu). With `"questions": true` in the request it
/// also answers `questions`, the page's questions as the chat's answers receipt shows them
/// (`page_questions_json`; added 2026-12-21, so an older gxserver leaves it out), and with
/// `"numbers": true` `numbers`, what each section number on the page stands for (added 2026-12-26).
pub(crate) fn handle_read_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let id = match page_id_param(body) {
        Ok(id) => id,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let record = read_record_shared(&state.paths.root_dir, &id);
    let source = record.as_deref().and_then(source_file_modified_ms);
    let changed = match (source, record.as_deref()) {
        (Some((_, modified)), Some(record)) => {
            let published = record.get("sourceModifiedMs").and_then(Value::as_u64);
            published.is_some() && modified != published
        }
        _ => false,
    };
    // The record and the page's questions are read once here, not again by each field below.
    let questions = record
        .as_ref()
        .and_then(|_| super::questions::stored_page_questions(&state.paths.root_dir, &id));
    let counts = match (record.as_deref(), &questions) {
        (Some(record), Some(questions)) => super::questions::question_counts_in(record, questions),
        _ => None,
    };
    let questions_left = record.as_deref().is_some_and(|record| {
        super::questions::questions_left_in(record, questions.as_deref().map(Vec::as_slice))
    });
    let answered = record.as_deref().is_some_and(super::questions::answered_in);
    // The session that published the page, for the page window's Snooze (added 2026-11-13).
    let (project_id, session_id) = record
        .as_deref()
        .and_then(|record| record.get("sessionRef"))
        .and_then(Value::as_str)
        .map(crate::agent_hooks::probing::parse_global_session_ref)
        .unwrap_or((None, None));
    // Whether the page (or a version of its file) is starred in that session, for the page
    // window's ⋯ menu (added 2026-11-16; an older gxserver leaves it out).
    let known_source_path = record
        .as_deref()
        .and_then(|record| record.get("sourcePath"))
        .and_then(Value::as_str);
    let starred = match (&project_id, &session_id) {
        (Some(project_id), Some(session_id)) => {
            crate::session_chat_open_questions::page_starred_for_source(
                state,
                project_id,
                session_id,
                &id,
                known_source_path,
            )
        }
        _ => None,
    };
    let created_at_ms = record
        .as_deref()
        .and_then(|record| record.get("createdAt"))
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.timestamp_millis());
    let seen_only = record
        .as_deref()
        .and_then(|record| record.get("awaitsSeen"))
        .and_then(Value::as_bool)
        == Some(true)
        && counts.is_none();
    let action_info = record.as_deref().map(|record| {
        super::user_actions::page_action_info(
            &state.paths,
            state.metadata.server_id.as_str(),
            record,
            answered,
        )
    });
    // Who sent the page, for the page window's menu (added 2026-12-28).
    let sender = project_id
        .as_deref()
        .zip(session_id.as_deref())
        .and_then(|(project, session)| page_sender(state, record.as_deref()?, project, session));
    let mut answer = json!({
        "pageId": id,
        "exists": record.is_some(),
        "retired": record.as_deref().and_then(|record| record.get("retiredAt")).is_some(),
        "refreshable": source.is_some(),
        "changed": changed,
        "questionsLeft": questions_left,
        // Answered anywhere: a hidden page's pill goes (desktop `note_answered`, the
        // phone's hiddenPages.ts).
        "answered": answered,
        // `sent` or `takenBack`, for Take back answer and Put answer back in the page's menu
        // (added 2026-12-26; an older gxserver leaves it out).
        "answerState": record.as_deref().and_then(|record| {
            super::take_back::answer_state(
                record,
                questions.as_ref().is_some_and(|questions| !questions.is_empty()),
            )
        }),
        "questionsAnswered": counts.map(|(answered, _)| answered),
        "questionsTotal": counts.map(|(_, total)| total),
        "questionsSent": record.as_deref().filter(|_| !answered).map_or(0, super::cards::sent_count),
        "projectId": project_id,
        "sessionId": session_id,
        "sender": sender,
        "starred": starred,
        "createdAtMs": created_at_ms,
        "seenOnly": seen_only,
        "canAskForChanges": action_info.as_ref().is_some_and(|info| info.can_ask_for_changes),
        "canWithdraw": action_info.as_ref().is_some_and(|info| info.can_withdraw),
        "withdrawnByUser": action_info.as_ref().is_some_and(|info| info.withdrawn_by_user),
        "withdrawUndoUntilMs": action_info.as_ref().and_then(|info| info.withdraw_undo_until_ms),
        "updating": action_info.as_ref().and_then(|info| info.updating.as_ref()),
        "target": action_info.as_ref().and_then(|info| info.target.as_ref()).map(|t| t.to_json()),
        // A change request that never reached the agent, for the app's box to bring back.
        "changeUnsent": record.as_deref().and_then(super::change_send::unsent_words),
        // The chat a change request goes to, for the app's own "Ask for changes" box
        // (apps/desktop/src/app/page_change_box.rs). Only this signed-in call says it: the page's
        // own `target` has no ids (added 2026-12-24; an older gxserver leaves it out).
        "changeTarget": action_info
            .as_ref()
            .and_then(|info| info.target.as_ref())
            .filter(|target| target.can_ask_for_changes)
            .map(|target| json!({
                "serverId": target.server_id,
                "projectId": target.project_id,
                "sessionId": target.session_id,
                "sameComputer": target.server_id == state.metadata.server_id.as_str(),
            })),
    });
    let wants_questions = read_domain_rpc_params(body)
        .ok()
        .and_then(|params| params.get("questions").and_then(Value::as_bool))
        == Some(true);
    let wants_numbers = read_domain_rpc_params(body)
        .ok()
        .and_then(|params| params.get("numbers").and_then(Value::as_bool))
        == Some(true);
    if wants_numbers {
        answer["numbers"] = super::store::read_page(&state.paths.root_dir, &id)
            .map(|html| section_numbers_json(&String::from_utf8_lossy(&html)))
            .unwrap_or(Value::Null);
    }
    if wants_questions {
        answer["questions"] = page_questions_json(questions.as_deref().map(Vec::as_slice));
    }
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, answer),
    )
}

/// A page's questions for the chat's answers receipt: what each answer is keyed by, its tag and
/// title, whether it takes several picks or typed words, and each choice's label with the value
/// the page sends for it. `null` for a page that is gone.
///
/// CDXC:SessionChat 2026-12-21 WHY:
/// The answers message a page sends carries only the keys and values the agent reads (`change-box`, `open-new-version-button`), so the chat drew those as the receipt's words. Only gxserver has the page's HTML, so the chat asks for the questions here (packages/gx-chat-core/src/transcript/page_labels.rs) rather than the message carrying them, which would change what every agent reads.
fn page_questions_json(questions: Option<&[super::questions::PageQuestion]>) -> Value {
    let Some(questions) = questions else {
        return Value::Null;
    };
    Value::Array(
        questions
            .iter()
            .map(|question| {
                json!({
                    "key": question.key,
                    "tag": question.tag,
                    "title": question.title,
                    "multiple": question.multiple,
                    "text": question.text,
                    "choices": question
                        .choices
                        .iter()
                        .map(|choice| json!({"label": choice.label, "value": choice.value}))
                        .collect::<Vec<_>>(),
                })
            })
            .collect(),
    )
}

/// A page's numbered headings in reading order (section_numbers.rs).
pub(super) fn section_numbers_json(html: &str) -> Value {
    super::section_numbers(html)
        .into_iter()
        .map(|number| {
            json!({
                "number": number.number,
                "title": number.title,
                "line": number.line(),
            })
        })
        .collect()
}

/// `/api/refreshVisualPage` `{pageId}`: prepares the page's file again and serves it at the same
/// address; answers `{pageId, refreshed: true}`, or an error that says why the file could not be
/// used (gone, too large, a local image that cannot be embedded).
pub(crate) fn handle_refresh_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let id = match page_id_param(body) {
        Ok(id) => id,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let state_dir = &state.paths.root_dir;
    let Some(record) = read_record(state_dir, &id) else {
        return refused(endpoint_path, request_id, "notFound", "No such page.");
    };
    let Some(source) = record
        .get("sourcePath")
        .and_then(Value::as_str)
        .map(Path::new)
        .filter(|path| path.is_absolute() && path.is_file())
    else {
        return refused(
            endpoint_path,
            request_id,
            "badRequest",
            "The page's file is gone, so it cannot be refreshed.",
        );
    };
    // Read before the file is: an edit made while it is prepared shows as a change again.
    let modified = source_modified_ms(source);
    let prepared = fs::metadata(source)
        .map_err(|error| format!("Could not read {}: {error}", source.display()))
        .and_then(|metadata| {
            if metadata.len() > VISUAL_PAGE_MAX_BYTES as u64 {
                return Err(page_too_large(
                    usize::try_from(metadata.len()).unwrap_or(usize::MAX),
                ));
            }
            fs::read_to_string(source)
                .map_err(|error| format!("Could not read {}: {error}", source.display()))
        })
        .and_then(|html| match super::doubled_page_refusal(&html) {
            Some(refusal) => Err(refusal),
            None => prepare_page(&html, source.parent().unwrap_or(Path::new("/"))),
        });
    let prepared = match prepared {
        Ok(prepared) => prepared,
        Err(message) => return refused(endpoint_path, request_id, "badRequest", &message),
    };
    let html = super::question_numbers::numbered(
        state,
        record.get("sessionRef").and_then(Value::as_str),
        &id,
        &prepared.html,
        source,
    );
    match replace_page_html(state_dir, &id, &html, modified) {
        Ok(()) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, json!({ "pageId": id, "refreshed": true })),
        ),
        Err(StoreAnswersError::NotFound) => {
            refused(endpoint_path, request_id, "notFound", "No such page.")
        }
        Err(StoreAnswersError::AlreadyAnswered(_)) | Err(StoreAnswersError::Io(_)) => refused(
            endpoint_path,
            request_id,
            "internalError",
            "Could not save the refreshed page.",
        ),
    }
}

fn refused(
    endpoint_path: String,
    request_id: String,
    code: &'static str,
    message: &str,
) -> RoutedResponse {
    domain_error_response(
        endpoint_path,
        request_id,
        DomainStateError {
            code,
            message: message.to_string(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::super::store::{read_record_shared, retire_page, write_page};
    use serde_json::Value;

    #[test]
    fn record_exists_and_retired_flags_match_page_lifecycle() {
        let dir = tempfile::tempdir().unwrap();
        let missing = "0123456789abcdef0123456789abcdef";
        assert!(read_record_shared(dir.path(), missing).is_none());

        let id = write_page(dir.path(), "Open page", "<p>hello</p>", None, None).unwrap();
        let open = read_record_shared(dir.path(), &id).unwrap();
        assert!(open.get("retiredAt").is_none());

        let replacement = write_page(dir.path(), "Newer page", "<p>v2</p>", None, None).unwrap();
        assert!(retire_page(dir.path(), &id, Some(&replacement)).unwrap());
        let retired = read_record_shared(dir.path(), &id).unwrap();
        assert!(retired.get("retiredAt").and_then(Value::as_str).is_some());
    }
}
