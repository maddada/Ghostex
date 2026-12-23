//! The chat extension routes: a click on an action, a message from a slot page, and the slot page
//! itself, under `/api/ext/v1/chat/` and as `/api/...` RPC doors for clients that reach gxserver
//! through RPCs (the phone over a remote link).
//!
//! | Route | Who | Does |
//! | --- | --- | --- |
//! | `POST /api/ext/v1/chat/action` (`/api/chatExtensionAction`) | your Ghostex apps and phones | Runs an action's handler; answers `ChatExtensionResponse` |
//! | `POST /api/ext/v1/chat/slotMessage` (`/api/chatExtensionSlotMessage`) | your Ghostex apps and phones | Hands a slot page's `ghostex.send(data)` to the slot's `onMessage` |
//! | `GET /api/ext/v1/chat/slot?extension=&session=&slot=&token=` | the page itself, by its token | The slot's HTML with the bridge first in `<head>` |
//! | `/api/chatExtensionSlotPage` `{extension, session, slot}` | your Ghostex apps and phones | The same HTML as JSON `{html, height, revision}`, for a WebView that loads HTML it was given |

use std::{sync::Arc, time::Duration};

use axum::{
    body::Body,
    http::{header, HeaderValue, Response, StatusCode},
};
use ghostex_gx_protocol::chat_extension::{
    ChatExtensionActionRequest, ChatExtensionDraft, ChatExtensionEffect, ChatExtensionResponse,
    ChatExtensionSlotMessageRequest,
};
use serde_json::{json, Value};

use super::engine::{CallOutcome, Command, InvokeKind, HANDLER_LIMIT};
use crate::extensions::{ExtensionError, ExtensionPermission, ExtensionResult};
use crate::server::{routed_json, AppState, RoutedResponse};

pub(crate) const ACTION_RPC_ENDPOINT: &str = "/api/chatExtensionAction";
pub(crate) const SLOT_MESSAGE_RPC_ENDPOINT: &str = "/api/chatExtensionSlotMessage";
pub(crate) const SLOT_PAGE_RPC_ENDPOINT: &str = "/api/chatExtensionSlotPage";

const BRIDGE_JS: &str = include_str!("bridge.js");

/// CDXC:Extensions 2026-12-09 WHY:
/// Slot pages talk to the app only through the host transport the bridge finds (the desktop's
/// `ghostexSlotHost`, the phone's WebView), never over the network, so `connect-src` is `'none'`
/// (stricter than the contract's "slot routes only"): the app, not the page, posts to
/// `chat/slotMessage` with the chat's own draft. The page token in the address is scoped to this
/// one extension's slot pages and opens no other route.
const SLOT_PAGE_CSP: &str = "default-src 'self' 'unsafe-inline' data:; connect-src 'none'; \
     form-action 'none'; base-uri 'none'; frame-src 'none'; object-src 'none'";

fn forbidden(message: &str) -> ExtensionError {
    ExtensionError {
        code: "forbidden",
        message: message.to_string(),
    }
}

fn response(ok: bool, effects: Vec<ChatExtensionEffect>, message: Option<String>) -> Value {
    serde_json::to_value(ChatExtensionResponse {
        ok,
        effects,
        message,
    })
    .unwrap_or_else(|_| json!({ "ok": false }))
}

/// The error code of a handler that did not finish, and of one refused for a missing permission.
const FAILED_CODE: &str = "extensionFailed";
const DENIED_CODE: &str = "permissionDenied";

/// CDXC:Extensions 2026-12-23 WHY: The desktop and web chats read `ok: false` as a failed call and look for its `error` code; without one they take it that Ghostex never answered, so a refused action said "Couldn't reach Ghostex. It may be restarting." Every `ok: false` therefore carries a code. SEE-ALSO: `humanize_unreachable` in packages/gx-chat-core/src/session/reads.rs.
fn coded(code: &str, mut answer: Value) -> Value {
    if let Some(answer) = answer.as_object_mut() {
        answer.insert("error".to_string(), json!(code));
    }
    answer
}

fn failed(message: impl Into<String>) -> Value {
    failed_with(Vec::new(), message)
}

/// [`failed`], with what the handler had already asked for.
fn failed_with(effects: Vec<ChatExtensionEffect>, message: impl Into<String>) -> Value {
    let message = message.into();
    // A handler that let `ctx.ai.quick` or `ctx.session` refuse it.
    let code = if super::refusals::is_refusal(&message) {
        DENIED_CODE
    } else {
        FAILED_CODE
    };
    coded(code, response(false, effects, Some(message)))
}

/// The refusal of a draft change, with whatever else the handler asked for.
fn draft_change_denied(effects: Vec<ChatExtensionEffect>) -> Value {
    let message = super::refusals::CHANGE_MESSAGE.to_string();
    coded(DENIED_CODE, response(false, effects, Some(message)))
}

/// What the handler sees of the draft: all of it with `composer.read`, only its revision without.
fn visible_draft(draft: &ChatExtensionDraft, grants: &[ExtensionPermission]) -> Value {
    if grants.contains(&ExtensionPermission::ComposerRead) {
        json!({ "text": draft.text, "caret": draft.caret, "revision": draft.revision })
    } else {
        json!({ "text": "", "caret": 0, "revision": draft.revision })
    }
}

/// The handler's effects as the client gets them: a draft change only with `composer.write`, and a
/// `replaceDraft` always against the revision of the click (the client asks before overwriting a
/// draft that changed since).
fn checked_effects(
    raw: Vec<Value>,
    draft: &ChatExtensionDraft,
    grants: &[ExtensionPermission],
) -> (Vec<ChatExtensionEffect>, bool) {
    let may_write = grants.contains(&ExtensionPermission::ComposerWrite);
    let mut refused = false;
    let effects = raw
        .into_iter()
        .filter_map(|value| serde_json::from_value::<ChatExtensionEffect>(value).ok())
        .filter_map(|effect| match effect {
            ChatExtensionEffect::ReplaceDraft { text, .. } if may_write => {
                Some(ChatExtensionEffect::ReplaceDraft {
                    text,
                    revision: draft.revision,
                })
            }
            ChatExtensionEffect::InsertDraft { .. } if may_write => Some(effect),
            ChatExtensionEffect::ReplaceDraft { .. } | ChatExtensionEffect::InsertDraft { .. } => {
                refused = true;
                None
            }
            ChatExtensionEffect::Toast { .. } => Some(effect),
            ChatExtensionEffect::Unknown => None,
        })
        .collect();
    (effects, refused)
}

/// Runs one handler and waits for its answer.
async fn invoke(
    state: &AppState,
    kind: InvokeKind,
    extension: &str,
    handler: &str,
    session: &str,
    draft: &ChatExtensionDraft,
    data: Value,
) -> ExtensionResult<Value> {
    let registry = state.extension_registry.clone();
    let id = extension.to_string();
    let target = tokio::task::spawn_blocking(move || registry.scripts().target(&registry, &id))
        .await
        .map_err(|error| ExtensionError::internal(format!("Extension task failed: {error}")))?
        .ok_or_else(|| ExtensionError::not_found(format!("{extension} isn't on.")))?;
    let contributes = target.manifest.contributes.clone().unwrap_or_default();
    let declared = match kind {
        InvokeKind::Action => contributes
            .actions
            .iter()
            .any(|action| action.id == handler),
        InvokeKind::Slot => contributes.slots.iter().any(|slot| slot.id == handler),
    };
    if !declared {
        return Err(ExtensionError::not_found(format!(
            "{} has no {} \"{handler}\".",
            target.manifest.title,
            match kind {
                InvokeKind::Action => "action",
                InvokeKind::Slot => "slot",
            }
        )));
    }
    if matches!(kind, InvokeKind::Slot)
        && data.get("type").and_then(Value::as_str) == Some("__setDraft")
    {
        if !target.grants.contains(&ExtensionPermission::ComposerWrite) {
            return Ok(draft_change_denied(Vec::new()));
        }
        let text = data.get("text").and_then(Value::as_str).unwrap_or_default();
        return Ok(response(
            true,
            vec![ChatExtensionEffect::ReplaceDraft {
                text: text.to_string(),
                revision: draft.revision,
            }],
            None,
        ));
    }
    let (reply, answer) = tokio::sync::oneshot::channel();
    let sent = target.engine.send(Command::Invoke {
        kind,
        id: handler.to_string(),
        event: json!({ "session": session, "draft": visible_draft(draft, &target.grants) }),
        data,
        reply,
    });
    if !sent {
        return Ok(failed(super::refusals::STOPPED));
    }
    let outcome = tokio::time::timeout(HANDLER_LIMIT + Duration::from_secs(5), answer).await;
    Ok(match outcome {
        Ok(Ok(CallOutcome::Done {
            ok,
            effects,
            message,
        })) => {
            let (effects, refused) = checked_effects(effects, draft, &target.grants);
            if refused {
                draft_change_denied(effects)
            } else if ok {
                response(true, effects, message)
            } else {
                failed_with(effects, message.unwrap_or_default())
            }
        }
        Ok(Ok(CallOutcome::TimedOut)) | Err(_) => failed(super::refusals::TOO_LONG),
        Ok(Ok(CallOutcome::Failed(message))) => failed(message),
        Ok(Err(_)) => failed(super::refusals::STOPPED),
    })
}

/// The request itself: the desktop wraps its calls as `{protocolVersion, params}` like every other
/// app call; a bare body works too.
fn unwrap_params(body: Value) -> Value {
    match body {
        Value::Object(mut object) if object.get("params").is_some_and(Value::is_object) => {
            object.remove("params").unwrap_or_default()
        }
        other => other,
    }
}

pub(crate) async fn chat_action(state: &AppState, body: Value) -> ExtensionResult<Value> {
    let request: ChatExtensionActionRequest =
        serde_json::from_value(unwrap_params(body)).map_err(|error| {
            ExtensionError::bad_request(format!(
                "Send {{extension, action, session, draft: {{text, caret, revision}}}}: {error}"
            ))
        })?;
    invoke(
        state,
        InvokeKind::Action,
        &request.extension,
        &request.action,
        &request.session,
        &request.draft,
        Value::Null,
    )
    .await
}

pub(crate) async fn chat_slot_message(state: &AppState, body: Value) -> ExtensionResult<Value> {
    let request: ChatExtensionSlotMessageRequest = serde_json::from_value(unwrap_params(body))
        .map_err(|error| {
            ExtensionError::bad_request(format!(
                "Send {{extension, slot, session, data, draft: {{text, caret, revision}}}}: {error}"
            ))
        })?;
    invoke(
        state,
        InvokeKind::Slot,
        &request.extension,
        &request.slot,
        &request.session,
        &request.draft,
        request.data,
    )
    .await
}

/// The slot's HTML as a whole page, with the bridge as the first script of its `<head>`.
fn slot_document(html: &str) -> String {
    let script = format!("<script>{BRIDGE_JS}</script>");
    let lower = html.to_ascii_lowercase();
    let after_tag = |tag: &str| {
        lower.find(tag).and_then(|start| {
            let rest = &lower[start + tag.len()..];
            // `<head>` or `<head …>`, never `<header>`.
            if !rest.starts_with('>') && !rest.starts_with(char::is_whitespace) {
                return None;
            }
            rest.find('>').map(|end| start + tag.len() + end + 1)
        })
    };
    if let Some(at) = after_tag("<head") {
        return format!("{}{script}{}", &html[..at], &html[at..]);
    }
    if let Some(at) = after_tag("<html") {
        return format!("{}<head>{script}</head>{}", &html[..at], &html[at..]);
    }
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">{script}</head><body>{html}</body></html>"
    )
}

fn query_param(query: Option<&str>, key: &str) -> String {
    query
        .and_then(|query| {
            url::form_urlencoded::parse(query.as_bytes())
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.into_owned())
        })
        .unwrap_or_default()
}

/// `GET /api/ext/v1/chat/slot`: answered before the caller check, by the page token alone.
pub(crate) fn slot_page_response(state: &AppState, query: Option<&str>) -> RoutedResponse {
    let page = state.extension_registry.scripts().slot_page(
        &query_param(query, "extension"),
        &query_param(query, "session"),
        &query_param(query, "slot"),
        &query_param(query, "token"),
    );
    let (status, body) = match page {
        Ok(slot) => (StatusCode::OK, slot_document(&slot.html)),
        Err("unauthorized") => (StatusCode::UNAUTHORIZED, String::new()),
        Err(_) => (StatusCode::NOT_FOUND, String::new()),
    };
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(SLOT_PAGE_CSP),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    RoutedResponse {
        endpoint_path: None,
        response,
    }
}

/// The RPC doors (`/api/chatExtensionAction`, `/api/chatExtensionSlotMessage`,
/// `/api/chatExtensionSlotPage`), for your own devices only, like `/api/extensionPanelAction`.
pub(crate) async fn handle_chat_extension_rpc(
    state: Arc<AppState>,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: Value,
) -> RoutedResponse {
    let error_response = |error: ExtensionError| {
        let status = match error.code {
            "badRequest" => StatusCode::BAD_REQUEST,
            "notFound" => StatusCode::NOT_FOUND,
            "forbidden" => StatusCode::FORBIDDEN,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        routed_json(
            Some(endpoint_path.clone()),
            status,
            crate::protocol::rpc_error(error.code, error.message, Some(request_id.clone())),
        )
    };
    if !caller.is_owner_device() {
        return error_response(forbidden(
            "Chat extensions answer your Ghostex apps and phones only.",
        ));
    }
    let params = match crate::domain::read_domain_rpc_params(&body) {
        Ok(params) => Value::Object(params),
        Err(error) => return error_response(ExtensionError::bad_request(error.message)),
    };
    let outcome = match endpoint_path.as_str() {
        ACTION_RPC_ENDPOINT => chat_action(&state, params).await,
        SLOT_MESSAGE_RPC_ENDPOINT => chat_slot_message(&state, params).await,
        _ => slot_page_json(&state, &params),
    };
    match outcome {
        Ok(result) => routed_json(
            Some(endpoint_path.clone()),
            StatusCode::OK,
            crate::protocol::rpc_success(request_id.clone(), result),
        ),
        Err(error) => error_response(error),
    }
}

fn slot_page_json(state: &AppState, params: &Value) -> ExtensionResult<Value> {
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    let scripts = state.extension_registry.scripts();
    let token = scripts
        .slot_token(text("extension"))
        .ok_or_else(|| ExtensionError::not_found(format!("{} isn't on.", text("extension"))))?;
    let slot = scripts
        .slot_page(text("extension"), text("session"), text("slot"), &token)
        .map_err(|_| ExtensionError::not_found("That slot isn't showing for this chat."))?;
    Ok(json!({
        "html": slot_document(&slot.html),
        "height": slot.height,
        "revision": slot.revision,
    }))
}
